import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pages } from "../ahead";
import { at, serve, settled, start, type Handler, UNREACHABLE, noFacts } from "../testing";
import { forgetEmailLink, keepEmailLink } from "../account/emailLink";
import { forgetShellShown } from "../shell/Shell";
import { forgetDoorShown } from "./Door";
import { Face } from "./Face";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.account();

beforeEach(() => {
  forgetDoorShown();
  forgetShellShown();
});

afterEach(() => {
  cleanup();
  localStorage.removeItem("bosh-last-profile");
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

const account = { id: "a", name: "simon", password_change_needed: false };
const simon = { id: "p-simon", name: "Simon", role: "owner", main: true };
const kids = { id: "p-kids", name: "Kids", role: "member", main: false };
const alex = { id: "p-alex", name: "Alex", role: "member", main: false };

type Who = typeof simon;

/** The account's profiles as seen from `current`: Alex asks for a PIN, except from Simon's. */
function picksFrom(current: Who, more: Who[] = []) {
  return [simon, alex, { id: "p-robin", name: "Robin", role: "member", main: false }, kids, ...more].map((p) => ({
    ...p,
    picture: null,
    current: p.id === current.id,
    pin_needed: current.id !== simon.id && p.id === alex.id,
  }));
}

/** A signed-in server whose session is on `who`, switching as `switchTo` answers. */
function household(
  who: Who,
  switchTo: (body: { profile: string; pin?: string | null }) => ReturnType<Handler>,
  more: Record<string, Handler> = {},
) {
  let now = who;
  const sent = serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: { account, profile: now } }),
    "GET /api/v1/server": () => ({ status: 200, body: { version: "1", api_versions: ["v1"], name: "Simon's server" } }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
    "GET /api/v1/account/profiles": () => ({ status: 200, body: picksFrom(now) }),
    "POST /api/v1/auth/switch": (body) => {
      const asked = body as { profile: string; pin?: string | null };
      const answer = switchTo(asked);
      if (answer.status === 200) now = [simon, alex, kids].find((p) => p.id === asked.profile) ?? now;
      return answer.status === 200 ? { status: 200, body: { account, profile: now } } : answer;
    },
    ...more,
  });
  return sent;
}

const switched = (): ReturnType<Handler> => ({ status: 200 });
// Each switch names this browser's device, whose channel the server stops once switched.
const switches = (sent: { route: string; body: unknown }[]) =>
  sent
    .filter((s) => s.route === "POST /api/v1/auth/switch")
    .map((s) => {
      const { device, ...rest } = s.body as { device?: unknown };
      expect(typeof device).toBe("string");
      return rest;
    });

