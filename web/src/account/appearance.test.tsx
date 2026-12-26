// A profile's theme, fonts and text size (accounts.md#appearance,
// DESIGN.md#appearance): chosen in Account → Profile → Appearance, drawn
// before the page is, and switched with the profile.
import { act, cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pages } from "../ahead";
import type { Me } from "../api";
import { forgetTakenUp, isDropped, noteDropped, takeUp } from "../askedAs";
import { forgetLook, savingFor } from "../shell/look";
import { forgetShellShown } from "../shell/Shell";
import { forgetDoorShown } from "../signin/Door";
import { nowWatching } from "../signin/session";
import { at, DROPPED, events, nextFrame, serve, start, type Handler } from "../testing";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.account();

const ACCOUNT = "a0000000-0000-4000-8000-000000000001";
const SIMON = "p0000000-0000-4000-8000-000000000001";
const KIDS = "p0000000-0000-4000-8000-000000000002";

type Look = { theme: string; fonts: string; size: string };
const bosh: Look = { theme: "bosh", fonts: "bosh", size: "standard" };

const account = { id: ACCOUNT, name: "simon", password_change_needed: false };
const view = (id: string, name: string, appearance: Look, more: Record<string, unknown> = {}) => ({
  id,
  account: ACCOUNT,
  name,
  role: "member",
  main: false,
  has_pin: false,
  subtitles: "foreign",
  language: null,
  audio_language: null,
  subtitle_language: null,
  picture: null,
  appearance,
  created: "2026-10-02T09:12:00Z",
  ...more,
});

const heat = {
  id: "w-heat",
  kind: "movie",
  title: "Heat",
  year: 1995,
  available: true,
  watched: false,
  copies: 1,
  ids: [],
  origin: "provider",
  summary: "A group of high-end professional thieves start to feel the heat. Then more.",
  backdrop: { address: "/api/v1/artwork/heat.webp", width: 1280, height: 720 },
  resume: { position_ms: 600_000, duration_ms: 10_200_000 },
};

/**
 * Simon (the main profile, in `simonLook`) and Kids (in `kidsLook`) on one
 * account, signed in as `who`; a change of appearance is kept, as the
 * server keeps it, and answered whole.
 */
/** A change as sent, without its place among the page's choices (checked on its own). */
function changeOf(sent: { body: unknown }): unknown {
  const body = sent.body as { appearance?: Record<string, unknown> };
  if (!body.appearance) return body;
  const { order: _, ...appearance } = body.appearance;
  return { ...body, appearance };
}

function household(who: "simon" | "kids", looks: { simon: Look; kids: Look }, more: Record<string, Handler> = {}) {
  let now = who;
  const kept = { ...looks };
  const meOf = (id: "simon" | "kids") => ({
    account,
    profile:
      id === "simon"
        ? { id: SIMON, name: "Simon", role: "owner", main: true, appearance: kept.simon }
        : { id: KIDS, name: "Kids", role: "member", main: false, appearance: kept.kids },
    server: {},
  });
  const profileOf = (id: "simon" | "kids") =>
    id === "simon" ? view(SIMON, "Simon", kept.simon, { role: "owner", main: true }) : view(KIDS, "Kids", kept.kids);
  const change = (id: "simon" | "kids") => (body: unknown) => {
    const asked = (body as { appearance?: Partial<Look> }).appearance;
    if (asked && id !== now)
      return {
        status: 403,
        body: {
          code: "forbidden",
          message: "Only the profile itself chooses its theme, fonts and text size.",
          details: { reason: "appearance_not_yours" },
        },
      };
    if (asked) {
      const { order: _, ...look } = asked as Partial<Look> & { order?: unknown };
      kept[id] = { ...kept[id], ...look };
    }
    return { status: 200, body: profileOf(id) };
  };
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: meOf(now) }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [{ kind: "continue_watching", items: [heat] }] } }),
    "GET /api/v1/works/w-heat": () => ({
      status: 200,
      body: {
        ...heat,
        duration_ms: 10_200_000,
        content_rating: "R",
        credits: [{ role: "director", name: "Michael Mann", person: "m" }],
      },
    }),
    "GET /api/v1/account/profiles": () => ({
      status: 200,
      body: [
        {
          id: SIMON,
          name: "Simon",
          role: "owner",
          main: true,
          current: now === "simon",
          pin_needed: false,
          picture: null,
        },
        {
          id: KIDS,
          name: "Kids",
          role: "member",
          main: false,
          current: now === "kids",
          pin_needed: false,
          picture: null,
        },
      ],
    }),
    [`GET /api/v1/profiles/${SIMON}`]: () => ({ status: 200, body: profileOf("simon") }),
    [`GET /api/v1/profiles/${KIDS}`]: () => ({ status: 200, body: profileOf("kids") }),
    [`PATCH /api/v1/profiles/${SIMON}`]: change("simon"),
    [`PATCH /api/v1/profiles/${KIDS}`]: change("kids"),
    "POST /api/v1/auth/switch": (body) => {
      now = (body as { profile: string }).profile === KIDS ? "kids" : "simon";
      return { status: 200, body: meOf(now) };
    },
    ...more,
  });
}

