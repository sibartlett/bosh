import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { startGamepad, stopGamepad } from "../shell/gamepad";
import { startTv, stopTv } from "../shell/tv";
import { scrollForAnchor } from "./listAnchor";
import { forgetListSizes, VirtualList } from "./VirtualList";

// A grid of three columns, each row 100 pixels with 20 between, laid out
// as a browser would: jsdom lays nothing out.
const COLUMNS = 3;
const ROW = 100;
const GAP = 20;
let scrollY = 0;

function rowTop(i: number) {
  return Math.floor(i / COLUMNS) * (ROW + GAP);
}

beforeEach(() => {
  scrollY = 0;
  vi.spyOn(window, "scrollY", "get").mockImplementation(() => scrollY);
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(600);
  const style = window.getComputedStyle.bind(window);
  vi.spyOn(window, "getComputedStyle").mockImplementation((el, pseudo) => {
    const real = style(el, pseudo);
    if (!(el as Element).classList.contains("grid")) return real;
    return new Proxy(real, {
      get: (target, name) =>
        name === "display"
          ? "grid"
          : name === "gridTemplateColumns"
            ? Array.from({ length: COLUMNS }, () => "200px").join(" ")
            : name === "rowGap"
              ? `${GAP}px`
              : (Reflect.get(target, name) as unknown),
    });
  });
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    const cell = this.closest<HTMLElement>("[data-i]");
    const i = cell ? Number(cell.dataset.i) : -1;
    const top = (i < 0 ? 0 : rowTop(i)) - scrollY;
    const left = i < 0 ? 0 : (i % COLUMNS) * 200;
    const [width, height] = i < 0 ? [600, 0] : [180, ROW];
    return { top, left, right: left + width, bottom: top + height, width, height, x: left, y: top } as DOMRect;
  });
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  forgetListSizes();
});

const many = (n: number) => Array.from({ length: n }, (_, i) => i);

function Grid({ items }: { items: number[] }) {
  return (
    <VirtualList className="grid" items={items} itemKey={String} estimate={ROW}>
      {(i) => (
        <li data-i={i}>
          <a href={`/works/${i}`}>Title {i}</a>
        </li>
      )}
    </VirtualList>
  );
}

const drawn = () => [...document.querySelectorAll<HTMLElement>("[data-i]")].map((el) => Number(el.dataset.i));

function scrollTo(y: number) {
  scrollY = y;
  act(() => void window.dispatchEvent(new Event("scroll")));
}

test("only the rows near the window are drawn, and others as the page scrolls to them", () => {
  render(<Grid items={many(600)} />);
  const shown = drawn();
  // The window's seven rows or so, and a few past it.
  expect(shown[0]).toBe(0);
  expect(shown.length).toBeLessThan(60);
  expect(shown.length % COLUMNS).toBe(0);
  scrollTo(rowTop(300));
  const later = drawn();
  expect(later).toContain(300);
  expect(later).not.toContain(0);
  // In order, each row whole.
  expect(later).toEqual(many(later.length).map((n) => n + (later[0] ?? 0)));
  // Each says where it is among all that's loaded.
  const cell = document.querySelector('[data-i="300"]');
  expect(cell?.getAttribute("aria-posinset")).toBe("301");
  expect(cell?.getAttribute("aria-setsize")).toBe("600");
});

test("by default a cell can read a new day when the list scrolls", () => {
  let day = "Today";
  render(
    <VirtualList className="grid" items={many(600)} itemKey={String} estimate={ROW}>
      {(item) => (
        <li data-i={item}>
          {day} {item}
        </li>
      )}
    </VirtualList>,
  );
  const cell = screen.getByText("Today 6");
  day = "Yesterday";
  scrollTo(rowTop(15));
  expect(cell.textContent).toBe("Yesterday 6");
});

test("scroll and focus can reuse cells, but a new position, item or renderer updates them", () => {
  const items = many(50000).map((id) => ({ id, title: `Title ${id}` }));
  const rendered = vi.fn();
  const draw = (item: (typeof items)[number], index: number) => {
    rendered(item.id);
    return (
      <li data-i={index}>
        <a href={`/works/${item.id}`}>
          {item.title} at {index}
        </a>
      </li>
    );
  };
  const grid = (rows: typeof items, renderCell = draw) => (
    <VirtualList className="grid" items={rows} itemKey={(item) => String(item.id)} estimate={ROW} reuseCells>
      {renderCell}
    </VirtualList>
  );
  const { rerender } = render(grid(items));
  const link = screen.getByText("Title 6 at 6");
  rendered.mockClear();
  act(() => link.focus());
  scrollTo(rowTop(15));
  expect(document.activeElement).toBe(link);
  expect(rendered).not.toHaveBeenCalledWith(6);
  expect(link.closest("li")?.getAttribute("aria-setsize")).toBe("50000");

  const moved = items.slice(1);
  rerender(grid(moved));
  expect(link.textContent).toBe("Title 6 at 5");
  expect(link.closest("li")?.getAttribute("aria-posinset")).toBe("6");
  expect(link.closest("li")?.getAttribute("aria-setsize")).toBe("49999");
  const changed = moved.map((item) => (item.id === 6 ? { ...item, title: "Changed" } : item));
  rerender(grid(changed));
  expect(link.textContent).toBe("Changed at 5");
  rerender(grid(changed, (item, index) => draw({ ...item, title: "New" }, index)));
  expect(link.textContent).toBe("New at 5");
  expect(document.activeElement).toBe(link);
});

