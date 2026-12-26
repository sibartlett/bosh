import { act, cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, onTestFinished, test, vi } from "vitest";
import { describedAs, focused, held, locked, ok, press, wrongCode, wrongPassword } from "../forms/testing";
import { limitsServer, ratings } from "../limits/testing";
import { forgetShellShown } from "../shell/Shell";
import { setTvMode, stopTv } from "../shell/tv";
import { at, events, framesAtOnce, noConnection, serve, settled, start, UNREACHABLE, type Route } from "../testing";
import { forgetLabelsOpened } from "../limits/Labels";
import { i18n } from "../i18n";
import { challenge, HERE, heldWindow } from "../passkeys/testing";
import { pages } from "../ahead";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.settings();

const SIMON_A = "a0000000-0000-4000-8000-000000000001";
const JORDAN_A = "a0000000-0000-4000-8000-000000000002";
const PRIYA_A = "a0000000-0000-4000-8000-000000000003";
const MARCUS_A = "a0000000-0000-4000-8000-000000000004";
const SIMON = "p0000000-0000-4000-8000-000000000001";
const KIDS = "p0000000-0000-4000-8000-000000000002";
const JORDAN = "p0000000-0000-4000-8000-000000000003";
const PRIYA = "p0000000-0000-4000-8000-000000000004";
const MILA = "p0000000-0000-4000-8000-000000000005";
const MARCUS = "p0000000-0000-4000-8000-000000000006";

const profile = (id: string, account: string, name: string, more: Record<string, unknown> = {}) => ({
  id,
  account,
  name,
  role: "member",
  main: false,
  has_pin: false,
  subtitles: "foreign",
  picture: null,
  created: "2026-10-02T09:12:00Z",
  ...more,
});

const account = (id: string, name: string, profiles: unknown[], more: Record<string, unknown> = {}) => ({
  id,
  name,
  home: false,
  password: true,
  password_change_needed: false,
  two_step: false,
  two_step_required: false,
  created: "2026-10-02T09:12:00Z",
  last_seen: "2026-11-20T20:40:00Z",
  profiles,
  passkeys: 0,
  ...more,
  // Two-step on is with an app, and a second step, unless said otherwise.
  two_step_app: more.two_step_app ?? more.two_step ?? false,
  has_second_step: more.has_second_step ?? more.two_step ?? false,
});

const simonA = account(
  SIMON_A,
  "simon",
  [profile(SIMON, SIMON_A, "Simon", { role: "owner", main: true }), profile(KIDS, SIMON_A, "Kids", { has_pin: true })],
  { home: true },
);
const jordanA = account(
  JORDAN_A,
  "jordan",
  [profile(JORDAN, JORDAN_A, "Jordan", { role: "administrator", main: true })],
  { home: true, two_step: true },
);
const priyaA = account(PRIYA_A, "priya.n", [
  profile(PRIYA, PRIYA_A, "Priya", { main: true }),
  profile(MILA, PRIYA_A, "Mila"),
]);
const marcusA = account(MARCUS_A, "marcus", [profile(MARCUS, MARCUS_A, "Marcus", { main: true })], {
  disabled: "2026-11-01T09:00:00Z",
});
const household = [simonA, jordanA, priyaA, marcusA];

const ownerMe = {
  account: { id: SIMON_A, name: "simon", password_change_needed: false },
  profile: { id: SIMON, name: "Simon", role: "owner", main: true },
};
const jordanMe = {
  account: { id: JORDAN_A, name: "jordan", password_change_needed: false },
  profile: { id: JORDAN, name: "Jordan", role: "administrator", main: true },
};

const movies = { id: "l1", name: "Movies", kind: "movies", hidden: false };
const kidsMovies = { id: "l2", name: "Kids Movies", kind: "movies", hidden: false };

function signedIn(more: Record<string, Route> = {}, who: unknown = ownerMe, accounts: unknown[] = household) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: who }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [movies, kidsMovies] } }),
    "GET /api/v1/accounts": () => ({ status: 200, body: accounts }),
    "GET /api/v1/invitations": () => ({ status: 200, body: [] }),
    ...Object.fromEntries(
      (accounts as { id: string }[]).map((a) => [`GET /api/v1/accounts/${a.id}`, () => ({ status: 200, body: a })]),
    ),
    ...Object.fromEntries(
      (accounts as { id: string }[]).map((a) => [
        `GET /api/v1/accounts/${a.id}/sessions`,
        () => ({ status: 200, body: [] }),
      ]),
    ),
    ...more,
  });
}

const sentTo = (sent: { route: string; body: unknown }[], route: string) => sent.filter((s) => s.route === route);

beforeEach(() => {
  vi.stubGlobal("scrollTo", vi.fn());
});

afterEach(() => {
  forgetLabelsOpened();
  cleanup();
  vi.unstubAllGlobals();
  forgetShellShown();
});

test("the accounts list: two lines each, an account versus a profile, and filters with their counts", async () => {
  signedIn();
  start("/settings/users");
  const list = await screen.findByRole("list", { name: "Accounts" });
  const rows = within(list)
    .getAllByRole("listitem")
    .filter((li) => li.parentElement === list);
  // The owner, administrators, members, then those disabled.
  expect(
    rows.map((r) => within(r).getAllByRole("strong")[0]?.textContent ?? r.querySelector("strong")?.textContent),
  ).toEqual(["Simon", "Jordan", "Priya", "Marcus"]);
  expect(within(rows[0]!).getByText("Owner")).toBeTruthy();
  expect(within(rows[1]!).getByText("Administrator")).toBeTruthy();
  expect(within(rows[1]!).getByText("Two-step")).toBeTruthy();
  expect(within(rows[0]!).getByText("Home network")).toBeTruthy();
  expect(within(rows[0]!).getByText("2 profiles")).toBeTruthy();
  expect(within(rows[2]!).queryByText("Member")).toBeNull();
  expect(within(rows[3]!).getByText("Disabled")).toBeTruthy();
  // Its own + Profile, named for the account; none on a disabled one.
  expect(within(rows[2]!).getByRole("button", { name: "Add a profile to Priya's account" })).toBeTruthy();
  expect(within(rows[3]!).queryByRole("button")).toBeNull();
  expect(screen.getByText(/is a person who signs in/)).toBeTruthy();
  expect(screen.getByText(/is someone watching on an account/)).toBeTruthy();
  expect(screen.getByText("4 accounts, 6 profiles")).toBeTruthy();
  // Three segments; Away from home and Disabled in More.
  const filter = screen.getByRole("group", { name: "Show" });
  expect(
    within(filter)
      .getAllByRole("radio")
      .map((r) => r.closest("label")?.textContent),
  ).toEqual(["Everyone 4", "Administrators 2", "No second step 2"]);
  await userEvent.click(within(filter).getByLabelText("Administrators 2"));
  expect(screen.getByText("2 of 4 accounts")).toBeTruthy();
  await userEvent.selectOptions(screen.getByLabelText("More ways to show accounts"), "Away from home (1)");
  expect(within(screen.getByRole("list", { name: "Accounts" })).getByText("Priya")).toBeTruthy();
  expect(screen.getByText("1 of 4 accounts")).toBeTruthy();
  // A household of 3 has no search; one of 30 has.
  expect(screen.queryByLabelText("Find an account")).toBeNull();
});

test("a household of 30 can be searched by sign-in or profile name", async () => {
  const many = Array.from({ length: 30 }, (_, n) =>
    account(`a${String(n).padStart(7, "0")}-0000-4000-8000-000000000000`, `person${n}`, [
      profile(`p${n}`, "x", n === 7 ? "Grandad" : `Person ${n}`, { main: true }),
    ]),
  );
  signedIn({}, ownerMe, many);
  start("/settings/users");
  const find = await screen.findByLabelText("Find an account");
  await userEvent.type(find, "grand");
  expect(screen.getByText("1 of 30 accounts")).toBeTruthy();
  await userEvent.clear(find);
  await userEvent.type(find, "nobody");
  expect(screen.getByText("No account matches “nobody”.")).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Show everyone" }));
  expect(screen.getByText("30 accounts, 30 profiles")).toBeTruthy();
});

