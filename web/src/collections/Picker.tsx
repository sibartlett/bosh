// What Add to a playlist (PlaylistPicker.tsx) and Add to a collection
// (WorkItems.tsx) share (DESIGN.md#adding-to-a-playlist): a menu headed
// with what it adds and the title, a checkbox row for each list, ticked
// where the title is in it already, and a foot saying what a tick did.
import { useRef, useState, type ReactNode, type RefObject } from "react";
import { cx, Menu } from "../ui";

/**
 * A picker's ticks: what was ticked here, while the server catches up, one
 * change at a time for each list, undone if it's refused. `change` makes
 * one and says what it did; `settle` asks the server again after each, and
 * its answer is then shown in place of the tick. An answer that didn't come
 * leaves the tick until one does.
 */
export function useTicks<T extends { id: string }>(options: {
  held: (item: T) => boolean;
  /** When the server's answer `held` goes by was read (its query's `dataUpdatedAt`). */
  readAt: number;
  change: (item: T, to: boolean) => Promise<string>;
  settle: () => Promise<unknown>;
}) {
  /** Each tick, and once its change is done, the reading of the server's answer it holds over. */
  const [ticked, setTicked] = useState<Record<string, { to: boolean; over?: number }>>({});
  const [said, setSaid] = useState("");
  const busy = useRef(new Set<string>());
  const readAt = useRef(options.readAt);
  readAt.current = options.readAt;
  const isIn = (item: T) => {
    const tick = ticked[item.id];
    return tick && (tick.over ?? options.readAt) === options.readAt ? tick.to : options.held(item);
  };
  const toggle = async (item: T) => {
    if (busy.current.has(item.id)) return;
    busy.current.add(item.id);
    let to = !isIn(item);
    setTicked((was) => ({ ...was, [item.id]: { to } }));
    try {
      setSaid(await options.change(item, to));
    } catch (error) {
      to = !to;
      setTicked((was) => ({ ...was, [item.id]: { to } }));
      setSaid((error as Error).message);
    } finally {
      busy.current.delete(item.id);
      const over = readAt.current;
      await options.settle();
      // Changed again meanwhile: that one's to settle.
      if (busy.current.has(item.id)) return;
      setTicked((was) => ({ ...was, [item.id]: { to, over } }));
    }
  };
  return { isIn, toggle, said, setSaid };
}

export function PickerMenu(props: {
  /** What it adds to: its menu's title and head. */
  title: string;
  /** The menu's name for screen readers. */
  label: string;
  /** The title it adds. */
  what: string;
  open: boolean;
  onClose: () => void;
  trigger: RefObject<HTMLElement | null>;
  className?: string;
  said: string;
  children: ReactNode;
}) {
  return (
    <Menu
      label={props.label}
      title={props.title}
      open={props.open}
      onClose={props.onClose}
      trigger={props.trigger}
      className={cx("pl-pick", props.className)}
    >
      {/* On phones the sheet's own bar says it. */}
      <p className="menu-head max-wide:hidden">{props.title}</p>
      <p className="pick-what">
        <bdi>{props.what}</bdi>
      </p>
      {props.children}
      <p className="pick-said" role="status">
        {props.said}
      </p>
    </Menu>
  );
}

/** A list in a picker: its checkbox, cover, name and count. */
export function PickRow(props: { checked: boolean; onToggle: () => void; art: ReactNode; name: string; line: string }) {
  return (
    <label className="pick-row">
      <input type="checkbox" checked={props.checked} onChange={props.onToggle} />
      {props.art}
      <span>
        <strong>
          <bdi>{props.name}</bdi>
        </strong>
        <small>{props.line}</small>
      </span>
      <svg className="pick-tick" viewBox="0 0 24 24" aria-hidden="true" focusable="false">
        <path d="M5 12.5l4.5 4.5L19 7.5" />
      </svg>
    </label>
  );
}
