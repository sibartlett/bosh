// Single sign-on's screens (DESIGN.md#single-sign-on): the sign-in page's
// button and what the provider answered, accepting an invitation through
// it, Account → Sign-in's link and an account with no password,
// confirming for administration through it, and Settings → Users →
// Sign-in with the provider's own form.
import { act, cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, onTestFinished, test, vi } from "vitest";
import { pages } from "../ahead";
import { forgetDoorShown } from "../signin/Door";
import { forgetShellShown } from "../shell/Shell";
import { ratings } from "../limits/testing";
import { challenge, HERE, heldWindow } from "../passkeys/testing";
import { describedAs, focused, goElsewhere, heard, held, press, wrongPassword } from "../forms/testing";
import {
  at,
  DROPPED,
  nextFrame,
  noConnection,
  serve,
  settled,
  start,
  twoTabs,
  UNREACHABLE,
  type Handler,
  type Route,
} from "../testing";
import { browser, forgetArrival } from "./data";

// The pages' code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await Promise.all([pages.account(), pages.settings(), import("../signin/InvitePage")]);

const ACCOUNT = "a0000000-0000-4000-8000-000000000001";
const PRIYA_A = "a0000000-0000-4000-8000-000000000003";
const SIMON = "p0000000-0000-4000-8000-000000000001";
const JORDAN = "p0000000-0000-4000-8000-000000000003";
const PRIYA = "p0000000-0000-4000-8000-000000000004";
const PROVIDER = "f0000000-0000-4000-8000-000000000001";
const ORIGIN = window.location.origin;

const ownerMe = {
  account: { id: ACCOUNT, name: "simon", password_change_needed: false },
  profile: { id: SIMON, name: "Simon", role: "owner", main: true },
};
const jordanMe = {
  account: { id: "a2", name: "jordan", password_change_needed: false },
  profile: { id: JORDAN, name: "Jordan", role: "administrator", main: true },
};
const priyaMe = {
  account: { id: PRIYA_A, name: "priya", password_change_needed: false },
  profile: { id: PRIYA, name: "Priya", role: "member", main: true },
};

const way = { provider: PROVIDER, kind: "oidc", name: "Authentik", address: ORIGIN, here: true };

const profile = (id: string, account: string, name: string, more: Record<string, unknown> = {}) => ({
  id,
  account,
  name,
  role: "member",
  main: true,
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
  ...more,
});
const simonA = account(ACCOUNT, "simon", [profile(SIMON, ACCOUNT, "Simon", { role: "owner" })]);
const jordanA = account("a2", "jordan", [profile(JORDAN, "a2", "Jordan", { role: "administrator" })]);
const priyaA = account(PRIYA_A, "priya", [profile(PRIYA, PRIYA_A, "Priya")], { password: false });

/** The provider as Settings shows it: set up, working, Priya linked with no password. */
const provider = (more: Record<string, unknown> = {}) => ({
  id: PROVIDER,
  kind: "oidc",
  name: "Authentik",
  enabled: true,
  issuer: "https://auth.example.com/application/o/bosh/",
  client_id: "bosh",
  has_secret: true,
  address: ORIGIN,
  redirect: `${ORIGIN}/api/v1/auth/sso/callback`,
  new_accounts: { who: "nobody", group: null, starting: { libraries: null, age_limit: null, home: false } },
  admin_group: "bosh-admins",
  sign_out_there: false,
  state: { state: "working", at: new Date().toISOString() },
  linked: 2,
  without_password: ["Priya"],
  only_way_in_for: ["Priya"],
  ...more,
});

const refused = (code: string, message: string, details?: unknown) => ({
  status: code === "conflict" ? 409 : code === "forbidden" ? 403 : 422,
  body: { code, message, ...(details ? { details } : {}) },
});

/** A set-up server: signed in as `who` (or signed out), with the provider's way in on. */
function server(more: Record<string, Route> = {}, who: unknown = ownerMe) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () =>
      who ? { status: 200, body: who } : { status: 401, body: { code: "unauthorized", message: "Sign in first." } },
    "GET /api/v1/server": () => ({ status: 200, body: { version: "1", api_versions: ["v1"], name: "Simon's server" } }),
    "GET /api/v1/auth/sso": () => ({ status: 200, body: { ways: [way] } }),
    "GET /api/v1/auth/sign-in-options": () => ({
      status: 200,
      body: { password: true, owner_password: false, home: false },
    }),
    "GET /api/v1/libraries": () => ({
      status: 200,
      body: {
        items: [
          { id: "l1", name: "Movies", kind: "movies", hidden: false },
          { id: "l2", name: "Kids Movies", kind: "movies", hidden: false },
        ],
      },
    }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
    "GET /api/v1/accounts": () => ({ status: 200, body: [simonA, jordanA, priyaA] }),
    "GET /api/v1/invitations": () => ({ status: 200, body: [] }),
    "GET /api/v1/limits/ratings": () => ({ status: 200, body: ratings }),
    ...more,
  });
}

const sentTo = (sent: { route: string; body: unknown; url: URL }[], route: string) =>
  sent.filter((s) => s.route === route);

/** The trip remembered as the page left for the provider, as it is when the browser comes back. */
function away(purpose: string, prefill?: string) {
  sessionStorage.setItem("bosh.sso", JSON.stringify({ purpose, prefill, at: Date.now() }));
}

let went: string[] = [];

beforeEach(() => {
  forgetDoorShown();
  forgetArrival();
  sessionStorage.clear();
  went = [];
  vi.spyOn(browser, "go").mockImplementation((address: string) => void went.push(address));
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  forgetShellShown();
});

/* ---------- The sign-in page ---------- */

