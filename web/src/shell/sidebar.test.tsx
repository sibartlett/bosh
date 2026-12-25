// Collapsing the sidebar to its icons (DESIGN.md#the-shell, "Collapsing the sidebar").
import { act, cleanup, fireEvent, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { afterEach, beforeEach, expect, onTestFinished, test, vi } from "vitest";
import { me, serve, start, type Handler } from "../testing";
import { forgetShellShown } from "./Shell";
import { forgetSidebar } from "./sidebar";

const libraries = [
  { id: "l1", name: "Movies", kind: "movies" },
  { id: "l2", name: "Kids' films", kind: "movies" },
  { id: "l3", name: "Shows", kind: "shows" },
];

function signedIn(more: Record<string, Handler> = {}) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: libraries } }),
    "GET /api/v1/libraries/l1/works": () => ({ status: 200, body: { total: 0, items: [] } }),
    ...more,
  });
}

/** The window's media queries, as a test sets them; `change` tells those listening. */
const media = { narrow: false, reduce: true, listeners: new Set<() => void>() };
function change(narrow: boolean) {
  media.narrow = narrow;
  act(() => media.listeners.forEach((listener) => listener()));
}

beforeEach(() => {
  vi.stubGlobal("scrollTo", vi.fn());
  media.narrow = false;
  media.reduce = true;
  media.listeners.clear();
  vi.stubGlobal("matchMedia", (query: string) => ({
    get matches() {
      if (query.includes("max-width: 1023px")) return media.narrow;
      if (query.includes("prefers-reduced-motion")) return media.reduce;
      return false;
    },
    media: query,
    addEventListener: (_: string, listener: () => void) => media.listeners.add(listener),
    removeEventListener: (_: string, listener: () => void) => media.listeners.delete(listener),
  }));
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.useRealTimers();
  localStorage.clear();
  forgetSidebar();
  forgetShellShown();
  document.documentElement.classList.remove("tv");
  document.querySelectorAll("section.player").forEach((el) => el.remove());
  window.innerWidth = 1024;
});

const shell = () => document.querySelector<HTMLElement>(".shell")!;
const collapsed = () => shell().dataset.rail === "collapsed";

test("the control collapses the sidebar to its icons and opens it again, kept in this browser", async () => {
  signedIn();
  const user = userEvent.setup();
  start();
  const sidebar = await screen.findByRole("complementary", { name: "Sidebar" });
  const control = within(sidebar).getByRole("button", { name: "Collapse sidebar" });
  expect(control.getAttribute("aria-expanded")).toBe("true");
  expect(control.getAttribute("aria-controls")).toBe(sidebar.id);
  expect(control.getAttribute("aria-keyshortcuts")).toBe("[");
  expect(collapsed()).toBe(false);

  await user.click(control);
  expect(collapsed()).toBe(true);
  expect(control.getAttribute("aria-expanded")).toBe("false");
  expect(control.getAttribute("aria-label")).toBe("Expand sidebar");
  expect(localStorage.getItem("bosh-sidebar")).toBe("collapsed");
  // The names stay for screen readers.
  expect(within(sidebar).getByRole("link", { name: "Movies" })).toBeTruthy();
  expect(within(sidebar).getByRole("link", { name: "Settings" })).toBeTruthy();

  await user.click(within(sidebar).getByRole("button", { name: "Expand sidebar" }));
  expect(collapsed()).toBe(false);
  expect(localStorage.getItem("bosh-sidebar")).toBe("expanded");
});

