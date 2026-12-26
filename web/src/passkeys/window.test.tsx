// The browser's passkey window, open over a form that asks who it is:
// closing it with the form, going another way meanwhile, and what's said and
// has focus once it, or the server, has answered.
import { act, cleanup, screen, waitFor, within } from "@testing-library/react";
import type { QueryClient } from "@tanstack/react-query";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, onTestFinished, test, vi } from "vitest";
import { pages } from "../ahead";
import {
  broken,
  describedAs,
  focused,
  held,
  locked,
  ok,
  paste,
  press,
  refused,
  type,
  wrongCode,
  wrongPassword,
} from "../forms/testing";
import { forgetDoorShown } from "../signin/Door";
import { nowWatching } from "../signin/session";
import { alex, at, nextFrame, noConnection, settled, start, type Route, UNREACHABLE } from "../testing";
import {
  app,
  both,
  accountServer,
  challenge,
  heldWindow,
  macBook,
  makingOptions,
  meWith,
  sentTo,
  signInServer,
} from "./testing";

// The pages' code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await Promise.all([pages.account(), pages.settings(), import("./SetUpPasskey")]);

beforeEach(() => forgetDoorShown());

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  Reflect.deleteProperty(navigator, "credentials");
});

const TWO_STEP = "POST /api/v1/auth/two-step";
const NONE_USED = "No passkey was used. Try again, or sign in another way.";
const NONE_USED_HERE = "No passkey was used.";
const LOCKED = "Too many wrong codes. Try again in 15 minutes.";
const challenged = ok(challenge);
const refusedPasskey = { status: 422, body: { code: "passkey_refused", message: "That passkey isn't yours." } };
const stopped = {
  status: 422,
  body: { code: "wrong_code", message: "Stopped.", details: { reason: "stopped" } },
};
const codes = Array.from({ length: 10 }, (_, n) => `code-${n}`);
const elsewhere = (to: HTMLElement) => act(() => to.focus());

let client: QueryClient;
const open = (path: string) => void ({ client } = start(path));
/** Answers what's held, and draws what comes of that. */
const answer = async (it: ReturnType<typeof held>, given: Parameters<typeof it.answer>[0]) => {
  await it.answer(given);
  await settled(client);
};
/** The question open, else the page: what Account's own Password form has too isn't meant. */
const form = () => screen.queryByRole("dialog") ?? undefined;

/** Sign-in's second step, with `ways` to take it. */
async function secondStep(ways: string[], more: Record<string, Route> = {}) {
  const sent = signInServer({
    "POST /api/v1/auth/sign-in": () => ({
      status: 401,
      body: { code: "two_step", message: "Confirm it's you.", details: { reason: "two_step", ways, stopped: false } },
    }),
    "POST /api/v1/auth/two-step/passkey": challenged,
    ...more,
  });
  open("/sign-in");
  await type("Sign-in name", "simon");
  await type("Password", "a long password");
  await press("Sign in");
  await screen.findByRole("heading", { name: "Two-step sign-in" });
  return { sent };
}
const passkeyOnly = ["passkey", "recovery"];
const either = ["totp", "passkey", "recovery"];