const root = document.documentElement;
const drawn = () => ({ palette: root.dataset.palette, fonts: root.dataset.fonts, size: root.dataset.size });

const scrolled = vi.fn();

beforeEach(() => {
  vi.stubGlobal("scrollTo", vi.fn());
  scrolled.mockClear();
  Element.prototype.scrollIntoView = scrolled;
  forgetLook();
  forgetDoorShown();
  forgetShellShown();
});

afterEach(async () => {
  cleanup();
  // Leaving the page sends a choice still settling: its save ends here, not once the test's page is gone.
  await waitFor(() => expect([SIMON, KIDS].map(savingFor)).toEqual([0, 0]));
  vi.useRealTimers();
  vi.unstubAllGlobals();
  forgetLook();
  delete root.dataset.theme;
  localStorage.clear();
});

test("Appearance shows each theme and font set in itself, beside a film page in the page's own", async () => {
  household("simon", { simon: { theme: "tide", fonts: "bosh", size: "standard" }, kids: bosh });
  start("/account/profile");
  const section = await screen.findByRole("region", { name: "Appearance" });
  const themes = within(section).getByRole("group", { name: "Theme" });
  expect(
    within(themes)
      .getAllByRole("radio")
      .map((r) => (r as HTMLInputElement).value),
  ).toEqual(["bosh", "tide", "plum", "cocoa", "slate"]);
  expect((within(themes).getByRole("radio", { name: "Tide: Sea blues" }) as HTMLInputElement).checked).toBe(true);
  // Each card is a little page drawn in its own theme, light and dark.
  const swatches = section.querySelectorAll(".look-swatch");
  expect([...swatches].map((s) => s.getAttribute("data-palette"))).toEqual(["bosh", "tide", "plum", "cocoa", "slate"]);
  expect(swatches[0]!.querySelectorAll(".look-half.is-light, .look-half.is-dark")).toHaveLength(2);
  // Each font set's sample is the profile's hero film, in its own faces.
  const fonts = within(section).getByRole("group", { name: "Fonts" });
  expect(within(fonts).getAllByRole("radio", { name: /^(Bosh|Plain|Clear|Marquee): / })).toHaveLength(4);
  const samples = [...section.querySelectorAll(".look-font-sample")];
  expect(samples.map((s) => s.getAttribute("data-fonts"))).toEqual(["bosh", "plain", "clear", "marquee"]);
  expect(await within(samples[0] as HTMLElement).findByText("1995 · 2 hr 50 min · R")).toBeTruthy();
  expect(samples[0]!.textContent).toContain("Heat");
  // Text size between them, and this browser's light or dark.
  expect((within(section).getByRole("radio", { name: "Standard" }) as HTMLInputElement).checked).toBe(true);
  expect(
    (
      within(within(section).getByRole("group", { name: "Light or dark, on this browser" })).getByRole("radio", {
        name: "System",
      }) as HTMLInputElement
    ).checked,
  ).toBe(true);
  // The preview: the film, its director in accent, and Resume.
  const preview = section.querySelector(".look-preview") as HTMLElement;
  expect(preview.getAttribute("aria-hidden")).toBe("true");
  expect(within(preview).getByText("Michael Mann")).toBeTruthy();
  expect(within(preview).getByText("Resume")).toBeTruthy();
  expect(drawn()).toEqual({ palette: "tide", fonts: undefined, size: undefined });
});

test.each([
  ["Dr. Smith meets Mr. J. Doe of the U.S. Army. Then more.", "Dr. Smith meets Mr. J. Doe of the U.S. Army."],
  ["Batman vs. Superman, e.g. St. Elmo vs. Rome. Then more.", "Batman vs. Superman, e.g. St. Elmo vs. Rome."],
  ["Set in L.A. in 1990. Next.", "Set in L.A. in 1990."],
  ["“Who goes there?” Nobody.", "“Who goes there?”"],
  ["彼は走る。そして止まる。", "彼は走る。"],
  ["Set in c. 1900 in Paris, a man waits. Then more.", "Set in c. 1900 in Paris, a man waits."],
  ["On Sept. 11, Lt. Cmdr. Data is lost. Then more.", "On Sept. 11, Lt. Cmdr. Data is lost."],
  ["Er sagt: „Komm mit.“ Dann geht er.", "Er sagt: „Komm mit.“"],
  ["ბიჭი მიდის სახლში. შემდეგ ბრუნდება.", "ბიჭი მიდის სახლში."],
  ["A love story\n\nTwo people meet. Then more.", "A love story"],
  ["An agent joins the FBI. He hunts a killer.", "An agent joins the FBI."],
  ["Er wird am 3. Oktober im Mt. Hope geboren. Ende.", "Er wird am 3. Oktober im Mt. Hope geboren."],
  ["« Qui va là ? » Personne ne répond.", "« Qui va là ? »"],
  ["No stop at all", "No stop at all"],
])("the preview's first line of %s", async (summary, line) => {
  household(
    "simon",
    { simon: bosh, kids: bosh },
    {
      "GET /api/v1/home": () => ({
        status: 200,
        body: { rows: [{ kind: "continue_watching", items: [{ ...heat, summary }] }] },
      }),
    },
  );
  start("/account/profile");
  const section = await screen.findByRole("region", { name: "Appearance" });
  await waitFor(() => expect(section.querySelector(".look-prev-text")?.textContent).toBe(line));
});