test("+ Profile adds a profile at its main profile's limits, and opens it to narrow them", async () => {
  const mila2 = profile("p-new", SIMON_A, "Robin");
  const sent = signedIn({
    ...limitsServer("p-new").routes,
    [`POST /api/v1/accounts/${SIMON_A}/profiles`]: () => ({ status: 201, body: mila2 }),
  });
  start("/settings/users");
  await userEvent.click(await screen.findByRole("button", { name: "Add a profile to Simon's account" }));
  const dialog = await screen.findByRole("dialog", { name: "Add a profile to Simon's account" });
  expect(
    within(dialog).getByText(/as an administrator, that's every library and rating, so narrow them on the next page/),
  ).toBeTruthy();
  const add = within(dialog).getByRole("button", { name: "Add, then set limits" });
  expect(add.getAttribute("aria-disabled")).toBe("true");
  await userEvent.type(within(dialog).getByLabelText("Name"), " {Enter}");
  expect(await within(dialog).findByText("Give the profile a name.")).toBeTruthy();
  await userEvent.type(within(dialog).getByLabelText("Name"), "Robin");
  await userEvent.click(within(dialog).getByRole("button", { name: "Add, then set limits" }));
  await waitFor(() => expect(at.current).toBe(`/settings/users/a/${SIMON_A}/p-new`));
  expect(sentTo(sent, `POST /api/v1/accounts/${SIMON_A}/profiles`)[0]?.body).toEqual({ name: "Robin" });
});

test("a member's account says a new profile can only narrow its limits", async () => {
  signedIn();
  start("/settings/users");
  await userEvent.click(await screen.findByRole("button", { name: "Add a profile to Priya's account" }));
  const dialog = await screen.findByRole("dialog", { name: "Add a profile to Priya's account" });
  expect(within(dialog).getByText(/starts with Priya's limits, and can only narrow them/)).toBeTruthy();
});

test("an account is disabled after asking, and enabled again", async () => {
  let current = { ...priyaA };
  const sent = signedIn({
    [`GET /api/v1/accounts/${PRIYA_A}`]: () => ({ status: 200, body: current }),
    [`PATCH /api/v1/accounts/${PRIYA_A}`]: (body) => {
      const { disabled } = body as { disabled: boolean };
      current = { ...current, disabled: disabled ? "2026-11-26T09:00:00Z" : undefined } as typeof current;
      return { status: 200, body: current };
    },
  });
  start(`/settings/users/a/${PRIYA_A}`);
  await userEvent.click(await screen.findByRole("button", { name: "Disable…" }));
  const dialog = await screen.findByRole("dialog", { name: "Disable Priya?" });
  expect(within(dialog).getByText(/Nothing is removed/)).toBeTruthy();
  await userEvent.click(within(dialog).getByRole("button", { name: "Disable the account" }));
  await waitFor(() =>
    expect(sentTo(sent, `PATCH /api/v1/accounts/${PRIYA_A}`).map((s) => s.body)).toEqual([{ disabled: true }]),
  );
  await userEvent.click(await screen.findByRole("button", { name: "Enable the account" }));
  await waitFor(() =>
    expect(sentTo(sent, `PATCH /api/v1/accounts/${PRIYA_A}`).map((s) => s.body)).toEqual([
      { disabled: true },
      { disabled: false },
    ]),
  );
});

test("deleting an account says what goes with it, then goes back to the list", async () => {
  const sent = signedIn({ [`DELETE /api/v1/accounts/${PRIYA_A}`]: () => ({ status: 204 }) });
  start(`/settings/users/a/${PRIYA_A}`);
  await userEvent.click(await screen.findByRole("button", { name: "Delete the account…" }));
  const dialog = await screen.findByRole("dialog", { name: "Delete Priya's account (priya.n)?" });
  expect(within(dialog).getByText("2 profiles: Priya and Mila")).toBeTruthy();
  expect(within(dialog).getByText(/Requests they made stay/)).toBeTruthy();
  // Cancel has focus: the safe choice.
  expect(document.activeElement?.textContent).toBe("Cancel");
  await userEvent.click(within(dialog).getByRole("button", { name: "Delete priya.n and 2 profiles" }));
  await waitFor(() => expect(at.current).toBe("/settings/users"));
  expect(sentTo(sent, `DELETE /api/v1/accounts/${PRIYA_A}`)).toHaveLength(1);
  expect(await screen.findByText("Deleted priya.n.")).toBeTruthy();
});

test("nobody disables or deletes their own account, or the owner's", async () => {
  signedIn();
  start(`/settings/users/a/${SIMON_A}`);
  expect(
    await screen.findByText(/The owner's account can't be disabled or deleted. To leave, hand ownership/),
  ).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Disable…" })).toBeNull();
  cleanup();
  signedIn({}, jordanMe);
  start(`/settings/users/a/${JORDAN_A}`);
  expect(await screen.findByText("Nobody disables or deletes their own account.")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Delete the account…" })).toBeNull();
});

test("an administrator who isn't the owner can't manage an account holding an administrator", async () => {
  const other = account("a-other", "lee", [profile("p-lee", "a-other", "Lee", { role: "administrator", main: true })]);
  signedIn({}, jordanMe, [...household, other]);
  start("/settings/users/a/a-other");
  expect(await screen.findByText("Only Simon, the owner, manages an account with an administrator.")).toBeTruthy();
  expect((screen.getByRole("button", { name: "Disable…" }) as HTMLButtonElement).disabled).toBe(true);
  expect((screen.getByRole("button", { name: "Delete the account…" }) as HTMLButtonElement).disabled).toBe(true);
  expect((screen.getByRole("button", { name: "Set a new password…" }) as HTMLButtonElement).disabled).toBe(true);
  expect((screen.getByRole("switch", { name: "Lives here" }) as HTMLButtonElement).disabled).toBe(true);
  cleanup();
  // Nor add, delete or unlock its profiles, or list it to add one to.
  signedIn({ ...limitsServer("p-kid").routes }, jordanMe, [
    ...household,
    { ...other, profiles: [...other.profiles, profile("p-kid", "a-other", "Kid", { has_pin: true })] },
  ]);
  start("/settings/users/a/a-other/p-kid");
  expect(await screen.findByRole("heading", { name: "Kid", level: 1 })).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Remove the PIN…" })).toBeNull();
  expect(screen.queryByRole("button", { name: /^Delete Kid/ })).toBeNull();
  cleanup();
  signedIn({}, jordanMe, [...household, other]);
  start("/settings/users");
  expect(await screen.findByRole("button", { name: "Add a profile to Priya's account" })).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Add a profile to Lee's account" })).toBeNull();
  cleanup();
  // A member's account, they manage.
  signedIn({}, jordanMe);
  start(`/settings/users/a/${PRIYA_A}`);
  expect(((await screen.findByRole("button", { name: "Disable…" })) as HTMLButtonElement).disabled).toBe(false);
});

test("only the owner sees when an administrator's account was last seen, and where it's signed in", async () => {
  // As the server answers another administrator: no last_seen, and sessions as not there.
  const other = account("a-other", "lee", [profile("p-lee", "a-other", "Lee", { role: "administrator", main: true })], {
    last_seen: undefined,
  });
  const hidden = { ...simonA, last_seen: undefined };
  const notThere = {
    "GET /api/v1/accounts/a-other/sessions": () => ({
      status: 404,
      body: { code: "not_found", message: "Not found." },
    }),
  };
  signedIn(notThere, jordanMe, [hidden, jordanA, priyaA, marcusA, other]);
  start("/settings/users");
  const lee = (await screen.findByText("lee")).closest("li") as HTMLElement;
  expect(within(lee).queryByText(/Not signed in yet|Seen /)).toBeNull();
  const simon = screen.getByText("simon").closest("li") as HTMLElement;
  expect(within(simon).queryByText(/Not signed in yet|Seen /)).toBeNull();
  // A member's account still says.
  const priya = screen.getByText("priya.n").closest("li") as HTMLElement;
  expect(within(priya).getByText(/^Seen /)).toBeTruthy();
  cleanup();
  const sent = signedIn(notThere, jordanMe, [hidden, jordanA, priyaA, marcusA, other]);
  start("/settings/users/a/a-other");
  expect(await screen.findByText("Only Simon, the owner, sees where Lee is signed in.")).toBeTruthy();
  expect(screen.queryByText(/not signed in yet|seen /)).toBeNull();
  expect(screen.queryByRole("button", { name: "Sign out everywhere" })).toBeNull();
  expect(sentTo(sent, "GET /api/v1/accounts/a-other/sessions")).toHaveLength(0);
});

test("the owner makes an administrator after asking; another administrator can't", async () => {
  const sent = signedIn({
    ...limitsServer(JORDAN, {}, { role: "administrator" }).routes,
    ...limitsServer(PRIYA).routes,
    [`PUT /api/v1/profiles/${PRIYA}/role`]: () => ({ status: 204 }),
  });
  start(`/settings/users/a/${PRIYA_A}/${PRIYA}/profile`);
  const role = await screen.findByRole("group", { name: "Priya is" });
  await userEvent.click(within(role).getByLabelText("Administrator"));
  const dialog = await screen.findByRole("dialog", { name: "Make Priya an administrator?" });
  await userEvent.click(within(dialog).getByRole("button", { name: "Make an administrator" }));
  await waitFor(() =>
    expect(sentTo(sent, `PUT /api/v1/profiles/${PRIYA}/role`).map((s) => s.body)).toEqual([{ role: "administrator" }]),
  );
  cleanup();
  signedIn({ ...limitsServer(PRIYA).routes }, jordanMe);
  start(`/settings/users/a/${PRIYA_A}/${PRIYA}/profile`);
  const theirs = await screen.findByRole("group", { name: "Priya is" });
  expect((within(theirs).getByLabelText("Administrator") as HTMLInputElement).disabled).toBe(true);
  expect(await screen.findByText("Only Simon, the owner, makes or unmakes administrators.")).toBeTruthy();
});

test("a profile can't be an administrator while its main profile is a member", async () => {
  signedIn({ ...limitsServer(MILA, {}, { within: { profile: PRIYA, name: "Priya", limits: {} } }).routes });
  start(`/settings/users/a/${PRIYA_A}/${MILA}/profile`);
  const role = await screen.findByRole("group", { name: "Mila is" });
  expect((within(role).getByLabelText("Administrator") as HTMLInputElement).disabled).toBe(true);
  expect((within(role).getByLabelText("Member") as HTMLInputElement).disabled).toBe(false);
  expect(
    screen.getByText(/can't be an administrator while Priya, the account's main profile, is a member/),
  ).toBeTruthy();
  // An administrator's saves aren't narrowed, so the main profile's line isn't theirs.
  await userEvent.click(screen.getByRole("link", { name: "Sees" }));
  expect(await screen.findByText(/own limits are as far as Mila can go/)).toBeTruthy();
  expect(screen.queryByText(/Saving also brings/)).toBeNull();
});

test("handing over ownership asks for the password, and says when it's wrong", async () => {
  let tries = 0;
  const sent = signedIn({
    ...limitsServer(JORDAN, {}, { role: "administrator" }).routes,
    [`POST /api/v1/profiles/${JORDAN}/ownership`]: () =>
      ++tries === 1
        ? { status: 422, body: { code: "wrong_password", message: "That password isn't right." } }
        : { status: 204 },
  });
  start(`/settings/users/a/${JORDAN_A}/${JORDAN}`);
  expect(await screen.findByText(/Administrators see every library and every rating/)).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Hand over ownership…" }));
  const dialog = await screen.findByRole("dialog", { name: "Hand ownership to Jordan?" });
  await userEvent.click(within(dialog).getByRole("button", { name: "Hand over ownership" }));
  expect(await within(dialog).findByText("Enter your password.")).toBeTruthy();
  await userEvent.type(within(dialog).getByLabelText("Your password"), "wrong");
  await userEvent.click(within(dialog).getByRole("button", { name: "Hand over ownership" }));
  expect(await within(dialog).findByText("That password isn't right.")).toBeTruthy();
  await userEvent.clear(within(dialog).getByLabelText("Your password"));
  await userEvent.type(within(dialog).getByLabelText("Your password"), "right");
  await userEvent.click(within(dialog).getByRole("button", { name: "Hand over ownership" }));
  expect(await screen.findByText("Jordan owns the server now. You're an administrator.")).toBeTruthy();
  expect(at.current).toBe(`/settings/users/a/${JORDAN_A}`);
  expect(sentTo(sent, `POST /api/v1/profiles/${JORDAN}/ownership`).map((s) => s.body)).toEqual([
    { password: "wrong" },
    { password: "right" },
  ]);
});

describe("handing over ownership, with two-step on", () => {
  const ROUTE = `POST /api/v1/profiles/${JORDAN}/ownership`;
  async function handing(it: ReturnType<typeof held>) {
    const who = { ...ownerMe, account: { ...ownerMe.account, two_step: true, passkeys: true } };
    const sent = signedIn(
      {
        ...limitsServer(JORDAN, {}, { role: "administrator" }).routes,
        "GET /api/v1/auth/sign-in-options": ok({ password: true, owner_password: false, home: true, passkeys: HERE }),
        "GET /api/v1/account/two-step": ok({
          on: true,
          required: false,
          stopped: false,
          recovery_codes_left: 10,
          recovery_codes_due: false,
          app_added: "2026-10-02T09:20:00Z",
        }),
        "POST /api/v1/account/passkeys/challenge": ok(challenge),
        [ROUTE]: it.route,
      },
      who,
    );
    const { client } = start(`/settings/users/a/${JORDAN_A}/${JORDAN}`);
    await press("Hand over ownership…");
    const dialog = await screen.findByRole("dialog", { name: "Hand ownership to Jordan?" });
    const code = await within(dialog).findByLabelText<HTMLInputElement>("Code from your app");
    await settled(client);
    return {
      client,
      dialog,
      code,
      password: within(dialog).getByLabelText("Your password"),
      cancel: within(dialog).getByRole<HTMLButtonElement>("button", { name: "Cancel" }),
      tries: () => sentTo(sent, ROUTE).length,
      answer: async (given: Parameters<typeof it.answer>[0]) => {
        await it.answer(given);
        await settled(client);
      },
    };
  }
  const send = "Hand over ownership";

  test("what's missing or refused takes focus with its reason, unless they moved on", async () => {
    const it = held();
    const { dialog, code, password, answer } = await handing(it);
    framesAtOnce();
    await press(send, dialog);
    expect(focused()).toBe(password);
    expect(describedAs()).toMatch(/Enter your password\./);
    await userEvent.paste("a long password");
    await press(send, dialog);
    expect(focused()).toBe(code);
    expect(code.getAttribute("aria-invalid")).toBe("true");
    await userEvent.paste("111111");
    await press(send, dialog);
    await answer(wrongPassword);
    expect(focused()).toBe(password);
    expect(describedAs()).toMatch(/That isn't your password\./);
    await press(send, dialog);
    await answer(wrongCode);
    expect(focused()).toBe(code);
    expect(describedAs()).toMatch(/Codes change every 30 seconds/);
    await userEvent.paste("111111");
    await press(send, dialog);
    await it.sent();
    const show = within(dialog).getByRole("button", { name: /show/i });
    act(() => show.focus());
    await answer(wrongCode);
    expect(code.getAttribute("aria-invalid")).toBe("true");
    expect(focused()).toBe(show);
  });

  test("too many wrong codes: none is sent during the wait", async () => {
    const { dialog, code, password, tries, answer } = await handing(held());
    await userEvent.click(password);
    await userEvent.paste("a long password");
    await userEvent.click(code);
    await userEvent.paste("111111");
    await press(send, dialog);
    await answer(locked);
    expect(within(dialog).getByText("Too many wrong codes. Try again in 15 minutes.")).toBeTruthy();
    await userEvent.type(code, "{Enter}");
    await press(send, dialog);
    expect(tries()).toBe(1);
    // Opened again, it doesn't say a wait that may be over.
    await press("Cancel", dialog);
    await press("Hand over ownership…");
    expect(within(await screen.findByRole("dialog")).queryByText(/Too many wrong codes/)).toBeNull();
  });

  test("canceled while the browser's passkey window is open, it isn't handed over", async () => {
    const browser = heldWindow({ deaf: true });
    onTestFinished(() => void Reflect.deleteProperty(navigator, "credentials"));
    const { client, dialog, password, cancel, tries } = await handing(held());
    await userEvent.click(password);
    await userEvent.paste("a long password");
    await press("Use a passkey instead", dialog);
    await browser.opened();
    expect(cancel.disabled).toBe(false);
    await userEvent.click(cancel);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(browser.stopped()).toBe(true);
    await browser.answer();
    await settled(client);
    expect(tries()).toBe(0);
    // Opened again, it starts afresh.
    await press("Hand over ownership…");
    expect(within(await screen.findByRole("dialog")).queryByText("No passkey was used.")).toBeNull();
  });
});

test("a profile is deleted after asking, its account staying", async () => {
  const sent = signedIn({ ...limitsServer(MILA).routes, [`DELETE /api/v1/profiles/${MILA}`]: () => ({ status: 204 }) });
  start(`/settings/users/a/${PRIYA_A}/${MILA}/profile`);
  await userEvent.click(await screen.findByRole("button", { name: "Delete Mila…" }));
  const dialog = await screen.findByRole("dialog", { name: "Delete Mila?" });
  expect(within(dialog).getByText(/Priya's account and its other profiles stay/)).toBeTruthy();
  await userEvent.click(within(dialog).getByRole("button", { name: "Delete Mila" }));
  await waitFor(() => expect(at.current).toBe(`/settings/users/a/${PRIYA_A}`));
  expect(sentTo(sent, `DELETE /api/v1/profiles/${MILA}`)).toHaveLength(1);
});

const waiting = {
  number: 1,
  id: "i1",
  note: "Sam, next door",
  role: "member",
  home: false,
  limits: {
    libraries: [movies.id],
    age_limit: { kind: "rating", country: "GB", rating: "15" },
    labels_hidden: ["Scary"],
    labels_shown: [],
    show_mode: "as_well",
  },
  created: "2026-11-24T19:40:00Z",
  expires: "2026-12-01T19:40:00Z",
  state: "waiting",
  made_by: "Simon",
};
const used = {
  ...waiting,
  id: "i2",
  note: "Priya",
  state: "used",
  used: "2026-10-20T18:31:00Z",
  used_by: "priya.n",
  limits: {},
};

test("invitations: waiting, used, and withdrawn after asking", async () => {
  let list = [waiting, used];
  const sent = signedIn({
    "GET /api/v1/invitations": () => ({ status: 200, body: list }),
    "DELETE /api/v1/invitations/i1": () => {
      list = [{ ...waiting, state: "withdrawn", withdrawn: "2026-11-26T09:00:00Z" } as typeof waiting, used];
      return { status: 204 };
    },
  });
  start("/settings/users/invitations");
  expect(await screen.findByText("Sam, next door")).toBeTruthy();
  // The library's name and the rating are read by themselves.
  expect(await screen.findByText(/Member · Movies · Up to 15 \(United Kingdom\) · Hides “Scary”/)).toBeTruthy();
  expect(screen.getByText(/By priya.n/)).toBeTruthy();
  // The tab says how many wait.
  expect(screen.getByText("1 waiting")).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Withdraw the invitation for Sam, next door" }));
  const dialog = await screen.findByRole("dialog", { name: "Withdraw the invitation for Sam, next door?" });
  await userEvent.click(within(dialog).getByRole("button", { name: "Withdraw it" }));
  expect(await screen.findByText("No invitation is waiting.")).toBeTruthy();
  expect(sentTo(sent, "DELETE /api/v1/invitations/i1")).toHaveLength(1);
});

test("invitations: a long label is cut in the line, and heard whole", async () => {
  const long = "Not for anyone under sixteen, whatever the rating on the box says";
  const limits = { ...waiting.limits, labels_hidden: ["Scary"], labels_shown: [long] };
  signedIn({ "GET /api/v1/invitations": () => ({ status: 200, body: [{ ...waiting, limits }] }) });
  start("/settings/users/invitations");
  const cut = await screen.findByText("Not for anyone under sixteen, whatever…");
  expect(cut.getAttribute("aria-hidden")).toBe("true");
  expect(screen.getByText(long).className).toBe("sr-only");
  expect(cut.closest("small")!.textContent).toMatch(/Hides “Scary” · Shows “.*” past the age limit$/);
});

test("an invitation's link follows Bosh's address, set while it's open", async () => {
  let server: object = { home: true };
  signedIn({
    ...limitsServer("none").routes,
    "GET /api/v1/me": () => ({ status: 200, body: { ...ownerMe, server } }),
    "POST /api/v1/network/address/offer": () => ({ status: 200, body: false }),
    "POST /api/v1/invitations": () => ({
      status: 201,
      body: { code: "K7QM", path: "/invite/K7QM", invitation: { ...waiting, expires: "2026-12-03T10:00:00Z" } },
    }),
  });
  start("/settings/users/invitations/new");
  await userEvent.click(await screen.findByRole("button", { name: "Make the invitation" }));
  const link = (await screen.findByLabelText("Invitation link")) as HTMLInputElement;
  expect(link.value).toBe(`${location.origin}/invite/K7QM`);
  // Set up in the tab the offer opened; back here, who's signed in is read again.
  server = { home: true, address: "https://bosh.example.com" };
  act(() => void window.dispatchEvent(new Event("visibilitychange")));
  await waitFor(() => expect(link.value).toBe("https://bosh.example.com/invite/K7QM"));
});

test("an invitation is made with its limits, and its link shown once", async () => {
  const writeText = vi.fn(async () => undefined);
  vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
  const sent = signedIn({
    ...limitsServer("none").routes,
    "POST /api/v1/invitations": (body) => ({
      status: 201,
      body: {
        code: "K7QM-3XRP-9TWD-H4NB",
        path: "/invite/K7QM-3XRP-9TWD-H4NB",
        invitation: {
          ...waiting,
          ...(body as object),
          limits: (body as { limits: object }).limits,
          expires: "2026-12-03T10:00:00Z",
        },
      },
    }),
  });
  start("/settings/users/invitations/new");
  await userEvent.type(await screen.findByLabelText("Who it's for (optional)"), "Grandma");
  const age = screen.getByRole("group", { name: "Age limit" });
  await userEvent.click(within(age).getByLabelText("An age"));
  // Labels: collapsed with a summary while none are set.
  expect(screen.getByText("None", { selector: "span" })).toBeTruthy();
  const toggle = screen.getByRole("button", { name: "Add labels" });
  expect(toggle.getAttribute("aria-expanded")).toBe("false");
  await userEvent.click(toggle);
  await userEvent.selectOptions(screen.getByLabelText("Add a label to hide"), "Scary");
  await userEvent.click(screen.getByRole("button", { name: "Make the invitation" }));
  expect(await screen.findByText("This is the only time the link is shown.")).toBeTruthy();
  expect((screen.getByLabelText("Invitation link") as HTMLInputElement).value).toMatch(
    /\/invite\/K7QM-3XRP-9TWD-H4NB$/,
  );
  expect(sentTo(sent, "POST /api/v1/invitations")[0]?.body).toEqual({
    note: "Grandma",
    role: "member",
    home: false,
    days: 7,
    limits: {
      libraries: null,
      age_limit: { kind: "age", age: 12 },
      labels_hidden: ["Scary"],
      labels_shown: [],
      show_mode: "as_well",
    },
  });
  await userEvent.click(screen.getByRole("button", { name: "Copy" }));
  expect(await screen.findByText("Copied.")).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Done" }));
  await waitFor(() => expect(at.current).toBe("/settings/users/invitations"));
  expect(screen.queryByLabelText("Invitation link")).toBeNull();
});

test("only the owner invites an administrator", async () => {
  signedIn({ ...limitsServer("none").routes }, jordanMe);
  start("/settings/users/invitations/new");
  const role = await screen.findByRole("group", { name: "Role" });
  expect((within(role).getByLabelText("Administrator") as HTMLInputElement).disabled).toBe(true);
  expect(await screen.findByText("Only Simon, the owner, invites administrators.")).toBeTruthy();
});

test("home network: home is set for each account", async () => {
  const sent = signedIn({
    [`PATCH /api/v1/accounts/${PRIYA_A}`]: () => ({ status: 200, body: { ...priyaA, home: true } }),
  });
  start("/settings/users/home");
  const owner = await screen.findByRole("switch", { name: "Simon lives here" });
  expect((owner as HTMLButtonElement).disabled).toBe(true);
  // Disabled accounts aren't listed.
  expect(screen.queryByRole("switch", { name: "Marcus lives here" })).toBeNull();
  await userEvent.click(screen.getByRole("switch", { name: "Priya lives here" }));
  await waitFor(() =>
    expect(sentTo(sent, `PATCH /api/v1/accounts/${PRIYA_A}`).map((s) => s.body)).toEqual([{ home: true }]),
  );
});

test("an account playing something says Watching now instead of when it was last seen (#200)", async () => {
  signedIn({}, ownerMe, [simonA, { ...jordanA, watching: 0 }, { ...priyaA, watching: 2 }, marcusA]);
  start("/settings/users");
  const list = await screen.findByRole("list", { name: "Accounts" });
  const rows = within(list)
    .getAllByRole("listitem")
    .filter((li) => li.parentElement === list);
  expect(within(rows[2]!).getByText("Watching now")).toBeTruthy();
  expect(within(rows[2]!).queryByText(/^Seen /)).toBeNull();
  // None playing, or not said: when it was last seen.
  expect(within(rows[1]!).getByText(/^Seen /)).toBeTruthy();
  expect(within(rows[0]!).getByText(/^Seen /)).toBeTruthy();
  expect(screen.getAllByText("Watching now")).toHaveLength(1);
});

test("an invitation's age limit can be a birthday, and the list says the month and the age it comes to (#224)", async () => {
  vi.useFakeTimers({ toFake: ["Date"], now: new Date("2026-11-25T12:00:00Z") });
  try {
    const born = {
      ...waiting,
      id: "i3",
      note: "Mila",
      limits: { ...waiting.limits, labels_hidden: [], age_limit: { kind: "birthday", month: 3, year: 2017 } },
    };
    const grown = {
      ...waiting,
      id: "i4",
      note: "Ollie",
      limits: { ...waiting.limits, labels_hidden: [], age_limit: { kind: "birthday", month: 1, year: 2004 } },
    };
    const sent = signedIn({
      ...limitsServer("none").routes,
      "GET /api/v1/invitations": () => ({ status: 200, body: [born, grown] }),
      "POST /api/v1/invitations": (body) => ({
        status: 201,
        body: {
          code: "K7QM-3XRP-9TWD-H4NB",
          path: "/invite/K7QM-3XRP-9TWD-H4NB",
          invitation: { ...waiting, ...(body as object), expires: "2026-12-03T10:00:00Z" },
        },
      }),
    });
    start("/settings/users/invitations");
    expect(await screen.findByText("Member · Movies · Born March 2017: up to age 9 now")).toBeTruthy();
    expect(screen.getByText("Member · Movies · Born January 2004: no age limit now, past 21")).toBeTruthy();
    await userEvent.click(screen.getAllByRole("link", { name: "Invite someone" })[0]!);
    const age = await screen.findByRole("group", { name: "Age limit" });
    await userEvent.click(within(age).getByLabelText("A birthday"));
    expect(screen.getByText(/The limit grows up with them/)).toBeTruthy();
    // A month still to come this year moves the year back, and says so.
    await userEvent.selectOptions(screen.getByLabelText("Year"), "2026");
    await userEvent.selectOptions(screen.getByLabelText("Month"), "12");
    expect((screen.getByLabelText("Year") as HTMLSelectElement).value).toBe("2025");
    expect(await screen.findByText("The year moved to 2025, since December hasn't come yet this year.")).toBeTruthy();
    await userEvent.selectOptions(screen.getByLabelText("Month"), "3");
    await userEvent.selectOptions(screen.getByLabelText("Year"), "2017");
    await userEvent.click(screen.getByRole("button", { name: "Make the invitation" }));
    expect(await screen.findByText("This is the only time the link is shown.")).toBeTruthy();
    expect(
      (sentTo(sent, "POST /api/v1/invitations")[0]?.body as { limits: { age_limit: unknown } }).limits.age_limit,
    ).toEqual({ kind: "birthday", month: 3, year: 2017 });
    expect(screen.getByText("Born March 2017: up to age 9 now")).toBeTruthy();
  } finally {
    vi.useRealTimers();
  }
});

test("a new invitation's rating starts in the server's country, each rating with its meaning (#200, #222)", async () => {
  const meant = {
    items: [
      {
        country: "GB",
        ratings: [
          { rating: "U", age: 0, meaning: "Suitable for all" },
          { rating: "12A", age: 12, meaning: "Suitable for 12 and over" },
        ],
      },
      { country: "US", ratings: [{ rating: "G", age: 0, meaning: "General audiences" }] },
    ],
  };
  signedIn(
    { ...limitsServer("none").routes, "GET /api/v1/limits/ratings": () => ({ status: 200, body: meant }) },
    { ...ownerMe, server: { country: "GB" } },
  );
  start("/settings/users/invitations/new");
  const age = await screen.findByRole("group", { name: "Age limit" });
  await userEvent.click(within(age).getByLabelText("A rating"));
  expect((screen.getByLabelText("Ratings of") as HTMLSelectElement).value).toBe("GB");
  expect(
    within(screen.getByLabelText("Up to"))
      .getAllByRole("option")
      .map((o) => o.textContent),
  ).toEqual(["U: Suitable for all", "12A: Suitable for 12 and over"]);
});

test("an invitation's limit keeps its age when its country or its kind changes (#491)", async () => {
  const portugal = { country: "PT", ratings: [3, 12, 18].map((age) => ({ rating: `M/${age}`, age })) };
  const sent = signedIn(
    {
      ...limitsServer("none").routes,
      "GET /api/v1/limits/ratings": () => ({ status: 200, body: { items: [...ratings.items, portugal] } }),
      "POST /api/v1/invitations": (body) => ({
        status: 201,
        body: {
          code: "K7QM-3XRP-9TWD-H4NB",
          path: "/invite/K7QM-3XRP-9TWD-H4NB",
          invitation: { ...waiting, ...(body as object), expires: "2026-12-03T10:00:00Z" },
        },
      }),
    },
    { ...ownerMe, server: { country: "US" } },
  );
  start("/settings/users/invitations/new");
  const age = await screen.findByRole("group", { name: "Age limit" });
  await userEvent.click(within(age).getByLabelText("A rating"));
  const rating = () => (screen.getByLabelText("Up to") as HTMLSelectElement).value;
  const inCountry = async (country: string) => {
    await userEvent.selectOptions(screen.getByLabelText("Ratings of"), country);
    return rating();
  };
  for (const [us, gb] of [
    ["NC-17", "18"],
    ["G", "U"],
  ] as const) {
    await userEvent.selectOptions(screen.getByLabelText("Up to"), us);
    expect(await inCountry("GB")).toBe(gb);
    expect(await inCountry("US")).toBe(us);
  }
  // Set by an age or a birthday, it holds to the same.
  await userEvent.selectOptions(screen.getByLabelText("Up to"), "R");
  await userEvent.click(within(age).getByLabelText("An age"));
  expect(screen.getByLabelText<HTMLInputElement>("Age").value).toBe("17");
  await userEvent.click(within(age).getByLabelText("A birthday"));
  expect(screen.getByLabelText<HTMLSelectElement>("Year").value).toBe(String(new Date().getFullYear() - 17));
  await userEvent.click(within(age).getByLabelText("A rating"));
  expect(rating()).toBe("R");
  // A birthday entered is there again after a look at the ratings, and gone once another is picked.
  await userEvent.click(within(age).getByLabelText("A birthday"));
  await userEvent.selectOptions(screen.getByLabelText("Year"), "2015");
  await userEvent.selectOptions(screen.getByLabelText("Month"), "1");
  await userEvent.click(within(age).getByLabelText("A rating"));
  expect(rating()).toBe("PG");
  await userEvent.click(within(age).getByLabelText("A birthday"));
  expect(["Month", "Year"].map((label) => screen.getByLabelText<HTMLSelectElement>(label).value)).toEqual([
    "1",
    "2015",
  ]);
  await userEvent.click(within(age).getByLabelText("A rating"));
  // Portugal's youngest is past G: none is chosen, and the age stays.
  await userEvent.selectOptions(screen.getByLabelText("Up to"), "G");
  expect(await inCountry("PT")).toBe("");
  expect(screen.getByLabelText<HTMLSelectElement>("Up to").selectedOptions[0]?.textContent).toBe("Choose…");
  expect(screen.getByText("Up to age 0")).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Make the invitation" }));
  await waitFor(() =>
    expect(sentTo(sent, "POST /api/v1/invitations")[0]?.body).toMatchObject({
      limits: { age_limit: { kind: "age", age: 0 } },
    }),
  );
});

test("withdrawing an invitation used meanwhile says so for the administrator, and the list moves it to used (#224)", async () => {
  let list = [waiting];
  signedIn({
    "GET /api/v1/invitations": () => ({ status: 200, body: list }),
    "DELETE /api/v1/invitations/i1": () => {
      list = [{ ...waiting, state: "used", used: "2026-11-26T09:00:00Z", used_by: "sam" } as typeof waiting];
      return {
        status: 409,
        body: {
          code: "conflict",
          message:
            "This invitation was used before it could be withdrawn, so it has made an account. To stop that account signing in, disable it on its page.",
          details: { reason: "invitation_gone", gone: "used" },
        },
      };
    },
  });
  start("/settings/users/invitations");
  await userEvent.click(await screen.findByRole("button", { name: "Withdraw the invitation for Sam, next door" }));
  const dialog = await screen.findByRole("dialog", { name: "Withdraw the invitation for Sam, next door?" });
  await userEvent.click(within(dialog).getByRole("button", { name: "Withdraw it" }));
  expect(await within(dialog).findByText(/used before it could be withdrawn/)).toBeTruthy();
  expect(await screen.findByText("No invitation is waiting.")).toBeTruthy();
  // Nothing's left to withdraw: only the way out.
  expect(within(dialog).queryByRole("button", { name: "Withdraw it" })).toBeNull();
  expect(within(dialog).getByRole("button", { name: "Close" })).toBeTruthy();
});

test("the copy line is worded as it's drawn, so a new language words it again (#206)", async () => {
  const writeText = vi.fn(async () => undefined);
  vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
  signedIn({
    ...limitsServer("none").routes,
    "POST /api/v1/invitations": (body) => ({
      status: 201,
      body: {
        code: "K7QM-3XRP-9TWD-H4NB",
        path: "/invite/K7QM-3XRP-9TWD-H4NB",
        invitation: { ...waiting, ...(body as object), expires: "2026-12-03T10:00:00Z" },
      },
    }),
  });
  start("/settings/users/invitations/new");
  await userEvent.click(await screen.findByRole("button", { name: "Make the invitation" }));
  await userEvent.click(await screen.findByRole("button", { name: "Copy" }));
  expect(await screen.findByText("Copied.")).toBeTruthy();
  // The client has only English, and the app holds the page to the
  // profile's language: new words for it, and the language said again,
  // stand in for another language.
  const before = i18n.getResource("en", "users", "made.copied") as string;
  try {
    i18n.addResource("en", "users", "made.copied", "Copied it.");
    await act(async () => {
      await i18n.changeLanguage("en");
    });
    expect(screen.getByText("Copied it.")).toBeTruthy();
  } finally {
    i18n.addResource("en", "users", "made.copied", before);
  }
});

test("Watching now follows playing as it starts and stops", async () => {
  const stream = events();
  let watching = 0;
  signedIn({ "GET /api/v1/accounts": () => ({ status: 200, body: [simonA, { ...priyaA, watching }] }) }, ownerMe, [
    simonA,
    priyaA,
  ]);
  start("/settings/users");
  await screen.findByRole("list", { name: "Accounts" });
  expect(screen.queryByText("Watching now")).toBeNull();
  watching = 1;
  stream.send("activity_session", {});
  expect(await screen.findByText("Watching now")).toBeTruthy();
  watching = 0;
  stream.send("activity_session", {});
  await waitFor(() => expect(screen.queryByText("Watching now")).toBeNull());
});

test("withdrawing an invitation that's gone, or the owner's to withdraw, offers only Close and asks for the list again", async () => {
  for (const answer of [
    { status: 404, body: { code: "not_found", message: "No such invitation." } },
    {
      status: 403,
      body: { code: "forbidden", message: "Only the owner can do that.", details: { reason: "owner_only" } },
    },
  ]) {
    const sent = signedIn({
      "GET /api/v1/invitations": () => ({ status: 200, body: [waiting] }),
      "DELETE /api/v1/invitations/i1": () => answer,
    });
    start("/settings/users/invitations");
    await userEvent.click(await screen.findByRole("button", { name: "Withdraw the invitation for Sam, next door" }));
    const dialog = await screen.findByRole("dialog", { name: "Withdraw the invitation for Sam, next door?" });
    const asked = sentTo(sent, "GET /api/v1/invitations").length;
    await userEvent.click(within(dialog).getByRole("button", { name: "Withdraw it" }));
    expect(await within(dialog).findByText(answer.body.message)).toBeTruthy();
    expect(within(dialog).queryByRole("button", { name: "Withdraw it" })).toBeNull();
    await waitFor(() => expect(sentTo(sent, "GET /api/v1/invitations").length).toBeGreaterThan(asked));
    cleanup();
  }
});

test("an administrator's invitation offers Withdraw to the owner alone", async () => {
  const admin = { ...waiting, id: "i5", note: "Alex, co-host", role: "administrator", limits: {} };
  for (const [who, shown] of [
    [jordanMe, false],
    [ownerMe, true],
  ] as const) {
    signedIn({ "GET /api/v1/invitations": () => ({ status: 200, body: [waiting, admin] }) }, who);
    start("/settings/users/invitations");
    expect(await screen.findByText("Alex, co-host")).toBeTruthy();
    // A member's invitation: anyone who administers withdraws it.
    expect(screen.getByRole("button", { name: "Withdraw the invitation for Sam, next door" })).toBeTruthy();
    expect(Boolean(screen.queryByRole("button", { name: "Withdraw the invitation for Alex, co-host" }))).toBe(shown);
    cleanup();
  }
});

test("an account's sign-ins say where each is, with the list's credit when a country shows", async () => {
  const dbip = { text: "IP Geolocation by DB-IP", link: "https://db-ip.com" };
  signedIn({
    [`GET /api/v1/accounts/${PRIYA_A}/sessions`]: () => ({
      status: 200,
      body: [
        {
          id: "s9",
          profile: { id: PRIYA, name: "Priya" },
          user_agent:
            "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 Version/18.0 Safari/604.1",
          address: "203.0.113.42",
          place: { kind: "country", country: "PT", places_by: dbip },
          created: "2026-10-04T18:30:00Z",
          last_used: "2026-11-02T07:55:00Z",
          current: false,
        },
      ],
    }),
  });
  start(`/settings/users/a/${PRIYA_A}`);
  const line = (await screen.findByText("203.0.113.42")).closest("small") as HTMLElement;
  expect(line.textContent).toMatch(/^Portugal · 203\.0\.113\.42 · As Priya · last used /);
  expect(screen.getByRole("link", { name: "IP Geolocation by DB-IP" }).getAttribute("href")).toBe("https://db-ip.com");
});

test("ending one of an account's sign-ins puts focus on the next one's button, and on the heading after the last", async () => {
  const signIn = (id: string) => ({
    id,
    profile: { id: PRIYA, name: "Priya" },
    user_agent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:133.0) Gecko/20100101 Firefox/133.0",
    address: null,
    created: "2026-10-04T18:30:00Z",
    last_used: "2026-11-02T07:55:00Z",
    current: false,
  });
  let list = [signIn("s1"), signIn("s2")];
  const gone = (id: string) => () => {
    list = list.filter((s) => s.id !== id);
    return { status: 204 };
  };
  signedIn({
    [`GET /api/v1/accounts/${PRIYA_A}/sessions`]: () => ({ status: 200, body: list }),
    [`DELETE /api/v1/accounts/${PRIYA_A}/sessions/s1`]: gone("s1"),
    [`DELETE /api/v1/accounts/${PRIYA_A}/sessions/s2`]: gone("s2"),
  });
  start(`/settings/users/a/${PRIYA_A}`);
  const buttons = () => screen.queryAllByRole("button", { name: /Firefox on Windows/ });
  await waitFor(() => expect(buttons()).toHaveLength(2));
  await userEvent.click(buttons()[0]!);
  await waitFor(() => expect(buttons()).toHaveLength(1));
  await waitFor(() => expect(focused()).toBe(buttons()[0]));
  await userEvent.click(buttons()[0]!);
  await waitFor(() => expect(buttons()).toHaveLength(0));
  await waitFor(() => expect(focused()).toBe(document.getElementById("account-sessions")));
});

test("a sign-in that had ended already goes from the list as its error is said", async () => {
  const signIn = (id: string) => ({
    id,
    profile: { id: PRIYA, name: "Priya" },
    user_agent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:133.0) Gecko/20100101 Firefox/133.0",
    address: null,
    created: "2026-10-04T18:30:00Z",
    last_used: "2026-11-02T07:55:00Z",
    current: false,
  });
  let list = [signIn("s1"), signIn("s2")];
  signedIn({
    [`GET /api/v1/accounts/${PRIYA_A}/sessions`]: () => ({ status: 200, body: list }),
    [`DELETE /api/v1/accounts/${PRIYA_A}/sessions/s1`]: () => {
      list = [signIn("s2")];
      return { status: 404, body: { code: "not_found", message: "That sign-in has ended already." } };
    },
  });
  start(`/settings/users/a/${PRIYA_A}`);
  const buttons = () => screen.queryAllByRole("button", { name: /Firefox on Windows/ });
  await waitFor(() => expect(buttons()).toHaveLength(2));
  await userEvent.click(buttons()[0]!);
  await screen.findByText("That sign-in has ended already.");
  await waitFor(() => expect(buttons()).toHaveLength(1));
  await waitFor(() => expect(focused()).toBe(buttons()[0]));
});

test("an administrator turns downloads off for a main profile's account; the main profile has all three, held", async () => {
  const seen = new Date("2026-11-24T12:00:00Z").getTime();
  const devices = [{ id: "d1", name: "iPhone · Bosh app", kind: "browser" as const, seen }];
  const sent = signedIn({ ...limitsServer(PRIYA, {}, { main: true, devices }).routes });
  start(`/settings/users/a/${PRIYA_A}/${PRIYA}/can-do`);
  const part = await screen.findByRole("region", { name: "Downloads" });
  expect(within(part).getByLabelText("Any device")).toHaveProperty("disabled", true);
  const send = within(part).getByRole("switch", { name: /Start downloads from another device/ });
  expect(send.getAttribute("aria-checked")).toBe("true");
  expect(send).toHaveProperty("disabled", true);
  await userEvent.click(within(part).getByRole("switch", { name: "Downloads for Priya’s account" }));
  await waitFor(() =>
    expect(sentTo(sent, `PUT /api/v1/profiles/${PRIYA}/limits`).at(-1)?.body).toMatchObject({ downloads: false }),
  );
  expect(await within(part).findByText("Off for every profile on it: no downloads of any kind.")).toBeTruthy();
});

test("a member's profile is in three tabs, each its own address, and Back steps between them", async () => {
  signedIn({ ...limitsServer(MILA).routes });
  const base = `/settings/users/a/${PRIYA_A}/${MILA}`;
  start(base);
  const tabs = await screen.findByRole("navigation", { name: "Mila's limits" });
  expect(within(tabs).getByRole("link", { name: "Sees" }).getAttribute("aria-current")).toBe("page");
  expect(await screen.findByRole("heading", { name: "Libraries" })).toBeTruthy();
  expect(screen.queryByRole("heading", { name: "Playing" })).toBeNull();
  await userEvent.click(within(tabs).getByRole("link", { name: "Can do" }));
  expect(screen.getByRole("link", { name: "Can do" }).getAttribute("aria-current")).toBe("page");
  expect(at.current).toBe(`${base}/can-do`);
  expect(await screen.findByRole("heading", { name: "Playing" })).toBeTruthy();
  expect(screen.queryByRole("heading", { name: "Libraries" })).toBeNull();
  await userEvent.click(screen.getByRole("link", { name: "Profile" }));
  expect(at.current).toBe(`${base}/profile`);
  expect(await screen.findByRole("group", { name: "Mila is" })).toBeTruthy();
  expect(screen.getByRole("button", { name: "Delete Mila…" })).toBeTruthy();
  act(() => at.go(-1));
  expect(await screen.findByRole("heading", { name: "Playing" })).toBeTruthy();
  // An address naming no tab is the profile's own.
  cleanup();
  signedIn({ ...limitsServer(MILA).routes });
  start(`${base}/elsewhere`);
  await waitFor(() => expect(at.current).toBe(base));
});

test("an administrator's profile is one page, its tabs' addresses leading to it; made a member, it opens on Sees", async () => {
  const mila = profile(MILA, PRIYA_A, "Mila", { role: "administrator" });
  const theirs = account(PRIYA_A, "priya.n", [profile(PRIYA, PRIYA_A, "Priya", { main: true }), mila]);
  const options: { role: string } = { role: "administrator" };
  signedIn(
    {
      ...limitsServer(MILA, {}, options).routes,
      [`PUT /api/v1/profiles/${MILA}/role`]: (body) => {
        mila.role = (body as { role: string }).role;
        options.role = mila.role;
        return { status: 204 };
      },
    },
    ownerMe,
    [simonA, theirs],
  );
  const base = `/settings/users/a/${PRIYA_A}/${MILA}`;
  start(`${base}/can-do`);
  expect(await screen.findByText(/Administrators see every library and every rating/)).toBeTruthy();
  await waitFor(() => expect(at.current).toBe(base));
  expect(screen.queryByRole("navigation", { name: "Mila's limits" })).toBeNull();
  await userEvent.click(within(screen.getByRole("group", { name: "Mila is" })).getByLabelText("Member"));
  const tabs = await screen.findByRole("navigation", { name: "Mila's limits" });
  expect(within(tabs).getByRole("link", { name: "Sees" }).getAttribute("aria-current")).toBe("page");
  expect(await screen.findByRole("heading", { name: "Libraries" })).toBeTruthy();
});

/** Mila's page, an administrator's until the server takes a change of role; `refuse` says no to the first. */
async function milaAdministrator(options: { refuse?: boolean; main?: boolean } = {}) {
  let refuse = options.refuse;
  const mila = profile(MILA, PRIYA_A, "Mila", { role: "administrator", main: options.main });
  const other = profile(PRIYA, PRIYA_A, "Priya", { role: "administrator", main: !options.main });
  const theirs = account(PRIYA_A, "priya.n", options.main ? [mila, other] : [other, mila]);
  const limits: { role: string } = { role: "administrator" };
  signedIn(
    {
      ...limitsServer(MILA, {}, limits).routes,
      [`PUT /api/v1/profiles/${MILA}/role`]: (body) => {
        if (refuse) {
          refuse = false;
          return { status: 409, body: { code: "conflict", message: "Try that again in a moment." } };
        }
        mila.role = limits.role = (body as { role: string }).role;
        return { status: 204 };
      },
    },
    ownerMe,
    [simonA, theirs],
  );
  const { client } = start(`/settings/users/a/${PRIYA_A}/${MILA}`);
  const role = await screen.findByRole("group", { name: "Mila is" });
  await settled(client);
  return { client, member: within(role).getByLabelText("Member"), admin: within(role).getByLabelText("Administrator") };
}
const seesTab = async () =>
  within(await screen.findByRole("navigation", { name: "Mila's limits" })).getByRole("link", { name: "Sees" });
const focusOnSees = async () => {
  const sees = await seesTab();
  await waitFor(() => expect(document.activeElement).toBe(sees));
};

test("made a member with the pointer, focus goes to the Sees tab (#491)", async () => {
  const { member } = await milaAdministrator();
  await userEvent.click(member);
  await focusOnSees();
});

test("made a member with the keyboard, focus goes to the Sees tab (#491)", async () => {
  const { admin } = await milaAdministrator();
  admin.focus();
  await userEvent.keyboard("{ArrowLeft}");
  await focusOnSees();
});

test("made a member with a TV's remote, focus goes to the Sees tab (#491)", async () => {
  setTvMode(true);
  try {
    const { client, member } = await milaAdministrator();
    member.focus();
    // OK chooses it.
    await userEvent.keyboard("{Enter}");
    const sees = await seesTab();
    expect(document.activeElement).toBe(sees);
    // And stays there, once the remote has looked for lost focus.
    await settled(client);
    expect(document.activeElement).toBe(sees);
  } finally {
    stopTv();
    localStorage.clear();
  }
});

test("made a member after asking, as its account's other administrators go too, focus goes to the Sees tab (#491)", async () => {
  const { client, member } = await milaAdministrator({ main: true });
  await userEvent.click(member);
  await userEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: /members/ }));
  const sees = await seesTab();
  await settled(client);
  expect(document.activeElement).toBe(sees);
});

test("a refused change of role keeps focus on the choice; the next one takes it to the Sees tab (#491)", async () => {
  const { member } = await milaAdministrator({ refuse: true });
  await userEvent.click(member);
  expect(await screen.findByText("Try that again in a moment.")).toBeTruthy();
  expect(document.activeElement).toBe(member);
  expect(screen.queryByRole("navigation", { name: "Mila's limits" })).toBeNull();
  await userEvent.click(member);
  await focusOnSees();
});

test("focus moved on while a change of role saves stays where it went (#491)", async () => {
  const { client, member } = await milaAdministrator();
  let saved = () => {};
  const waiting = new Promise<void>((done) => (saved = done));
  const send = globalThis.fetch;
  vi.stubGlobal("fetch", async (...asked: Parameters<typeof fetch>) => {
    if (asked[0] instanceof Request && asked[0].method === "PUT") await waiting;
    return send(...asked);
  });
  await userEvent.click(member);
  const search = screen.getByRole("searchbox");
  search.focus();
  saved();
  await seesTab();
  await settled(client);
  expect(document.activeElement).toBe(search);
});

const tailscaleOn = {
  reachable: true,
  socket: "/var/run/tailscale/tailscaled.sock",
  tailnet: "example.com",
  address: "http://bosh.example.ts.net:2674",
  enabled: true,
  moved: false,
  provider: "t0000000-0000-4000-8000-000000000001",
  linked: 1,
};

test("Settings → Users → Sign-in: the owner turns Tailscale sign-in off and on", async () => {
  let now = { ...tailscaleOn };
  const sent = signedIn({
    "GET /api/v1/sign-in/providers/tailscale": () => ({ status: 200, body: now }),
    "PATCH /api/v1/sign-in/providers/tailscale": (body) => {
      now = { ...now, enabled: (body as { enabled: boolean }).enabled };
      return { status: 200, body: now };
    },
  });
  start("/settings/users/sign-in");
  expect(await screen.findByRole("heading", { name: "Tailscale" })).toBeTruthy();
  expect(await screen.findByText("example.com")).toBeTruthy();
  expect(screen.getByText("http://bosh.example.ts.net:2674")).toBeTruthy();
  expect(screen.getByText("1 account")).toBeTruthy();
  const on = screen.getByRole("switch", { name: "Sign in with Tailscale" });
  expect(on.getAttribute("aria-checked")).toBe("true");
  await userEvent.click(on);
  await waitFor(() => expect(on.getAttribute("aria-checked")).toBe("false"));
  expect(sentTo(sent, "PATCH /api/v1/sign-in/providers/tailscale")[0]?.body).toEqual({ enabled: false });
});

test("Settings → Users → Sign-in: Tailscale out of reach says how to connect it; only the owner checks again", async () => {
  const sent = signedIn({
    "GET /api/v1/sign-in/providers/tailscale": () => ({
      status: 200,
      body: { reachable: false, socket: "/var/run/tailscale/tailscaled.sock", enabled: false, linked: 0 },
    }),
  });
  start("/settings/users/sign-in");
  expect(await screen.findByText(/Bosh can't reach it now\./)).toBeTruthy();
  expect(screen.queryByRole("switch")).toBeNull();
  await userEvent.click(screen.getByText("How to connect Tailscale"));
  const askedOfProvider = () => sentTo(sent, "GET /api/v1/sign-in/providers/oidc").length;
  const before = askedOfProvider();
  await userEvent.click(screen.getByRole("button", { name: "Check again" }));
  await waitFor(() => expect(sentTo(sent, "GET /api/v1/sign-in/providers/tailscale").length).toBeGreaterThan(1));
  // Who can't sign in without the single sign-on provider follows.
  await waitFor(() => expect(askedOfProvider()).toBeGreaterThan(before));
  cleanup();
  signedIn(
    {
      "GET /api/v1/sign-in/providers/tailscale": () => ({
        status: 200,
        body: { reachable: false, socket: "", enabled: false, linked: 0 },
      }),
    },
    jordanMe,
  );
  start("/settings/users/sign-in");
  expect(await screen.findByText(/Bosh can't reach it now\./)).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Check again" })).toBeNull();
});

test("an account's page shows its Tailscale link, which an administrator unlinks", async () => {
  let links = [
    {
      provider: tailscaleOn.provider,
      kind: "tailscale",
      provider_name: "Tailscale",
      name: "jordan@example.com",
      created: "2026-11-02T20:10:00Z",
      sessions: 0,
      can_unlink: true,
    },
  ];
  const sent = signedIn({
    "GET /api/v1/sign-in/providers/tailscale": () => ({ status: 200, body: tailscaleOn }),
    [`GET /api/v1/accounts/${JORDAN_A}/links`]: () => ({ status: 200, body: links }),
    [`DELETE /api/v1/accounts/${JORDAN_A}/links/${tailscaleOn.provider}`]: () => {
      links = [];
      return { status: 200, body: { signed_out: 0 } };
    },
  });
  start(`/settings/users/a/${JORDAN_A}`);
  expect(await screen.findByText("jordan@example.com")).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Unlink jordan@example.com from Jordan's account" }));
  const dialog = await screen.findByRole("dialog", { name: "Unlink Tailscale?" });
  await userEvent.click(within(dialog).getByRole("button", { name: "Unlink" }));
  expect(await screen.findByText("Not linked")).toBeTruthy();
  expect(sentTo(sent, `DELETE /api/v1/accounts/${JORDAN_A}/links/${tailscaleOn.provider}`)).toHaveLength(1);
});

test("Settings → Users → Sign-in: left on while Tailscale is out of reach, the owner can still turn it off", async () => {
  let now = { reachable: false, socket: "/var/run/tailscale/tailscaled.sock", enabled: true, linked: 1 };
  const sent = signedIn({
    "GET /api/v1/sign-in/providers/tailscale": () => ({ status: 200, body: now }),
    "PATCH /api/v1/sign-in/providers/tailscale": () => {
      now = { ...now, enabled: false };
      return { status: 200, body: now };
    },
  });
  start("/settings/users/sign-in");
  expect(await screen.findByText(/Bosh can't reach it now\./)).toBeTruthy();
  const on = screen.getByRole("switch", { name: "Sign in with Tailscale" });
  await userEvent.click(on);
  expect(sentTo(sent, "PATCH /api/v1/sign-in/providers/tailscale")[0]?.body).toEqual({ enabled: false });
  // The switch stays where it was, so focus isn't lost.
  await waitFor(() => expect(on.getAttribute("aria-checked")).toBe("false"));
  expect(screen.getByRole("switch", { name: "Sign in with Tailscale" })).toBe(on);
});

test("an account's Tailscale fact: your own points to Account; another administrator's isn't guessed at", async () => {
  signedIn({
    "GET /api/v1/sign-in/providers/tailscale": () => ({ status: 200, body: tailscaleOn }),
    "GET /api/v1/account/sign-in": () => ({
      status: 200,
      body: {
        password: true,
        links: [
          {
            provider: tailscaleOn.provider,
            kind: "tailscale",
            provider_name: "Tailscale",
            name: "simon@example.com",
            created: "2026-11-02T20:10:00Z",
            sessions: 1,
            can_unlink: true,
          },
        ],
      },
    }),
  });
  start(`/settings/users/a/${SIMON_A}`);
  expect(await screen.findByText("simon@example.com")).toBeTruthy();
  expect(screen.getByRole("link", { name: "Unlink in Account" }).getAttribute("href")).toBe("/account/sign-in");
  expect(screen.queryByRole("button", { name: /^Unlink/ })).toBeNull();
  cleanup();
  const sent = signedIn(
    {
      "GET /api/v1/sign-in/providers/tailscale": () => ({ status: 200, body: tailscaleOn }),
      [`GET /api/v1/accounts/${SIMON_A}/links`]: () => ({
        status: 403,
        body: { code: "forbidden", message: "Only the owner can do that.", details: { reason: "owner_only" } },
      }),
    },
    jordanMe,
  );
  const { client } = start(`/settings/users/a/${SIMON_A}`);
  expect(await screen.findByRole("heading", { name: "Simon" })).toBeTruthy();
  await waitFor(() => expect(sentTo(sent, `GET /api/v1/accounts/${SIMON_A}/links`).length).toBeGreaterThan(0));
  await settled(client);
  expect(screen.queryByText("Tailscale")).toBeNull();
  expect(screen.queryByText("Not linked")).toBeNull();
});

test("Settings → Users → Sign-in: on another tailnet, it says nobody signs in until it's turned on there", async () => {
  signedIn({
    "GET /api/v1/sign-in/providers/tailscale": () => ({
      status: 200,
      body: { ...tailscaleOn, tailnet: "elsewhere.example", moved: true },
    }),
  });
  start("/settings/users/sign-in");
  expect(await screen.findByText("Tailscale is on another tailnet now, so nobody signs in with it.")).toBeTruthy();
  expect(screen.getByText("Off")).toBeTruthy();
});

const signInSettings = (more: Record<string, unknown> = {}) => ({
  two_step_required: false,
  password_sign_in: true,
  provider_on: false,
  with_password: 3,
  with_second_step: 1,
  without_second_step: [
    { id: SIMON_A, name: "Simon" },
    { id: PRIYA_A, name: "Priya" },
  ],
  password_only: [],
  ...more,
});

test("at an IP address, Settings explains why only the chosen domain is listed", async () => {
  vi.stubGlobal("location", new URL("https://192.0.2.1"));
  signedIn({
    "GET /api/v1/sign-in/settings": () => ({
      status: 200,
      body: signInSettings({
        passkeys: { address: "https://bosh.example.com", name: "bosh.example.com" },
        passkeys_made_at: [],
      }),
    }),
  });
  start("/settings/users/sign-in");
  expect(await screen.findByText("bosh.example.com")).toBeTruthy();
  expect(screen.getByText(/Passkeys need Bosh at an HTTPS address/)).toBeTruthy();
});

test("moving passkeys asks again who can't sign in without the single sign-on provider", async () => {
  vi.stubGlobal("location", new URL("https://new.example.com"));
  const passkeys = (name: string, made: unknown[]) => ({
    status: 200,
    body: signInSettings({ passkeys: { address: `https://${name}`, name }, passkeys_made_at: made }),
  });
  const sent = signedIn({
    "GET /api/v1/sign-in/settings": () => passkeys("old.example.com", [{ name: "old.example.com", count: 1 }]),
    "PATCH /api/v1/sign-in/settings": () => passkeys("new.example.com", [{ name: "old.example.com", count: 1 }]),
  });
  const { client } = start("/settings/users/sign-in");
  await userEvent.click(await screen.findByRole("radio", { name: /new\.example\.com/ }));
  const dialog = await screen.findByRole("dialog", { name: "Move passkeys to new.example.com?" });
  await settled(client);
  const asked = () => sentTo(sent, "GET /api/v1/sign-in/providers/oidc").length;
  const before = asked();
  await userEvent.click(within(dialog).getByRole("button", { name: "Move them" }));
  await waitFor(() => expect(asked()).toBeGreaterThan(before));
});

test("Settings → Users → Sign-in: requiring two-step names who it signs out; not before your own is on", async () => {
  // Named by their main profiles, as the household knows them.
  let now = signInSettings({ without_second_step: [{ id: PRIYA_A, name: "Priya" }], with_second_step: 2 });
  const sent = signedIn(
    {
      "GET /api/v1/sign-in/settings": () => ({ status: 200, body: now }),
      "PATCH /api/v1/sign-in/settings": (body) => {
        now = { ...now, ...(body as object) };
        return { status: 200, body: now };
      },
    },
    { ...ownerMe, account: { ...ownerMe.account, second_step: true } },
    [
      { ...simonA, password: true, two_step: false, passkeys: 2 },
      { ...jordanA, password: true, two_step: true, passkeys: 1 },
      { ...marcusA, password: false, two_step: false, passkeys: 1 },
      priyaA,
    ],
  );
  start("/settings/users/sign-in");
  expect(await screen.findByText("2 of the 3 accounts with a password")).toBeTruthy();
  expect(screen.getByRole("link", { name: "See who doesn't" })).toBeTruthy();
  const user = userEvent.setup();
  const toggle = screen.getByRole("switch", { name: "Require it of everyone" });
  await user.click(toggle);
  const dialog = await screen.findByRole("dialog", { name: "Require two-step sign-in?" });
  // There as it opens, however late the accounts came.
  expect(within(dialog).getByText("1 account will use its passkeys as the second step.")).toBeTruthy();
  expect(within(dialog).getByText(/Priya has no second step, so is signed out everywhere now/)).toBeTruthy();
  await user.click(within(dialog).getByRole("button", { name: "Require it" }));
  await waitFor(() => expect(toggle.getAttribute("aria-checked")).toBe("true"));
  expect(sentTo(sent, "PATCH /api/v1/sign-in/settings")[0]?.body).toEqual({ two_step_required: true });
  cleanup();

  signedIn({ "GET /api/v1/sign-in/settings": () => ({ status: 200, body: signInSettings() }) });
  start("/settings/users/sign-in");
  const off = await screen.findByRole("switch", { name: "Require it of everyone" });
  expect((off as HTMLButtonElement).disabled).toBe(true);
  expect(screen.getByRole("link", { name: "Account → Sign-in" })).toBeTruthy();
});

test("an account's two-step, turned off by an administrator for someone who lost their phone", async () => {
  let on = true;
  const sent = signedIn({
    // Required of everyone, as its account says.
    [`GET /api/v1/accounts/${JORDAN_A}`]: () => ({
      status: 200,
      body: { ...jordanA, two_step: on, two_step_required: true },
    }),
    [`POST /api/v1/accounts/${JORDAN_A}/two-step/off`]: () => {
      on = false;
      return { status: 204 };
    },
  });
  start(`/settings/users/a/${JORDAN_A}`);
  expect(await screen.findByText("On, with an authenticator app")).toBeTruthy();
  const user = userEvent.setup();
  await user.click(screen.getByRole("button", { name: "Turn off Jordan's two-step sign-in" }));
  const dialog = await screen.findByRole("dialog", { name: "Turn off Jordan's two-step sign-in?" });
  expect(within(dialog).getByText(/lost their phone and recovery codes/)).toBeTruthy();
  expect(within(dialog).getByText(/is signed out everywhere, and sets it up again at the next sign-in/)).toBeTruthy();
  await user.click(within(dialog).getByRole("button", { name: "Turn it off" }));
  await waitFor(() => expect(sentTo(sent, `POST /api/v1/accounts/${JORDAN_A}/two-step/off`)).toHaveLength(1));
  expect(await screen.findByText("Off: sets it up at the next sign-in")).toBeTruthy();
  // The account's answer says it's required: the server's settings aren't read.
  expect(sentTo(sent, "GET /api/v1/sign-in/settings")).toHaveLength(0);
});

test("required, an administrator's turn-off says their passkeys go too, with no box", async () => {
  signedIn({
    [`GET /api/v1/accounts/${JORDAN_A}`]: () => ({
      status: 200,
      body: { ...jordanA, two_step: true, two_step_app: false, passkeys: 2, two_step_required: true },
    }),
  });
  start(`/settings/users/a/${JORDAN_A}`);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Turn off Jordan's two-step sign-in" }));
  const dialog = await screen.findByRole("dialog", { name: "Turn off Jordan's two-step sign-in?" });
  expect(within(dialog).getByText(/lost their devices and recovery codes/)).toBeTruthy();
  expect(within(dialog).getByText(/their passkeys are removed, and they set it up again/)).toBeTruthy();
  expect(within(dialog).queryByRole("checkbox")).toBeNull();
});

test("See who doesn't: the accounts list, cut to those with no second step", async () => {
  signedIn();
  start("/settings/users", { state: { filter: "no-two-step" } });
  expect(await screen.findByText("2 of 4 accounts")).toBeTruthy();
});

test("direct creation can suggest an email without changing the sign-in name", async () => {
  const sent = signedIn({ "POST /api/v1/accounts": () => ({ status: 201, body: priyaA }) });
  start("/settings/users");
  await userEvent.click(await screen.findByRole("button", { name: "Make an account with a password" }));
  const dialog = within(await screen.findByRole("dialog"));
  await userEvent.type(dialog.getByLabelText("Sign-in name"), "priya");
  await userEvent.type(dialog.getByLabelText("Email address (optional)"), "priya@example.com");
  await userEvent.click(dialog.getByRole("button", { name: "Make the account" }));
  await waitFor(() =>
    expect(sentTo(sent, "POST /api/v1/accounts")[0]?.body).toMatchObject({ name: "priya", email: "priya@example.com" }),
  );
});

test("without an address for the link, an invitation isn't offered by email", async () => {
  signedIn({
    ...limitsServer("none").routes,
    "GET /api/v1/connections": () => ({ status: 200, body: { items: [{ integration: "smtp" }] } }),
    "GET /api/v1/network/address": () => ({ status: 200, body: { way: "home" } }),
  });
  let known = () => {};
  const routes = globalThis.fetch;
  vi.stubGlobal("fetch", async (request: Request) => {
    if (request.url.endsWith("/api/v1/network/address")) await new Promise<void>((done) => (known = done));
    return routes(request);
  });
  start("/settings/users/invitations/new");
  // Typed before it's known.
  await userEvent.type(await screen.findByLabelText("Email address (optional)"), "sam@example.com");
  known();
  expect(await screen.findByText(/^To send invitations by email, set Bosh’s address/)).toBeTruthy();
  expect(screen.queryByLabelText("Email address (optional)")).toBeNull();
  expect(screen.getByRole("button", { name: "Make the invitation" })).toBeTruthy();
});

test.each([200, 404])("a failed invitation keeps Copy and retries the original code (%s)", async (status) => {
  const sent = signedIn({
    ...limitsServer("none").routes,
    "GET /api/v1/connections": () => ({ status: 200, body: { items: [{ integration: "smtp" }] } }),
    "GET /api/v1/network/address": () => ({ status: 200, body: { way: "home", local: "http://bosh.test" } }),
    "POST /api/v1/invitations": () => ({
      status: 201,
      body: {
        code: "ABCD",
        path: "/invite/ABCD",
        invitation: { ...waiting, note: "", number: 7, recipient: "river@example.com", delivery: "failed" },
      },
    }),
    "POST /api/v1/invitations/i1/retry": () =>
      status === 200 ? { status: 200, body: "sent" } : { status: 404, body: { code: "not_found", message: "Gone" } },
  });
  start("/settings/users/invitations/new");
  await userEvent.type(await screen.findByLabelText("Email address (optional)"), "river@example.com");
  await userEvent.click(screen.getByRole("button", { name: "Send invitation" }));
  expect(await screen.findByText(/Invitation 7 ·/)).toBeTruthy();
  expect(screen.getByLabelText("Invitation link")).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Try again" }));
  if (status === 200) expect(await screen.findByText("Invitation sent")).toBeTruthy();
  else {
    await waitFor(() => expect(at.current).toBe("/settings/users/invitations"));
    expect(screen.queryByLabelText("Invitation link")).toBeNull();
    expect(screen.queryByText("river@example.com")).toBeNull();
  }
  expect(sentTo(sent, "POST /api/v1/invitations")).toHaveLength(1);
  expect(sentTo(sent, "POST /api/v1/invitations/i1/retry")[0]?.body).toEqual({ code: "ABCD" });
});

test("canceling the password prompt while sending an invitation again keeps its link", async () => {
  let tries = 0;
  signedIn({
    ...limitsServer("none").routes,
    "GET /api/v1/connections": () => ({ status: 200, body: { items: [{ integration: "smtp" }] } }),
    "GET /api/v1/network/address": () => ({ status: 200, body: { way: "home", local: "http://bosh.test" } }),
    "POST /api/v1/invitations": () => ({
      status: 201,
      body: {
        code: "ABCD",
        path: "/invite/ABCD",
        invitation: { ...waiting, recipient: "river@example.com", delivery: "failed" },
      },
    }),
    // The first retry meets the send limit, the next asks for the password.
    "POST /api/v1/invitations/i1/retry": () =>
      tries++
        ? { status: 403, body: { code: "confirmation_required", message: "Confirm it's you." } }
        : { status: 200, body: "limited" },
  });
  start("/settings/users/invitations/new");
  await userEvent.type(await screen.findByLabelText("Email address (optional)"), "river@example.com");
  await userEvent.click(screen.getByRole("button", { name: "Send invitation" }));
  await userEvent.click(await screen.findByRole("button", { name: "Try again" }));
  expect(await screen.findByText(/in a minute/)).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Try again" }));
  const dialog = await screen.findByRole("dialog");
  await userEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(screen.getByLabelText("Invitation link")).toBeTruthy();
  // Nothing was sent, so the last answer stands.
  expect(screen.getByText(/in a minute/)).toBeTruthy();
  expect(at.current).toBe("/settings/users/invitations/new");
});

test("an invitation without a note is withdrawn by its number", async () => {
  signedIn({
    "GET /api/v1/invitations": () => ({ status: 200, body: [{ ...waiting, note: "", number: 5 }] }),
  });
  start("/settings/users/invitations");
  await userEvent.click(await screen.findByRole("button", { name: "Withdraw invitation 5" }));
  expect(await screen.findByRole("dialog", { name: "Withdraw invitation 5?" })).toBeTruthy();
});

test("another account's limits ask for the password once it has lapsed, and the change made is the one saved", async () => {
  const limits = `/api/v1/profiles/${MILA}/limits`;
  const { routes } = limitsServer(MILA);
  let lapsed = false;
  const unless = (route: string): Route => {
    return (body, url) =>
      lapsed
        ? { status: 403, body: { code: "confirmation_required", message: "Confirm it's you." } }
        : routes[route]!(body, url);
  };
  const sent = signedIn({
    ...routes,
    [`GET ${limits}`]: unless(`GET ${limits}`),
    [`PUT ${limits}`]: unless(`PUT ${limits}`),
    "POST /api/v1/auth/confirm": () => {
      lapsed = false;
      return { status: 204 };
    },
  });
  const ages = () => sentTo(sent, `PUT ${limits}`).map((s) => (s.body as { age: unknown }).age);
  start(`/settings/users/a/${PRIYA_A}/${MILA}`);
  const how = within(await screen.findByRole("group", { name: "Set it by" }));
  const anAge = () => how.getByLabelText<HTMLInputElement>("An age");
  lapsed = true;
  await userEvent.click(anAge());
  // Cancelled, nothing is changed.
  const cancel = await screen.findByRole("dialog");
  await userEvent.click(within(cancel).getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(anAge().checked).toBe(false));
  expect(screen.getByText("Confirm it's you.")).toBeTruthy();
  await userEvent.click(anAge());
  const dialog = await screen.findByRole("dialog");
  await userEvent.type(within(dialog).getByLabelText(/Password/), "secret{Enter}");
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  await waitFor(() => expect(ages()).toHaveLength(3));
  expect(ages()[2]).toEqual(ages()[1]);
  expect(ages()[2]).toMatchObject({ how: "age" });
  expect(anAge().checked).toBe(true);
  expect(screen.queryByText("Confirm it's you.")).toBeNull();
});

test("with no connection, an invitation sent again keeps what's known of its email, and Try again", async () => {
  const sent = signedIn({
    ...limitsServer("none").routes,
    "GET /api/v1/connections": () => ({ status: 200, body: { items: [{ integration: "smtp" }] } }),
    "GET /api/v1/network/address": () => ({ status: 200, body: { way: "home", local: "http://bosh.test" } }),
    "POST /api/v1/invitations": () => ({
      status: 201,
      body: {
        code: "ABCD",
        path: "/invite/ABCD",
        invitation: { ...waiting, recipient: "river@example.com", delivery: "failed" },
      },
    }),
  });
  const { client } = start("/settings/users/invitations/new");
  await userEvent.type(await screen.findByLabelText("Email address (optional)"), "river@example.com");
  await userEvent.click(screen.getByRole("button", { name: "Send invitation" }));
  const again = await screen.findByRole("button", { name: "Try again" });
  const { back } = noConnection(client);
  await userEvent.click(again);
  expect(await screen.findByText(UNREACHABLE)).toBeTruthy();
  expect(screen.queryByText(/may have accepted the email/)).toBeNull();
  expect(screen.getByRole("button", { name: "Try again" })).toBe(again);
  await back();
  expect(sentTo(sent, "POST /api/v1/invitations/i1/retry")).toHaveLength(0);
});