describe("canceled while the browser's window is open", () => {
  /** Turning two-step on with passkeys, up to the window. */
  async function turningOn(browser: ReturnType<typeof heldWindow>, answer: Route) {
    const sent = accountServer({}, [macBook], {
      "POST /api/v1/account/passkeys/challenge": challenged,
      "POST /api/v1/account/two-step/passkeys": answer,
    });
    open("/account/sign-in");
    await press("Turn on…");
    await userEvent.click(await screen.findByRole("radio", { name: /^Your passkeys/ }));
    await press("Continue");
    const dialog = await screen.findByRole("dialog", { name: "Use your passkeys?" });
    await type("Your password", "a long password");
    await press("Continue", dialog);
    await browser.opened();
    return { sent, dialog };
  }

  test.each([
    ["Cancel", (dialog: HTMLElement) => press("Cancel", dialog)],
    ["Escape", async (dialog: HTMLElement) => void act(() => dialog.dispatchEvent(new Event("cancel")))],
  ])("with %s, two-step isn't turned on, though the passkey is used all the same", async (_, cancel) => {
    const browser = heldWindow({ deaf: true });
    const { sent, dialog } = await turningOn(browser, () => ({ status: 200, body: { recovery_codes: codes } }));
    await cancel(dialog);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(browser.stopped()).toBe(true);
    await browser.answer();
    await settled(client);
    expect(sentTo(sent, "POST /api/v1/account/two-step/passkeys")).toEqual([]);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.queryByText(/Two-step sign-in is on/)).toBeNull();
  });

  test("turning two-step on, sent already: it waits for the answer, and shows the codes", async () => {
    const browser = heldWindow();
    const it = held();
    const { dialog } = await turningOn(browser, it.route);
    await browser.answer();
    await it.sent();
    const cancel = within(dialog).getByRole<HTMLButtonElement>("button", { name: "Cancel" });
    expect(cancel.disabled).toBe(true);
    act(() => void dialog.dispatchEvent(new Event("cancel")));
    await answer(it, { status: 200, body: { recovery_codes: codes } });
    const on = await screen.findByRole("dialog", { name: "Two-step sign-in is on" });
    expect(within(on).getByText("code-0")).toBeTruthy();
  });

  test("a passkey already made isn't added, and the browser is told to forget it", async () => {
    const browser = heldWindow({ deaf: true });
    const sent = accountServer({}, [], {
      "POST /api/v1/account/passkeys/options": () => ({
        status: 200,
        body: { publicKey: { ...makingOptions().body.publicKey, rp: { id: "bosh.example.com", name: "Bosh" } } },
      }),
    });
    open("/account/sign-in");
    await press("Add a passkey…");
    await type("Your password", "a long password");
    await press("Continue");
    await browser.opened();
    await press("Cancel", await screen.findByRole("dialog", { name: /./ }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(browser.stopped()).toBe(true);
    await browser.answer();
    await settled(client);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(sentTo(sent, "POST /api/v1/account/passkeys")).toEqual([]);
    expect(browser.forgotten.mock.calls).toEqual([[{ rpId: "bosh.example.com", credentialId: "k1" }]]);
  });

  test("the app instead, as two-step is set up on the way in: the passkey isn't added", async () => {
    const browser = heldWindow({ deaf: true });
    const sent = accountServer(
      {},
      [],
      {
        "POST /api/v1/account/passkeys/options": makingOptions,
        "POST /api/v1/account/two-step/app": () => ({
          status: 200,
          body: { secret: "ABCD", uri: "otpauth://totp/Bosh", password_needed: false },
        }),
      },
      meWith({ two_step_setup_needed: true }),
    );
    open("/");
    await press("Use a passkey instead");
    await press("Add the passkey");
    await browser.opened();
    await press("Use an authenticator app instead");
    await browser.answer();
    await settled(client);
    expect(sentTo(sent, "POST /api/v1/account/passkeys")).toEqual([]);
    expect(browser.forgotten).toHaveBeenCalledTimes(1);
    expect(screen.getByLabelText("The code your app shows")).toBeTruthy();
  });

  test("proving who it is, nothing is changed", async () => {
    const browser = heldWindow({ deaf: true });
    const sent = accountServer(app, [macBook], { "POST /api/v1/account/passkeys/challenge": challenged }, both);
    open("/account/sign-in");
    await press("Turn off…");
    const dialog = await screen.findByRole("dialog", { name: "Turn off two-step sign-in?" });
    await type("Your password", "a long password");
    await press("Use a passkey instead", dialog);
    await browser.opened();
    await press("Cancel", dialog);
    await browser.answer();
    await settled(client);
    expect(sentTo(sent, "POST /api/v1/account/two-step/off")).toEqual([]);
  });

  test("left as the password is checked before a passkey is added, the browser's window never opens", async () => {
    const browser = heldWindow();
    const it = held();
    accountServer({}, [], { "POST /api/v1/account/passkeys/options": it.route });
    open("/account/sign-in");
    await press("Add a passkey…");
    await type("Your password", "a long password");
    await press("Continue");
    await it.sent();
    act(() => at.navigate("/account/apps"));
    await answer(it, makingOptions());
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(browser.windows).toHaveLength(0);
  });

  describe("as a passkey is named", () => {
    /** The dialog that names one just made. */
    async function naming(it: ReturnType<typeof held>) {
      const browser = heldWindow();
      const sent = accountServer({}, [], {
        "POST /api/v1/account/passkeys/options": makingOptions,
        "POST /api/v1/account/passkeys": it.route,
      });
      open("/account/sign-in");
      await press("Add a passkey…");
      await type("Your password", "a long password");
      await press("Continue", screen.getByRole("dialog"));
      await browser.opened();
      await browser.answer();
      const dialog = await screen.findByRole("dialog", { name: "Name your passkey" });
      return { dialog, sent, client, forgotten: browser.forgotten };
    }
    const escape = (dialog: HTMLElement) => act(() => void dialog.dispatchEvent(new Event("cancel")));

    test.each([
      ["closing it", (dialog: HTMLElement) => escape(dialog)],
      ["leaving the page", () => act(() => at.navigate("/account/apps"))],
    ])("%s has the browser forget it", async (_, leave) => {
      const { dialog, forgotten } = await naming(held());
      leave(dialog);
      await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
      expect(forgotten).toHaveBeenCalledTimes(1);
    });

    test("turned down, it's forgotten once it's closed", async () => {
      const it = held();
      const { dialog, forgotten } = await naming(it);
      await press("Save", dialog);
      await answer(it, refused({ name: "Choose another name." }));
      expect(forgotten).not.toHaveBeenCalled();
      escape(dialog);
      expect(forgotten).toHaveBeenCalledTimes(1);
    });

    test("never sent, it's forgotten once it's closed", async () => {
      const { dialog, sent, forgotten, client } = await naming(held());
      noConnection(client);
      await press("Save", dialog);
      expect(await within(dialog).findByText(UNREACHABLE)).toBeTruthy();
      expect(sentTo(sent, "POST /api/v1/account/passkeys")).toHaveLength(0);
      expect(forgotten).not.toHaveBeenCalled();
      escape(dialog);
      expect(forgotten).toHaveBeenCalledTimes(1);
    });

    test("the answer lost, it isn't forgotten: the server may have it", async () => {
      const it = held();
      const { dialog, sent, forgotten } = await naming(it);
      await press("Save", dialog);
      await it.sent();
      // Its answer may be recovery codes, shown only then.
      escape(dialog);
      expect(screen.getByRole("dialog")).toBe(dialog);
      const before = sentTo(sent, "GET /api/v1/account/passkeys").length;
      await answer(it, broken);
      await waitFor(() => expect(sentTo(sent, "GET /api/v1/account/passkeys").length).toBeGreaterThan(before));
      await press("Save", dialog);
      const read = sentTo(sent, "GET /api/v1/account/passkeys").length;
      await answer(it, {
        status: 422,
        body: { code: "passkey_refused", message: "Start again.", details: { reason: "gone" } },
      });
      expect(await screen.findByRole("dialog", { name: "Your passkey wasn't added" })).toBeTruthy();
      await waitFor(() => expect(sentTo(sent, "GET /api/v1/account/passkeys").length).toBeGreaterThan(read));
      await press("Close", screen.getByRole("dialog"));
      expect(forgotten).not.toHaveBeenCalled();
    });

    test("saved as the page takes up another profile, it isn't forgotten", async () => {
      const it = held();
      const { dialog, forgotten } = await naming(it);
      await press("Save", dialog);
      await it.sent();
      await act(async () => {
        // Answered before the page is drawn again as theirs.
        nowWatching(client, alex as never);
        await it.answer({ status: 200, body: { passkey: macBook } });
      });
      await settled(client);
      expect(dialog.isConnected).toBe(false);
      expect(forgotten).not.toHaveBeenCalled();
    });
  });

  test.each([
    ["turned down, the browser is told to forget it", refused({ name: "Choose another name." }), 1],
    ["its answer lost, the browser isn't told to forget it", broken, 0],
  ])("a passkey made as two-step is set up on the way in: %s", async (_, given, times) => {
    const browser = heldWindow();
    const it = held();
    accountServer(
      {},
      [],
      { "POST /api/v1/account/passkeys/options": makingOptions, "POST /api/v1/account/passkeys": it.route },
      meWith({ two_step_setup_needed: true }),
    );
    open("/");
    await press("Use a passkey instead");
    await press("Add the passkey");
    await browser.opened();
    await browser.answer();
    await answer(it, given);
    expect(browser.forgotten).toHaveBeenCalledTimes(times);
  });

  test("back at sign-in from its second step, they aren't signed in", async () => {
    const browser = heldWindow({ deaf: true });
    const { sent } = await secondStep(passkeyOnly);
    await press("Use your passkey");
    await browser.opened();
    await press("Back to sign in");
    await screen.findByLabelText("Sign-in name");
    await browser.answer();
    await settled(client);
    expect(sentTo(sent, TWO_STEP)).toEqual([]);
    expect(at.current).toMatch(/^\/sign-in/);
  });
});

describe("someone who moved on while the window was open stays where they are", () => {
  /** The password refused after the passkey: to its field, or, once they're at `Cancel`, not. */
  async function refusedAfter(
    button: string,
    it: ReturnType<typeof held>,
    browser: ReturnType<typeof heldWindow>,
    { password, cancel }: { password: HTMLElement; cancel: HTMLElement },
  ) {
    await press(button, form());
    await browser.opened(1);
    await browser.answer();
    await answer(it, wrongPassword);
    await waitFor(() => expect(focused()).toBe(password));
    expect(describedAs()).toMatch(/That isn't your password\./);
    await press(button, form());
    await browser.opened(2);
    elsewhere(cancel);
    await browser.answer();
    await answer(it, wrongPassword);
    await waitFor(() => expect(password.getAttribute("aria-invalid")).toBe("true"));
    await nextFrame();
    expect(focused()).toBe(cancel);
  }

  test.each([
    ["turning two-step off", "Turn off…", "POST /api/v1/account/two-step/off"],
    ["adding another passkey", "Add a passkey…", "POST /api/v1/account/passkeys/options"],
  ])("%s", async (_, opens, route) => {
    const browser = heldWindow();
    const it = held();
    accountServer(app, [macBook], { "POST /api/v1/account/passkeys/challenge": challenged, [route]: it.route }, both);
    open("/account/sign-in");
    await press(opens);
    const dialog = await screen.findByRole("dialog");
    await type("Your password", "not this one");
    await refusedAfter("Use a passkey instead", it, browser, {
      password: within(dialog).getByLabelText("Your password"),
      cancel: within(dialog).getByRole("button", { name: "Cancel" }),
    });
  });

  test("changing the password", async () => {
    const browser = heldWindow();
    const it = held();
    accountServer(
      app,
      [macBook],
      { "POST /api/v1/account/passkeys/challenge": challenged, "POST /api/v1/account/password": it.route },
      both,
    );
    open("/account/sign-in");
    await type("Current password", "not this one");
    await type("New password", "another long password");
    await screen.findByLabelText("Code from your app");
    await refusedAfter("Use a passkey instead", it, browser, {
      password: screen.getByLabelText("Current password"),
      cancel: screen.getByLabelText("New password"),
    });
  });

  test("turning two-step on with passkeys", async () => {
    const browser = heldWindow();
    const it = held();
    accountServer({}, [macBook], {
      "POST /api/v1/account/passkeys/challenge": challenged,
      "POST /api/v1/account/two-step/passkeys": it.route,
    });
    open("/account/sign-in");
    await press("Turn on…");
    await userEvent.click(await screen.findByRole("radio", { name: /^Your passkeys/ }));
    await press("Continue");
    const dialog = await screen.findByRole("dialog", { name: "Use your passkeys?" });
    await type("Your password", "not this one");
    await refusedAfter("Continue", it, browser, {
      password: within(dialog).getByLabelText("Your password"),
      cancel: within(dialog).getByRole("button", { name: "Cancel" }),
    });
  });

  test("confirming for administration, whose server can't be reached", async () => {
    const browser = heldWindow();
    const it = held();
    accountServer(
      app,
      [macBook],
      {
        "GET /api/v1/network/settings": () => ({
          status: 403,
          body: { code: "confirmation_required", message: "Enter your password again to use Settings." },
        }),
        "POST /api/v1/account/passkeys/challenge": challenged,
        "POST /api/v1/auth/confirm": it.route,
      },
      both,
    );
    open("/settings/network");
    const dialog = await screen.findByRole("dialog", { name: "Confirm it's you" });
    await press("Use a passkey", dialog);
    await browser.opened();
    const cancel = within(dialog).getByRole("button", { name: "Cancel" });
    elsewhere(cancel);
    await browser.answer();
    await it.answer(broken);
    expect(await within(dialog).findByText("Something went wrong.")).toBeTruthy();
    expect(focused()).toBe(cancel);
    // A code wrong, once they've gone on, doesn't bring them back either; still there, it does.
    await type("Password", "a long password");
    const code = within(dialog).getByLabelText("Code from your app");
    await paste(code, "111111");
    await press("Confirm", dialog);
    await it.sent();
    const show = within(dialog).getByRole("button", { name: /show/i });
    elsewhere(show);
    await it.answer(wrongCode);
    await waitFor(() => expect(code.getAttribute("aria-invalid")).toBe("true"));
    expect(focused()).toBe(show);
    await paste(code, "111111");
    await press("Confirm", dialog);
    await it.answer(wrongCode);
    await waitFor(() => expect(focused()).toBe(code));
    // So does one sent over the window, opened from the passkey's button.
    await press("Use a passkey", dialog);
    await browser.opened(2);
    await paste(code, "111111");
    await press("Confirm", dialog);
    await it.answer(wrongCode);
    await waitFor(() => expect(focused()).toBe(code));
  });
});

test("confirming for administration, with two-step turned on since: someone who moved on stays there", async () => {
  const it = held();
  let who = meWith();
  const sent = accountServer(
    app,
    [],
    {
      "GET /api/v1/me": () => ({ status: 200, body: who }),
      "GET /api/v1/network/settings": () => ({
        status: 403,
        body: { code: "confirmation_required", message: "Enter your password again to use Settings." },
      }),
      "POST /api/v1/auth/confirm": it.route,
    },
    who,
  );
  open("/settings/network");
  const dialog = await screen.findByRole("dialog", { name: "Confirm it's you" });
  await type("Password", "a long password");
  await press("Confirm", dialog);
  await it.sent();
  const show = within(dialog).getByRole("button", { name: /show/i });
  elsewhere(show);
  who = both;
  await it.answer({
    status: 422,
    body: { code: "wrong_code", message: "Enter a code.", details: { reason: "needed" } },
  });
  expect(await within(dialog).findByLabelText("Code from your app")).toBeTruthy();
  await nextFrame();
  expect(focused()).toBe(show);
  expect(sentTo(sent, "POST /api/v1/auth/confirm")).toHaveLength(1);
});

describe("sign-in's second step", () => {
  test.each([
    ["passkey first", passkeyOnly, "Use your passkey"],
    ["beside the app's code", either, "Use a passkey instead"],
  ])("a passkey the server couldn't check says so, and is tried again, %s", async (_, ways, button) => {
    const browser = heldWindow();
    const it = held();
    const { sent } = await secondStep(ways, { [TWO_STEP]: it.route });
    await press(button);
    await browser.opened(1);
    await browser.answer();
    await answer(it, broken);
    const alert = (words: string) =>
      expect(screen.getAllByRole("alert").filter((a) => a.textContent?.includes(words))).toHaveLength(1);
    alert("Your passkey couldn't be checked. Try again, or sign in another way.");
    alert("Something went wrong.");
    // Focus stays where trying again is.
    const again = screen.getByRole("button", { name: button });
    expect(focused()).toBe(again);
    await press(button);
    await browser.opened(2);
    expect(screen.queryByText(/couldn't be checked/)).toBeNull();
    await browser.answer();
    await answer(it, refusedPasskey);
    alert("That passkey isn't yours.");
    expect(screen.queryByText(/couldn't be checked/)).toBeNull();
    expect(sentTo(sent, TWO_STEP)).toHaveLength(2);
  });

  test("a server that can't be reached for the passkey's challenge says it couldn't be checked too", async () => {
    heldWindow();
    await secondStep(passkeyOnly, {
      "POST /api/v1/auth/two-step/passkey": () => Promise.reject(new TypeError("Failed to fetch")),
    });
    await press("Use your passkey");
    expect(await screen.findByText(/Your passkey couldn't be checked\./)).toBeTruthy();
    expect(screen.getByText(UNREACHABLE)).toBeTruthy();
  });

  test("a code typed stays as a passkey isn't checked, and sending it takes back what was said of the passkey", async () => {
    const browser = heldWindow();
    const it = held();
    await secondStep(either, { [TWO_STEP]: it.route });
    const code = await screen.findByLabelText<HTMLInputElement>("Code from your app");
    await paste(code, "111111");
    await press("Use a passkey instead");
    await browser.opened(1);
    await browser.answer();
    await answer(it, broken);
    expect(code.value).toBe("111 111");
    await press("Use a passkey instead");
    await browser.opened(2);
    await browser.close();
    expect(screen.getByText(NONE_USED)).toBeTruthy();
    await press("Continue");
    await it.sent();
    expect(screen.queryByText(NONE_USED)).toBeNull();
    await answer(it, wrongCode);
    expect(focused()).toBe(code);
    expect(screen.queryByText(NONE_USED)).toBeNull();
  });

  test("a code sent while the window is open closes it, and the passkey isn't sent too", async () => {
    const browser = heldWindow({ deaf: true });
    const it = held();
    const { sent } = await secondStep(either, { [TWO_STEP]: it.route });
    const code = await screen.findByLabelText("Code from your app");
    await press("Use a passkey instead");
    await browser.opened();
    await paste(code, "111111");
    await press("Continue");
    await it.sent();
    expect(browser.stopped()).toBe(true);
    await browser.answer();
    await answer(it, wrongCode);
    expect(sentTo(sent, TWO_STEP).map((s) => s.body)).toEqual([{ code: "111111" }]);
    expect(screen.queryByText(NONE_USED)).toBeNull();
  });

  test("a code sent over the open window, and wrong, takes focus", async () => {
    const browser = heldWindow();
    const it = held();
    await secondStep(either, { [TWO_STEP]: it.route });
    const code = await screen.findByLabelText("Code from your app");
    await press("Use a passkey instead");
    await browser.opened();
    await paste(code, "111111");
    await press("Continue");
    await answer(it, wrongCode);
    await waitFor(() => expect(focused()).toBe(code));
  });

  test("too many wrong codes: none is sent, a passkey still is, and the wait goes on, then ends by itself", async () => {
    const browser = heldWindow();
    const it = held();
    const { sent } = await secondStep(either, { [TWO_STEP]: it.route });
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const code = await screen.findByLabelText<HTMLInputElement>("Code from your app");
    await paste(code, "111111");
    await press("Continue");
    await answer(it, locked);
    const [alert] = screen.getAllByRole("alert");
    expect(alert!.textContent).toBe(LOCKED);
    // Said once: nothing in the live region changes as the wait goes on.
    const changes = vi.fn();
    const watch = new MutationObserver(changes);
    watch.observe(alert!, { childList: true, characterData: true, subtree: true });
    onTestFinished(() => watch.disconnect());
    await act(() => vi.advanceTimersByTimeAsync(60_000));
    expect(code.readOnly).toBe(true);
    await userEvent.type(code, "{Enter}");
    await press("Continue");
    expect(sentTo(sent, TWO_STEP)).toHaveLength(1);
    await press("Use a passkey instead");
    await browser.opened();
    await browser.answer();
    await answer(it, refusedPasskey);
    expect(alert!.textContent).toBe(LOCKED);
    expect(code.readOnly).toBe(true);
    expect(changes).not.toHaveBeenCalled();
    await act(() => vi.advanceTimersByTimeAsync(14 * 60_000));
    expect(alert!.textContent).toBe("");
    expect(code.readOnly).toBe(false);
    // What the passkey came to isn't the wait's to clear.
    expect(screen.getByText("That passkey isn't yours.")).toBeTruthy();
  });

  test("the app's codes stopping gives the recovery code focus", async () => {
    heldWindow();
    const it = held();
    await secondStep(either, { [TWO_STEP]: it.route });
    await paste(await screen.findByLabelText("Code from your app"), "111111");
    await press("Continue");
    await answer(it, stopped);
    const recovery = await screen.findByLabelText("Recovery code");
    await nextFrame();
    expect(focused()).toBe(recovery);
    expect(describedAs()).toMatch(/so enter a recovery code/);
  });
});

test("on the sign-in page, what a passkey came to goes once a password is sent", async () => {
  const browser = heldWindow();
  const it = held();
  signInServer({ "POST /api/v1/auth/sign-in": it.route });
  open("/sign-in");
  await press("Sign in with a passkey");
  await browser.opened();
  await browser.close();
  expect(screen.getByText(NONE_USED)).toBeTruthy();
  await type("Sign-in name", "simon");
  await type("Password", "a long password");
  await press("Sign in");
  await it.sent();
  expect(screen.queryByText(NONE_USED)).toBeNull();
  await answer(it, broken);
});

describe("forms that ask for a code", () => {
  const fill = { "Your password": "a long password" };
  const forms: [string, string, string, string, Record<string, string>][] = [
    ["turning two-step off", "Turn off…", "Turn it off", "POST /api/v1/account/two-step/off", fill],
    ["adding a passkey", "Add a passkey…", "Continue", "POST /api/v1/account/passkeys/options", fill],
    [
      "changing the password",
      "",
      "Change password",
      "POST /api/v1/account/password",
      { "Current password": "a long password", "New password": "another long password" },
    ],
  ];

  async function opened([, opens, , route, fields]: (typeof forms)[number]) {
    const browser = heldWindow();
    const it = held();
    const sent = accountServer(
      app,
      [macBook],
      { "POST /api/v1/account/passkeys/challenge": challenged, [route]: it.route },
      both,
    );
    open("/account/sign-in");
    if (opens) await press(opens);
    for (const [label, text] of Object.entries(fields)) await type(label, text);
    if (opens) await screen.findByRole("dialog");
    const code = await (form() ? within(form()!) : screen).findByLabelText<HTMLInputElement>("Code from your app");
    return { browser, it, code, tries: () => sentTo(sent, route).length };
  }

  test.each(forms)("%s: none is sent during the wait, but a passkey is", async (...asked) => {
    const { browser, it, code, tries } = await opened(asked);
    const send = asked[2];
    vi.useFakeTimers({ shouldAdvanceTime: true });
    await paste(code, "111111");
    await press(send, form());
    await answer(it, locked);
    expect(screen.getByText(LOCKED)).toBeTruthy();
    expect((form() ? within(form()!) : screen).getByRole("button", { name: send }).getAttribute("aria-disabled")).toBe(
      "true",
    );
    await userEvent.type(code, "{Enter}");
    await press(send, form());
    expect(tries()).toBe(1);
    await press("Use a passkey instead", form());
    await browser.opened();
    await browser.answer();
    await answer(it, wrongPassword);
    expect(tries()).toBe(2);
    expect(screen.getByText(LOCKED)).toBeTruthy();
    expect(code.readOnly).toBe(true);
    await press("Use a passkey instead", form());
    await browser.opened(2);
    await browser.answer();
    await answer(it, broken);
    expect(screen.getByText("Something went wrong.")).toBeTruthy();
    expect(screen.getByText(LOCKED)).toBeTruthy();
    await act(() => vi.advanceTimersByTimeAsync(15 * 60_000));
    expect(screen.queryByText(LOCKED)).toBeNull();
    expect(code.readOnly).toBe(false);
    // The wrong one isn't there to be sent again.
    expect(code.value).toBe("");
  });

  test.each(forms)("%s: that no passkey was used goes once a code is sent", async (...asked) => {
    const { browser, it, code } = await opened(asked);
    await press("Use a passkey instead", form());
    await browser.opened();
    await browser.close();
    expect(screen.getByText(NONE_USED_HERE)).toBeTruthy();
    await paste(code, "111111");
    await press(asked[2], form());
    await it.sent();
    expect(screen.queryByText(NONE_USED_HERE)).toBeNull();
    await answer(it, wrongCode);
    expect(screen.queryByText(NONE_USED_HERE)).toBeNull();
  });
});

test("two-step turned on elsewhere as a passkey's added: its field shows, and has focus", async () => {
  heldWindow();
  let on = false;
  accountServer({}, [], {
    "GET /api/v1/me": () => ({ status: 200, body: on ? both : meWith() }),
    "GET /api/v1/account/two-step": () => ({
      status: 200,
      body: {
        on: false,
        required: false,
        stopped: false,
        recovery_codes_left: 0,
        recovery_codes_due: false,
        ...(on && app),
      },
    }),
    "POST /api/v1/account/passkeys/options": () => {
      on = true;
      return { status: 422, body: { code: "wrong_code", message: "Enter a code.", details: { reason: "needed" } } };
    },
  });
  open("/account/sign-in");
  await press("Add a passkey…");
  const dialog = await screen.findByRole("dialog");
  await type("Your password", "a long password");
  await press("Continue", dialog);
  await waitFor(() => expect(document.querySelector("dialog input:not([type=password])")).toBeTruthy());
  await waitFor(() => expect(focused()).toBe(document.querySelector("dialog input:not([type=password])")));
});

describe("Account → Email's question", () => {
  const ROUTE = "POST /api/v1/account/email";
  async function removing(it: ReturnType<typeof held>) {
    const sent = accountServer(
      app,
      [macBook],
      {
        "GET /api/v1/auth/sso": () => ({ status: 200, body: { ways: [] } }),
        "GET /api/v1/account/email": () => ({ status: 200, body: { pending: "alex@example.com" } }),
        "POST /api/v1/account/passkeys/challenge": challenged,
        [ROUTE]: it.route,
      },
      both,
    );
    open("/account/email");
    await press("Remove address…");
    const dialog = await screen.findByRole("dialog");
    await type("Current password", "a long password");
    const code = await within(dialog).findByLabelText<HTMLInputElement>("Code from your app");
    return { sent, dialog, code };
  }

  test("a wrong code takes focus, unless they moved on, and none is sent during the wait", async () => {
    heldWindow();
    const it = held();
    const { sent, dialog, code } = await removing(it);
    const send = within(dialog).getByRole("button", { name: /^Remove/ });
    await paste(code, "111111");
    await userEvent.click(send);
    await answer(it, wrongCode);
    await waitFor(() => expect(focused()).toBe(code));
    expect(describedAs()).toMatch(/Codes change every 30 seconds/);
    const show = within(dialog).getByRole("button", { name: /show/i });
    await paste(code, "111111");
    await userEvent.click(send);
    await it.sent();
    elsewhere(show);
    await answer(it, wrongCode);
    await nextFrame();
    expect(focused()).toBe(show);
    await paste(code, "111111");
    await userEvent.click(send);
    await answer(it, locked);
    expect(within(dialog).getByText(LOCKED)).toBeTruthy();
    expect(code.readOnly).toBe(true);
    await userEvent.type(code, "{Enter}");
    await userEvent.click(send);
    expect(sentTo(sent, ROUTE)).toHaveLength(3);
  });

  test("a wrong password is said at its field, which takes focus", async () => {
    const it = held();
    const { dialog, code } = await removing(it);
    const password = within(dialog).getByLabelText("Current password");
    await paste(code, "111111");
    await press(/^Remove/, dialog);
    await answer(it, wrongPassword);
    await waitFor(() => expect(focused()).toBe(password));
    expect(describedAs()).toMatch(/That isn't your password\./);
    expect(within(dialog).queryByRole("alert")).toBeNull();
    await userEvent.paste("!");
    expect(password.getAttribute("aria-invalid")).not.toBe("true");
  });

  test("canceled while the window is open, the address stays", async () => {
    const browser = heldWindow({ deaf: true });
    const { sent, dialog } = await removing(held());
    await press("Use a passkey instead", dialog);
    await browser.opened();
    await press("Cancel", dialog);
    expect(screen.queryByRole("dialog")).toBeNull();
    await browser.answer();
    await settled(client);
    expect(sentTo(sent, ROUTE)).toEqual([]);
  });
});