test("choosing saves at once, redraws the page in it, and Account links to Appearance", async () => {
  const sent = household("simon", { simon: bosh, kids: bosh });
  const user = userEvent.setup();
  start("/account/profile");
  const section = await screen.findByRole("region", { name: "Appearance" });
  await user.click(within(section).getByRole("radio", { name: /^Plum/ }));
  expect(drawn().palette).toBe("plum");
  await waitFor(() => expect(within(section).getByText("Saved")).toBeTruthy());
  // Said a frame after the mark shows (the live region is cleared first).
  expect(await screen.findByText("Plum theme. Saved for Simon.")).toBeTruthy();
  await user.click(within(section).getByRole("radio", { name: /^Clear: / }));
  await user.click(within(section).getByRole("radio", { name: "Larger" }));
  await waitFor(() => expect(drawn()).toEqual({ palette: "plum", fonts: "clear", size: "larger" }));
  expect(sent.filter((s) => s.route === `PATCH /api/v1/profiles/${SIMON}`).map(changeOf)).toEqual([
    { appearance: { theme: "plum" } },
    { appearance: { fonts: "clear" } },
    { appearance: { size: "larger" } },
  ]);
  // Kept for the next page load, which draws it before the server answers.
  expect(JSON.parse(localStorage.getItem("bosh-look") ?? "null")).toEqual({
    theme: "plum",
    fonts: "clear",
    size: "larger",
  });
  // Open Appearance through Account’s navigation.
  await user.click(screen.getByRole("button", { name: "User menu for Simon" }));
  const menu = screen.getByRole("dialog", { name: "User menu" });
  expect(within(menu).queryByRole("link", { name: /Theme and fonts/ })).toBeNull();
  await user.click(within(menu).getByRole("link", { name: "Account" }));
  await user.click(await screen.findByRole("link", { name: /^Appearance/ }));
  await waitFor(() => expect(at.current).toBe("/account/profile/appearance"));
  const arrived = await screen.findByRole("region", { name: "Appearance" });
  // Scrolled to, after the page's own scroll to the top.
  await waitFor(() => expect(scrolled.mock.contexts).toContain(arrived));
});

test("arrowing through the themes draws each, and saves only the one it settles on (#243)", async () => {
  const sent = household("simon", { simon: bosh, kids: bosh });
  const user = userEvent.setup();
  start("/account/profile");
  const section = await screen.findByRole("region", { name: "Appearance" });
  const themes = within(section).getByRole("group", { name: "Theme" });
  await user.click(within(themes).getByRole("radio", { name: /^Tide/ }));
  const patches = () => sent.filter((s) => s.route === `PATCH /api/v1/profiles/${SIMON}`).map(changeOf);
  // A click saves at once.
  await waitFor(() => expect(patches()).toEqual([{ appearance: { theme: "tide" } }]));
  await waitFor(() => expect(within(section).getByText("Saved")).toBeTruthy());
  await user.keyboard("{ArrowRight}");
  expect(drawn().palette).toBe("plum");
  await user.keyboard("{ArrowRight}");
  expect(drawn().palette).toBe("cocoa");
  await user.keyboard("{ArrowRight}");
  expect(drawn().palette).toBe("slate");
  expect((within(themes).getByRole("radio", { name: /^Slate/ }) as HTMLInputElement).checked).toBe(true);
  expect(patches()).toHaveLength(1);
  // Settled: the last one alone is sent, and said.
  await waitFor(
    () => expect(patches()).toEqual([{ appearance: { theme: "tide" } }, { appearance: { theme: "slate" } }]),
    { timeout: 5000 },
  );
  expect(await screen.findByText("Slate theme. Saved for Simon.")).toBeTruthy();
  expect(drawn().palette).toBe("slate");
});

