// Dragging a row to a new place in a list (DESIGN.md#reordering-a-list):
// the order it would leave, redrawn as it passes over each row's upper or
// lower half. The list's own Move buttons stay for keys and the remote;
// where the row lands, and when a drag ends, is each list's.
import { useState, type DragEvent } from "react";

/** A row being dragged, by its key, and the order it would leave. */
export interface Dragging {
  key: string;
  order: string[];
  /** Let go over the list: its move is on its way. */
  dropped?: boolean;
}

export function useDragOrder() {
  const [drag, setDrag] = useState<Dragging | null>(null);
  /** Picks up the row `key` of the list in `order`. */
  const start = (event: DragEvent, key: string, order: string[]) => {
    setDrag({ key, order });
    event.dataTransfer.effectAllowed = "move";
    try {
      event.dataTransfer.setData("text/plain", key);
    } catch {
      // A browser that won't carry it still drags.
    }
  };
  /** Over the row `key`: the dragged row goes before it in its upper half, after it in its lower. */
  const over = (event: DragEvent, key: string) => {
    if (!drag) return;
    event.preventDefault();
    if (key === drag.key) return;
    const box = (event.currentTarget as HTMLElement).getBoundingClientRect();
    const before = event.clientY < box.top + box.height / 2;
    const order = drag.order.filter((k) => k !== drag.key);
    order.splice(order.indexOf(key) + (before ? 0 : 1), 0, drag.key);
    if (order.join() !== drag.order.join()) setDrag({ ...drag, order });
  };
  return { drag, setDrag, start, over };
}

/** `rows` in the order a drag would leave them, or as they are. */
export function inDragOrder<T>(rows: T[], drag: Dragging | null, keyOf: (row: T) => string): T[] {
  if (!drag) return rows;
  const byKey = new Map(rows.map((row) => [keyOf(row), row]));
  return drag.order.map((key) => byKey.get(key)).filter((row): row is T => row !== undefined);
}