test("signing in to an account with several profiles asks who's watching, and a choice without a PIN goes Home as it", async () => {
  let signedIn = false;
  let now = simon;
  const sent = household(
    simon,
    (body) => {
      now = body.profile === kids.id ? kids : simon;
      return switched();
    },
    {
      "GET /api/v1/me": () =>
        signedIn
          ? { status: 200, body: { account, profile: now } }
          : { status: 401, body: { code: "unauthorized", message: "Sign in first." } },
      "POST /api/v1/auth/sign-in": () => {
        signedIn = true;
        return { status: 200, body: { account, profile: simon } };
      },
    },
  );
  const user = userEvent.setup();
  start("/sign-in");
  await user.type(await screen.findByLabelText("Sign-in name"), "simon");
  await user.type(screen.getByLabelText("Password"), "a long password");
  await user.click(screen.getByRole("button", { name: "Sign in" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Who's watching?" })).toBeTruthy();
  expect(at.current).toBe("/profiles");
  expect(screen.getByText("On Simon's server")).toBeTruthy();
  // From the main profile, nothing asks for a PIN.
  expect(screen.queryByText(/asks for a PIN/)).toBeNull();
  await user.click(screen.getByRole("button", { name: "Kids" }));
  await waitFor(() => expect(at.current).toBe("/"));
  expect(switches(sent)).toEqual([{ profile: "p-kids", pin: null, playback: null }]);
});

test("Who's watching? marks the profile last chosen on this browser, after signing out too", async () => {
  household(simon, switched, { "POST /api/v1/auth/sign-out": () => ({ status: 204 }) });
  const user = userEvent.setup();
  start("/profiles");
  await screen.findByRole("button", { name: "Kids" });
  // Nothing chosen here yet: nothing marked.
  expect(screen.queryByText("Last used here")).toBeNull();
  await user.click(screen.getByRole("button", { name: "Kids" }));
  await waitFor(() => expect(at.current).toBe("/"));
  cleanup();

  household(simon, switched);
  start("/profiles");
  const kidsChoice = await screen.findByRole("button", { name: /^Kids,\s*Last used here$/ });
  expect(within(kidsChoice).getByText("Last used here")).toBeTruthy();
  expect(screen.getAllByText("Last used here")).toHaveLength(1);
  // Choosing the profile already watching marks it too.
  await user.click(screen.getByRole("button", { name: "Simon" }));
  await waitFor(() => expect(at.current).toBe("/"));
  cleanup();

  household(simon, switched);
  start("/profiles");
  expect(await screen.findByRole("button", { name: /^Simon,\s*Last used here$/ })).toBeTruthy();
});

test("switching in the user menu is remembered as last used here", async () => {
  household(simon, switched);
  const user = userEvent.setup();
  start("/");
  await user.click(await screen.findByRole("button", { name: /User menu/ }));
  await user.click(await screen.findByRole("button", { name: "Switch to Kids" }));
  expect(await screen.findByText("Switched to Kids.")).toBeTruthy();
  cleanup();

  household(simon, switched);
  start("/profiles");
  expect(await screen.findByRole("button", { name: /^Kids,\s*Last used here$/ })).toBeTruthy();
});

test("the user menu shows the profile's picture, on its button and in the menu", async () => {
  household({ ...simon, picture: "/api/v1/profiles/p-simon/picture" } as Who, switched);
  const user = userEvent.setup();
  start("/");
  const button = await screen.findByRole("button", { name: /User menu/ });
  expect(button.querySelector("img")?.getAttribute("src")).toBe("/api/v1/profiles/p-simon/picture");
  await user.click(button);
  const menu = screen.getByRole("dialog", { name: "User menu" });
  const row = within(menu).getByText("Simon").closest("[aria-current=true]");
  expect(row?.querySelector("img")?.getAttribute("src")).toBe("/api/v1/profiles/p-simon/picture");
  expect(within(menu).getByRole("link", { name: "Account" }).getAttribute("href")).toBe("/account");
});

test("a profile's circle draws a flag or an emoji upright, and letters italic", () => {
  // As code points, as no emoji goes in the client's files (AGENTS.md).
  const circle = (name: string) => render(<Face id="p" name={name} />).container.querySelector<HTMLElement>(".avatar")!;
  for (const letter of ["Sam", "Жанна", "7 of nine"]) expect(circle(letter).classList, letter).toContain("italic");
  for (const emoji of ["\u{1F1EB}\u{1F1F7} Amélie", "\u{1F469}\u200D\u{1F467} Family", "\u2764\uFE0F Robin"])
    expect(circle(emoji).classList, emoji).not.toContain("italic");
});

test("signing in to an account with one profile goes straight Home", async () => {
  let signedIn = false;
  household(simon, switched, {
    "GET /api/v1/me": () =>
      signedIn
        ? { status: 200, body: { account, profile: simon } }
        : { status: 401, body: { code: "unauthorized", message: "Sign in first." } },
    "POST /api/v1/auth/sign-in": () => {
      signedIn = true;
      return { status: 200, body: { account, profile: simon } };
    },
    "GET /api/v1/account/profiles": () => ({
      status: 200,
      body: [{ ...simon, picture: null, current: true, pin_needed: false }],
    }),
  });
  const user = userEvent.setup();
  start("/sign-in");
  await user.type(await screen.findByLabelText("Sign-in name"), "simon");
  await user.type(screen.getByLabelText("Password"), "a long password");
  await user.click(screen.getByRole("button", { name: "Sign in" }));
  await waitFor(() => expect(at.current).toBe("/"));
  expect(at.visited).not.toContain("/profiles");
});

test("a profile with a PIN asks for it: too short, wrong, then right", async () => {
  let tries = 0;
  const sent = household(kids, ({ pin }) => {
    tries += 1;
    if (!pin) return { status: 403, body: { code: "pin_needed", message: "Enter the profile's PIN." } };
    return pin === "2468" ? switched() : { status: 422, body: { code: "wrong_pin", message: "That PIN is wrong." } };
  });
  const user = userEvent.setup();
  start("/profiles");
  const choice = await screen.findByRole("button", { name: "Alex, asks for a PIN" });
  expect(choice.querySelector(".face-lock")).toBeTruthy();
  await user.click(choice);
  expect(at.current).toBe("/profiles/p-alex");
  expect(await screen.findByRole("heading", { level: 1, name: "Enter Alex's PIN" })).toBeTruthy();
  const field = screen.getByLabelText("Enter Alex's PIN");
  // Typing starts at once.
  expect(document.activeElement).toBe(field);
  expect(field.getAttribute("type")).toBe("password");
  expect(field.getAttribute("autocomplete")).toBe("off");

  await user.type(field, "12a");
  expect((field as HTMLInputElement).value).toBe("12");
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByText("Enter the PIN: 4 to 6 digits.")).toBeTruthy();
  expect(field.getAttribute("aria-invalid")).toBe("true");
  expect(tries).toBe(0);

  // The number pad types too, and its Delete takes the last digit away.
  const pad = screen.getByRole("group", { name: "Number pad" });
  const press = (name: string) => user.click(within(pad).getByRole("button", { name }));
  for (const key of ["1", "3", "5", "7"]) await press(key);
  expect((field as HTMLInputElement).value).toBe("121357");
  await press("Delete");
  expect((field as HTMLInputElement).value).toBe("12135");
  await press("9");
  expect((field as HTMLInputElement).value).toBe("121359");
  await press("0");
  expect((field as HTMLInputElement).value).toBe("121359");
  await press("Delete");
  expect((field as HTMLInputElement).value).toBe("12135");
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByText("That PIN didn't work. Try again.")).toBeTruthy();
  // Cleared, for the next try, with focus back in it.
  expect((field as HTMLInputElement).value).toBe("");
  expect(document.activeElement).toBe(field);

  await user.type(field, "2468");
  await user.click(screen.getByRole("button", { name: "Continue" }));
  await waitFor(() => expect(at.current).toBe("/"));
  expect(switches(sent).at(-1)).toEqual({ profile: "p-alex", pin: "2468", playback: null });
});

test("after too many wrong PINs, the PIN rests and says for how long, then asks again", async () => {
  household(kids, () => ({
    status: 429,
    headers: { "Retry-After": "840" },
    body: { code: "too_many_requests", message: "Too many tries." },
  }));
  const user = userEvent.setup();
  start("/profiles/p-alex");
  await user.type(await screen.findByLabelText("Enter Alex's PIN"), "1111");
  vi.useFakeTimers({ shouldAdvanceTime: true });
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Alex's PIN is resting" })).toBeTruthy();
  expect(screen.getByText(/Too many wrong PINs\. Try again in 14 minutes\. Or choose another profile\./)).toBeTruthy();
  expect(screen.queryByLabelText("Enter Alex's PIN")).toBeNull();
  expect(screen.getByRole("link", { name: "Choose another profile" }).getAttribute("href")).toBe("/profiles");
  await act(async () => void vi.advanceTimersByTime(841_000));
  expect(await screen.findByLabelText("Enter Alex's PIN")).toBeTruthy();
});

test("a PIN stopped after too many wrong in a row says who can set it again", async () => {
  household(kids, () => ({ status: 403, body: { code: "pin_locked", message: "This PIN is locked." } }));
  const user = userEvent.setup();
  start("/profiles/p-alex");
  await user.type(await screen.findByLabelText("Enter Alex's PIN"), "1111");
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Alex's PIN has stopped working" })).toBeTruthy();
  expect(screen.getByText(/Simon can set it again in Account\./)).toBeTruthy();
});

test("the main profile is never asked for a PIN: its PIN page leads back to the faces", async () => {
  household(simon, switched);
  start("/profiles/p-alex");
  expect(await screen.findByRole("heading", { level: 1, name: "Who's watching?" })).toBeTruthy();
  expect(at.current).toBe("/profiles");
});

test("the user menu lists the other profiles, and switches to one without a PIN in place", async () => {
  const sent = household(simon, switched);
  const user = userEvent.setup();
  start("/");
  await user.click(await screen.findByRole("button", { name: /User menu/ }));
  const row = await screen.findByRole("list", { name: "Switch profile" });
  const names = within(row)
    .getAllByRole("button")
    .map((b) => b.getAttribute("aria-label"));
  expect(names).toEqual(["Switch to Alex", "Switch to Robin", "Switch to Kids"]);
  await user.click(within(row).getByRole("button", { name: "Switch to Kids" }));
  await waitFor(() => expect(switches(sent)).toEqual([{ profile: "p-kids", pin: null, playback: null }]));
  // The menu closes, focus goes back to its button, and the switch is said.
  await waitFor(() => expect(screen.queryByRole("list", { name: "Switch profile" })).toBeNull());
  expect(document.activeElement).toBe(screen.getByRole("button", { name: /User menu/ }));
  expect(await screen.findByText("Switched to Kids.")).toBeTruthy();
  expect(at.current).toBe("/");
});

test("switching in the menu asks for a PIN in place of the profiles, with Back, and the menu drops it as it closes", async () => {
  const sent = household(kids, ({ pin }) =>
    pin === "2468" ? switched() : { status: 422, body: { code: "wrong_pin", message: "Wrong." } },
  );
  const user = userEvent.setup();
  start("/");
  const menuButton = await screen.findByRole("button", { name: /User menu/ });
  await user.click(menuButton);
  await user.click(await screen.findByRole("button", { name: "Switch to Alex, asks for a PIN" }));
  const field = await screen.findByLabelText("Alex's PIN", { selector: "input" });
  expect(document.activeElement).toBe(field);
  expect(screen.queryByRole("list", { name: "Switch profile" })).toBeNull();
  await user.type(field, "1357");
  await user.click(screen.getByRole("button", { name: "9" }));
  expect((field as HTMLInputElement).value).toBe("13579");
  await user.click(screen.getByRole("button", { name: "Switch to Alex" }));
  expect(await screen.findByText("That PIN didn't work. Try again.")).toBeTruthy();

  // Back: the profiles again.
  await user.click(screen.getByRole("button", { name: "Back" }));
  expect(await screen.findByRole("list", { name: "Switch profile" })).toBeTruthy();

  // Closing the menu drops a half-typed PIN.
  await user.click(screen.getByRole("button", { name: "Switch to Alex, asks for a PIN" }));
  await user.type(await screen.findByLabelText("Alex's PIN", { selector: "input" }), "24");
  await user.keyboard("{Escape}");
  await user.click(menuButton);
  await user.click(await screen.findByRole("button", { name: "Switch to Alex, asks for a PIN" }));
  const again = (await screen.findByLabelText("Alex's PIN", { selector: "input" })) as HTMLInputElement;
  expect(again.value).toBe("");
  await user.type(again, "2468");
  await user.click(screen.getByRole("button", { name: "Switch to Alex" }));
  await waitFor(() => expect(switches(sent).at(-1)).toEqual({ profile: "p-alex", pin: "2468", playback: null }));
  expect(await screen.findByText("Switched to Alex.")).toBeTruthy();
});

test("with more than four other profiles, the menu shows three and More, which opens Who's watching?", async () => {
  const extra = ["Jamie", "Sam"].map((name) => ({ id: `p-${name}`, name, role: "member", main: false }));
  household(simon, switched, {
    "GET /api/v1/account/profiles": () => ({ status: 200, body: picksFrom(simon, extra) }),
  });
  const user = userEvent.setup();
  start("/");
  await user.click(await screen.findByRole("button", { name: /User menu/ }));
  const row = await screen.findByRole("list", { name: "Switch profile" });
  expect(within(row).getAllByRole("button")).toHaveLength(3);
  const more = within(row).getByRole("link", { name: "More: all 6 profiles" });
  await user.click(more);
  expect(at.current).toBe("/profiles");
  expect(await screen.findByRole("heading", { level: 1, name: "Who's watching?" })).toBeTruthy();
});

test("a switch forgets what the old profile saw: a work it can't see answers Nothing here, with no trace of it", async () => {
  const tenet = {
    id: "w9",
    kind: "movie",
    title: "Tenet",
    year: 2020,
    origin: "provider",
    available: true,
    watched: false,
    genres: [],
    ids: [],
    credits: [],
    labels: ["Not for kids"],
    copies: [],
    ...noFacts,
  };
  let profile = simon;
  household(
    simon,
    (body) => {
      profile = body.profile === kids.id ? kids : simon;
      return switched();
    },
    {
      // Kids doesn't see it: the server answers as for one that doesn't exist.
      "GET /api/v1/works/w9": () =>
        profile === simon
          ? { status: 200, body: tenet }
          : { status: 404, body: { code: "not_found", message: "There's nothing here." } },
    },
  );
  const user = userEvent.setup();
  start("/works/w9");
  expect(await screen.findByRole("heading", { name: "Tenet" })).toBeTruthy();
  await user.click(screen.getByRole("button", { name: /User menu/ }));
  await user.click(await screen.findByRole("button", { name: "Switch to Kids" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Nothing here" })).toBeTruthy();
  expect(document.body.textContent).not.toMatch(/Tenet|Not for kids/);
  expect(document.querySelector("nav [aria-current]")).toBeNull();
});

test("on a TV, Who's watching? starts on the first face, and the remote's arrows go from face to face", async () => {
  const { startTv, stopTv } = await import("../shell/tv");
  window.history.replaceState(null, "", "/?tv");
  startTv();
  // Laid out in one row, as the screen draws them.
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    const all = [...document.querySelectorAll(".who-choice")];
    const i = all.indexOf(this);
    const left = i < 0 ? 0 : 100 + i * 160;
    const top = i < 0 ? 600 : 300;
    return {
      left,
      right: left + 128,
      top,
      bottom: top + 150,
      width: 128,
      height: 150,
      x: left,
      y: top,
      toJSON: () => ({}),
    } as DOMRect;
  });
  try {
    household(simon, switched);
    start("/profiles");
    await screen.findByRole("button", { name: "Kids" });
    const focused = () =>
      document.activeElement?.matches(".who-choice")
        ? document.activeElement.querySelector(".who-name")?.textContent
        : undefined;
    await waitFor(() => expect(focused()).toBe("Simon"));
    fireEvent.keyDown(document.activeElement!, { key: "ArrowRight" });
    expect(focused()).toBe("Alex");
    fireEvent.keyDown(document.activeElement!, { key: "ArrowRight" });
    fireEvent.keyDown(document.activeElement!, { key: "ArrowLeft" });
    expect(focused()).toBe("Alex");
  } finally {
    stopTv();
    sessionStorage.clear();
    window.history.replaceState(null, "", "/");
    vi.restoreAllMocks();
  }
});

test("a profile that asks for its PIN after all, since the faces were shown, asks for it", async () => {
  let pinSet = false;
  household(
    kids,
    ({ pin }) => {
      if (!pin) {
        pinSet = true;
        return { status: 403, body: { code: "pin_needed", message: "Enter the profile's PIN." } };
      }
      return switched();
    },
    {
      // The faces were shown before Robin's PIN was set.
      "GET /api/v1/account/profiles": () => ({
        status: 200,
        body: picksFrom(kids).map((p) => ({ ...p, pin_needed: p.name === "Robin" ? pinSet : p.pin_needed })),
      }),
    },
  );
  const user = userEvent.setup();
  start("/profiles");
  await user.click(await screen.findByRole("button", { name: "Robin" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Enter Robin's PIN" })).toBeTruthy();
});

test("a switch refused for a stopped PIN, where none was asked, says so", async () => {
  household(kids, () => ({ status: 403, body: { code: "pin_locked", message: "Locked." } }));
  const user = userEvent.setup();
  start("/profiles");
  await user.click(await screen.findByRole("button", { name: "Robin" }));
  expect(await screen.findByText("Robin's PIN has stopped working")).toBeTruthy();
});

test("a kept verification link is opened by the main profile only", async () => {
  const link = "#" + "a1".repeat(32);
  keepEmailLink(link);
  try {
    household(kids, switched);
    start("/profiles");
    const user = userEvent.setup();
    await user.click(await screen.findByRole("button", { name: "Kids" }));
    await waitFor(() => expect(at.current).toBe("/"));
    cleanup();
    start("/profiles");
    await user.click(await screen.findByRole("button", { name: "Simon" }));
    await waitFor(() => expect(at.current).toBe("/account/email/verify"));
  } finally {
    forgetEmailLink();
  }
});

const switchedTo = (sent: Parameters<typeof switches>[0]) =>
  switches(sent).map((body) => (body as { profile?: string }).profile);

/** At "Who's watching?" as Simon, having chosen Kids, whose answer was lost, as was who's signed in, asked at once. */
async function switchLost(made: boolean) {
  const server = { stopped: false, ended: false, now: simon };
  const answer = (body: () => unknown) => (): ReturnType<Handler> => {
    if (server.stopped) throw new TypeError("Failed to fetch");
    return { status: 200, body: body() };
  };
  const sent = household(simon, switched, {
    "GET /api/v1/me": () =>
      server.ended
        ? { status: 401, body: { code: "unauthorized", message: "Sign in first." } }
        : answer(() => ({ account, profile: server.now }))(),
    "GET /api/v1/account/profiles": answer(() => picksFrom(server.now)),
    "POST /api/v1/auth/switch": (body) => {
      const to = (body as { profile: string }).profile;
      if (to === kids.id) {
        if (made) server.now = kids;
        server.stopped = true;
      } else if (!server.stopped) server.now = simon;
      return answer(() => ({ account, profile: server.now }))();
    },
  });
  const { client } = start("/profiles");
  await userEvent.click(await screen.findByRole("button", { name: "Kids" }));
  expect(await screen.findByText(UNREACHABLE)).toBeTruthy();
  await settled(client);
  return { sent, server, choose: () => userEvent.click(screen.getByRole("button", { name: /^Simon/ })) };
}

test("choosing the profile that's watching, after a switch whose answer was lost: with no answer it says so, and stays", async () => {
  const { choose } = await switchLost(true);
  await choose();
  await waitFor(() => expect(screen.getByText(UNREACHABLE)).toBeTruthy());
  expect(at.current).toBe("/profiles");
});

test("choosing the profile that's watching, after a switch that was made and not answered, switches back to it", async () => {
  const { sent, server, choose } = await switchLost(true);
  server.stopped = false;
  await choose();
  await waitFor(() => expect(at.current).toBe("/"));
  expect(server.now).toBe(simon);
  expect(switchedTo(sent)).toEqual([kids.id, simon.id]);
  expect(await screen.findByRole("button", { name: /user menu/i })).toBeTruthy();
});

test("choosing the profile that's watching, after a switch that was never made, asks who it is and goes in", async () => {
  const { sent, server, choose } = await switchLost(false);
  server.stopped = false;
  const asked = () => sent.filter((s) => s.route === "GET /api/v1/me").length;
  const before = asked();
  await choose();
  await waitFor(() => expect(at.current).toBe("/"));
  expect(asked()).toBeGreaterThan(before);
  expect(switchedTo(sent)).toEqual([kids.id]);
});

test("choosing the profile that's watching, after a switch whose answer was lost, once signed out: on to sign in", async () => {
  const { server, choose } = await switchLost(false);
  server.stopped = false;
  server.ended = true;
  await choose();
  await waitFor(() => expect(at.current).toBe("/sign-in"));
});