test("a theme arrowed to is still saved when the page is left before it settles (#243)", async () => {
  const sent = household("simon", { simon: { theme: "tide", fonts: "bosh", size: "standard" }, kids: bosh });
  const user = userEvent.setup();
  start("/account/profile");
  const section = await screen.findByRole("region", { name: "Appearance" });
  within(within(section).getByRole("group", { name: "Theme" }))
    .getByRole("radio", { name: /^Tide/ })
    .focus();
  await user.keyboard("{ArrowRight}");
  expect(drawn().palette).toBe("plum");
  await user.click(within(screen.getByRole("complementary", { name: "Sidebar" })).getByRole("link", { name: "Home" }));
  await waitFor(() =>
    expect(sent.filter((s) => s.route === `PATCH /api/v1/profiles/${SIMON}`).map(changeOf)).toEqual([
      { appearance: { theme: "plum" } },
    ]),
  );
  await waitFor(() => expect(drawn().palette).toBe("plum"));
});

test("themes arrowed through, then another choice before they settle: one change, and what was chosen said (#243)", async () => {
  const sent = household("simon", { simon: bosh, kids: bosh });
  const user = userEvent.setup();
  start("/account/profile");
  const section = await screen.findByRole("region", { name: "Appearance" });
  within(within(section).getByRole("group", { name: "Theme" }))
    .getByRole("radio", { name: /^Bosh/ })
    .focus();
  await user.keyboard("{ArrowRight}{ArrowRight}");
  await user.click(within(section).getByRole("radio", { name: "Larger" }));
  await waitFor(() =>
    expect(sent.filter((s) => s.route === `PATCH /api/v1/profiles/${SIMON}`).map(changeOf)).toEqual([
      { appearance: { theme: "plum", size: "larger" } },
    ]),
  );
  // Tide, passed over, isn't said.
  expect(await screen.findByText("Plum theme. Saved for Simon. Larger text. Saved for Simon.")).toBeTruthy();
});

test("a theme still settling as the tab goes is sent as the page goes (#243)", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const sent = household("simon", { simon: bosh, kids: bosh });
  const user = userEvent.setup();
  start("/account/profile");
  const section = await screen.findByRole("region", { name: "Appearance" });
  within(within(section).getByRole("group", { name: "Theme" }))
    .getByRole("radio", { name: /^Bosh/ })
    .focus();
  await user.keyboard("{ArrowRight}");
  globalThis.dispatchEvent(new Event("pagehide"));
  await waitFor(() =>
    expect(sent.filter((s) => s.route === `PATCH /api/v1/profiles/${SIMON}`).map(changeOf)).toEqual([
      { appearance: { theme: "tide" } },
    ]),
  );
  // Not sent again when it would have settled.
  await act(() => vi.advanceTimersByTimeAsync(5000));
  expect(sent.filter((s) => s.route === `PATCH /api/v1/profiles/${SIMON}`)).toHaveLength(1);
});

test("back from the back/forward cache, Appearance asks the server again (#243)", async () => {
  const sent = household("simon", { simon: bosh, kids: bosh });
  start("/account/profile");
  await screen.findByRole("region", { name: "Appearance" });
  const asked = () => sent.filter((s) => s.route === `GET /api/v1/profiles/${SIMON}`).length;
  const before = asked();
  const back = new Event("pageshow") as Event & { persisted: boolean };
  Object.defineProperty(back, "persisted", { value: true });
  globalThis.dispatchEvent(back);
  await waitFor(() => expect(asked()).toBe(before + 1));
});

test("a theme still settling as the profile is switched is never sent, to either profile (#243)", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const sent = household("simon", { simon: bosh, kids: { theme: "plum", fonts: "clear", size: "larger" } });
  const user = userEvent.setup();
  start("/account/profile");
  const section = await screen.findByRole("region", { name: "Appearance" });
  within(within(section).getByRole("group", { name: "Theme" }))
    .getByRole("radio", { name: /^Bosh/ })
    .focus();
  await user.keyboard("{ArrowRight}");
  await user.click(screen.getByRole("button", { name: "User menu for Simon" }));
  await user.click(await screen.findByRole("button", { name: "Switch to Kids" }));
  await waitFor(() => expect(drawn()).toEqual({ palette: "plum", fonts: "clear", size: "larger" }));
  await act(() => vi.advanceTimersByTimeAsync(5000));
  expect(sent.filter((s) => s.route.startsWith("PATCH /api/v1/profiles/"))).toEqual([]);
  expect(drawn()).toEqual({ palette: "plum", fonts: "clear", size: "larger" });
});

test("a theme still settling as another tab switches profile is said not to be saved", async () => {
  household("simon", { simon: bosh, kids: bosh });
  const user = userEvent.setup();
  const { client } = start("/account/profile");
  const section = await screen.findByRole("region", { name: "Appearance" });
  within(within(section).getByRole("group", { name: "Theme" }))
    .getByRole("radio", { name: /^Bosh/ })
    .focus();
  await user.keyboard("{ArrowRight}");
  takeUp(KIDS, true);
  client.setQueryData<Me>(["me"], (me) => me && { ...me, profile: { ...me.profile, id: KIDS } });
  cleanup();
  expect(isDropped()).toBe(true);
  forgetTakenUp();
});

