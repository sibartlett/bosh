// A passkey sent to be added whose answer is lost: it may be in the list
// all the same, so the list is read before anything's said of it.
import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { broken, held, press, refused, type } from "../forms/testing";
import { forgetDoorShown } from "../signin/Door";
import { settled, start, type Route } from "../testing";
import { accountServer, heldWindow, HERE, macBook, makingOptions, meWith, sentTo } from "./testing";

beforeEach(() => forgetDoorShown());

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  Reflect.deleteProperty(navigator, "credentials");
});

const ADD = "POST /api/v1/account/passkeys";
const RENAME = "PATCH /api/v1/account/passkeys/pk1";
const LIST = "GET /api/v1/account/passkeys";
const gone = {
  status: 422,
  body: { code: "passkey_refused", message: "Start again.", details: { reason: "gone" } },
};
const MAYBE = /Bosh may not have it, so it may not sign you in\. Try again\./;

/** The server's list, which a test adds to. */
function listed() {
  const keys: unknown[] = [];
  const list = () => ({ status: 200, body: { passkeys: keys, at_most: 10, address: HERE.address, name: HERE.name } });
  return { keys, list };
}

describe("naming one, in Account", () => {
  async function naming(adding: Route, list: Route, more: Record<string, Route> = {}) {
    const browser = heldWindow();
    const sent = accountServer({}, [], {
      "POST /api/v1/account/passkeys/options": makingOptions,
      [ADD]: adding,
      [LIST]: list,
      [RENAME]: () => ({ status: 204 }),
      ...more,
    });
    const { client } = start("/account/sign-in");
    await press("Add a passkey…");
    await type("Your password", "a long password");
    await press("Continue", screen.getByRole("dialog"));
    await browser.opened();
    await browser.answer();
    const dialog = await screen.findByRole("dialog", { name: "Name your passkey" });
    const name = within(dialog).getByRole<HTMLInputElement>("textbox");
    await userEvent.clear(name);
    await userEvent.paste("MacBook");
    return { browser, sent, client, dialog, name };
  }

  test("in the list all the same, it's added", async () => {
    const it = held();
    const { keys, list } = listed();
    const { dialog, client, sent, browser } = await naming(it.route, list);
    await press("Save", dialog);
    await it.sent();
    keys.push(macBook);
    await it.answer(broken);
    await settled(client);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByText(/Added MacBook\./)).toBeTruthy();
    expect(sentTo(sent, ADD)).toHaveLength(1);
    expect(browser.forgotten).not.toHaveBeenCalled();
  });

  test("added once the list was read, the next Save finds it, by its new name, and none is said not to be made", async () => {
    const it = held();
    const { keys, list } = listed();
    const { dialog, client, name, sent } = await naming(it.route, list);
    await press("Save", dialog);
    await it.answer(broken);
    await settled(client);
    expect(within(dialog).getByText(MAYBE)).toBeTruthy();
    expect(name.value).toBe("MacBook");
    keys.push(macBook);
    await userEvent.clear(name);
    await userEvent.paste("MacBook Pro");
    await press("Save", dialog);
    await settled(client);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(sentTo(sent, ADD)).toHaveLength(1);
    expect(sentTo(sent, RENAME).map((s) => s.body)).toEqual([{ name: "MacBook Pro" }]);
  });

  test("one there before with its name isn't it: the browser's own is said not to be in the list", async () => {
    const it = held();
    const { keys, list } = listed();
    keys.push(macBook);
    const { dialog, client, browser } = await naming(it.route, list);
    await press("Save", dialog);
    await it.answer(broken);
    await settled(client);
    await press("Save", dialog);
    await it.answer(gone);
    await settled(client);
    const lost = screen.getByRole("dialog", { name: "Your passkey wasn't added" });
    expect(within(lost).getByText(/Remove it from the device/)).toBeTruthy();
    expect(browser.forgotten).not.toHaveBeenCalled();
  });

  test("with the list not read either, it says what's not known, and nothing is sent until it is", async () => {
    const it = held();
    let reads = true;
    const { keys, list } = listed();
    const { dialog, client, sent } = await naming(it.route, () => (reads ? list() : broken));
    await press("Save", dialog);
    await it.sent();
    reads = false;
    keys.push(macBook);
    await it.answer(broken);
    await settled(client);
    expect(within(dialog).getByText(MAYBE)).toBeTruthy();
    await press("Save", dialog);
    await settled(client);
    expect(sentTo(sent, ADD)).toHaveLength(1);
    reads = true;
    await press("Save", dialog);
    await settled(client);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(sentTo(sent, ADD)).toHaveLength(1);
  });

  test("the new name's answer lost too, it's added all the same", async () => {
    const it = held();
    const { keys, list } = listed();
    const { dialog, client, name, sent } = await naming(it.route, list, { [RENAME]: () => broken });
    await press("Save", dialog);
    await it.answer(broken);
    await settled(client);
    keys.push(macBook);
    await userEvent.clear(name);
    await userEvent.paste("MacBook Pro");
    await press("Save", dialog);
    await settled(client);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByText(/Added MacBook\./)).toBeTruthy();
    expect(sentTo(sent, ADD)).toHaveLength(1);
  });

  test("one of its name added on another device since the page was read isn't it", async () => {
    const it = held();
    const { keys, list } = listed();
    let options = false;
    const { dialog, client } = await naming(it.route, list, {
      "POST /api/v1/account/passkeys/options": () => {
        if (!options) keys.push(macBook);
        options = true;
        return makingOptions();
      },
    });
    await press("Save", dialog);
    await it.answer(broken);
    await settled(client);
    expect(within(dialog).getByText(MAYBE)).toBeTruthy();
  });

  test("two-step having come on with it, that's said, and where to make the codes its answer had", async () => {
    const it = held();
    const { keys, list } = listed();
    let on = false;
    const { dialog, client } = await naming(it.route, list, {
      "GET /api/v1/account/two-step": () => ({
        status: 200,
        body: { on, required: on, stopped: false, recovery_codes_left: on ? 10 : 0, recovery_codes_due: false },
      }),
    });
    await press("Save", dialog);
    await it.sent();
    keys.push(macBook);
    on = true;
    await it.answer(broken);
    await settled(client);
    expect(screen.getByText(/Added MacBook\..*so make new ones in Account → Sign-in\./)).toBeTruthy();
  });

  test("turned down, the list isn't asked", async () => {
    const it = held();
    const { list } = listed();
    const { dialog, client, sent } = await naming(it.route, list);
    await press("Save", dialog);
    await it.sent();
    const read = sentTo(sent, LIST).length;
    await it.answer(refused({ name: "Choose another name." }));
    await settled(client);
    expect(sentTo(sent, LIST)).toHaveLength(read);
    expect(within(dialog).queryByText(MAYBE)).toBeNull();
  });
});

