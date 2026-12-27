// A long list drawn only near the window (specs/web.md#lists): a grid's
// rows, or a list's entries, are laid out as the page scrolls, so a
// library of thousands scrolls as one of a few dozen. What's loaded is the
// list's whole height: the scrollbar grows as pages come, as paging after
// a cursor can't jump ahead. The list keeps its own markup and styles: a
// grid's columns are its stylesheet's, read from the page.
import { defaultRangeExtractor, useWindowVirtualizer, type Range, type VirtualItem } from "@tanstack/react-virtual";
import {
  Fragment,
  memo,
  useCallback,
  useLayoutEffect,
  useRef,
  useState,
  type FocusEvent,
  type HTMLAttributes,
  type ReactElement,
} from "react";

/** How far past the window rows are drawn. */
const OVERSCAN = 3;

/** How many rows away the entry with focus stays drawn, so focus isn't lost while it's near. */
const KEEP_NEAR = 40;

/** How many rows away a row being dragged stays drawn: past that, the list would be drawn whole. */
const KEEP_DRAGGED = 200;

/** What each list's rows last measured, by its place and columns: a list come back to starts at its height. */
const sizes = new Map<string, VirtualItem[]>();
/** How many lists' heights are kept: the most recent. */
const SIZES_KEPT = 50;

/** Forgets what lists measured: for tests. */
export function forgetListSizes() {
  sizes.clear();
}

/** A place in a list: an item, and how far below the window's top it starts. */
export interface ListAnchor {
  place: string;
  key: string;
  offset: number;
}

interface Handle {
  anchor: () => ListAnchor | null;
  scrollFor: (key: string, offset: number) => number | null;
}

/** The lists shown, by place. */
const handles = new Map<string, Handle>();

/**
 * Where the page is in the lists shown: the item with focus if it's in
 * sight, else the first in sight, in the list that has one.
 */
export function listAnchor(): ListAnchor | null {
  for (const handle of handles.values()) {
    const anchor = handle.anchor();
    if (anchor) return anchor;
  }
  return null;
}

/**
 * Where the page scrolls to for an anchor's item to be where it was: in
 * its list, else another shown with it (the list sorted otherwise); null
 * while it isn't there.
 */
export function scrollForAnchor({ place, key, offset }: ListAnchor): number | null {
  const own = handles.get(place)?.scrollFor(key, offset);
  if (own != null) return own;
  for (const [other, handle] of handles) {
    const y = other === place ? null : handle.scrollFor(key, offset);
    if (y != null) return y;
  }
  return null;
}

/** How many columns a grid lays out: its tracks as the page resolved them; a list's one. */
function columnsOf(style: CSSStyleDeclaration): number {
  if (!style.display.includes("grid")) return 1;
  const tracks = style.gridTemplateColumns.split(/\s+/).filter((track) => /^[\d.]+px$/.test(track));
  return Math.max(tracks.length, 1);
}

/** A cell's height with its margins (`zoom` times its stylesheet's): how much of the list it takes. */
function heightOf(el: Element, zoom: number): number {
  const style = getComputedStyle(el);
  const margins = (parseFloat(style.marginTop) || 0) + (parseFloat(style.marginBottom) || 0);
  return el.getBoundingClientRect().height + margins * zoom;
}

/** A row's first cell: cells carry their row. */
function rowStart(el: Element): Element {
  const row = el.getAttribute("data-index");
  let first = el;
  while (first.previousElementSibling?.getAttribute("data-index") === row) first = first.previousElementSibling;
  return first;
}

/**
 * Lengths are the page's, as it scrolls and as boxes measure: a stylesheet's
 * gaps and paddings, and those written back, are times the zoom a TV's
 * layout sets (shell/tv.css).
 */
interface Layout {
  columns: number;
  zoom: number;
  gap: number;
  /** Where the list starts on the page. */
  top: number;
  paddingStart: number;
  paddingEnd: number;
  width: number;
}

