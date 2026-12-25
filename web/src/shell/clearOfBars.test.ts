// What has focus stays clear of the bars over the page (DESIGN.md#focus-and-keyboard). The page drawn is checked in
// site/capture/navigation.mjs; here, when it moves and when it must not.
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { keepClearOfBars } from "./clearOfBars";

const [TOP, JUMP, FOOT, WINDOW] = [52, 716, 783, 844];
let stop: () => void;
/** Where the page is scrolled to, and where on it each thing is: its top and its height. */
let scrolled: number;
let placed: Map<Element, [number, number]>;
let queued: FrameRequestCallback[];

const rect = (el: Element) => {
  const at = placed.get(el);
  if (at) return new DOMRect(0, at[0] - scrolled, 390, at[1]);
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
  scrolled = 0;
  placed = new Map();
  queued = [];
  document.body.innerHTML =
    '<div id="bar" data-tv="bar" style="position:sticky"></div><main tabindex="-1"></main><nav id="foot" style="position:fixed"></nav>';
  vi.stubGlobal("innerHeight", WINDOW);
  vi.stubGlobal("innerWidth", 390);
  vi.stubGlobal("requestAnimationFrame", (frame: FrameRequestCallback) => queued.push(frame));
  vi.stubGlobal("cancelAnimationFrame", () => queued.splice(0));
  vi.stubGlobal("scrollBy", ({ top }: { top: number }) => (scrolled += top));
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
    return rect(this);
  });
  document.elementsFromPoint = (_, y) =>
    [...document.querySelectorAll("#bar, #jump, #foot"), ...placed.keys()].filter((el) => {
      const { top, bottom } = rect(el);
      return y >= top && y <= bottom;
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

test("nothing moves for what's pressed, or its label, or for a field that a press elsewhere goes to", () => {
  const label = put('<label for="name">Name</label>', 700);
  const field = put('<input id="name">', 770);
  const elsewhere = put("<button>Add a link</button>", 300);
  for (const at of [field, label, elsewhere]) {
    press(at);
    field.focus();
    frames(20);
    expect(scrolled).toBe(0);
    field.blur();
  }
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

test("with a controller, what a dialog gives focus back to comes clear, and its arrows are left to themselves", () => {
  const low = put("<input>", 790);
  const pad = () => document.documentElement.toggleAttribute("data-pad-focus", true);
  pad();
  key("ArrowDown");
  low.focus();
  frames(20);
  expect(scrolled).toBe(0);
  // B, its Back; and A on Cancel, reached with an arrow, which is a click alone.
  const closed = [
    () => key("GoBack"),
    () => {
      key("ArrowRight");
      document.querySelector("main")!.click();
    },
    // The mouse was used last before it.
    () => {
      press(document.body);
      pad();
      document.querySelector("main")!.click();
    },
  ];
  for (const close of closed) {
    scrolled = 0;
    low.blur();
    close();
    low.focus({ preventScroll: true });
    frames(20);
    expect(rect(low).bottom).toBe(FOOT);
  }
});