test("what a switch of profile dropped is said at the top, which Appearance opened by itself doesn't scroll past", async () => {
  household("simon", { simon: bosh, kids: bosh });
  const { client } = start("/account/profile/appearance");
  await waitFor(() => expect(scrolled).toHaveBeenCalled());
  const simons = await screen.findByRole("region", { name: "Appearance" });
  scrolled.mockClear();
  const kids = client.getQueryData<Me>(["me"])!;
  await act(async () => {
    nowWatching(client, { ...kids, profile: { ...kids.profile, id: KIDS, name: "Kids" } }, true);
    noteDropped();
  });
  expect(await screen.findByText(DROPPED)).toBeTruthy();
  await waitFor(() => expect(screen.getByRole("region", { name: "Appearance" })).not.toBe(simons));
  await nextFrame();
  await nextFrame();
  expect(scrolled).not.toHaveBeenCalled();
  forgetTakenUp();
});

test("a choice the server refuses draws the page as it was", async () => {
  household(
    "simon",
    { simon: bosh, kids: bosh },
    {
      [`PATCH /api/v1/profiles/${SIMON}`]: () => ({
        status: 422,
        body: {
          code: "invalid",
          message: "That isn't one of the choices.",
          details: { fields: { "appearance.theme": "That isn't one of the choices." } },
        },
      }),
    },
  );
  const user = userEvent.setup();
  start("/account/profile");
  const section = await screen.findByRole("region", { name: "Appearance" });
  await user.click(within(section).getByRole("radio", { name: /^Cocoa/ }));
  expect(await within(section).findByText("That isn't one of the choices.")).toBeTruthy();
  expect(drawn().palette).toBeUndefined();
  expect(
    (
      within(within(section).getByRole("group", { name: "Theme" })).getByRole("radio", {
        name: /^Bosh/,
      }) as HTMLInputElement
    ).checked,
  ).toBe(true);
});

test("light or dark is set in Appearance and kept for this browser", async () => {
  household("simon", { simon: bosh, kids: bosh });
  const user = userEvent.setup();
  start("/account/profile");
  const group = await screen.findByRole("group", { name: "Light or dark, on this browser" });
  await user.click(within(group).getByRole("radio", { name: "Dark" }));
  expect(root.dataset.theme).toBe("dark");
  expect(localStorage.getItem("bosh-theme")).toBe("dark");
  await user.click(screen.getByRole("button", { name: "User menu for Simon" }));
  const menu = within(screen.getByRole("dialog", { name: "User menu" }));
  expect(menu.queryByRole("radiogroup", { name: "Light or dark" })).toBeNull();
  await user.keyboard("{Escape}");
  await user.click(within(group).getByRole("radio", { name: "System" }));
  expect(root.dataset.theme).toBeUndefined();
  expect(localStorage.getItem("bosh-theme")).toBeNull();
});

test("quick choices, answered late, draw the latest, whatever the earlier answers and events say", async () => {
  household("simon", { simon: bosh, kids: bosh });
  const stream = events();
  // Each PATCH waits until let go, as a slow server's would.
  const served = globalThis.fetch;
  const waiting: (() => void)[] = [];
  vi.stubGlobal("fetch", (input: RequestInfo | URL, init?: RequestInit) =>
    (input instanceof Request ? input.method : init?.method) === "PATCH"
      ? new Promise<void>((go) => waiting.push(go)).then(() => served(input, init))
      : served(input, init),
  );
  const user = userEvent.setup();
  start("/account/profile");
  const section = await screen.findByRole("region", { name: "Appearance" });
  await waitFor(() => expect(stream.opened.length).toBeGreaterThan(0));
  const themes = within(section).getByRole("group", { name: "Theme" });
  await user.click(within(themes).getByRole("radio", { name: /^Tide/ }));
  await user.click(within(section).getByRole("radio", { name: /^Clear: / }));
  // The second choice keeps the first's theme, on the cards and the page.
  expect((within(themes).getByRole("radio", { name: /^Tide/ }) as HTMLInputElement).checked).toBe(true);
  expect(drawn()).toEqual({ palette: "tide", fonts: "clear", size: undefined });
  await waitFor(() => expect(waiting).toHaveLength(1));
  // The first is answered, and its event comes back: the page stays at the latest.
  waiting.shift()!();
  stream.send("profile_changed", { profile: SIMON, appearance: { theme: "tide", fonts: "bosh", size: "standard" } });
  await waitFor(() => expect(waiting).toHaveLength(1));
  expect(drawn()).toEqual({ palette: "tide", fonts: "clear", size: undefined });
  expect((within(section).getByRole("radio", { name: /^Clear: / }) as HTMLInputElement).checked).toBe(true);
  waiting.shift()!();
  await waitFor(() => expect(within(section).getByText("Saved")).toBeTruthy());
  expect(drawn()).toEqual({ palette: "tide", fonts: "clear", size: undefined });
});

