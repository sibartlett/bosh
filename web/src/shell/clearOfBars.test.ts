// What has focus stays clear of the bars over the page (DESIGN.md#focus-and-keyboard). The page drawn is checked in
// site/capture/navigation.mjs; here, when it moves and when it must not.
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { PHONE } from "../ui";
import * as scrollPlace from "./scrollPlace";
import { keepClearOfBars } from "./clearOfBars";

const [TOP, JUMP, FOOT, WINDOW, RAIL] = [52, 716, 783, 844, 232];
let phone: boolean;
let rail: boolean;
let stop: () => void;
/** Where the page is scrolled to, and where on it each thing is: its top, its height and its left. */
let scrolled: number;
let placed: Map<Element, [top: number, height: number, left?: number]>;
let queued: FrameRequestCallback[];

const rect = (el: Element) => {
  const at = placed.get(el);
  if (at) return new DOMRect(at[2] ?? 0, at[0] - scrolled, 390, at[1]);
  if (el.id === "rail") return new DOMRect(0, 0, RAIL, WINDOW);
  if (el.tagName === "MAIN") return new DOMRect(rail ? RAIL : 0, 0, innerWidth, 3000);
  if (el.id === "bar") return new DOMRect(0, 0, 390, TOP);
  if (el.id === "jump") return new DOMRect(0, JUMP, 390, 40);
  if (el.id === "foot") return new DOMRect(0, FOOT, 390, WINDOW - FOOT);
  return new DOMRect(0, 0, 0, 0);
};

/** Lets the page draw this many frames. */
function frames(count: number) {
  for (let i = 0; i < count; i++) for (const frame of queued.splice(0)) frame(i);
}

/** Puts one of `html` on the page at `top`, as tall as `height`, and gives it. */
function put(html: string, top: number, height = 44) {
  const main = document.querySelector("main")!;
  main.insertAdjacentHTML("beforeend", html);
  const el = main.lastElementChild as HTMLElement;
  placed.set(el, [top, height]);
  return el;
}

const press = (el: Element) => el.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true }));
const key = (key: string) => document.body.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true }));

beforeEach(() => {
  phone = true;
  rail = false;
  scrolled = 0;
  placed = new Map();
  queued = [];
  document.body.innerHTML =
    '<div id="bar" data-tv="bar" style="position:sticky"></div><main tabindex="-1"></main><nav id="foot" style="position:fixed"></nav>';
  vi.stubGlobal("innerHeight", WINDOW);
  vi.stubGlobal("innerWidth", 390);
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: phone && query === PHONE }));
  vi.stubGlobal("requestAnimationFrame", (frame: FrameRequestCallback) => queued.push(frame));
  vi.stubGlobal("cancelAnimationFrame", () => queued.splice(0));
  vi.stubGlobal("scrollBy", ({ top }: { top: number }) => (scrolled += top));
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
    return rect(this);
  });
  document.elementsFromPoint = (x, y) =>
    [...document.querySelectorAll("#bar, #jump, #foot, #rail"), ...placed.keys()].filter((el) => {
      const { left, right, top, bottom } = rect(el);
      return x >= left && x <= right && y >= top && y <= bottom;
    });
  stop = keepClearOfBars();
});