test("the sign-in page offers the provider's button above the name and password, as a link", async () => {
  server({}, null);
  start("/sign-in");
  const button = await screen.findByRole("link", { name: "Sign in with Authentik" });
  expect(button.getAttribute("href")).toBe(
    `/api/v1/auth/sso/start?provider=${PROVIDER}&return_to=%2Fsign-in%3Fsso%3Din`,
  );
  expect(screen.getByText("or")).toBeTruthy();
  // Above the name and password.
  const name = screen.getByLabelText("Sign-in name");
  expect(button.compareDocumentPosition(name) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  // Stop only the browser's trip to the provider, after the page handles the click.
  let followed = false;
  const follow = (event: MouseEvent) => {
    followed = !event.defaultPrevented;
    event.preventDefault();
  };
  document.addEventListener("click", follow, { once: true });
  onTestFinished(() => document.removeEventListener("click", follow));
  await userEvent.click(button);
  expect(followed).toBe(true);
  expect(await screen.findByText("Opening Authentik…")).toBeTruthy();
  expect(JSON.parse(sessionStorage.getItem("bosh.sso") ?? "{}").purpose).toBe("sign_in");
});

test("with no provider on, the sign-in page is the name and password alone", async () => {
  server({ "GET /api/v1/auth/sso": () => ({ status: 200, body: { ways: [] } }) }, null);
  start("/sign-in");
  await screen.findByLabelText("Sign-in name");
  expect(screen.queryByRole("link", { name: /Sign in with/ })).toBeNull();
  expect(screen.queryByText("or")).toBeNull();
});

test.each([
  [
    "not_linked",
    "Authentik signed you in, but that account isn't linked to one here.",
    /To join, open your invitation's link/,
  ],
  [
    "not_in_group",
    "Authentik signed you in, but you're not in the group this server lets in.",
    /Ask an administrator to add you/,
  ],
  ["denied", "Authentik didn't let you into this server.", /Try again, or ask an administrator/],
  ["refused", "Authentik didn't sign you in.", /sign in with your name and password/],
  ["unreachable", "Authentik can't be reached right now.", /Try again in a moment/],
  ["off", "Single sign-on is turned off on this server.", /Sign in with your name and password/],
  ["disabled", "That account is disabled.", /Ask an administrator to turn it back on/],
  ["too_many", "Too many sign-ins from here.", /Try again in a few minutes/],
])("a sign-in the provider answered with %s says so, and the address loses it", async (code, title, more) => {
  server({}, null);
  away("sign_in");
  start(`/sign-in?sso=${code}`);
  // Said above the ways in, in its own alert.
  const notice = (await screen.findByText(title)).closest("[role=alert]") as HTMLElement;
  expect(within(notice).getByText(more)).toBeTruthy();
  await waitFor(() => expect(at.current).toBe("/sign-in"));
  // The button is still there, under it, to try again.
  const button = await screen.findByRole("link", { name: "Sign in with Authentik" });
  expect(notice.compareDocumentPosition(button) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
});

test("back from a sign-in through the provider, the page goes on as a password's would", async () => {
  server({ "GET /api/v1/profiles": () => ({ status: 200, body: [] }) }, ownerMe);
  away("sign_in");
  start("/sign-in?sso=in");
  await waitFor(() => expect(at.current).not.toMatch(/^\/sign-in/));
});

/* ---------- An invitation ---------- */

const CODE = "ABCD-EFGH-JKLM-NPQR";
const waiting = () => ({
  status: 200,
  body: { expires: "2026-12-01T12:00:00Z", made_by: "Simon", server: "Simon's server" },
});

test("an invitation is accepted through the provider, and its sign-in name chosen after", async () => {
  const sent = server(
    {
      [`GET /api/v1/auth/invitations/${CODE}`]: waiting,
      "POST /api/v1/auth/sso/start": () => ({ status: 200, body: { address: "https://auth.example.com/authorize?x" } }),
    },
    null,
  );
  start(`/invite/${CODE}`);
  expect(await screen.findByText("Simon invited you. This invitation works once, until December 1.")).toBeTruthy();
  await userEvent.click(await screen.findByRole("button", { name: "Continue with Authentik" }));
  await waitFor(() => expect(went).toEqual(["https://auth.example.com/authorize?x"]));
  expect(sentTo(sent, "POST /api/v1/auth/sso/start")[0]?.body).toEqual({
    provider: PROVIDER,
    purpose: "invitation",
    return_to: `/invite/${CODE}`,
    invitation: CODE,
    again: false,
  });
  // The name and password are still there, under the rule.
  expect(screen.getByLabelText("Sign-in name")).toBeTruthy();
});

test("an invitation opened away from the saved address says where to open it to join with the provider", async () => {
  server(
    {
      [`GET /api/v1/auth/invitations/${CODE}`]: waiting,
      "GET /api/v1/auth/sso": () => ({
        status: 200,
        body: { ways: [{ ...way, here: false, address: "https://bosh.example.com/" }] },
      }),
    },
    null,
  );
  start(`/invite/${CODE}`);
  expect(await screen.findByText(/To join with Authentik, open the invitation at/)).toBeTruthy();
  expect(screen.getByText(`https://bosh.example.com/invite/${CODE}`)).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Continue with Authentik" })).toBeNull();
  expect(screen.getByLabelText("Sign-in name")).toBeTruthy();
});

test("back with the invitation accepted, the person chooses a sign-in name and is in", async () => {
  let joined = false;
  const sent = server(
    {
      "POST /api/v1/auth/invitations/prefill": () => ({ status: 200, body: "river@example.com" }),
      "GET /api/v1/auth/sso/join": () => ({
        status: 200,
        body: { provider: PROVIDER, provider_name: "Authentik", suggested_name: "robin" },
      }),
      "POST /api/v1/auth/sso/join": () => {
        joined = true;
        return { status: 200, body: priyaMe };
      },
      "GET /api/v1/profiles": () => ({ status: 200, body: [] }),
    },
    null,
  );
  away("invitation", "reference");
  start(`/invite/${CODE}?sso=join`);
  expect(await screen.findByText(/Authentik signed you in as/)).toBeTruthy();
  const name = screen.getByLabelText("Sign-in name") as HTMLInputElement;
  expect(name.value).toBe("robin");
  expect(await screen.findByDisplayValue("river@example.com")).toBeTruthy();
  expect(screen.getByText("You sign in with Authentik. This name is for apps, with an app password.")).toBeTruthy();
  await userEvent.clear(name);
  await userEvent.type(name, "priya");
  await userEvent.click(screen.getByRole("button", { name: "Create account" }));
  await waitFor(() => expect(joined).toBe(true));
  expect(sentTo(sent, "POST /api/v1/auth/sso/join")[0]?.body).toMatchObject({
    name: "priya",
    email: "river@example.com",
  });
});

test("with password sign-in off, choosing the sign-in name stays on sign-in's card, going back to the invitation", async () => {
  server(
    {
      "GET /api/v1/auth/sign-in-options": () => ({
        status: 200,
        body: { password: false, owner_password: false, home: false },
      }),
      "GET /api/v1/auth/sso/join": () => ({
        status: 200,
        body: { provider: PROVIDER, provider_name: "Authentik", suggested_name: "robin" },
      }),
    },
    null,
  );
  away("invitation");
  start(`/invite/${CODE}?sso=join`);
  expect(await screen.findByText(/Authentik signed you in as/)).toBeTruthy();
  expect(document.querySelector(".door-art")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Use a password instead" })).toBeNull();
  expect(screen.getByRole("button", { name: "Back to the invitation" })).toBeTruthy();
});

test("a provider account already linked here keeps the invitation, offering another or a password", async () => {
  server({ [`GET /api/v1/auth/invitations/${CODE}`]: waiting }, null);
  away("invitation");
  start(`/invite/${CODE}?sso=taken`);
  expect(await screen.findByRole("heading", { name: "That Authentik account is already here" })).toBeTruthy();
  expect(screen.getByText("It's linked to another account here, and the invitation still works.")).toBeTruthy();
  expect(screen.getByRole("button", { name: "Use another Authentik account" })).toBeTruthy();
  // Back to the invitation, at the same address.
  await userEvent.click(screen.getByRole("button", { name: "Choose a password instead" }));
  expect(await screen.findByLabelText("Sign-in name")).toBeTruthy();
  expect(screen.getByRole("button", { name: "Continue with Authentik" })).toBeTruthy();
});

test("a provider that didn't sign them in leaves the invitation as it was, with a password below", async () => {
  server({ [`GET /api/v1/auth/invitations/${CODE}`]: waiting }, null);
  away("invitation");
  start(`/invite/${CODE}?sso=unreachable`);
  expect(await screen.findByText("Authentik can't be reached right now.")).toBeTruthy();
  expect(screen.getByText("Try again in a moment, or choose a password below.")).toBeTruthy();
  expect(screen.getByRole("button", { name: "Continue with Authentik" })).toBeTruthy();
});

/* ---------- Account → Sign-in ---------- */

const accountServer = (signIn: unknown, more: Record<string, Route> = {}, who: unknown = ownerMe) =>
  server(
    {
      "GET /api/v1/account": () => ({ status: 200, body: { ...simonA, profiles: simonA.profiles } }),
      "GET /api/v1/account/profiles": () => ({ status: 200, body: [] }),
      "GET /api/v1/account/sessions": () => ({ status: 200, body: [] }),
      "GET /api/v1/account/sign-in": () => ({ status: 200, body: signIn }),
      ...more,
    },
    who,
  );

const linked = (more: Record<string, unknown> = {}) => ({
  provider: PROVIDER,
  kind: "oidc",
  provider_name: "Authentik",
  name: "simon",
  created: "2026-11-02T20:10:00Z",
  last_used: "2026-11-20T20:10:00Z",
  sessions: 3,
  can_unlink: true,
  ...more,
});

test("Account → Sign-in links the provider after the password, through the provider", async () => {
  const sent = accountServer(
    { password: true, links: [] },
    {
      "POST /api/v1/auth/confirm": () => ({ status: 204 }),
      "POST /api/v1/auth/sso/start": () => ({ status: 200, body: { address: "https://auth.example.com/authorize?l" } }),
    },
  );
  start("/account/sign-in");
  expect(await screen.findByText("Sign in with your Authentik account, as well as your password.")).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Link Authentik…" }));
  const dialog = await screen.findByRole("dialog", { name: "Link Authentik?" });
  await userEvent.type(within(dialog).getByLabelText("Your password"), "right password");
  await userEvent.click(within(dialog).getByRole("button", { name: "Continue" }));
  await waitFor(() => expect(went).toEqual(["https://auth.example.com/authorize?l"]));
  expect(sentTo(sent, "POST /api/v1/auth/sso/start")[0]?.body).toMatchObject({
    purpose: "link",
    return_to: "/account/sign-in",
  });
});

test("back with the link made, Account → Sign-in says so; one already someone else's offers another", async () => {
  accountServer({ password: true, links: [linked()] });
  away("link");
  start("/account/sign-in?sso=linked");
  expect(await screen.findByText("Linked. You can sign in with Authentik now.")).toBeTruthy();
  cleanup();
  forgetArrival();
  accountServer({ password: true, links: [] });
  away("link");
  start("/account/sign-in?sso=taken");
  expect(
    await screen.findByText(
      "That Authentik account is already linked to another account here, so it wasn't linked to yours.",
    ),
  ).toBeTruthy();
  expect(screen.getByRole("button", { name: "Link another Authentik account…" })).toBeTruthy();
});

test("unlinking asks for the password, and can sign out the other browsers the link signed in", async () => {
  const sent = accountServer(
    { password: true, links: [linked()] },
    {
      "POST /api/v1/auth/confirm": () => ({ status: 204 }),
      [`DELETE /api/v1/account/sign-in/links/${PROVIDER}`]: () => ({ status: 200, body: { signed_out: 2 } }),
    },
  );
  start("/account/sign-in");
  expect(await screen.findByText(/Linked as/)).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Unlink…" }));
  const dialog = await screen.findByRole("dialog", { name: "Unlink Authentik?" });
  const out = within(dialog).getByRole("checkbox", { name: /Also sign out the 3 other browsers it signed in/ });
  expect((out as HTMLInputElement).checked).toBe(false);
  expect(within(dialog).getByText("This one stays signed in.")).toBeTruthy();
  await userEvent.click(out);
  await userEvent.type(within(dialog).getByLabelText("Your password"), "right password");
  await userEvent.click(within(dialog).getByRole("button", { name: "Unlink" }));
  expect(
    await screen.findByText("Unlinked. The 2 other browsers it signed in are signed out. Sign in with your password."),
  ).toBeTruthy();
  expect(sentTo(sent, `DELETE /api/v1/account/sign-in/links/${PROVIDER}`)[0]?.url.searchParams.get("sign_out")).toBe(
    "true",
  );
});

test("a group's administrator unlinks through the provider, and back, the unlink is done", async () => {
  const sent = accountServer(
    { password: true, links: [linked()] },
    {
      "POST /api/v1/auth/confirm": () =>
        refused("forbidden", "Confirm through your provider.", { reason: "confirm_through_provider" }),
      "POST /api/v1/auth/sso/start": () => ({ status: 200, body: { address: "https://auth.example.com/authorize?u" } }),
      [`DELETE /api/v1/account/sign-in/links/${PROVIDER}`]: () => ({ status: 200, body: { signed_out: 0 } }),
    },
  );
  start("/account/sign-in");
  await userEvent.click(await screen.findByRole("button", { name: "Unlink…" }));
  let dialog = await screen.findByRole("dialog", { name: "Unlink Authentik?" });
  await userEvent.type(within(dialog).getByLabelText("Your password"), "right password");
  await userEvent.click(within(dialog).getByRole("button", { name: "Unlink" }));
  await userEvent.click(await within(dialog).findByRole("button", { name: "Continue with Authentik" }));
  await waitFor(() => expect(went).toEqual(["https://auth.example.com/authorize?u"]));
  expect(sentTo(sent, "POST /api/v1/auth/sso/start")[0]?.body).toMatchObject({ purpose: "confirm" });
  // Back, confirmed: the dialog opens again, asking nothing, and unlinks.
  cleanup();
  forgetArrival();
  const back = accountServer(
    { password: true, links: [linked()] },
    { [`DELETE /api/v1/account/sign-in/links/${PROVIDER}`]: () => ({ status: 200, body: { signed_out: 0 } }) },
  );
  away("unlink");
  start("/account/sign-in?sso=confirmed");
  dialog = await screen.findByRole("dialog", { name: "Unlink Authentik?" });
  expect(within(dialog).queryByLabelText("Your password")).toBeNull();
  await userEvent.click(within(dialog).getByRole("button", { name: "Unlink" }));
  expect(await screen.findByText(/^Unlinked\./)).toBeTruthy();
  expect(sentTo(back, `DELETE /api/v1/account/sign-in/links/${PROVIDER}`)).toHaveLength(1);
});

describe("where the question before a change of how they sign in opens", () => {
  /** As a browser opens it: on its first control. */
  beforeEach(() => {
    const modal = HTMLDialogElement.prototype as { showModal?: () => void };
    modal.showModal = function (this: HTMLDialogElement) {
      this.setAttribute("open", "");
      this.querySelector<HTMLElement>("button, input")?.focus();
    };
    onTestFinished(() => void delete modal.showModal);
  });
  const confirming = "POST /api/v1/auth/confirm";
  const throughProvider = refused("forbidden", "Confirm through your provider.", {
    reason: "confirm_through_provider",
  });

  test("the provider alone proves it's them: on going to it, not on Cancel", async () => {
    accountServer({ password: false, links: [linked({ can_unlink: false })] }, {}, priyaMe);
    start("/account/sign-in");
    await press("Set a password…");
    const dialog = await screen.findByRole("dialog", { name: "Set a password?" });
    expect(focused()).toBe(within(dialog).getByRole("button", { name: "Continue with Authentik" }));
  });

  test("a password proves it: on the password, then where it's missing, wrong, or won't do", async () => {
    const it = held();
    accountServer({ password: true, links: [linked()] }, { [confirming]: it.route });
    const { client } = start("/account/sign-in");
    await press("Unlink…");
    const dialog = await screen.findByRole("dialog", { name: "Unlink Authentik?" });
    const password = within(dialog).getByLabelText("Your password");
    expect(focused()).toBe(password);
    await press("Unlink", dialog);
    expect(focused()).toBe(password);
    expect(describedAs()).toMatch(/password/i);
    await userEvent.paste("not this one");
    await press("Unlink", dialog);
    await it.answer(wrongPassword);
    await settled(client);
    expect(focused()).toBe(password);
    expect(password.getAttribute("aria-invalid")).toBe("true");
    await userEvent.paste("a long password");
    await press("Unlink", dialog);
    await it.answer(throughProvider);
    await settled(client);
    expect(focused()).toBe(within(dialog).getByRole("button", { name: "Continue with Authentik" }));
  });

  test("changing an email address: on the password, though the provider's button is before it", async () => {
    accountServer(
      { password: true, links: [linked()] },
      { "GET /api/v1/account/email": () => ({ status: 200, body: { pending: "alex@example.com" } }) },
    );
    const { client } = start("/account/sign-in");
    await screen.findByRole("button", { name: "Unlink…" });
    await userEvent.click(screen.getByRole("link", { name: /^Email/ }));
    await press("Remove address…");
    await settled(client);
    const dialog = screen.getByRole("dialog");
    expect(within(dialog).getByRole("button", { name: /Authentik/ })).toBeTruthy();
    expect(focused()).toBe(within(dialog).getByLabelText("Current password"));
  });

  test("someone who moved on as the password is refused stays there", async () => {
    const it = held();
    accountServer({ password: true, links: [linked()] }, { [confirming]: it.route });
    const { client } = start("/account/sign-in");
    await press("Unlink…");
    const dialog = await screen.findByRole("dialog", { name: "Unlink Authentik?" });
    await userEvent.paste("not this one");
    const show = within(dialog).getByRole("button", { name: /show/i });
    for (const given of [wrongPassword, throughProvider]) {
      await userEvent.click(within(dialog).getByLabelText("Your password"));
      await userEvent.paste("not this one");
      await press("Unlink", dialog);
      await it.sent();
      act(() => show.focus());
      await it.answer(given);
      await settled(client);
      // Going to the provider takes the password's place, and its button with it.
      if (given === wrongPassword) expect(focused()).toBe(show);
    }
    expect(within(dialog).getByRole("button", { name: "Continue with Authentik" })).toBeTruthy();
  });

  test("proved already, it only asks: on Cancel", async () => {
    accountServer({ password: true, links: [linked()] });
    away("unlink");
    start("/account/sign-in?sso=confirmed");
    const dialog = await screen.findByRole("dialog", { name: "Unlink Authentik?" });
    expect(focused()).toBe(within(dialog).getByRole("button", { name: "Cancel" }));
  });
});

test("an answer the page it came back to didn't take isn't said on another page", async () => {
  accountServer({ password: true, links: [] }, {}, null);
  // A link's trip, its purpose lost, came back with what only a sign-in would take.
  start("/account/sign-in?sso=denied");
  await waitFor(() => expect(at.current).toMatch(/^\/sign-in/));
  await screen.findByLabelText("Sign-in name");
  expect(screen.queryByText("Authentik didn't let you into this server.")).toBeNull();
});

test("an account with no password can't unlink its only way in, and sets a password through the provider", async () => {
  const sent = accountServer(
    { password: false, links: [linked({ can_unlink: false })] },
    {
      "POST /api/v1/auth/sso/start": () => ({ status: 200, body: { address: "https://auth.example.com/authorize?c" } }),
    },
    priyaMe,
  );
  start("/account/sign-in");
  expect(await screen.findByText("None")).toBeTruthy();
  const unlink = screen.getByRole("button", { name: "Unlink…" });
  expect(unlink.getAttribute("aria-disabled")).toBe("true");
  expect(screen.getByText("It's your only way to sign in. Set a password before unlinking it.")).toBeTruthy();
  expect(screen.getAllByRole("link", { name: "Quick Connect" }).length).toBeGreaterThan(0);
  await userEvent.click(screen.getByRole("button", { name: "Set a password…" }));
  const dialog = await screen.findByRole("dialog", { name: "Set a password?" });
  expect(within(dialog).queryByLabelText("Your password")).toBeNull();
  await userEvent.click(within(dialog).getByRole("button", { name: "Continue with Authentik" }));
  await waitFor(() => expect(went).toEqual(["https://auth.example.com/authorize?c"]));
  expect(sentTo(sent, "POST /api/v1/auth/sso/start")[0]?.body).toMatchObject({ purpose: "confirm" });
});

test("back from the provider for a first password, it's chosen and saved", async () => {
  const sent = accountServer(
    { password: false, links: [linked({ can_unlink: false })] },
    { "POST /api/v1/account/password": () => ({ status: 204 }) },
    priyaMe,
  );
  away("password");
  start("/account/sign-in?sso=confirmed");
  const dialog = await screen.findByRole("dialog", { name: "Set a password" });
  expect(within(dialog).getByRole("button", { name: "Save the password" }).getAttribute("aria-disabled")).toBe("true");
  await userEvent.type(within(dialog).getByLabelText("New password"), "a long new password");
  // Backing out asks before it's dropped.
  await userEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
  await userEvent.click(await screen.findByRole("button", { name: "Keep editing" }));
  await userEvent.click(within(dialog).getByRole("button", { name: "Save the password" }));
  expect(await screen.findByText("Password set. It works here and in Jellyfin apps.")).toBeTruthy();
  expect(sentTo(sent, "POST /api/v1/account/password")[0]?.body).toEqual({
    current: "",
    new: "a long new password",
    sign_out_elsewhere: false,
  });
});

test("away from the saved address, linking says where to open Bosh", async () => {
  accountServer(
    { password: true, links: [] },
    {
      "GET /api/v1/auth/sso": () => ({
        status: 200,
        body: { ways: [{ ...way, here: false, address: "https://bosh.example.com" }] },
      }),
    },
  );
  start("/account/sign-in");
  expect(await screen.findByText(/To link your Authentik account, open Bosh at/)).toBeTruthy();
  expect(screen.getByText("https://bosh.example.com")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Link Authentik…" })).toBeNull();
});

/* ---------- Confirming for administration ---------- */

function asking(signIn: unknown, more: Record<string, Handler> = {}, confirmedAlready = false) {
  let confirmed = confirmedAlready;
  return server({
    "GET /api/v1/network/settings": () =>
      confirmed
        ? { status: 200, body: { casting: false } }
        : { status: 403, body: { code: "confirmation_required", message: "Confirm it's you." } },
    "GET /api/v1/account/sign-in": () => ({ status: 200, body: signIn }),
    "POST /api/v1/auth/confirm": () => {
      confirmed = true;
      return { status: 204 };
    },
    "POST /api/v1/auth/sso/start": () => ({ status: 200, body: { address: "https://auth.example.com/authorize?a" } }),
    ...more,
  });
}

test("an administrator linked to the provider confirms with the password or through the provider", async () => {
  const sent = asking({ password: true, links: [linked()] });
  start("/settings/network");
  const dialog = await screen.findByRole("dialog", { name: "Confirm it's you" });
  expect(within(dialog).getByLabelText("Password")).toBeTruthy();
  await userEvent.click(await within(dialog).findByRole("button", { name: "Sign in again with Authentik" }));
  await waitFor(() => expect(went).toEqual(["https://auth.example.com/authorize?a"]));
  expect(sentTo(sent, "POST /api/v1/auth/sso/start")[0]?.body).toMatchObject({
    purpose: "confirm",
    return_to: "/settings/network",
  });
});

test("an administrator with no password confirms only through the provider", async () => {
  asking({ password: false, links: [linked({ can_unlink: false })] });
  start("/settings/network");
  const dialog = await screen.findByRole("dialog", { name: "Confirm it's you" });
  expect(
    await within(dialog).findByText("This changes the whole server, so Authentik asks you to sign in again."),
  ).toBeTruthy();
  expect(within(dialog).queryByLabelText("Password")).toBeNull();
  expect(within(dialog).getByRole("button", { name: "Sign in again with Authentik" })).toBeTruthy();
  // Asked again, with all that's known at once, a browser opens it on its first button: focus goes on to the provider's.
  await userEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
  const modal = HTMLDialogElement.prototype as { showModal?: () => void };
  modal.showModal = function (this: HTMLDialogElement) {
    this.setAttribute("open", "");
    this.querySelector("button")?.focus();
  };
  try {
    await userEvent.click((await screen.findAllByRole("button", { name: "Try again" }))[0]!);
    const again = await screen.findByRole("dialog", { name: "Confirm it's you" });
    expect(document.activeElement).toBe(within(again).getByRole("button", { name: "Sign in again with Authentik" }));
  } finally {
    delete modal.showModal;
  }
});

test("a group's administrator is sent to the provider when the password is refused for it", async () => {
  asking(
    { password: true, links: [linked()] },
    {
      "POST /api/v1/auth/confirm": () =>
        refused("forbidden", "Confirm through your provider.", { reason: "confirm_through_provider" }),
    },
  );
  start("/settings/network");
  const dialog = await screen.findByRole("dialog", { name: "Confirm it's you" });
  await userEvent.type(within(dialog).getByLabelText("Password"), "right");
  await userEvent.click(within(dialog).getByRole("button", { name: "Confirm" }));
  await waitFor(() => expect(within(dialog).queryByLabelText("Password")).toBeNull());
  await userEvent.click(within(dialog).getByRole("button", { name: "Sign in again with Authentik" }));
  await waitFor(() => expect(went).toHaveLength(1));
  // Someone else signed in there: back, it's still only through the provider.
  cleanup();
  forgetArrival();
  asking({ password: true, links: [linked()] });
  start("/settings/network?sso=not_this_account");
  const again = await screen.findByRole("dialog", { name: "Confirm it's you" });
  expect(
    await within(again).findByText("Authentik signed in someone else, not simon, so nothing was confirmed."),
  ).toBeTruthy();
  expect(within(again).queryByLabelText("Password")).toBeNull();
  expect(within(again).getByText("simon")).toBeTruthy();
});

test("back from the provider, confirming is done; someone else signed in confirms nothing", async () => {
  // The provider confirmed this session: the page's read is answered.
  asking({ password: true, links: [linked()] }, {}, true);
  away("confirm");
  start("/settings/network?sso=confirmed");
  expect(await screen.findByText(/Confirmed/)).toBeTruthy();
  expect(screen.queryByRole("dialog", { name: "Confirm it's you" })).toBeNull();
  cleanup();
  forgetArrival();
  asking({ password: true, links: [linked()] });
  away("confirm");
  start("/settings/network?sso=not_this_account");
  const dialog = await screen.findByRole("dialog", { name: "Confirm it's you" });
  expect(
    await within(dialog).findByText("Authentik signed in someone else, not simon, so nothing was confirmed."),
  ).toBeTruthy();
});

/* ---------- Settings → Users → Sign-in ---------- */

const PUT = "PUT /api/v1/sign-in/providers/oidc";

const settings = (answer: unknown, more: Record<string, Route> = {}, who: unknown = ownerMe, stranded: string[] = []) =>
  server(
    { "GET /api/v1/sign-in/providers/oidc": () => ({ status: 200, body: { provider: answer, stranded } }), ...more },
    who,
  );

test("with no provider, the owner sets one up; another administrator is told who does", async () => {
  settings(null);
  start("/settings/users/sign-in");
  expect(
    await screen.findByRole("tab", { name: "Sign-in" }).catch(() => screen.findByRole("link", { name: "Sign-in" })),
  ).toBeTruthy();
  expect(await screen.findByRole("link", { name: "Set up single sign-on…" })).toBeTruthy();
  cleanup();
  settings(null, {}, jordanMe);
  start("/settings/users/sign-in");
  expect(await screen.findByText("Only Simon, the owner, sets it up.")).toBeTruthy();
  expect(screen.queryByRole("link", { name: "Set up single sign-on…" })).toBeNull();
});

test("a working provider shows its facts, its button, and the owner's actions", async () => {
  settings(provider());
  start("/settings/users/sign-in");
  expect(await screen.findByText("Working")).toBeTruthy();
  expect(screen.getByText("https://auth.example.com/application/o/bosh/")).toBeTruthy();
  expect(screen.getByText("Kept with the server's keys")).toBeTruthy();
  expect(screen.getByText(`${ORIGIN}/api/v1/auth/sso/callback`)).toBeTruthy();
  expect(screen.getByText("2 accounts, 1 with no password")).toBeTruthy();
  expect(screen.getByRole("button", { name: "Try a sign-in" })).toBeTruthy();
  expect(screen.getByRole("link", { name: "Change…" })).toBeTruthy();
  expect(screen.getByRole("button", { name: "Remove…" })).toBeTruthy();
  expect(screen.getByRole("switch", { name: "Sign in with Authentik" }).getAttribute("aria-checked")).toBe("true");
});

test("another administrator reads it all, and changes nothing", async () => {
  settings(provider(), {}, jordanMe);
  start("/settings/users/sign-in");
  expect(await screen.findByText("Only Simon, the owner, changes how people sign in.")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Try a sign-in" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Remove…" })).toBeNull();
  expect((screen.getByRole("switch", { name: "Sign in with Authentik" }) as HTMLButtonElement).disabled).toBe(true);
  for (const radio of screen.getAllByRole("radio")) expect((radio as HTMLInputElement).disabled).toBe(true);
  expect((screen.getByLabelText(/Administrators' group/) as HTMLInputElement).readOnly).toBe(true);
});

test("a provider Bosh can't reach says what to check, and Check again asks it", async () => {
  let now: unknown = provider({ state: { state: "unreachable", at: new Date().toISOString() } });
  const sent = settings(now, {
    "GET /api/v1/sign-in/providers/oidc": () => ({ status: 200, body: { provider: now, stranded: [] } }),
    "POST /api/v1/sign-in/providers/oidc/check": () => ({ status: 200, body: (now = provider()) }),
  });
  start("/settings/users/sign-in");
  expect(await screen.findByText("Can’t reach it")).toBeTruthy();
  expect(screen.getByText(/Bosh couldn't reach Authentik at auth\.example\.com/)).toBeTruthy();
  expect(screen.getByText("Authentik is running;")).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Check again" }));
  expect(await screen.findByText("Working")).toBeTruthy();
  expect(sentTo(sent, "POST /api/v1/sign-in/providers/oidc/check")).toHaveLength(1);
});

test("a provider the server's environment sets says so, and only its choices change here", async () => {
  settings(provider({ set_by: "environment" }));
  start("/settings/users/sign-in");
  expect(await screen.findByText("BOSH_OIDC_…")).toBeTruthy();
  expect(screen.queryByText("Kept with the server's keys")).toBeNull();
  expect(screen.getByRole("button", { name: "Try a sign-in" })).toBeTruthy();
  expect(screen.queryByRole("link", { name: "Change…" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Remove…" })).toBeNull();
  expect((screen.getByRole("switch", { name: "Sign in with Authentik" }) as HTMLButtonElement).disabled).toBe(false);
  cleanup();
  // Turned down, there's no form to change it in.
  const turnedDown = { state: "turned_down", at: new Date().toISOString() };
  settings(provider({ set_by: "environment", state: turnedDown }));
  start("/settings/users/sign-in/provider");
  await waitFor(() => expect(at.current).toBe("/settings/users/sign-in"));
  expect(await screen.findByText("the client id and secret are the ones Authentik gives for Bosh;")).toBeTruthy();
  expect(screen.queryByRole("link", { name: "Change…" })).toBeNull();
});

test("a provider from the environment waits for Bosh to have an address", async () => {
  settings(provider({ set_by: "environment", address: "", redirect: "" }));
  start("/settings/users/sign-in");
  expect(await screen.findByText("Nobody can sign in with Authentik until Bosh has an address.")).toBeTruthy();
  expect(screen.getByRole("link", { name: "Set Bosh's address…" })).toBeTruthy();
  expect(screen.queryByText("Redirect address")).toBeNull();
  expect(screen.queryByRole("button", { name: "Try a sign-in" })).toBeNull();
});

test("who can't sign in as another provider is used now is said, with one set up or none", async () => {
  const said = "leo can't sign in: they have no password, and the provider they're linked through isn't used now.";
  settings(provider(), {}, ownerMe, ["leo"]);
  start("/settings/users/sign-in");
  expect(await screen.findByText(said)).toBeTruthy();
  cleanup();
  settings(null, {}, ownerMe, ["leo"]);
  start("/settings/users/sign-in");
  expect(await screen.findByText(said)).toBeTruthy();
});

test("a provider without what Bosh needs says so, and can be checked again", async () => {
  settings(provider({ set_by: "environment", state: { state: "unsuitable", at: new Date().toISOString() } }));
  start("/settings/users/sign-in");
  expect(
    await screen.findByText(/^Authentik doesn't offer what Bosh needs, so nobody can sign in with it/),
  ).toBeTruthy();
  expect(screen.getByRole("button", { name: "Check again" })).toBeTruthy();
});

test("a provider that turned the client down says so, with Change…", async () => {
  settings(provider({ state: { state: "turned_down", at: new Date().toISOString() } }));
  start("/settings/users/sign-in");
  expect(await screen.findByText("Not working")).toBeTruthy();
  expect(screen.getByText(/Authentik turned down Bosh's client id or secret/)).toBeTruthy();
  expect(screen.getAllByRole("link", { name: "Change…" })).toHaveLength(2);
});

test("turned off, it says who can't sign in, and turning it on again is saved", async () => {
  let now: unknown = provider({ enabled: false });
  const sent = settings(now, {
    "GET /api/v1/sign-in/providers/oidc": () => ({ status: 200, body: { provider: now, stranded: [] } }),
    "PATCH /api/v1/sign-in/providers/oidc": () => ({ status: 200, body: (now = provider()) }),
  });
  start("/settings/users/sign-in");
  expect(await screen.findByText("Off")).toBeTruthy();
  expect(screen.getByText(/Priya has no password, so can't sign in until it's on again/)).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Try a sign-in" })).toBeNull();
  await userEvent.click(screen.getByRole("switch", { name: "Sign in with Authentik" }));
  expect(await screen.findByText("Working")).toBeTruthy();
  expect(sentTo(sent, "PATCH /api/v1/sign-in/providers/oidc")[0]?.body).toEqual({ enabled: true });
});

test("who has another way in without it isn't said to be shut out, turned off or removed", async () => {
  // Priya has no password, and a Tailscale link that works; Sam has neither.
  const both = { without_password: ["Priya", "Sam"], only_way_in_for: ["Sam"] };
  settings(provider({ ...both, enabled: false }));
  start("/settings/users/sign-in");
  expect(await screen.findByText(/^Sam has no password, so can't sign in until it's on again/)).toBeTruthy();
  expect(screen.getByText("2 accounts, 2 with no password")).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Remove…" }));
  expect(
    within(await screen.findByRole("dialog", { name: "Remove Authentik?" })).getByText("Sam has no password"),
  ).toBeTruthy();
  cleanup();
  settings(provider({ enabled: false, only_way_in_for: [] }));
  start("/settings/users/sign-in");
  await userEvent.click(await screen.findByRole("button", { name: "Remove…" }));
  await screen.findByRole("dialog", { name: "Remove Authentik?" });
  expect(screen.queryByText(/can't sign in/)).toBeNull();
});

test("a try goes through the provider and back, showing what it sent", async () => {
  const sent = settings(provider(), {
    "POST /api/v1/auth/sso/start": () => ({ status: 200, body: { address: "https://auth.example.com/authorize?t" } }),
  });
  start("/settings/users/sign-in");
  await userEvent.click(await screen.findByRole("button", { name: "Try a sign-in" }));
  await waitFor(() => expect(went).toEqual(["https://auth.example.com/authorize?t"]));
  expect(sentTo(sent, "POST /api/v1/auth/sso/start")[0]?.body).toMatchObject({
    purpose: "try",
    return_to: "/settings/users/sign-in",
  });
  cleanup();
  forgetArrival();
  settings(provider(), {
    "GET /api/v1/auth/sso/tried": () => ({
      status: 200,
      body: {
        provider: PROVIDER,
        subject: "8c2f41d0-77b3-4c4e-9a51-0e6d3f2b9a17",
        name: "simon",
        groups: ["bosh-users", "bosh-admins"],
        second_factor: true,
        linked_to: "simon",
        administrator: true,
        would_make_account: false,
      },
    }),
  });
  away("try");
  start("/settings/users/sign-in?sso=tried");
  const card = await screen.findByRole("region", { name: "Authentik signed in simon" });
  expect(within(card).getByText("8c2f41d0-77b3-4c4e-9a51-0e6d3f2b9a17")).toBeTruthy();
  expect(within(card).getByText("bosh-admins")).toBeTruthy();
  expect(within(card).getByText("Used")).toBeTruthy();
  expect(within(card).getByText("Linked to simon's account. In bosh-admins, so an administrator.")).toBeTruthy();
  expect(within(card).getByText("A try signs nobody in, and links and makes nothing.")).toBeTruthy();
  await userEvent.click(within(card).getByRole("button", { name: "Done" }));
  expect(screen.queryByRole("region", { name: "Authentik signed in simon" })).toBeNull();
});

test("removing it asks first, naming who has no password", async () => {
  let now: unknown = provider();
  const sent = settings(now, {
    "GET /api/v1/sign-in/providers/oidc": () => ({ status: 200, body: { provider: now, stranded: [] } }),
    "DELETE /api/v1/sign-in/providers/oidc": () => {
      now = null;
      return { status: 204 };
    },
  });
  start("/settings/users/sign-in");
  await userEvent.click(await screen.findByRole("button", { name: "Remove…" }));
  const dialog = await screen.findByRole("dialog", { name: "Remove Authentik?" });
  expect(within(dialog).getByText(/Its 2 linked accounts are unlinked/)).toBeTruthy();
  expect(within(dialog).getByText("Priya has no password")).toBeTruthy();
  await userEvent.click(within(dialog).getByRole("button", { name: "Remove Authentik" }));
  expect(await screen.findByText("Removed. Nobody signs in with Authentik now.")).toBeTruthy();
  expect(sentTo(sent, "DELETE /api/v1/sign-in/providers/oidc")).toHaveLength(1);
  expect(await screen.findByRole("link", { name: "Set up single sign-on…" })).toBeTruthy();
});

test("accounts for anyone are confirmed under their choice; a group's name is asked for under its own", async () => {
  let now = provider();
  const sent = settings(now, {
    "GET /api/v1/sign-in/providers/oidc": () => ({ status: 200, body: { provider: now, stranded: [] } }),
    "PATCH /api/v1/sign-in/providers/oidc": (body) => {
      const change = (body as { new_accounts: { who: string; group: string | null } }).new_accounts;
      now = provider({ new_accounts: { who: change.who, group: change.group, starting: now.new_accounts.starting } });
      return { status: 200, body: now };
    },
  });
  start("/settings/users/sign-in");
  await userEvent.click(await screen.findByRole("radio", { name: /Anyone Authentik signs in/ }));
  const ask = await screen.findByRole("group", { name: /Turn this on only if Authentik's access rules/ });
  expect(sentTo(sent, "PATCH /api/v1/sign-in/providers/oidc")).toHaveLength(0);
  await userEvent.click(within(ask).getByRole("button", { name: "Cancel" }));
  expect((screen.getByRole("radio", { name: /Nobody/ }) as HTMLInputElement).checked).toBe(true);

  await userEvent.click(screen.getByRole("radio", { name: /Anyone Authentik signs in/ }));
  await userEvent.click(await screen.findByRole("button", { name: "Make accounts for anyone" }));
  expect(await screen.findByText("Accounts for anyone")).toBeTruthy();
  expect(sentTo(sent, "PATCH /api/v1/sign-in/providers/oidc")[0]?.body).toMatchObject({
    new_accounts: { who: "anyone", confirm_anyone: true },
  });
  expect(screen.getByText("Accounts made for anyone Authentik signs in start as members, with:")).toBeTruthy();

  await userEvent.click(screen.getByRole("radio", { name: /People in a group/ }));
  const group = await screen.findByLabelText("Group");
  expect(sentTo(sent, "PATCH /api/v1/sign-in/providers/oidc")).toHaveLength(1);
  await userEvent.type(group, "bosh-users{Enter}");
  await waitFor(() =>
    expect(sentTo(sent, "PATCH /api/v1/sign-in/providers/oidc")[1]?.body).toMatchObject({
      new_accounts: { who: "group", group: "bosh-users" },
    }),
  );
  expect(await screen.findByText("bosh-users", { selector: "span" })).toBeTruthy();
});

test("the starting limits are saved as they change", async () => {
  const start_ = provider({
    new_accounts: { who: "group", group: "bosh-users", starting: { libraries: null, age_limit: null, home: false } },
  });
  const sent = settings(start_, {
    "PATCH /api/v1/sign-in/providers/oidc": () => ({ status: 200, body: start_ }),
  });
  start("/settings/users/sign-in");
  await userEvent.click(await screen.findByRole("radio", { name: "Only these" }));
  await userEvent.click(screen.getByRole("checkbox", { name: "Kids Movies" }));
  await waitFor(() =>
    expect(sentTo(sent, "PATCH /api/v1/sign-in/providers/oidc").at(-1)?.body).toMatchObject({
      new_accounts: { who: "group", group: "bosh-users", starting: { libraries: ["l1"] } },
    }),
  );
  // No birthday for an account not made yet.
  expect(screen.queryByRole("radio", { name: "A birthday" })).toBeNull();
  await userEvent.click(screen.getByRole("switch", { name: "Lives here" }));
  await waitFor(() =>
    expect(sentTo(sent, "PATCH /api/v1/sign-in/providers/oidc").at(-1)?.body).toMatchObject({
      new_accounts: { starting: { home: true } },
    }),
  );
});

test("the starting limit keeps its age when its rating's country changes, and comes back with it (#491)", async () => {
  const start_ = provider({
    new_accounts: {
      who: "group",
      group: "bosh-users",
      starting: { libraries: null, age_limit: { kind: "rating", country: "US", rating: "G" }, home: false },
    },
  });
  const sent = settings(start_, {
    "PATCH /api/v1/sign-in/providers/oidc": () => ({ status: 200, body: start_ }),
    "GET /api/v1/limits/ratings": () => ({
      status: 200,
      body: { items: [...ratings.items, { country: "PT", ratings: [{ rating: "M/3", age: 3 }] }] },
    }),
  });
  start("/settings/users/sign-in");
  const saves = async (field: string, value: string, age_limit: object) => {
    await userEvent.selectOptions(await screen.findByLabelText(field), value);
    await waitFor(() =>
      expect(sentTo(sent, "PATCH /api/v1/sign-in/providers/oidc").at(-1)?.body).toMatchObject({
        new_accounts: { starting: { age_limit } },
      }),
    );
  };
  await saves("Ratings of", "GB", { kind: "rating", country: "GB", rating: "U" });
  await saves("Ratings of", "US", { kind: "rating", country: "US", rating: "G" });
  await saves("Up to", "R", { kind: "rating", country: "US", rating: "R" });
  await saves("Ratings of", "GB", { kind: "rating", country: "GB", rating: "15" });
  // Portugal's youngest is past U: none is chosen, and the age stays.
  await saves("Up to", "U", { kind: "rating", country: "GB", rating: "U" });
  await saves("Ratings of", "PT", { kind: "age", age: 0 });
  expect(screen.getByLabelText<HTMLSelectElement>("Up to").value).toBe("");
  await saves("Up to", "M/3", { kind: "rating", country: "PT", rating: "M/3" });
});

test("a starting limit that couldn't be saved says so once, for the whole of New accounts", async () => {
  const start_ = provider({
    new_accounts: { who: "group", group: "bosh-users", starting: { libraries: null, age_limit: null, home: false } },
  });
  settings(start_, {
    "PATCH /api/v1/sign-in/providers/oidc": () => ({
      status: 500,
      body: { code: "internal", message: "Something went wrong on the server." },
    }),
  });
  start("/settings/users/sign-in");
  await userEvent.click(await screen.findByRole("switch", { name: "Lives here" }));
  await waitFor(() => expect(screen.getAllByText("Something went wrong on the server.")).toHaveLength(1));
});

test("the administrators' group and signing out there are saved on their own", async () => {
  const sent = settings(provider(), {
    "PATCH /api/v1/sign-in/providers/oidc": () => ({ status: 200, body: provider() }),
  });
  start("/settings/users/sign-in");
  const group = await screen.findByLabelText(/Administrators' group/);
  await userEvent.clear(group);
  await userEvent.type(group, "media-admins");
  await userEvent.tab();
  await waitFor(() =>
    expect(sentTo(sent, "PATCH /api/v1/sign-in/providers/oidc")[0]?.body).toEqual({ admin_group: "media-admins" }),
  );
  expect(screen.getByText("Signing out of Bosh leaves that browser signed in to Authentik.")).toBeTruthy();
  await userEvent.click(screen.getByRole("switch", { name: "Sign out of Authentik too" }));
  await waitFor(() =>
    expect(sentTo(sent, "PATCH /api/v1/sign-in/providers/oidc")[1]?.body).toEqual({ sign_out_there: true }),
  );
});

/* ---------- The provider's form ---------- */

test("setting up fills this server's address, builds the redirect address, and checks before saving", async () => {
  const sent = settings(null, {
    [PUT]: () => ({ status: 200, body: provider() }),
  });
  start("/settings/users/sign-in/provider");
  expect(await screen.findByRole("heading", { level: 1, name: "Set up single sign-on" })).toBeTruthy();
  const address = (await screen.findByLabelText("This server's address")) as HTMLInputElement;
  expect(address.value).toBe(ORIGIN);
  expect((screen.getByLabelText("Redirect address") as HTMLInputElement).value).toBe(
    `${ORIGIN}/api/v1/auth/sso/callback`,
  );
  await userEvent.clear(address);
  await userEvent.type(address, "https://bosh.example.com/");
  expect((screen.getByLabelText("Redirect address") as HTMLInputElement).value).toBe(
    "https://bosh.example.com/api/v1/auth/sso/callback",
  );
  await userEvent.type(screen.getByLabelText("Issuer address"), "https://auth.example.com/application/o/bosh/");
  await userEvent.type(screen.getByLabelText("Client id"), "bosh");
  await userEvent.type(screen.getByLabelText("Client secret"), "a-secret");
  const name = screen.getByLabelText("Provider's name") as HTMLInputElement;
  expect(name.placeholder).toBe("Your provider");
  expect(screen.getAllByText("Sign in with your provider")).toHaveLength(2);
  await userEvent.type(name, "Authentik");
  expect(screen.getAllByText("Sign in with Authentik")).toHaveLength(2);
  const described = (name.getAttribute("aria-describedby") ?? "").split(" ").map((id) => document.getElementById(id));
  expect(described.some((hint) => hint?.textContent?.includes("Sign in with Authentik"))).toBe(true);
  await userEvent.click(screen.getByRole("button", { name: "Check and save" }));
  await waitFor(() => expect(at.current).toBe("/settings/users/sign-in"));
  expect(
    await screen.findByText(
      "Saved. Authentik answered, and its button is on the sign-in page. Try a sign-in to check the client id and secret.",
    ),
  ).toBeTruthy();
  expect(sentTo(sent, PUT)[0]?.body).toEqual({
    name: "Authentik",
    address: "https://bosh.example.com/",
    issuer: "https://auth.example.com/application/o/bosh/",
    client_id: "bosh",
    client_secret: "a-secret",
    unlink: false,
  });
});

test("an issuer that doesn't answer as itself is said beside it, and nothing is saved", async () => {
  settings(null, {
    [PUT]: () => ({
      status: 422,
      body: {
        code: "invalid",
        message: "Check the fields.",
        details: {
          fields: { issuer: "The provider answers as another issuer. Check the issuer's address." },
          reason: "wrong_issuer",
        },
      },
    }),
  });
  start("/settings/users/sign-in/provider");
  await userEvent.type(await screen.findByLabelText("Issuer address"), "https://auth.example.com/old/");
  await userEvent.click(screen.getByRole("button", { name: "Check and save" }));
  expect(await screen.findByText("The provider answers as another issuer. Check the issuer's address.")).toBeTruthy();
  expect(at.current).toBe("/settings/users/sign-in/provider");
});

/** The server, once nothing else is wrong with a form whose new issuer would unlink people. */
const issuerChange = (linked: number, shutOut: string[]) =>
  refused("conflict", "A new issuer unlinks the accounts linked now.", {
    reason: "issuer_change",
    linked,
    only_way_in_for: shutOut,
  });
/** Whether a form sent agrees to unlink people. */
const agrees = (body: unknown) => (body as { unlink: boolean }).unlink;
/** Saved with another issuer: another provider, with nobody linked. */
const unlinked = {
  status: 200,
  body: provider({ id: "f0000000-0000-4000-8000-000000000002", linked: 0, without_password: [], only_way_in_for: [] }),
};

/** The form, with another issuer typed. */
async function otherIssuer() {
  const issuer = (await screen.findByLabelText("Issuer address")) as HTMLInputElement;
  await userEvent.clear(issuer);
  await userEvent.type(issuer, "https://id.example.com/");
  return issuer;
}

test("changing the issuer asks once the server finds nothing else wrong, saying who's unlinked by its counts", async () => {
  // Since the form was opened, someone else linked their account.
  const sent = settings(provider(), {
    [PUT]: (body) => (agrees(body) ? unlinked : issuerChange(3, ["Priya", "Sam"])),
  });
  start("/settings/users/sign-in/provider");
  expect(await screen.findByRole("heading", { level: 1, name: "Change single sign-on" })).toBeTruthy();
  await otherIssuer();
  await userEvent.type(screen.getByLabelText("New client secret (optional)"), "new-secret");
  const save = screen.getByRole("button", { name: "Check and save" });
  await userEvent.click(save);
  const dialog = await screen.findByRole("dialog", { name: "Change the issuer?" });
  expect(within(dialog).getByText(/the 3 accounts linked now are unlinked/)).toBeTruthy();
  expect(within(dialog).getByText("Priya and Sam have no password")).toBeTruthy();
  // Nobody is unlinked before it's agreed to, and backing out goes back to the button.
  expect(sentTo(sent, PUT).map((s) => agrees(s.body))).toEqual([false]);
  await userEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(document.activeElement).toBe(save);
  await userEvent.click(save);
  await userEvent.click(
    within(await screen.findByRole("dialog", { name: "Change the issuer?" })).getByRole("button", {
      name: "Change it",
    }),
  );
  await waitFor(() => expect(at.current).toBe("/settings/users/sign-in"));
  const puts = sentTo(sent, PUT);
  expect(puts).toHaveLength(3);
  expect(puts[2]?.body).toMatchObject({
    issuer: "https://id.example.com/",
    client_secret: "new-secret",
    unlink: true,
  });
  expect(await screen.findByText("Saved. Everyone linked before links again from their Account.")).toBeTruthy();
});

test("who has another way in without it isn't said to be shut out by another issuer", async () => {
  // Priya has no password, and a Tailscale link that works; Sam has neither.
  settings(provider({ without_password: ["Priya", "Sam"], only_way_in_for: ["Sam"] }), {
    [PUT]: () => issuerChange(2, ["Sam"]),
  });
  start("/settings/users/sign-in/provider");
  await otherIssuer();
  expect(screen.getByRole("main").textContent).not.toMatch(/Priya/);
  await userEvent.click(screen.getByRole("button", { name: "Check and save" }));
  const dialog = await screen.findByRole("dialog", { name: "Change the issuer?" });
  expect(within(dialog).getByText("Sam has no password")).toBeTruthy();
  expect(dialog.textContent).not.toMatch(/Priya/);
});

test("a new issuer refused for something else isn't asked about, and focus goes to the field in error", async () => {
  const words = "Enter the client secret for the new issuer. The old one is never sent to another provider.";
  const sent = settings(provider(), {
    [PUT]: () => refused("invalid", "Check the fields.", { fields: { secret: words } }),
  });
  start("/settings/users/sign-in/provider");
  await otherIssuer();
  await userEvent.click(screen.getByRole("button", { name: "Check and save" }));
  const error = await screen.findByText(words);
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(sentTo(sent, PUT).map((s) => agrees(s.body))).toEqual([false]);
  const secret = screen.getByLabelText("New client secret (optional)");
  expect(secret.getAttribute("aria-describedby")?.split(" ")).toContain(error.id);
  await waitFor(() => expect(document.activeElement).toBe(secret));
  // Heard once: with its field, not said by itself too.
  expect(error.closest("[role=alert], [role=status], [aria-live]")).toBeNull();
});

test("an issuer left empty is refused, not asked about, and the question then carries no old error", async () => {
  const words = "The issuer can't be used. Check it and try again.";
  const sent = settings(provider(), {
    [PUT]: (body) =>
      (body as { issuer: string }).issuer
        ? issuerChange(2, ["Priya"])
        : refused("invalid", "Check the fields.", { fields: { issuer: words } }),
  });
  start("/settings/users/sign-in/provider");
  const issuer = await screen.findByLabelText("Issuer address");
  await userEvent.clear(issuer);
  await userEvent.type(issuer, "   ");
  await userEvent.click(screen.getByRole("button", { name: "Check and save" }));
  expect(await screen.findByText(words)).toBeTruthy();
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(sentTo(sent, PUT)[0]?.body).toMatchObject({ issuer: "", unlink: false });
  await otherIssuer();
  await userEvent.click(screen.getByRole("button", { name: "Check and save" }));
  const dialog = await screen.findByRole("dialog", { name: "Change the issuer?" });
  expect(within(dialog).queryByRole("alert")).toBeNull();
});

test("an error after agreeing closes the question, and takes focus to its field", async () => {
  const words = "The provider can't be reached.";
  settings(provider(), {
    [PUT]: (body) =>
      agrees(body)
        ? refused("invalid", "Check the fields.", { fields: { issuer: words } })
        : issuerChange(2, ["Priya"]),
  });
  start("/settings/users/sign-in/provider");
  const issuer = await otherIssuer();
  await userEvent.click(screen.getByRole("button", { name: "Check and save" }));
  const dialog = await screen.findByRole("dialog", { name: "Change the issuer?" });
  await userEvent.click(within(dialog).getByRole("button", { name: "Change it" }));
  expect(await screen.findByText(words)).toBeTruthy();
  expect(screen.queryByRole("dialog")).toBeNull();
  await waitFor(() => expect(document.activeElement).toBe(issuer));
});

test("an error of someone who has moved on is said at its field, and focus stays with them", async () => {
  const words = "The provider can't be reached.";
  const { sent, answer } = slowly();
  start("/settings/users/sign-in/provider");
  await userEvent.type(await screen.findByLabelText("Provider's name"), " at home");
  await press("Check and save");
  await waitFor(() => expect(sentTo(sent, PUT)).toHaveLength(1));
  const elsewhere = goElsewhere();
  await answer(refused("invalid", "Check the fields.", { fields: { issuer: words } }));
  expect(await screen.findByText(words)).toBeTruthy();
  await nextFrame();
  expect(focused()).toBe(elsewhere);
});

/** A server that answers the form when the test says. */
function slowly() {
  let answer: (it: ReturnType<Handler>) => void = () => {};
  const sent = settings(provider(), { [PUT]: () => new Promise((done) => (answer = done)) });
  return { sent, answer: (it: ReturnType<Handler>) => act(async () => answer(it)) };
}

test("while it checks, the fields stay as they were sent, and an error gives them back", async () => {
  const words = "The provider can't be reached.";
  const { sent, answer } = slowly();
  start("/settings/users/sign-in/provider");
  const name = await screen.findByLabelText<HTMLInputElement>("Provider's name");
  await userEvent.type(name, " at home{Enter}");
  const checking = await screen.findByRole("button", { name: "Checking…" });
  const secret = screen.getByLabelText<HTMLInputElement>("New client secret (optional)");
  const boxes = [...screen.getAllByRole<HTMLInputElement>("textbox"), secret];
  expect(boxes.filter((box) => !box.readOnly)).toEqual([]);
  // Sent once, however often it's pressed.
  await userEvent.click(checking);
  await userEvent.type(name, " now{Enter}");
  await userEvent.type(secret, "new-secret");
  expect(sentTo(sent, PUT)).toHaveLength(1);
  expect([name.value, secret.value]).toEqual(["Authentik at home", ""]);
  await answer(refused("invalid", "Check the fields.", { fields: { issuer: words } }));
  await screen.findByText(words);
  await userEvent.type(name, " now");
  await userEvent.type(secret, "new-secret");
  expect([name.value, secret.value]).toEqual(["Authentik at home now", "new-secret"]);
});

test.each([
  ["another provider now", unlinked, "Saved. Everyone linked before links again from their Account."],
  ["the same one still, which unlinked nobody", { status: 200, body: provider() }, "Saved."],
])("agreeing sends the form again as it shows: %s", async (_, saved, said) => {
  const { sent, answer } = slowly();
  start("/settings/users/sign-in/provider");
  await otherIssuer();
  await userEvent.click(screen.getByRole("button", { name: "Check and save" }));
  await screen.findByRole("button", { name: "Checking…" });
  await answer(issuerChange(2, ["Priya"]));
  const dialog = await screen.findByRole("dialog", { name: "Change the issuer?" });
  await userEvent.click(within(dialog).getByRole("button", { name: "Change it" }));
  await waitFor(() => expect(sentTo(sent, PUT)).toHaveLength(2));
  expect(sentTo(sent, PUT)[1]?.body).toMatchObject({ issuer: "https://id.example.com/", unlink: true });
  const words = heard();
  await answer(saved);
  expect(await screen.findByText(said, { selector: "strong" })).toBeTruthy();
  // Said there too, once: the form's own live region went with it.
  await waitFor(() => expect(words).toEqual([said]));
  await nextFrame();
  expect(words).toHaveLength(1);
  expect(at.state).toBeNull();
});

test("leaving while it checks stops it, and Settings is read again", async () => {
  const sent = settings(provider());
  const others = globalThis.fetch;
  // Kept, as a browser keeps one on its way: collected as garbage, it would never hear that it's stopped.
  const checks: Request[] = [];
  const stopped = () => checks.map((check) => check.signal.aborted);
  vi.stubGlobal("fetch", (request: Request) => {
    if (request.method !== "PUT") return others(request);
    checks.push(request);
    return new Promise((_, refuse) =>
      request.signal.addEventListener("abort", () => refuse(request.signal.reason as Error)),
    );
  });
  const { client } = start("/settings/users/sign-in/provider");
  await userEvent.type(await screen.findByLabelText("Provider's name"), " at home{Enter}");
  await screen.findByRole("button", { name: "Checking…" });
  expect(stopped()).toEqual([false]);
  const reads = () => sentTo(sent, "GET /api/v1/sign-in/providers/oidc").length;
  const before = reads();
  await userEvent.click(screen.getByRole("link", { name: "Cancel" }));
  await screen.findByRole("button", { name: "Try a sign-in" });
  await settled(client);
  expect(stopped()).toEqual([true]);
  expect(reads()).toBeGreaterThan(before);
  expect(screen.queryByText(/^Saved/)).toBeNull();
});

test("with no connection it says so at once, and isn't sent once it's back", async () => {
  const sent = settings(provider(), { [PUT]: () => ({ status: 200, body: provider({ name: "Authentik at home" }) }) });
  const { client } = start("/settings/users/sign-in/provider");
  const name = await screen.findByLabelText<HTMLInputElement>("Provider's name");
  await userEvent.type(name, " at home");
  const { back } = noConnection(client);
  await userEvent.click(screen.getByRole("button", { name: "Check and save" }));
  expect(await within(name.form!).findByText(UNREACHABLE)).toBeTruthy();
  await back();
  expect(name.value).toBe("Authentik at home");
  expect(sentTo(sent, PUT)).toHaveLength(0);
});

test("saved all the same after leaving, it moves nobody, and Settings shows what was saved", async () => {
  const { answer } = slowly();
  const { client } = start("/settings/users/sign-in/provider");
  await userEvent.type(await screen.findByLabelText("Provider's name"), " at home{Enter}");
  await screen.findByRole("button", { name: "Checking…" });
  act(() => at.navigate("/settings/users"));
  await screen.findByRole("heading", { level: 1, name: "Users" });
  const focused = document.activeElement;
  await answer({ status: 200, body: provider({ name: "Authentik at home" }) });
  await settled(client);
  expect(at.current).toBe("/settings/users");
  expect(document.activeElement).toBe(focused);
  expect(screen.queryByText(/^Saved/)).toBeNull();
  expect(client.getQueryData(["sso", "provider"])).toMatchObject({ provider: { name: "Authentik at home" } });
});

test("with nobody linked, changing the issuer isn't warned of, and nobody is said to link again", async () => {
  settings(provider({ linked: 0, without_password: [], only_way_in_for: [] }), {
    [PUT]: () => unlinked,
  });
  start("/settings/users/sign-in/provider");
  await otherIssuer();
  expect(screen.queryByText(/changing it unlinks/)).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "Check and save" }));
  await waitFor(() => expect(at.current).toBe("/settings/users/sign-in"));
  expect(screen.queryByText("Saved. Everyone linked before links again from their Account.")).toBeNull();
});

test("another administrator can't open the provider's form", async () => {
  settings(provider(), {}, jordanMe);
  start("/settings/users/sign-in/provider");
  await waitFor(() => expect(at.current).toBe("/settings/users/sign-in"));
});

/* ---------- An account's page ---------- */

test("an account's page shows its link, a first password for one with none, and an administrator's unlink", async () => {
  const others: Record<string, Handler> = {
    [`GET /api/v1/accounts/${PRIYA_A}`]: () => ({ status: 200, body: priyaA }),
    [`GET /api/v1/accounts/${PRIYA_A}/sessions`]: () => ({ status: 200, body: [] }),
    [`GET /api/v1/accounts/${PRIYA_A}/links`]: () => ({
      status: 200,
      body: [linked({ name: "priya", can_unlink: false })],
    }),
    [`GET /api/v1/accounts/a2`]: () => ({ status: 200, body: jordanA }),
    [`GET /api/v1/accounts/a2/sessions`]: () => ({ status: 200, body: [] }),
    [`GET /api/v1/accounts/a2/links`]: () => ({ status: 200, body: [linked({ name: "jordan", sessions: 2 })] }),
    [`DELETE /api/v1/accounts/a2/links/${PROVIDER}`]: () => ({ status: 200, body: { signed_out: 2 } }),
  };
  settings(provider(), others);
  start(`/settings/users/a/${PRIYA_A}`);
  expect(await screen.findByText("None: signs in with Authentik")).toBeTruthy();
  expect((await screen.findAllByText("priya")).length).toBeGreaterThan(0);
  // Her only way in: never unlinked.
  expect(screen.queryByRole("button", { name: /^Unlink Authentik/ })).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "Set a password…" }));
  const set = await screen.findByRole("dialog", { name: "A password for Priya" });
  expect(within(set).getByText(/Priya signs in with it as well as Authentik/)).toBeTruthy();
  // It opens with a password made up, so there's already something to save.
  expect(
    within(set)
      .getByRole("button", { name: /^(Set|Save)/ })
      .getAttribute("aria-disabled"),
  ).toBe("false");
  cleanup();
  // Linked through another provider, which isn't used now.
  settings(provider(), {
    [`GET /api/v1/accounts/${PRIYA_A}`]: () => ({ status: 200, body: priyaA }),
    [`GET /api/v1/accounts/${PRIYA_A}/sessions`]: () => ({ status: 200, body: [] }),
    [`GET /api/v1/accounts/${PRIYA_A}/links`]: () => ({ status: 200, body: [] }),
  });
  start(`/settings/users/a/${PRIYA_A}`);
  expect(await screen.findByText("None")).toBeTruthy();
  expect(screen.queryByText(/Through Authentik/)).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "Set a password…" }));
  expect(await screen.findByText(/^Priya signs in with it, and chooses their own/)).toBeTruthy();
  cleanup();
  const sent = settings(provider(), others);
  start(`/settings/users/a/a2`);
  await userEvent.click(await screen.findByRole("button", { name: "Unlink Authentik from Jordan's account" }));
  const dialog = await screen.findByRole("dialog", { name: "Unlink Authentik?" });
  expect(
    within(dialog).getByText("Jordan can't sign in with it any more, and can link it again from their Account."),
  ).toBeTruthy();
  await userEvent.click(within(dialog).getByRole("checkbox", { name: /Also sign out the 2 browsers it signed in/ }));
  await userEvent.click(within(dialog).getByRole("button", { name: "Unlink" }));
  expect(await screen.findByText("Unlinked from Jordan's account. Those 2 browsers are signed out.")).toBeTruthy();
  expect(sentTo(sent, `DELETE /api/v1/accounts/a2/links/${PROVIDER}`)[0]?.url.searchParams.get("sign_out")).toBe(
    "true",
  );
});

/* ---------- Signing out ---------- */

test("signing out goes on to sign out at the provider, when the owner chose that", async () => {
  server({
    "POST /api/v1/auth/sign-out": () => ({
      status: 200,
      body: { sign_out_at: "https://auth.example.com/end-session?x" },
    }),
    "GET /api/v1/profiles": () => ({ status: 200, body: [] }),
  });
  start("/");
  await userEvent.click(await screen.findByRole("button", { name: "User menu for Simon" }));
  await userEvent.click(screen.getByRole("button", { name: "Sign out" }));
  await waitFor(() => expect(went).toEqual(["https://auth.example.com/end-session?x"]));
});

/* ---------- Beside Tailscale ---------- */

const tailnet = (device: unknown, more: Record<string, Handler> = {}) => ({
  "POST /api/v1/auth/tailscale/device": () => ({ status: 200, body: device }),
  ...more,
});

test("the sign-in page puts Continue as first, then the provider's button, under one rule", async () => {
  server(tailnet({ state: "linked", login: "simon@example.com", account: { profile: SIMON, name: "Simon" } }), null);
  start("/sign-in");
  const continueAs = await screen.findByRole("button", { name: /Continue as Simon/ });
  const provider = await screen.findByRole("link", { name: "Sign in with Authentik" });
  expect(continueAs.compareDocumentPosition(provider) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  await waitFor(() => expect(document.activeElement).toBe(continueAs));
  expect(screen.getAllByText("or")).toHaveLength(1);
});

test("signing in with Tailscale instead closes the browser's passkey window", async () => {
  const browser = heldWindow({ deaf: true });
  onTestFinished(() => void Reflect.deleteProperty(navigator, "credentials"));
  const sent = server(
    tailnet(
      { state: "linked", login: "simon@example.com", account: { profile: SIMON, name: "Simon" } },
      {
        "GET /api/v1/auth/sign-in-options": () => ({
          status: 200,
          body: { password: true, owner_password: false, home: false, passkeys: HERE },
        }),
        "POST /api/v1/auth/passkey/challenge": () => ({ status: 200, body: { id: "c1", options: challenge } }),
        "POST /api/v1/auth/tailscale/sign-in": () => ({ status: 503, body: { code: "unavailable", message: "Busy." } }),
      },
    ),
    null,
  );
  const { client } = start("/sign-in");
  await press("Sign in with a passkey");
  await browser.opened();
  const window = browser.windows[0]!;
  await press(/Continue as Simon/);
  await settled(client);
  expect(window.signal?.aborted).toBe(true);
  await act(async () => window.settle());
  await settled(client);
  expect(sent.filter((s) => s.route === "POST /api/v1/auth/passkey")).toEqual([]);
});

test("back from the provider, signing in with Tailscale keeps its button where it was, and focused", async () => {
  server(
    tailnet(
      { state: "unlinked", login: "simon@example.com" },
      {
        "POST /api/v1/auth/tailscale/sign-in": () => ({ status: 503, body: { code: "unavailable", message: "Busy." } }),
      },
    ),
    null,
  );
  away("sign_in");
  start("/sign-in?sso=not_linked");
  expect(await screen.findByText("Authentik signed you in, but that account isn't linked to one here.")).toBeTruthy();
  const button = await screen.findByRole("button", { name: "Sign in with Tailscale" });
  await userEvent.click(button);
  await waitFor(() =>
    expect(screen.queryByText("Authentik signed you in, but that account isn't linked to one here.")).toBeNull(),
  );
  expect(screen.getByRole("button", { name: "Sign in with Tailscale" })).toBe(button);
  expect(document.activeElement).toBe(button);
});

test("an invitation offers the provider and joining with Tailscale side by side, under one rule", async () => {
  server(
    tailnet({ state: "unlinked", login: "sam@example.com" }, { [`GET /api/v1/auth/invitations/${CODE}`]: waiting }),
    null,
  );
  start(`/invite/${CODE}`);
  const provider = await screen.findByRole("button", { name: "Continue with Authentik" });
  const join = await screen.findByRole("button", { name: "Join as sam@example.com with Tailscale" });
  expect(provider.compareDocumentPosition(join) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(screen.getAllByText("or")).toHaveLength(1);
  expect(screen.getByText("Simon invited you. This invitation works once, until December 1.")).toBeTruthy();
});

test("Account → Sign-in has the provider's section and Tailscale's together", async () => {
  accountServer(
    {
      password: true,
      links: [
        linked(),
        { ...linked(), provider: "t1", kind: "tailscale", provider_name: "Tailscale", name: "simon@example.com" },
      ],
    },
    tailnet({ state: "away" }),
  );
  start("/account/sign-in");
  expect(await screen.findByText(/Linked as/)).toBeTruthy();
  expect(await screen.findByRole("heading", { name: "Tailscale" })).toBeTruthy();
  expect(screen.getByText(/Any browser on a device signed in to Tailscale as that user/)).toBeTruthy();
});

const signInSettings = (more: Record<string, unknown> = {}) => ({
  two_step_required: false,
  password_sign_in: true,
  provider_on: true,
  with_password: 2,
  with_second_step: 1,
  without_second_step: [{ id: "a2", name: "Jordan" }],
  password_only: [],
  ...more,
});

test("Settings → Users → Sign-in: password sign-in stays on while someone has only a password, naming them", async () => {
  server({
    "GET /api/v1/sign-in/providers/oidc": () => ({ status: 200, body: { provider: provider() } }),
    "GET /api/v1/sign-in/settings": () => ({
      status: 200,
      body: signInSettings({ password_only: [{ id: "a2", name: "Jordan" }] }),
    }),
  });
  start("/settings/users/sign-in");
  const toggle = await screen.findByRole("switch", { name: "Sign in with a password" });
  expect((toggle as HTMLButtonElement).disabled).toBe(true);
  expect(screen.getByRole("link", { name: "Jordan" }).getAttribute("href")).toBe("/settings/users/a/a2");
  expect(screen.getByText(/signs in only with a password, so it stays on until they link Authentik/)).toBeTruthy();
});

test("Settings → Users → Sign-in: the owner turns password sign-in off, asked first; the provider's going turns it back on", async () => {
  let now = signInSettings();
  const sent = server({
    "GET /api/v1/sign-in/providers/oidc": () => ({ status: 200, body: { provider: provider() } }),
    "GET /api/v1/sign-in/settings": () => ({ status: 200, body: now }),
    "PATCH /api/v1/sign-in/settings": (body) => {
      now = { ...now, ...(body as object) };
      return { status: 200, body: now };
    },
  });
  start("/settings/users/sign-in");
  const user = userEvent.setup();
  const toggle = await screen.findByRole("switch", { name: "Sign in with a password" });
  await user.click(toggle);
  const dialog = await screen.findByRole("dialog", { name: "Turn off password sign-in?" });
  expect(within(dialog).getByText(/your password still signs you in on the home network/)).toBeTruthy();
  await user.click(within(dialog).getByRole("button", { name: "Turn it off" }));
  await waitFor(() => expect(toggle.getAttribute("aria-checked")).toBe("false"));
  expect(sentTo(sent, "PATCH /api/v1/sign-in/settings")[0]?.body).toEqual({ password_sign_in: false });
  const section = screen.getByRole("heading", { name: "Password sign-in" }).closest("section")!;
  expect(within(section).getByText("Off")).toBeTruthy();
  await user.click(screen.getByRole("button", { name: /^Remove/ }));
  expect(await screen.findByText(/Password sign-in turns back on/)).toBeTruthy();
});

test("Email asks the linked provider for a fresh email confirmation", async () => {
  const sent = accountServer(
    { password: false, links: [linked()] },
    {
      "GET /api/v1/account/email": () => ({ status: 200, body: { pending: "alex@example.com", configured: false } }),
      "POST /api/v1/auth/sso/start": () => ({ status: 200, body: { address: "https://auth.example.com/authorize" } }),
    },
  );
  start("/account/email");
  await userEvent.click(await screen.findByRole("button", { name: "Remove address…" }));
  await userEvent.click(await screen.findByRole("button", { name: "Sign in again with Authentik" }));
  await waitFor(() => expect(went).toHaveLength(1));
  expect(sentTo(sent, "POST /api/v1/auth/sso/start")[0]?.body).toMatchObject({
    purpose: "email",
    provider: PROVIDER,
    return_to: "/account/email",
    again: true,
  });
  expect(sentTo(sent, "POST /api/v1/account/email")).toHaveLength(0);
});

test("returning from email confirmation still waits for a deliberate change", async () => {
  away("email");
  const sent = accountServer(
    { password: false, links: [linked()] },
    {
      "GET /api/v1/account/email": () => ({ status: 200, body: { pending: "alex@example.com", configured: false } }),
      "POST /api/v1/account/email": () => ({ status: 200, body: { pending: null, configured: false } }),
    },
  );
  start("/account/email?sso=confirmed");
  await userEvent.click(await screen.findByRole("button", { name: "Remove address…" }));
  expect(sentTo(sent, "POST /api/v1/account/email")).toHaveLength(0);
  await userEvent.click(await screen.findByRole("button", { name: "Remove email" }));
  expect(await screen.findByText("Email removed.")).toBeTruthy();
  expect(sentTo(sent, "POST /api/v1/account/email")[0]?.body).toEqual({ action: "remove", provider: true });
});

test("Email asks for a local second step only when the provider didn't check one", async () => {
  away("email");
  const sent = accountServer(
    { password: false, links: [linked()] },
    {
      "GET /api/v1/account/email": () => ({ status: 200, body: { pending: "alex@example.com", configured: false } }),
      "GET /api/v1/account/two-step": () => ({ status: 200, body: { app_added: "2026-10-02T09:12:00Z" } }),
      "POST /api/v1/account/email": (body) =>
        (body as { code?: string }).code === "123456"
          ? { status: 200, body: { pending: null, configured: false } }
          : refused("wrong_code", "Enter the code.", { reason: "needed" }),
    },
    { ...ownerMe, account: { ...ownerMe.account, two_step: true } },
  );
  start("/account/email?sso=confirmed");
  await userEvent.click(await screen.findByRole("button", { name: "Remove address…" }));
  expect(screen.queryByLabelText("Recovery code")).toBeNull();
  await userEvent.click(await screen.findByRole("button", { name: "Remove email" }));
  await userEvent.type(await screen.findByLabelText("Code from your app"), "123456");
  await userEvent.click(screen.getByRole("button", { name: "Remove email" }));
  expect(await screen.findByText("Email removed.")).toBeTruthy();
  expect(sentTo(sent, "POST /api/v1/account/email")[1]?.body).toEqual({
    action: "remove",
    provider: true,
    code: "123456",
  });
});

test("the password confirmed as another tab switches profile, nothing's unlinked, and that's said", async () => {
  const UNLINK = `DELETE /api/v1/account/sign-in/links/${PROVIDER}`;
  accountServer(
    { password: true, links: [linked()] },
    {
      "POST /api/v1/auth/confirm": () => ({ status: 204 }),
      [UNLINK]: () => ({ status: 200, body: { signed_out: 0 } }),
    },
  );
  const { done, switchAfter } = twoTabs({ who: ownerMe });
  const { client } = start("/account/sign-in");
  await userEvent.click(await screen.findByRole("button", { name: "Unlink…" }));
  const dialog = await screen.findByRole("dialog", { name: "Unlink Authentik?" });
  await userEvent.type(within(dialog).getByLabelText("Your password"), "right password");
  switchAfter("POST /api/v1/auth/confirm", client);
  await userEvent.click(within(dialog).getByRole("button", { name: "Unlink" }));
  expect(await screen.findByText(DROPPED)).toBeTruthy();
  expect(done.some((change) => change.endsWith(UNLINK))).toBe(false);
});
