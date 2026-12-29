// What the tests of every form share (errors.test.tsx and
// leaving.test.tsx): a server with what the forms ask for, whose answer
// to a save can be held back and let go at the exact point.
import { act, cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, onTestFinished, vi } from "vitest";
import { forgetLabelsOpened } from "../limits/Labels";
import { limitsServer } from "../limits/testing";
import { forgetChoices } from "../movingIn/data";
import { forgetSignInPage } from "../movingIn/SignIn";
import { forgetShellShown } from "../shell/Shell";
import { me, serve, type Handler, type Route } from "../testing";

export type Answer = ReturnType<Handler>;

export const ok = (body: unknown): Handler => {
  return () => ({ status: 200, body });
};
export const refused = (fields: Record<string, string>): Answer => ({
  status: 422,
  body: { code: "invalid", message: Object.values(fields)[0], details: { fields } },
});
/** A refusal that's of no field. */
export const broken: Answer = { status: 500, body: { code: "internal", message: "Something went wrong." } };
/** The password given to confirm it's them isn't theirs, and the second step's code isn't right. */
export const wrongPassword: Answer = {
  status: 422,
  body: { code: "wrong_password", message: "That isn't your password." },
};
export const wrongCode: Answer = {
  status: 422,
  body: { code: "wrong_code", message: "Wrong.", details: { reason: "wrong" } },
};
/** Too many wrong codes: none is taken for 15 minutes. */
export const locked: Answer = {
  status: 429,
  body: {
    code: "too_many_requests",
    message: "Too many wrong codes.",
    details: { reason: "two_step_locked", retry_after: 900 },
  },
};

const settings = {
  name: "Home",
  language: "en",
  country: "GB",
  time_zone: "Europe/London",
  time_zone_set: false,
  host_time_zone: "Europe/London",
};
/** The Plex server there is to move in. */
export const plexServer = { id: "m1", name: "DS920", owned: true, reachable: false };

export const smtp = {
  id: "mail",
  integration: "smtp",
  config: { host: "smtp.example.com", from: "library@example.com", port: 587, encryption: "STARTTLS" },
  secrets_set: [],
  health: { state: "online" },
};
export const sd = { id: "c-sd", integration: "schedulesdirect", name: "Schedules Direct", config: {}, secrets_set: [] };

/** A server with what these forms ask for: what's given wins. */
export function signedIn(routes: Record<string, Route> = {}) {
  return serve({
    ...limitsServer("none").routes,
    "GET /api/v1/auth/setup": ok({ needed: false }),
    "GET /api/v1/me": ok(me),
    "GET /api/v1/libraries": ok({ items: [{ id: "l1", name: "Movies", kind: "movies" }] }),
    "GET /api/v1/home": ok({ rows: [] }),
    "GET /api/v1/server/settings": ok(settings),
    "GET /api/v1/folders": ok({ path: "/media", parent: null, items: [], more: false }),
    "GET /api/v1/integrations": ok({ items: [{ id: "smtp" }] }),
    "GET /api/v1/connections": ok({ items: [] }),
    "GET /api/v1/live/providers": ok({ items: [] }),
    "GET /api/v1/live/guides": ok({ items: [] }),
    "GET /api/v1/live/admin/groups": ok({ items: [] }),
    "GET /api/v1/live/groups": ok({ items: [] }),
    "GET /api/v1/live/discover": ok({ items: [] }),
    "GET /api/v1/network/settings": ok({ casting: false, reachable: true, docker_bridge: false }),
    "GET /api/v1/network/devices": ok([]),
    "GET /api/v1/network/airplay-pairings": ok([]),
    "GET /api/v1/network/proxies": ok({
      set_by: null,
      changes: true,
      owner: "Sam",
      proxies: [],
      suggested: { address: "192.168.1.5", place: "home", gateway: false },
      you: null,
    }),
    "GET /api/v1/network/address": ok({
      way: "home",
      name: null,
      url: null,
      local: "http://192.168.1.10:2674",
      changes: true,
      owner: "Sam",
      set_by: null,
    }),
    "GET /api/v1/accounts": ok([]),
    "GET /api/v1/invitations": ok([]),
    "GET /api/v1/moving-in/plex": ok({ state: "none" }),
    "GET /api/v1/moving-in/plex/sign-in": ok({ signed_in: false }),
    "GET /api/v1/moving-in/plex/servers": ok([plexServer]),
    ...routes,
  });
}

/** Answers held back, each given at the exact point a test says. */
export function held() {
  const waiting: ((it: Answer) => void)[] = [];
  let answered = 0;
  const route: Route = () => new Promise<Answer>((resolve) => waiting.push(resolve));
  /** Waits until one has been asked for, and one only. */
  const sent = () => waitFor(() => expect(waiting).toHaveLength(1));
  return {
    route,
    sent,
    /** Answers it, and draws what comes of that. */
    answer: async (it: Answer, beforeAnswer?: () => void) => {
      await sent();
      answered += 1;
      await act(async () => {
        beforeAnswer?.();
        waiting.shift()!(it);
      });
    },
    answered: () => answered,
  };
}

/** What the page's live region says: only words put in one already there are heard. */
export function heard() {
  const said: string[] = [];
  const watch = new MutationObserver((changes) => {
    for (const { target } of changes) {
      const region = (target instanceof Element ? target : target.parentElement)?.closest("[aria-live=polite].sr-only");
      if (region?.textContent) said.push(region.textContent);
    }
  });
  watch.observe(document.body, { childList: true, characterData: true, subtree: true });
  onTestFinished(() => watch.disconnect());
  return said;
}

export const focused = () => document.activeElement;
/** What a screen reader says of the control with focus, besides its name. */
export const describedAs = () =>
  (focused()?.getAttribute("aria-describedby") ?? "")
    .split(" ")
    .map((id) => document.getElementById(id)?.textContent)
    .join(" ");
/** At once: a key at a time would draw the whole page for each. */
export const paste = async (field: HTMLElement, text: string) => {
  await userEvent.click(field);
  await userEvent.paste(text);
};
export const type = async (label: string | RegExp, text: string) => paste(await screen.findByLabelText(label), text);
export const press = async (name: string | RegExp, form?: HTMLElement) =>
  userEvent.click(await (form ? within(form) : screen).findByRole("button", { name }));

/** The mail server's form, filled in. */
export const mail = async () => {
  await type("SMTP server", "smtp.example.com");
  await type("From address", "library@example.com");
  await type("Username", "user");
  await type("Password", "pass");
};
/** On to something else, as someone who doesn't wait: what has focus then. */
export const goElsewhere = () => {
  const link = screen.getByRole("link", { name: "Skip to content" });
  act(() => link.focus());
  return link;
};

/** Before each test. */
export function openForms() {
  vi.stubGlobal("scrollTo", vi.fn());
  // Plex's window.
  vi.stubGlobal("open", vi.fn());
  sessionStorage.clear();
  forgetLabelsOpened();
  forgetChoices();
  forgetSignInPage();
}

/** After each test. */
export function closeForms() {
  cleanup();
  vi.unstubAllGlobals();
  forgetShellShown();
}