afterEach(() => {
  stop();
  document.documentElement.className = "";
  document.documentElement.removeAttribute("data-pad-focus");
  document.body.innerHTML = "";
  Reflect.deleteProperty(document, "elementsFromPoint");
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

test("what Tab reaches behind the bottom bar comes just clear of it, and below the top bar from under that", () => {
  const low = put("<button>Low</button>", 790);
  key("Tab");
  low.focus();
  frames(2);
  expect(rect(low).bottom).toBe(FOOT);
  const high = put("<button>High</button>", scrolled + 20);
  key("Tab");
  high.focus();
  frames(2);
  expect(rect(high).top).toBe(TOP);
});

test("taller than the room between the bars, its top shows", () => {
  const tall = put("<button>Tall</button>", 120, 800);
  key("Tab");
  tall.focus();
  frames(2);
  expect(rect(tall).top).toBe(TOP);
});

test("a bar of the page's own, above a gap over the bottom bar, is cleared too", () => {
  document.body.insertAdjacentHTML("beforeend", '<button id="jump" style="position:fixed">Jump to newest</button>');
  const row = put("<button>A long line</button>", 610, 190);
  key("Tab");
  row.focus();
  frames(2);
  expect(rect(row).bottom).toBe(JUMP);
});

test("a dialog's opener, given focus back, comes clear once the page is still", () => {
  // A text field, whose focus jsdom always takes as shown.
  const opener = put("<input>", 790);
  key("Escape");
  opener.focus({ preventScroll: true });
  key("Shift");
  // The page is on its way there itself.
  for (let i = 0; i < 4; i++) {
    frames(1);
    scrolled += 5;
  }
  expect(scrolled).toBe(20);
  frames(20);
  expect(rect(opener).bottom).toBe(FOOT);
});

test("a radio button's label is what comes clear", () => {
  const label = put('<label><input type="radio">Dark</label>', 750);
  const input = label.querySelector("input")!;
  placed.set(input, [770, 1]);
  key("Tab");
  input.focus();
  frames(2);
  expect(rect(label).bottom).toBe(FOOT);
});

test("nothing moves for what's pressed, or its label", () => {
  const label = put('<label for="name">Name</label>', 700);
  const field = put('<input id="name">', 770);
  for (const at of [field, label]) {
    press(at);
    field.focus();
    frames(20);
    expect(scrolled).toBe(0);
    field.blur();
  }
});

test("a field that a press elsewhere goes to comes clear on a phone, and stays put in a wider window", () => {
  const field = put("<input>", 770);
  const elsewhere = put("<button>From a link</button>", 300);
  for (phone of [false, true]) {
    press(elsewhere);
    field.focus();
    frames(20);
    expect(scrolled > 0).toBe(phone);
    field.blur();
  }
  expect(rect(field).bottom).toBe(FOOT);
});

test("a card part-way out of its shelf, under the sidebar, isn't moved for it", () => {
  phone = false;
  rail = true;
  vi.stubGlobal("innerWidth", 1366);
  document.body.insertAdjacentHTML("beforeend", '<div id="rail" style="position:sticky"></div>');
  const card = put("<a href='#'>A card</a>", 400, 300);
  // Some of it shows, then none.
  for (const left of [-100, -300, -500]) {
    placed.set(card, [400, 300, left]);
    key("Tab");
    card.focus();
    frames(20);
    expect(scrolled).toBe(0);
    card.blur();
  }
});

test("the person's own scrolling, right after, is left alone, and a key without a name is no trouble", () => {
  const low = put("<input>", 790);
  for (const pressed of ["ArrowDown", "PageDown", "End", " "]) {
    key("Escape");
    low.focus({ preventScroll: true });
    frames(3);
    key(pressed);
    frames(20);
    expect(scrolled).toBe(0);
    low.blur();
  }
  // As a browser filling in a field sends it.
  const error = vi.fn();
  window.addEventListener("error", error, { once: true });
  document.body.dispatchEvent(new Event("keydown", { bubbles: true }));
  window.removeEventListener("error", error);
  expect(error).not.toHaveBeenCalled();
});

test("in a wider window, nothing moves for focus put back where the wheel has scrolled since", () => {
  phone = false;
  key("Escape");
  document.dispatchEvent(new Event("wheel"));
  put("<input>", 20).focus({ preventScroll: true });
  frames(20);
  expect(scrolled).toBe(0);
});

test("the first arrow is left to itself too, which counts as one once it has moved focus", () => {
  phone = false;
  key("ArrowDown");
  put("<input>", 20).focus({ preventScroll: true });
  document.documentElement.toggleAttribute("data-pad-focus", true);
  frames(20);
  expect(scrolled).toBe(0);
});

test("nothing moves as Back returns to where the page was", () => {
  vi.spyOn(scrollPlace, "isRestoring").mockReturnValue(true);
  key("Escape");
  put("<input>", 20).focus();
  frames(20);
  expect(scrolled).toBe(0);
});

test("nothing moves as the window has focus again", () => {
  const low = put("<input>", 700);
  low.focus();
  frames(20);
  // Scrolled by hand since, partly behind the bar.
  placed.set(low, [770, 44]);
  window.dispatchEvent(new Event("blur"));
  low.dispatchEvent(new FocusEvent("focusin", { bubbles: true }));
  frames(20);
  expect(scrolled).toBe(0);
});

test("in a window wider than a phone's too, but never on a TV, which keeps focus in sight its own way", () => {
  phone = false;
  vi.stubGlobal("innerWidth", 1366);
  const high = put("<button>High</button>", 520);
  scrolled = 500;
  document.documentElement.className = "tv";
  key("Tab");
  high.focus();
  frames(20);
  expect(scrolled).toBe(500);
  document.documentElement.className = "";
  high.blur();
  key("Tab");
  high.focus();
  frames(2);
  expect(rect(high).top).toBe(TOP);
});

test("with a controller, what a dialog gives focus back to comes clear, and its arrows are left to themselves", async () => {
  const low = put("<input>", 790);
  const pad = () => document.documentElement.toggleAttribute("data-pad-focus", true);
  pad();
  key("ArrowDown");
  low.focus();
  frames(20);
  expect(scrolled).toBe(0);
  // B, its Back; A on Save, reached with an arrow, a click alone; and A where the mouse was used last.
  const closed = [
    () => key("GoBack"),
    () => key("ArrowRight"),
    () => {
      press(document.body);
      pad();
    },
  ];
  for (const close of closed) {
    scrolled = 0;
    low.blur();
    close();
    await new Promise((resolve) => setTimeout(resolve));
    low.focus({ preventScroll: true });
    frames(20);
    expect(rect(low).bottom).toBe(FOOT);
  }
});