test("a choice answered after another tab switches profile leaves the new profile's look alone", async () => {
  household("simon", { simon: bosh, kids: { theme: "plum", fonts: "clear", size: "larger" } });
  const stream = events();
  // Simon's choice is answered only after the switch, with what the server answered when it was sent.
  const served = globalThis.fetch;
  const waiting: (() => void)[] = [];
  vi.stubGlobal("fetch", (input: RequestInfo | URL, init?: RequestInit) => {
    if ((input instanceof Request ? input.method : init?.method) !== "PATCH") return served(input, init);
    const answer = served(input, init);
    return new Promise<void>((go) => waiting.push(go)).then(() => answer);
  });
  const user = userEvent.setup();
  const { client } = start("/account/profile");
  const section = await screen.findByRole("region", { name: "Appearance" });
  await user.click(within(section).getByRole("radio", { name: /^Cocoa/ }));
  await waitFor(() => expect(waiting).toHaveLength(1));
  // One made here would wait for it.
  await served(
    new Request(new URL("/api/v1/auth/switch", location.origin), {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ profile: KIDS }),
    }),
  );
  await act(() => client.invalidateQueries({ queryKey: ["me"] }));
  await waitFor(() => expect(drawn()).toEqual({ palette: "plum", fonts: "clear", size: "larger" }));
  // Kids' own look, changed on another screen meanwhile, is drawn: Simon's wait holds only Simon's.
  await waitFor(() => expect(stream.opened.length).toBeGreaterThan(0));
  const slate = { theme: "slate", fonts: "clear", size: "larger" };
  await served(
    new Request(new URL(`/api/v1/profiles/${KIDS}`, location.origin), {
      method: "PATCH",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ appearance: slate }),
    }),
  );
  stream.send("profile_changed", { profile: KIDS, appearance: slate });
  await waitFor(() => expect(drawn()).toEqual({ palette: "slate", fonts: "clear", size: "larger" }));
  waiting.shift()!();
  await waitFor(() => expect(savingFor(SIMON)).toBe(0));
  expect(drawn()).toEqual({ palette: "slate", fonts: "clear", size: "larger" });
  expect(JSON.parse(localStorage.getItem("bosh-look") ?? "null")).toEqual(slate);
});

test("signing out forgets the look, so the next page load starts at Bosh's own", async () => {
  household(
    "simon",
    { simon: { theme: "plum", fonts: "marquee", size: "larger" }, kids: bosh },
    { "POST /api/v1/auth/sign-out": () => ({ status: 204 }) },
  );
  const user = userEvent.setup();
  start("/");
  await waitFor(() => expect(localStorage.getItem("bosh-look")).not.toBeNull());
  await user.click(await screen.findByRole("button", { name: "User menu for Simon" }));
  await user.click(screen.getByRole("button", { name: "Sign out" }));
  await waitFor(() => expect(localStorage.getItem("bosh-look")).toBeNull());
});

test("the server's answer wins over the look this browser kept", async () => {
  localStorage.setItem("bosh-look", JSON.stringify({ theme: "cocoa", fonts: "marquee", size: "larger" }));
  household("simon", { simon: { theme: "slate", fonts: "plain", size: "standard" }, kids: bosh });
  start("/");
  await waitFor(() => expect(drawn()).toEqual({ palette: "slate", fonts: "plain", size: undefined }));
  expect(JSON.parse(localStorage.getItem("bosh-look") ?? "null")).toEqual({
    theme: "slate",
    fonts: "plain",
    size: "standard",
  });
});

test("names this client doesn't know draw as Bosh's own", async () => {
  household("simon", { simon: { theme: "sunset", fonts: "gothic", size: "huge" }, kids: bosh });
  start("/account/profile");
  const section = await screen.findByRole("region", { name: "Appearance" });
  expect(drawn()).toEqual({ palette: undefined, fonts: undefined, size: undefined });
  expect(
    (
      within(within(section).getByRole("group", { name: "Theme" })).getByRole("radio", {
        name: /^Bosh/,
      }) as HTMLInputElement
    ).checked,
  ).toBe(true);
  expect((within(section).getByRole("radio", { name: "Standard" }) as HTMLInputElement).checked).toBe(true);
});