test("the open logo leaves a classic scrollbar's room, scrolling or not, so it's one size (#292, #491)", async () => {
  media.reduce = false;
  localStorage.setItem("bosh-sidebar", "collapsed");
  signedIn();
  const user = userEvent.setup();
  start();
  const sidebar = await screen.findByRole("complementary", { name: "Sidebar" });
  // What scrolls gives up 17px to its scrollbar, as on Windows; the sidebar has nothing to scroll yet.
  const scrolls = (el: HTMLElement) => el.style.overflow === "scroll";
  vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockImplementation(() => 100);
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(function (this: HTMLElement) {
    return scrolls(this) ? 83 : 100;
  });
  onTestFinished(() => void vi.restoreAllMocks());
  await user.click(within(sidebar).getByRole("button", { name: "Expand sidebar" }));
  expect(shell().dataset.railMoving).toBe("");
  expect(sidebar.style.getPropertyValue("--rail-scrollbar")).toBe("17px");
  // The open column's width, less the padding and that room, holds the logo, moving or still.
  const css = readFileSync(fileURLToPath(import.meta.url).replace(/sidebar\.test\.tsx$/, "sidebar.css"), "utf8");
  expect(css).toMatch(
    /\.shell:not\(\[data-rail="collapsed"\]\) \.rail-brand \{\s*flex: none;\s*width: min\(118px, calc\(var\(--rail-width\) - 80px - var\(--rail-scrollbar, 0px\)\)\);/,
  );
});

test("libraries sharing an icon carry their initials", async () => {
  signedIn();
  start();
  const sidebar = await screen.findByRole("complementary", { name: "Sidebar" });
  const movies = await within(sidebar).findByRole("link", { name: "Movies" });
  expect(movies.querySelector(".rail-initial")?.textContent).toBe("M");
  expect(within(sidebar).getByRole("link", { name: "Kids' films" }).querySelector(".rail-initial")?.textContent).toBe(
    "K",
  );
  expect(within(sidebar).getByRole("link", { name: "Shows" }).querySelector(".rail-initial")).toBeNull();
});

test("libraries sharing an icon and a first letter carry the letters that tell them apart", async () => {
  const alike = [
    { id: "l1", name: "Movies", kind: "movies" },
    { id: "l2", name: "Movies 4K", kind: "movies" },
    { id: "l3", name: "Shows", kind: "shows" },
  ];
  signedIn({ "GET /api/v1/libraries": () => ({ status: 200, body: { items: alike } }) });
  start();
  const sidebar = await screen.findByRole("complementary", { name: "Sidebar" });
  const badge = async (name: string) =>
    (await within(sidebar).findByRole("link", { name })).querySelector(".rail-initial")?.textContent;
  // The badge isn't in the link's name, which has the library's whole.
  expect(await badge("Movies")).toBe("M");
  expect(await badge("Movies 4K")).toBe("M4");
  expect(await badge("Shows")).toBeUndefined();
});

test("[ collapses and opens it from the page, but not in a field, a menu, the player, or held down", async () => {
  signedIn();
  const user = userEvent.setup();
  start();
  const field = await screen.findByLabelText("Search");
  await user.keyboard("[[");
  expect(collapsed()).toBe(true);
  await user.keyboard("[[");
  expect(collapsed()).toBe(false);

  // Typed into a field, it's a letter.
  await user.click(field);
  await user.keyboard("[[");
  expect(collapsed()).toBe(false);
  expect((field as HTMLInputElement).value).toBe("[");
  field.blur();

  // Held down, it doesn't repeat.
  fireEvent.keyDown(document.body, { key: "[" });
  fireEvent.keyDown(document.body, { key: "[", repeat: true });
  expect(collapsed()).toBe(true);
  fireEvent.keyDown(document.body, { key: "[" });
  expect(collapsed()).toBe(false);

  // With the browser's own keys, it's theirs.
  fireEvent.keyDown(document.body, { key: "[", metaKey: true });
  fireEvent.keyDown(document.body, { key: "[", ctrlKey: true });
  expect(collapsed()).toBe(false);
  // AltGr (Ctrl+Alt off a Mac) types it on some layouts.
  fireEvent.keyDown(document.body, { key: "[", ctrlKey: true, altKey: true });
  expect(collapsed()).toBe(true);
  fireEvent.keyDown(document.body, { key: "[", ctrlKey: true, altKey: true });

  // An open menu stays where it is.
  await user.click(screen.getByRole("button", { name: "User menu for Sam" }));
  expect(screen.getByRole("dialog", { name: "User menu" })).toBeTruthy();
  fireEvent.keyDown(document.body, { key: "[" });
  expect(collapsed()).toBe(false);
  await user.keyboard("{Escape}");

  // The player keeps its keys; the small player leaves them.
  const player = document.createElement("section");
  player.className = "player";
  document.body.append(player);
  fireEvent.keyDown(document.body, { key: "[" });
  expect(collapsed()).toBe(false);
  player.classList.add("mini");
  fireEvent.keyDown(document.body, { key: "[" });
  expect(collapsed()).toBe(true);
});

test("with no choice it follows the window: collapsed when narrow with a mouse, until someone chooses", async () => {
  media.narrow = true;
  signedIn();
  const user = userEvent.setup();
  start();
  await screen.findByRole("complementary", { name: "Sidebar" });
  expect(collapsed()).toBe(true);
  change(false);
  expect(collapsed()).toBe(false);
  change(true);
  expect(collapsed()).toBe(true);
  expect(localStorage.getItem("bosh-sidebar")).toBeNull();

  // Chosen, it holds at every width.
  await user.click(screen.getByRole("button", { name: "Expand sidebar" }));
  change(true);
  expect(collapsed()).toBe(false);
  change(false);
  expect(collapsed()).toBe(false);
});

test("what's kept is only expanded or collapsed", async () => {
  localStorage.setItem("bosh-sidebar", "collapsed");
  signedIn();
  start();
  await screen.findByRole("complementary", { name: "Sidebar" });
  expect(collapsed()).toBe(true);
  cleanup();

  forgetSidebar();
  localStorage.setItem("bosh-sidebar", "<b>wide</b>");
  start();
  await screen.findByRole("complementary", { name: "Sidebar" });
  expect(collapsed()).toBe(false);
});

test("collapsed, an icon's name shows beside it on hover after a moment, and at once on keyboard focus", async () => {
  localStorage.setItem("bosh-sidebar", "collapsed");
  signedIn();
  const user = userEvent.setup();
  start();
  const sidebar = await screen.findByRole("complementary", { name: "Sidebar" });
  const movies = await within(sidebar).findByRole("link", { name: "Movies" });
  const tip = () => document.querySelector(".rail-tip");

  await user.hover(movies);
  expect(tip()).toBeNull();
  await vi.waitFor(() => expect(tip()?.textContent).toBe("Movies"));
  expect(tip()?.getAttribute("aria-hidden")).toBe("true");
  // Then at once, moving down the list.
  await user.hover(within(sidebar).getByRole("link", { name: "Shows" }));
  expect(tip()?.textContent).toBe("Shows");
  // Escape puts it away.
  await user.keyboard("{Escape}");
  expect(tip()).toBeNull();
  await user.unhover(sidebar);

  // Keyboard focus: at once; the control's label has its key.
  screen.getByRole("button", { name: "Expand sidebar" }).focus();
  await user.tab({ shift: true });
  expect(tip()?.textContent).toBe("Bosh Home");
  await user.tab();
  expect(tip()?.textContent).toBe("Expand sidebar[");
  // Leaving the sidebar takes it away.
  within(sidebar).getByRole("link", { name: "Settings" }).focus();
  await user.tab();
  expect(tip()).toBeNull();
});

test("a keyboard focus's label put away with Escape stays away while focus holds; a hover's comes back", async () => {
  localStorage.setItem("bosh-sidebar", "collapsed");
  signedIn();
  const user = userEvent.setup();
  start();
  const sidebar = await screen.findByRole("complementary", { name: "Sidebar" });
  const shows = await within(sidebar).findByRole("link", { name: "Shows" });
  const tip = () => document.querySelector(".rail-tip");

  screen.getByRole("button", { name: "Expand sidebar" }).focus();
  await user.tab({ shift: true });
  expect(tip()?.textContent).toBe("Bosh Home");
  await user.keyboard("{Escape}");
  expect(tip()).toBeNull();
  // The pointer passing through doesn't bring it back.
  await user.hover(shows);
  await vi.waitFor(() => expect(tip()?.textContent).toBe("Shows"));
  await user.unhover(sidebar);
  expect(tip()).toBeNull();
  // Focus moving does.
  await user.tab();
  expect(tip()?.textContent).toBe("Expand sidebar[");

  // A hover's label put away comes back once the pointer has left it.
  within(sidebar).getByRole("link", { name: "Settings" }).focus();
  await user.tab();
  await user.hover(shows);
  await vi.waitFor(() => expect(tip()?.textContent).toBe("Shows"));
  await user.keyboard("{Escape}");
  expect(tip()).toBeNull();
  await user.unhover(sidebar);
  await user.hover(shows);
  await vi.waitFor(() => expect(tip()?.textContent).toBe("Shows"));
});

test("a tap shows no label", async () => {
  localStorage.setItem("bosh-sidebar", "collapsed");
  signedIn();
  start();
  const sidebar = await screen.findByRole("complementary", { name: "Sidebar" });
  const shows = await within(sidebar).findByRole("link", { name: "Shows" });
  vi.useFakeTimers();
  fireEvent.pointerDown(shows, { pointerType: "touch" });
  fireEvent.pointerOver(shows, { pointerType: "touch" });
  await act(() => vi.advanceTimersByTimeAsync(2000));
  expect(document.querySelector(".rail-tip")).toBeNull();
});

test("open, only the icon button has a label", async () => {
  signedIn();
  const user = userEvent.setup();
  start();
  const sidebar = await screen.findByRole("complementary", { name: "Sidebar" });
  within(sidebar).getByRole("link", { name: "Home" }).focus();
  await user.tab();
  vi.useFakeTimers({ shouldAdvanceTime: true });
  await user.hover(within(sidebar).getByRole("link", { name: "Shows" }));
  await act(() => vi.advanceTimersByTimeAsync(2000));
  expect(document.querySelector(".rail-tip")).toBeNull();
  await user.hover(within(sidebar).getByRole("button", { name: "Collapse sidebar" }));
  await vi.waitFor(() => expect(document.querySelector(".rail-tip")?.textContent).toBe("Collapse sidebar["));
});

test("a TV's browser keeps its sidebar: no control, nothing kept applies, and [ does nothing", async () => {
  document.documentElement.classList.add("tv");
  localStorage.setItem("bosh-sidebar", "collapsed");
  signedIn();
  start();
  const sidebar = await screen.findByRole("complementary", { name: "Sidebar" });
  expect(within(sidebar).queryByRole("button", { name: /sidebar/ })).toBeNull();
  expect(collapsed()).toBe(false);
  fireEvent.keyDown(document.body, { key: "[" });
  expect(collapsed()).toBe(false);
  expect(localStorage.getItem("bosh-sidebar")).toBe("collapsed");
});

test("on a phone the bottom bar stays as it is, and [ does nothing", async () => {
  window.innerWidth = 400;
  signedIn();
  start();
  const bar = await screen.findByRole("navigation", { name: "Main navigation on phones" });
  expect(within(bar).getByRole("link", { name: "Home" })).toBeTruthy();
  expect(within(bar).queryByRole("button", { name: /sidebar/ })).toBeNull();
  fireEvent.keyDown(document.body, { key: "[" });
  expect(collapsed()).toBe(false);
  expect(localStorage.getItem("bosh-sidebar")).toBeNull();
});

test("the column eases between widths, and changes at once under reduced motion", async () => {
  signedIn();
  const user = userEvent.setup();
  start();
  const control = await screen.findByRole("button", { name: "Collapse sidebar" });
  await user.click(control);
  expect(shell().dataset.railMoving).toBeUndefined();

  media.reduce = false;
  await user.click(control);
  expect(shell().dataset.railMoving).toBe("");
  const ended = new Event("transitionend", { bubbles: true });
  Object.assign(ended, { propertyName: "grid-template-columns" });
  fireEvent(shell(), ended);
  expect(shell().dataset.railMoving).toBeUndefined();
});