test("focus, kept rows and Back use the current item positions even after a prepend", () => {
  const key = vi.fn(String);
  const grid = (items: number[]) => (
    <VirtualList
      className="grid"
      items={items}
      itemKey={key}
      positions={new Map(items.map((item, index) => [String(item), index]))}
      keep="880"
      place="library"
      estimate={ROW}
    >
      {(item, index) => (
        <li data-i={index}>
          <a href={`/works/${item}`}>Title {item}</a>
        </li>
      )}
    </VirtualList>
  );
  const items = many(1000);
  const { rerender, unmount } = render(grid(items));
  scrollTo(rowTop(900));
  const link = screen.getByText("Title 900");
  key.mockClear();
  act(() => link.focus());
  expect(screen.getByText("Title 880")).toBeTruthy();
  expect(key).not.toHaveBeenCalledWith(0);
  const back = (key: string) => scrollForAnchor({ place: "library", key, offset: 10 });
  key.mockClear();
  expect(back("900")).toBe(rowTop(900) - 10);
  expect(back("gone")).toBeNull();
  expect(key).not.toHaveBeenCalled();
  rerender(grid([-3, -2, -1, ...items]));
  expect(back("900")).toBe(rowTop(903) - 10);
  expect(link.closest("li")?.ariaPosInSet).toBe("904");
  expect(document.activeElement).toBe(link);
  unmount();
  expect(back("900")).toBeNull();
});

test("the list is as tall as what's loaded, and grows as more comes", () => {
  const { rerender, container } = render(<Grid items={many(30)} />);
  const height = () => {
    const box = container.firstElementChild as HTMLElement;
    const rows = Math.ceil(drawn().length / COLUMNS);
    return (
      parseFloat(box.style.paddingTop || "0") +
      rows * ROW +
      (rows - 1) * GAP +
      parseFloat(box.style.paddingBottom || "0")
    );
  };
  expect(height()).toBe(10 * ROW + 9 * GAP);
  rerender(<Grid items={many(90)} />);
  expect(height()).toBe(30 * ROW + 29 * GAP);
});

test("on a TV, Down past the rows drawn draws the next and moves focus to it", () => {
  window.history.replaceState(null, "", "/?tv");
  startTv();
  try {
    render(<Grid items={many(600)} />);
    const last = Math.max(...drawn());
    // The first title in the last row drawn.
    const from = last - (last % COLUMNS);
    act(() => screen.getByRole("link", { name: `Title ${from}` }).focus());
    for (let n = 1; n <= 5; n++) {
      act(() => void fireEvent.keyDown(document.activeElement ?? document.body, { key: "ArrowDown" }));
      expect(document.activeElement?.textContent).toBe(`Title ${from + n * COLUMNS}`);
    }
    // The window didn't move: what focus is on, and the row after it, stay drawn.
    expect(drawn()).toContain(from + 6 * COLUMNS);
    // Up comes back the way it went.
    act(() => void fireEvent.keyDown(document.activeElement ?? document.body, { key: "ArrowUp" }));
    expect(document.activeElement?.textContent).toBe(`Title ${from + 4 * COLUMNS}`);
  } finally {
    stopTv();
    sessionStorage.clear();
    window.history.replaceState(null, "", "/");
  }
});

test("a controller's Down, held, draws the rows past those drawn and moves focus to them", () => {
  const frames: FrameRequestCallback[] = [];
  vi.spyOn(window, "requestAnimationFrame").mockImplementation((run) => frames.push(run));
  const buttons = Array.from({ length: 17 }, () => ({ pressed: false, value: 0 }));
  const pad = { connected: true, mapping: "standard", buttons, axes: [0, 0, 0, 0] };
  Object.defineProperty(navigator, "getGamepads", { configurable: true, value: () => [pad] });
  let now = 0;
  const frame = (ms: number) => {
    now += ms;
    act(() => frames.splice(0).forEach((run) => run(now)));
  };
  try {
    render(<Grid items={many(600)} />);
    const last = Math.max(...drawn());
    const from = last - (last % COLUMNS);
    act(() => screen.getByRole("link", { name: `Title ${from}` }).focus());
    startGamepad();
    // The D-pad's Down, held: once, then repeating.
    buttons[13] = { pressed: true, value: 1 };
    frame(16);
    expect(document.activeElement?.textContent).toBe(`Title ${from + COLUMNS}`);
    frame(400);
    frame(120);
    frame(120);
    expect(document.activeElement?.textContent).toBe(`Title ${from + 4 * COLUMNS}`);
    expect(drawn()).toContain(from + 5 * COLUMNS);
  } finally {
    stopGamepad();
    stopTv();
    sessionStorage.clear();
    // @ts-expect-error -- the fake, gone again.
    delete navigator.getGamepads;
  }
});

test("a row being dragged stays drawn as the page scrolls away, up to a couple of hundred rows", () => {
  function Dragging() {
    const [keep] = useState("2");
    return (
      <VirtualList className="grid" items={many(1500)} itemKey={String} estimate={ROW} keep={keep}>
        {(i) => <li data-i={i}>Title {i}</li>}
      </VirtualList>
    );
  }
  render(<Dragging />);
  scrollTo(rowTop(60));
  expect(drawn()).toContain(2);
  expect(drawn()).toContain(60);
  // Past that, the list would be drawn whole: it's let go.
  scrollTo(rowTop(3 * 300));
  expect(drawn()).not.toContain(2);
});