test("switching profile draws the new profile's look at once, and back", async () => {
  household("simon", {
    simon: { theme: "tide", fonts: "bosh", size: "standard" },
    kids: { theme: "plum", fonts: "clear", size: "larger" },
  });
  const user = userEvent.setup();
  start("/");
  await waitFor(() => expect(drawn().palette).toBe("tide"));
  await user.click(await screen.findByRole("button", { name: "User menu for Simon" }));
  await user.click(await screen.findByRole("button", { name: "Switch to Kids" }));
  await waitFor(() => expect(drawn()).toEqual({ palette: "plum", fonts: "clear", size: "larger" }));
  await user.click(await screen.findByRole("button", { name: "User menu for Kids" }));
  await user.click(await screen.findByRole("button", { name: "Switch to Simon" }));
  await waitFor(() => expect(drawn()).toEqual({ palette: "tide", fonts: undefined, size: undefined }));
});

test("a change on another screen redraws this one", async () => {
  household("simon", { simon: bosh, kids: bosh });
  const stream = events();
  start("/");
  await screen.findByRole("button", { name: "User menu for Simon" });
  await waitFor(() => expect(stream.opened.length).toBeGreaterThan(0));
  stream.send("profile_changed", {
    profile: SIMON,
    appearance: { theme: "cocoa", fonts: "marquee", size: "standard" },
  });
  await waitFor(() => expect(drawn()).toEqual({ palette: "cocoa", fonts: "marquee", size: undefined }));
});

test("the pages before a profile is chosen stay Bosh's own, and the profile's comes back after", async () => {
  household("simon", { simon: { theme: "plum", fonts: "marquee", size: "larger" }, kids: bosh });
  const user = userEvent.setup();
  start("/");
  await waitFor(() => expect(drawn().palette).toBe("plum"));
  cleanup();
  forgetShellShown();
  start("/profiles");
  expect(await screen.findByRole("heading", { name: "Who's watching?" })).toBeTruthy();
  expect(drawn()).toEqual({ palette: undefined, fonts: undefined, size: undefined });
  expect(root.dataset.beforeProfile).toBe("");
  await user.click(await screen.findByRole("button", { name: /Simon/ }));
  await waitFor(() => expect(drawn()).toEqual({ palette: "plum", fonts: "marquee", size: "larger" }));
  expect(root.dataset.beforeProfile).toBeUndefined();
});

test("Who's watching? never shows the profile's look while it waits to draw (#243)", async () => {
  household("simon", { simon: { theme: "plum", fonts: "marquee", size: "larger" }, kids: bosh });
  // Every look drawn on the way, not only the last.
  const seen: (string | undefined)[] = [];
  const watch = new MutationObserver(() => seen.push(root.dataset.palette));
  watch.observe(root, { attributes: true, attributeFilter: ["data-palette"] });
  try {
    start("/profiles");
    expect(await screen.findByRole("heading", { name: "Who's watching?" })).toBeTruthy();
    await screen.findByRole("button", { name: /Simon/ });
    await new Promise((done) => setTimeout(done, 0));
    expect(seen).not.toContain("plum");
    expect(drawn()).toEqual({ palette: undefined, fonts: undefined, size: undefined });
  } finally {
    watch.disconnect();
  }
});

test("Kids' Appearance is Kids' own: its main profile's page of it has none", async () => {
  household("simon", { simon: bosh, kids: bosh });
  start(`/account/profiles/${KIDS}`);
  expect(await screen.findByRole("heading", { level: 1, name: "Kids" })).toBeTruthy();
  expect(screen.queryByRole("region", { name: "Appearance" })).toBeNull();
});

// The theme script, which runs before anything else draws (public/theme.js).
const script = readFileSync(fileURLToPath(import.meta.url).replace(/src\/account\/[^/]*$/, "public/theme.js"), "utf8");
const runScript = (path: string) => {
  history.replaceState(null, "", path);
  for (const name of ["theme", "palette", "fonts", "size", "beforeProfile"]) delete root.dataset[name];
  new Function(script)();
};

test("the theme script draws the last profile's look before the page does, but not before a profile is chosen", () => {
  localStorage.setItem("bosh-theme", "dark");
  localStorage.setItem("bosh-look", JSON.stringify({ theme: "plum", fonts: "clear", size: "larger" }));
  runScript("/libraries/l1");
  expect({ theme: root.dataset.theme, ...drawn() }).toEqual({
    theme: "dark",
    palette: "plum",
    fonts: "clear",
    size: "larger",
  });
  for (const before of ["/sign-in", "/setup/libraries", "/profiles", "/profiles/p1", "/invite/abc"]) {
    runScript(before);
    expect({ path: before, ...drawn(), before: root.dataset.beforeProfile }).toEqual({
      path: before,
      palette: undefined,
      fonts: undefined,
      size: undefined,
      before: "",
    });
    expect(root.dataset.theme).toBe("dark");
  }
  // Served from the server's root, as the script says it is: the same.
  const currentScript = vi
    .spyOn(document, "currentScript", "get")
    .mockReturnValue(Object.assign(document.createElement("script"), { src: `${location.origin}/theme.js` }));
  try {
    runScript("/profiles");
    expect({ ...drawn(), before: root.dataset.beforeProfile }).toEqual({
      palette: undefined,
      fonts: undefined,
      size: undefined,
      before: "",
    });
    runScript("/libraries/l1");
    expect(drawn().palette).toBe("plum");
  } finally {
    currentScript.mockRestore();
  }
  // Account's own profiles page is a profile's.
  runScript("/account/profiles");
  expect(drawn().palette).toBe("plum");
  // Bosh's own, a name it doesn't know, or nothing kept: no attributes.
  localStorage.setItem("bosh-look", JSON.stringify({ theme: "bosh", fonts: "gothic", size: "huge" }));
  runScript("/");
  expect(drawn()).toEqual({ palette: undefined, fonts: undefined, size: undefined });
  localStorage.setItem("bosh-look", "not json");
  runScript("/");
  expect(drawn()).toEqual({ palette: undefined, fonts: undefined, size: undefined });
  history.replaceState(null, "", "/");
});