export interface VirtualListProps<T> extends Omit<HTMLAttributes<HTMLElement>, "children"> {
  items: T[];
  itemKey: (item: T) => string;
  /** Current zero-based index by item key, when the caller has one. */
  positions?: ReadonlyMap<string, number>;
  /** One element for each item: the list's cell. */
  children: (item: T, index: number) => ReactElement;
  /** Skip unchanged cells on focus and scroll. Leave off for content that reads the clock, such as day headings. */
  reuseCells?: boolean;
  /** The list's element. */
  as?: "ul" | "ol" | "div";
  /** A row's height before it's measured, in pixels. */
  estimate: number;
  /** Which list this is, so its rows' heights are kept for coming back to it. */
  place?: string;
  /** An item that stays drawn wherever the page scrolls: one being dragged. */
  keep?: string | null;
}

// Focus and scrolling move the window. Only draw a cell again if its
// item, position or the caller's way of drawing it changed.
function Cell<T>({ item, index, draw }: { item: T; index: number; draw: VirtualListProps<T>["children"] }) {
  return draw(item, index);
}

const MemoCell = memo(Cell) as typeof Cell;

/** A list or grid whose cells are drawn only near the window. */
export function VirtualList<T>({
  items,
  itemKey,
  positions,
  children,
  reuseCells,
  as: List = "ul",
  estimate,
  place,
  keep,
  onFocus,
  onBlur,
  ...attributes
}: VirtualListProps<T>) {
  const outer = useRef<HTMLDivElement>(null);
  const list = useRef<HTMLElement | null>(null);
  const [layout, setLayout] = useState<Layout | null>(null);
  const [focused, setFocused] = useState<string | null>(null);
  // A list with no width has nothing to be laid out against (a page
  // that isn't drawn): all of it is there.
  const on = layout !== null && layout.width > 0;
  const columns = layout?.columns ?? 1;
  const rows = Math.ceil(items.length / columns);
  const zoom = layout?.zoom ?? 1;
  const sizeKey = layout && place ? `${place}|${columns}|${zoom}` : null;

  // Reads where the list is and how its stylesheet lays it out; again
  // when it or the page around it changes size.
  const read = useCallback(() => {
    const box = outer.current;
    const el = list.current;
    if (!box || !el) return;
    const style = getComputedStyle(el);
    const rect = box.getBoundingClientRect();
    // offsetWidth is whole pixels: a ratio a hair from 1 is none.
    const width = parseFloat(getComputedStyle(box).width);
    const ratio = width > 0 && rect.width > 0 ? rect.width / width : 1;
    const zoom = Math.abs(ratio - 1) < 0.001 ? 1 : ratio;
    const next: Layout = {
      columns: columnsOf(style),
      zoom,
      gap: (parseFloat(style.rowGap) || 0) * zoom,
      top: rect.top + window.scrollY,
      paddingStart: ((parseFloat(style.paddingTop) || 0) + (parseFloat(style.borderTopWidth) || 0)) * zoom,
      paddingEnd: ((parseFloat(style.paddingBottom) || 0) + (parseFloat(style.borderBottomWidth) || 0)) * zoom,
      width: el.clientWidth,
    };
    // Nothing laid out to read yet.
    if (!Object.values(next).every(Number.isFinite)) return;
    setLayout((was) =>
      was &&
      was.columns === next.columns &&
      Math.abs(was.zoom - next.zoom) < 0.001 &&
      was.gap === next.gap &&
      Math.abs(was.top - next.top) < 1 &&
      was.paddingStart === next.paddingStart &&
      was.paddingEnd === next.paddingEnd &&
      Math.abs(was.width - next.width) < 1
        ? was
        : next,
    );
  }, []);
  useLayoutEffect(read);
  useLayoutEffect(() => {
    if (typeof ResizeObserver === "undefined") return;
    const watch = new ResizeObserver(() => read());
    if (list.current) watch.observe(list.current);
    // What's above the list moving it down or up.
    watch.observe(document.documentElement);
    return () => watch.disconnect();
  }, [read]);

  const indexOf = (key: string) =>
    positions ? (positions.get(key) ?? -1) : items.findIndex((item) => itemKey(item) === key);
  const focusRow = focused ? indexOf(focused) : -1;
  const keepRow = keep ? indexOf(keep) : -1;
  const rangeExtractor = (range: Range) => {
    const drawn = defaultRangeExtractor(range);
    if (drawn.length === 0) return drawn;
    let from = drawn[0] ?? 0;
    let to = drawn[drawn.length - 1] ?? 0;
    // The row with focus, and the ones either side of it, so the arrows
    // and Tab reach the next row before it's scrolled to; and the row
    // being dragged, however far. The rows between are drawn too, as the
    // list is laid out in order.
    const near = (row: number) => row >= from - KEEP_NEAR && row <= to + KEEP_NEAR;
    const held = [
      ...(focusRow >= 0 && near(Math.floor(focusRow / columns)) ? [Math.floor(focusRow / columns)] : []),
      ...(keepRow >= 0 &&
      Math.floor(keepRow / columns) >= from - KEEP_DRAGGED &&
      Math.floor(keepRow / columns) <= to + KEEP_DRAGGED
        ? [Math.floor(keepRow / columns)]
        : []),
    ];
    for (const row of held) {
      from = Math.min(from, row - 1);
      to = Math.max(to, row + 1);
    }
    from = Math.max(from, 0);
    to = Math.min(to, range.count - 1);
    return Array.from({ length: to - from + 1 }, (_, i) => from + i);
  };

  const getItemKey = useCallback((row: number) => `${columns}:${row}`, [columns]);
  const kept = sizeKey ? sizes.get(sizeKey) : undefined;
  // Rows not yet measured are taken to be as tall as those that were:
  // those measured last time, then those measured since.
  const typical = kept?.length ? kept.reduce((sum, row) => sum + row.size, 0) / kept.length : estimate * zoom;
  const measured = useRef({ sum: 0, count: 0, layout: "" });
  // Measured in another layout, rows are as tall as another's.
  const layoutKey = `${columns}|${zoom}`;
  if (measured.current.layout !== layoutKey) measured.current = { sum: 0, count: 0, layout: layoutKey };
  const virtualizer = useWindowVirtualizer({
    count: rows,
    enabled: on,
    estimateSize: () => (measured.current.count ? measured.current.sum / measured.current.count : typical),
    overscan: OVERSCAN,
    gap: layout?.gap ?? 0,
    scrollMargin: layout?.top ?? 0,
    paddingStart: layout?.paddingStart ?? 0,
    paddingEnd: layout?.paddingEnd ?? 0,
    initialMeasurementsCache: kept,
    getItemKey,
    rangeExtractor,
    // A row is as tall as its tallest cell.
    measureElement: (el) => {
      let height = 0;
      let cell: Element | null = rowStart(el);
      for (let i = 0; i < columns && cell; i++, cell = cell.nextElementSibling)
        height = Math.max(height, heightOf(cell, zoom));
      if (height > 0) {
        measured.current.sum += height;
        measured.current.count++;
      }
      return Math.round(height);
    },
  });

  // Each cell carries its row; a row's first cell is measured for it and
  // watched for its changes. In a list, each says where it is in the whole
  // of what's loaded, as only some are there.
  const offset = on ? (virtualizer.getVirtualItems()[0]?.index ?? 0) * columns : 0;
  useLayoutEffect(() => {
    const el = list.current;
    if (!el) return;
    if (!on) {
      // Drawn whole now: what the cells said of where they were is gone.
      if (numbered.current)
        for (const cell of el.children)
          for (const name of ["data-index", "aria-posinset", "aria-setsize"]) cell.removeAttribute(name);
      numbered.current = false;
      return;
    }
    numbered.current = true;
    const listed = List !== "div";
    [...el.children].forEach((cell, i) => {
      const index = offset + i;
      cell.setAttribute("data-index", String(Math.floor(index / columns)));
      if (listed) {
        cell.setAttribute("aria-posinset", String(index + 1));
        cell.setAttribute("aria-setsize", String(items.length));
      }
      if (index % columns === 0) virtualizer.measureElement(cell as HTMLElement);
    });
  });
  // What the rows measured, for the next time the list is shown.
  const numbered = useRef(false);
  const keepSizes = useRef<() => void>(() => undefined);
  keepSizes.current = () => {
    // Not laid out, it's measured nothing to keep.
    const snapshot = on ? virtualizer.takeSnapshot() : [];
    if (!sizeKey || snapshot.length === 0) return;
    sizes.delete(sizeKey);
    sizes.set(sizeKey, snapshot);
    for (const old of sizes.keys()) {
      if (sizes.size <= SIZES_KEPT) break;
      sizes.delete(old);
    }
  };
  useLayoutEffect(() => () => keepSizes.current(), []);

  const drawn = on ? virtualizer.getVirtualItems() : [];
  const first = drawn[0];
  const last = drawn[drawn.length - 1];
  const margin = layout?.top ?? 0;
  const before = first ? first.start - margin - (layout?.paddingStart ?? 0) : 0;
  const after = last ? Math.max(virtualizer.getTotalSize() - (last.end - margin) - (layout?.paddingEnd ?? 0), 0) : 0;
  // Before it's laid out, the first rows a window could hold.
  const cells = on
    ? first && last
      ? items.slice(first.index * columns, (last.index + 1) * columns)
      : []
    : layout
      ? items
      : items.slice(0, columns * Math.ceil((globalThis.innerHeight || 1000) / Math.max(estimate, 1)));

  // Coming back to a place in it (shell/scrollPlace.ts): what's in sight,
  // and where an item is.
  const now = useRef({ indexOf, cells, itemKey, columns, on, virtualizer });
  now.current = { indexOf, cells, itemKey, columns, on, virtualizer };
  useLayoutEffect(() => {
    if (!place) return;
    const handle: Handle = {
      anchor: () => {
        const { cells, itemKey, on } = now.current;
        const el = list.current;
        if (!on || !el) return null;
        const children = [...el.children];
        const inSight = (cell: Element) => {
          const r = cell.getBoundingClientRect();
          return r.bottom > 0 && r.top < window.innerHeight;
        };
        const active = document.activeElement;
        const focusedCell = children.find((cell) => cell.contains(active) && inSight(cell));
        const cell = focusedCell ?? children.find(inSight);
        const item = cell ? cells[children.indexOf(cell)] : undefined;
        if (!cell || item === undefined) return null;
        return { place, key: itemKey(item), offset: Math.round(cell.getBoundingClientRect().top) };
      },
      scrollFor: (key, offset) => {
        const { indexOf, columns, on, virtualizer } = now.current;
        if (!on) return null;
        const index = indexOf(key);
        if (index < 0) return null;
        // Brings the rows' places up to date first.
        virtualizer.getVirtualItems();
        const row = virtualizer.measurementsCache[Math.floor(index / columns)];
        return row ? row.start - offset : null;
      },
    };
    handles.set(place, handle);
    return () => {
      if (handles.get(place) === handle) handles.delete(place);
    };
  }, [place]);

  const cellOf = (target: EventTarget | null) => {
    const el = list.current;
    let node = target instanceof Element ? target : null;
    while (node && node.parentElement !== el) node = node.parentElement;
    return node && el ? [...el.children].indexOf(node) : -1;
  };

  return (
    <div ref={outer} style={before || after ? { paddingTop: before / zoom, paddingBottom: after / zoom } : undefined}>
      <List
        {...attributes}
        ref={(el: HTMLElement | null) => {
          list.current = el;
        }}
        onFocus={(event: FocusEvent<HTMLElement>) => {
          const at = cellOf(event.target);
          const item = at >= 0 ? cells[at] : undefined;
          if (item !== undefined) setFocused(itemKey(item));
          onFocus?.(event);
        }}
        onBlur={(event: FocusEvent<HTMLElement>) => {
          if (event.relatedTarget instanceof Node) {
            if (!list.current?.contains(event.relatedTarget)) setFocused(null);
          } else
            // To nothing: let go unless it's still in the list (the window lost focus).
            queueMicrotask(() => {
              if (!list.current?.contains(document.activeElement)) setFocused(null);
            });
          onBlur?.(event);
        }}
      >
        {cells.map((item, i) =>
          reuseCells ? (
            <MemoCell key={itemKey(item)} item={item} index={offset + i} draw={children} />
          ) : (
            <Fragment key={itemKey(item)}>{children(item, offset + i)}</Fragment>
          ),
        )}
      </List>
    </div>
  );
}
