// Back to a long list lands on the item that was at the top of the window,
// though its rows measure otherwise than they were guessed.
import { act, cleanup, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, test, vi } from "vitest";
import { at, me, serve, start } from "../testing";
import { forgetListSizes } from "../ui/VirtualList";
import { forgetShellShown } from "./Shell";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  forgetShellShown();
  forgetListSizes();
});

// A grid of three columns, laid out as a browser would lay out what's
// drawn: the list starts 500 pixels down; its rows are 420 or 460 pixels
// tall, every other one, 24 apart, though a poster row is guessed at 320.
const COLUMNS = 3;
const TOP = 500;
const GAP = 24;
const height = (row: number) => (row % 2 ? 460 : 420);

test("Back to a long list lands on the item that was at the top, its rows measured or not", () => backToAList());

// On a busy computer frames come slowly: a click within a frame of the
// page last moving (the list nudging it as its rows are measured) leaves
// from where it moved to, not from where it was a frame before.
test("Back lands there when the title is clicked a frame after the page moved", () => backToAList(100));

/** Down a long list, to a title, and Back; with `frame`, frames drawn that many milliseconds apart, the title clicked within one of the page moving. */
async function backToAList(frame?: number) {
  const works = Array.from({ length: 600 }, (_, i) => ({
    id: `w${i}`,
    kind: "movie",
    title: `Film ${i}`,
    year: 2000,
    available: true,
    watched: false,
  }));
  serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [{ id: "l1", name: "Movies", kind: "movies" }] } }),
    "GET /api/v1/libraries/l1/works": () => ({ status: 200, body: { total: 600, items: works } }),
  });
  if (frame) {
    vi.stubGlobal("requestAnimationFrame", (draw: FrameRequestCallback) =>
      window.setTimeout(() => draw(performance.now()), frame),
    );
    vi.stubGlobal("cancelAnimationFrame", (id: number) => window.clearTimeout(id));
  }
  let y = 0;
  vi.spyOn(window, "scrollY", "get").mockImplementation(() => y);
  vi.spyOn(Element.prototype, "scrollHeight", "get").mockReturnValue(1_000_000);
  vi.stubGlobal(
    "scrollTo",
    vi.fn((x: number | ScrollToOptions, to?: number) => {
      y = typeof x === "number" ? (to ?? 0) : (x.top ?? y);
      // The browser reports the scroll after layout, outside the list's render.
      queueMicrotask(() => window.dispatchEvent(new Event("scroll")));
    }),
  );
  const grid = () => document.querySelector<HTMLElement>(".poster-grid");
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(function (this: HTMLElement) {
    return this.classList.contains("poster-grid") ? 600 : 0;
  });
  const style = window.getComputedStyle.bind(window);
  vi.spyOn(window, "getComputedStyle").mockImplementation((el, pseudo) => {
    const real = style(el, pseudo);
    if (!(el as Element).classList.contains("poster-grid")) return real;
    return new Proxy(real, {
      get: (target, name) =>
        name === "display"
          ? "grid"
          : name === "gridTemplateColumns"
            ? "200px 200px 200px"
            : name === "rowGap"
              ? `${GAP}px`
              : (Reflect.get(target, name) as unknown),
    });
  });
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    const list = grid();
    const box = list?.parentElement;
    const rect = (top: number, h: number, left = 0, width = 600) =>
      ({ top, left, right: left + width, bottom: top + h, width, height: h, x: left, y: top }) as DOMRect;
    if (!list || !box) return rect(0, 0);
    if (this === box) return rect(TOP - y, 0);
    const cell = [...list.children].find((child) => child.contains(this));
    if (!cell) return rect(0, 0);
    // Where the drawn rows are: after the space kept for those above.
    const first = Number(list.firstElementChild?.getAttribute("aria-posinset") ?? 1) - 1;
    const index = first + [...list.children].indexOf(cell);
    const row = Math.floor(index / COLUMNS);
    let top = TOP + (parseFloat(box.style.paddingTop) || 0);
    for (let r = Math.floor(first / COLUMNS); r < row; r++) top += height(r) + GAP;
    return rect(top - y, height(row), (index % COLUMNS) * 200, 180);
  });
  // The first cell in the window, and where.
  const atTop = () => {
    const cell = [...(grid()?.children ?? [])].find((el) => el.getBoundingClientRect().bottom > 0);
    return { title: cell?.textContent, top: Math.round(cell?.getBoundingClientRect().top ?? NaN) };
  };
  // Until the list stays put: rows drawn while it scrolls are measured once
  // it stops (the list waits out its scrolling for 150 ms, then nudges the
  // page for them). Still for six looks 50 ms apart is longer than that
  // wait, which is due first, however busy the computer.
  const settle = async () => {
    let last = "";
    let still = 0;
    await waitFor(
      () => {
        const now = JSON.stringify([y, atTop()]);
        still = now === last ? still + 1 : 0;
        last = now;
        if (still < 6) throw new Error(`still moving: ${now}`);
      },
      { interval: 50, timeout: 10_000 },
    );
  };
  const scroll = async (to: number) => {
    y = to;
    act(() => void window.dispatchEvent(new Event("scroll")));
    await settle();
  };

  const user = userEvent.setup();
  start("/libraries/l1");
  await screen.findByRole("link", { name: /Film 0 / }, { timeout: 5000 });
  await settle();
  // Down the list by leaps: the rows leapt over are only guessed at.
  for (const to of [6_000, 12_000, 18_000, 24_000]) await scroll(to);
  if (frame) {
    // The page moves (as the list nudges it), and the title is clicked
    // before the next frame.
    y += 30;
    act(() => void window.dispatchEvent(new Event("scroll")));
  }
  const was = atTop();
  expect(was.title).toMatch(/Film \d+/);
  const open = screen.getAllByRole("link", { name: /Film \d+ / }).find((link) => {
    const r = link.getBoundingClientRect();
    return r.top >= 0 && r.top < 800;
  });
  if (!open) throw new Error("No title in the window");
  await user.click(open);
  expect(at.current).toMatch(/^\/works\//);

  act(() => at.go(-1));
  // As long as the page gives itself to get back there (scrollPlace's
  // WAIT_MS), with time over for a busy computer: not the default second.
  await vi.waitFor(() => expect(atTop()).toEqual(was), { timeout: 5000 });
}