describe("as two-step is set up on the way in", () => {
  async function adding(it: ReturnType<typeof held>, list: Route) {
    const browser = heldWindow();
    const sent = accountServer(
      {},
      [],
      {
        "POST /api/v1/account/passkeys/options": makingOptions,
        [ADD]: it.route,
        [LIST]: list,
        [RENAME]: () => ({ status: 204 }),
      },
      meWith({ two_step_setup_needed: true }),
    );
    const { client } = start("/");
    await press("Use a passkey instead");
    const name = await screen.findByRole<HTMLInputElement>("textbox");
    await userEvent.clear(name);
    await userEvent.paste("MacBook");
    await press("Add the passkey");
    await browser.opened();
    await browser.answer();
    await it.sent();
    return { client, sent, browser };
  }

  test("in the list all the same, it's set up, and new recovery codes are asked for", async () => {
    const it = held();
    const { keys, list } = listed();
    const { client, sent } = await adding(it, list);
    keys.push(macBook);
    await it.answer(broken);
    await settled(client);
    expect(screen.getByRole("heading", { name: "Your passkey was added" })).toBeTruthy();
    expect(sentTo(sent, ADD)).toHaveLength(1);
  });

  test("not in the list, it says the browser made one, and another try asks the list first", async () => {
    const it = held();
    const { keys, list } = listed();
    const { client, sent, browser } = await adding(it, list);
    await it.answer(broken);
    await settled(client);
    expect(screen.getByText(MAYBE)).toBeTruthy();
    keys.push(macBook);
    const name = screen.getByRole("textbox");
    await userEvent.clear(name);
    await userEvent.paste("Work laptop");
    await press("Add the passkey");
    await settled(client);
    await waitFor(() => expect(screen.getByRole("heading", { name: "Your passkey was added" })).toBeTruthy());
    expect(browser.windows).toHaveLength(1);
    expect(sentTo(sent, ADD)).toHaveLength(1);
    expect(sentTo(sent, RENAME).map((s) => s.body)).toEqual([{ name: "Work laptop" }]);
  });

  test("the browser's window closed at the next try, the first one is still said", async () => {
    const it = held();
    const { client, browser } = await adding(it, listed().list);
    await it.answer(broken);
    await settled(client);
    await press("Add the passkey");
    await browser.opened(2);
    await browser.close();
    expect(await screen.findByText("No passkey was made")).toBeTruthy();
    expect(screen.getByText(MAYBE)).toBeTruthy();
  });
});
