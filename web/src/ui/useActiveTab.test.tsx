import { cleanup, render, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { useActiveTab } from "./useActiveTab";

// Four tabs, the last chosen, in a row 200 wide: jsdom lays nothing out, so each tab is as wide as `wide` says.
let wide = 40;
let room = 200;
let resized = () => {};

beforeEach(() => {
  wide = 40;
  room = 200;
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(then: () => void) {
        resized = then;
      }
      observe() {}
      disconnect() {}
    },
  );
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(() => room);
  vi.spyOn(HTMLElement.prototype, "scrollWidth", "get").mockImplementation(() => 4 * wide);
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    if (this.matches("[role=tablist]")) return new DOMRect(0, 0, room, 40);
    const before = [...this.parentElement!.children].indexOf(this);
    return new DOMRect(before * wide - this.parentElement!.scrollLeft, 0, wide, 40);
  });
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

function Row({ chosen = 4 }: { chosen?: number }) {
  return (
    <div role="tablist" ref={useActiveTab()}>
      {[1, 2, 3, 4].map((n) => (
        <button key={n} type="button" role="tab" aria-selected={n === chosen}>
          Season {n}
        </button>
      ))}
    </div>
  );
}

/** The row drawn, all of it in view. */
function drawn() {
  const { container, rerender } = render(<Row />);
  const strip = container.querySelector<HTMLElement>("[role=tablist]")!;
  expect(strip.scrollLeft).toBe(0);
  return { strip, rerender };
}

/** The tabs as wide as `to`, as words arriving make them. */
function widen(to: number) {
  wide = to;
  resized();
}

// The last tab's middle, at the row's.
const middle = () => 3.5 * wide - room / 2;

test("the chosen tab comes back into view as the tabs widen", () => {
  const { strip } = drawn();
  widen(100);
  expect(strip.scrollLeft).toBe(middle());
  widen(120);
  expect(strip.scrollLeft).toBe(middle());
});

test("a row the person scrolled stays where they left it, until another tab is chosen", async () => {
  const { strip, rerender } = drawn();
  widen(100);
  strip.scrollLeft = 90;
  widen(120);
  expect(strip.scrollLeft).toBe(90);
  rerender(<Row chosen={3} />);
  // The third tab's middle, at the row's.
  await waitFor(() => expect(strip.scrollLeft).toBe(2.5 * 120 - 100));
});

test("a row stays where it is once focus went to another of its tabs, though it has left the row", () => {
  const { strip } = drawn();
  strip.querySelectorAll<HTMLElement>("[role=tab]")[1]!.focus();
  widen(100);
  expect(strip.scrollLeft).toBe(0);
  (document.activeElement as HTMLElement).blur();
  widen(120);
  expect(strip.scrollLeft).toBe(0);
});

test("focus on the chosen tab doesn't stop the row following it", () => {
  const { strip } = drawn();
  strip.querySelectorAll<HTMLElement>("[role=tab]")[3]!.focus();
  widen(100);
  expect(strip.scrollLeft).toBe(middle());
});

test("another tab chosen while focus stays on the one before leaves the focused one where it is after", async () => {
  const { strip, rerender } = drawn();
  widen(100);
  strip.querySelectorAll<HTMLElement>("[role=tab]")[3]!.focus();
  rerender(<Row chosen={2} />);
  await waitFor(() => expect(strip.scrollLeft).toBe(1.5 * 100 - 100));
  widen(120);
  expect(strip.scrollLeft).toBe(50);
});

test("the chosen tab comes back when the window changes width, wherever the row was scrolled", () => {
  const { strip } = drawn();
  widen(100);
  strip.scrollLeft = 0;
  vi.stubGlobal("innerWidth", window.innerWidth - 50);
  room = 150;
  resized();
  expect(strip.scrollLeft).toBe(middle());
});

test("a row that grows with its tabs isn't the window changing width: focus on another tab still holds it", () => {
  const { strip } = drawn();
  strip.querySelectorAll<HTMLElement>("[role=tab]")[0]!.focus();
  room = 250;
  widen(100);
  expect(strip.scrollLeft).toBe(0);
});

test("a row the person scrolled stays put though its tabs shrink and pull it back", () => {
  const { strip } = drawn();
  widen(100);
  strip.scrollLeft = 90;
  strip.dispatchEvent(new Event("scroll"));
  strip.scrollLeft = 4 * 60 - room;
  widen(60);
  widen(100);
  expect(strip.scrollLeft).toBe(40);
});

test("a row pulled back to its end as its tabs shrank wasn't scrolled by the person", () => {
  const { strip } = drawn();
  widen(100);
  // The browser leaves it no further than its new end.
  strip.scrollLeft = 4 * 60 - room;
  widen(60);
  widen(100);
  expect(strip.scrollLeft).toBe(middle());
});