test("with no light or dark kept, the client a server sends follows the system (the demo starts dark: demo/theme.test.ts)", () => {
  localStorage.removeItem("bosh-theme");
  runScript("/");
  expect(root.dataset.theme).toBeUndefined();
  const page = readFileSync(fileURLToPath(import.meta.url).replace(/src\/account\/[^/]*$/, "index.html"), "utf8");
  // The demo's start in dark is an inline script of its own index.html; none runs here.
  expect(page).not.toMatch(/<script(?![^>]*\bsrc=)[^>]*>/);
});

test("each change says its place among the page's choices, later for a later choice (#346)", async () => {
  const sent = household("simon", { simon: bosh, kids: bosh });
  const user = userEvent.setup();
  start("/account/profile");
  const section = await screen.findByRole("region", { name: "Appearance" });
  await user.click(within(section).getByRole("radio", { name: /^Tide/ }));
  await user.click(within(section).getByRole("radio", { name: "Larger" }));
  await waitFor(() => expect(sent.filter((s) => s.route === `PATCH /api/v1/profiles/${SIMON}`)).toHaveLength(2));
  const orders = sent
    .filter((s) => s.route === `PATCH /api/v1/profiles/${SIMON}`)
    .map((s) => (s.body as { appearance: { order: { page: string; n: number } } }).appearance.order);
  expect(orders[0]!.page).toMatch(/^[0-9a-f-]{36}$/);
  expect(orders[1]!.page).toBe(orders[0]!.page);
  expect(orders[1]!.n).toBeGreaterThan(orders[0]!.n);
});

test("a theme still settling as the tab is hidden is sent then, as a discarded tab would lose it (#346)", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const sent = household("simon", { simon: bosh, kids: bosh });
  const user = userEvent.setup();
  start("/account/profile");
  const section = await screen.findByRole("region", { name: "Appearance" });
  within(within(section).getByRole("group", { name: "Theme" }))
    .getByRole("radio", { name: /^Bosh/ })
    .focus();
  await user.keyboard("{ArrowRight}");
  const hidden = vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
  document.dispatchEvent(new Event("visibilitychange"));
  hidden.mockRestore();
  await waitFor(() =>
    expect(sent.filter((s) => s.route === `PATCH /api/v1/profiles/${SIMON}`).map(changeOf)).toEqual([
      { appearance: { theme: "tide" } },
    ]),
  );
  // Not sent again when it would have settled.
  await act(() => vi.advanceTimersByTimeAsync(5000));
  expect(sent.filter((s) => s.route === `PATCH /api/v1/profiles/${SIMON}`)).toHaveLength(1);
});

test("choices queued behind one on its way go at once as the tab goes, as the latest (#346)", async () => {
  // The first change waits on the server, so the next queues behind it.
  let answer: (() => void) | null = null;
  const sent = household("simon", { simon: bosh, kids: bosh });
  const user = userEvent.setup();
  start("/account/profile");
  const section = await screen.findByRole("region", { name: "Appearance" });
  const fetched = globalThis.fetch;
  vi.stubGlobal("fetch", async (request: Request) => {
    if (request.method === "PATCH" && !answer) await new Promise<void>((done) => (answer = done));
    return fetched(request);
  });
  await user.click(within(section).getByRole("radio", { name: /^Tide/ }));
  await user.click(within(section).getByRole("radio", { name: "Larger" }));
  await waitFor(() => expect(answer).not.toBeNull());
  globalThis.dispatchEvent(new Event("pagehide"));
  // Both parts chosen since, sent kept alive, as the last choice.
  await waitFor(() =>
    expect(sent.filter((s) => s.route === `PATCH /api/v1/profiles/${SIMON}`).map(changeOf)).toContainEqual({
      appearance: { theme: "tide", size: "larger" },
    }),
  );
  answer!();
});
