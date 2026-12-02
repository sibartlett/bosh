import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useLayoutEffect } from "react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { startTv, stopTv } from "../shell/tv";
import { LoadMore, type Paged } from "./LoadMore";
import { forgetListSizes, VirtualList } from "./VirtualList";

// A list of one column, each row 100 pixels, laid out as a browser would
// (jsdom lays nothing out); Show more sits under the last row.
const ROW = 100;
let scrollY = 0;
let count = 0;

beforeEach(() => {
  scrollY = 0;
  vi.spyOn(window, "scrollY", "get").mockImplementation(() => scrollY);
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(600);
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    const cell = this.closest<HTMLElement>("[data-i]");
    const more = this.closest(".load-more");
    const i = cell ? Number(cell.dataset.i) : more ? count : -1;
    const top = (i < 0 ? 0 : i * ROW) - scrollY;
    const [width, height] = i < 0 ? [600, 0] : [180, ROW - 10];
    return { top, left: 0, right: width, bottom: top + height, width, height, x: 0, y: top } as DOMRect;
  });
  window.history.replaceState(null, "", "/?tv");
  startTv();
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  forgetListSizes();
  stopTv();
  sessionStorage.clear();
  window.history.replaceState(null, "", "/");
});

const many = (n: number) => Array.from({ length: n }, (_, i) => i);

function List({ items, list, drawn = 0 }: { items: number[]; list: Paged; drawn?: number }) {
  // Show more moves down as the rows above it are drawn.
  useLayoutEffect(() => {
    count = items.length;
  });
  return (
    <main>
      <VirtualList items={items} itemKey={(i) => `${drawn}:${i}`} estimate={ROW}>
        {(i) => (
          <li data-i={i}>
            <a href={`/works/${i}`}>Title {i}</a>
          </li>
        )}
      </VirtualList>
      <LoadMore list={list} />
    </main>
  );
}

const paged = (state: Partial<Paged> = {}): Paged => ({
  hasNextPage: true,
  isFetchingNextPage: false,
  isFetchNextPageError: false,
  error: null,
  fetchNextPage: () => Promise.resolve(),
  ...state,
});

const down = () => act(() => void fireEvent.keyDown(document.activeElement ?? document.body, { key: "ArrowDown" }));

test("on a TV, Down onto Show more keeps focus while the next page loads, then moves into it", () => {
  // Down the list to its end, the window following.
  const { rerender } = render(<List items={many(10)} list={paged()} />);
  act(() => screen.getByRole("link", { name: "Title 9" }).focus());
  down();
  const more = screen.getByRole("button", { name: "Show more" });
  expect(document.activeElement).toBe(more);

  rerender(<List items={many(10)} list={paged({ isFetchingNextPage: true })} />);
  // It's still there and still has focus; pressed again, it asks nothing.
  expect(more.isConnected).toBe(true);
  expect(more.hasAttribute("disabled")).toBe(false);
  expect(more.getAttribute("aria-disabled")).toBe("true");
  expect(more.getAttribute("aria-busy")).toBe("true");
  expect(document.activeElement).toBe(more);

  scrollY = 5 * ROW;
  rerender(<List items={many(20)} list={paged()} />);
  expect(document.activeElement?.textContent).toBe("Title 10");
  down();
  expect(document.activeElement?.textContent).toBe("Title 11");
});

test("on a TV, entries drawn again while the page loads still hand focus on to the first that came", () => {
  // A long list redraws its entries as the window scrolls to Show more:
  // what was there is other elements by the time the page comes.
  const { rerender } = render(<List items={many(10)} list={paged()} />);
  act(() => screen.getByRole("link", { name: "Title 9" }).focus());
  down();
  // Show more in sight, under the last row.
  scrollY = 5 * ROW;
  rerender(<List items={many(10)} list={paged({ isFetchingNextPage: true })} drawn={1} />);
  rerender(<List items={many(20)} list={paged()} drawn={1} />);
  expect(document.activeElement?.textContent).toBe("Title 10");
});

test("Show more scrolled away from while the page loads keeps focus", async () => {
  const { rerender } = render(<List items={many(10)} list={paged()} />);
  act(() => screen.getByRole("link", { name: "Title 9" }).focus());
  down();
  const more = screen.getByRole("button", { name: "Show more" });
  scrollY = 5 * ROW;
  rerender(<List items={many(10)} list={paged({ isFetchingNextPage: true })} />);
  // Back up the list: what's drawn there isn't its end.
  scrollY = 0;
  rerender(<List items={many(10)} list={paged({ isFetchingNextPage: true })} drawn={1} />);
  rerender(<List items={many(20)} list={paged()} drawn={1} />);
  await new Promise((done) => requestAnimationFrame(done));
  expect(document.activeElement).toBe(more);
});

test("on a TV, focus on the last title stays there as the next page comes", () => {
  const { rerender } = render(<List items={many(10)} list={paged()} />);
  act(() => screen.getByRole("link", { name: "Title 9" }).focus());
  rerender(<List items={many(10)} list={paged({ isFetchingNextPage: true })} />);
  rerender(<List items={many(20)} list={paged()} />);
  expect(document.activeElement?.textContent).toBe("Title 9");
  down();
  expect(document.activeElement?.textContent).toBe("Title 10");
});

test("on a TV, the last page coming moves focus from Show more, gone, to its first title", () => {
  const { rerender } = render(<List items={many(10)} list={paged()} />);
  act(() => screen.getByRole("link", { name: "Title 9" }).focus());
  down();
  rerender(<List items={many(10)} list={paged({ isFetchingNextPage: true })} />);
  rerender(<List items={many(15)} list={paged({ hasNextPage: false })} />);
  expect(screen.queryByRole("button", { name: "Show more" })).toBeNull();
  expect(document.activeElement?.textContent).toBe("Title 10");
});

test("on a TV, a last page with nothing new gives focus back to the last title", async () => {
  const { rerender } = render(<List items={many(10)} list={paged()} />);
  act(() => screen.getByRole("link", { name: "Title 9" }).focus());
  down();
  rerender(<List items={many(10)} list={paged({ isFetchingNextPage: true })} />);
  rerender(<List items={many(10)} list={paged({ hasNextPage: false })} />);
  await vi.waitFor(() => expect(document.activeElement?.textContent).toBe("Title 9"));
});

test("Show more left before the page comes leaves focus where it went", async () => {
  const { rerender } = render(<List items={many(10)} list={paged()} />);
  const more = screen.getByRole("button", { name: "Show more" });
  act(() => more.focus());
  rerender(<List items={many(10)} list={paged({ isFetchingNextPage: true })} />);
  await act(async () => more.blur());
  rerender(<List items={many(20)} list={paged()} />);
  await new Promise((done) => requestAnimationFrame(done));
  expect(document.activeElement).toBe(document.body);
});

test("a page that fails leaves focus on Show more", () => {
  const error = new Error("The server didn't answer.");
  const { rerender } = render(<List items={many(10)} list={paged()} />);
  const more = screen.getByRole("button", { name: "Show more" });
  act(() => more.focus());
  rerender(<List items={many(10)} list={paged({ isFetchingNextPage: true })} />);
  rerender(<List items={many(10)} list={paged({ isFetchNextPageError: true, error })} />);
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Show more" }));
});
