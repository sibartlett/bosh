// The stops follow the server's filtered order, including its sort titles.
// A jump is a starting place in the grid. It doesn't change the filters.
import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent, type RefObject } from "react";
import { useTranslation } from "react-i18next";
import { verticalJumpBar } from "./navigation/library";
import type { components } from "./schema";
import { forward } from "./navigation/direction";
import { Button, Problem } from "./ui";

type Stop = components["schemas"]["LibraryStop"];

export function JumpBar({
  stops,
  alphabet,
  start,
  jump,
  chosen,
}: {
  stops: Stop[];
  alphabet: boolean;
  start: number;
  jump: (value: string) => void;
  chosen?: string;
}) {
  const { t } = useTranslation("library");
  const bar = useRef<HTMLDivElement>(null);
  const [tab, setTab] = useState<string>();
  const [current, setCurrent] = useState<string>();
  // Whether the page has scrolled since the last jump landed.
  const left = useRef(false);
  const available = stops.filter((s) => s.count);
  const entry = available.find((s) => s.value === (tab ?? current))?.value ?? available[0]?.value;
  const visible = available.length > 1;

  useLayoutEffect(() => {
    const el = bar.current;
    if (!el || !alphabet) return;
    const grid = el.closest(".library");
    // Focusing the target and inserting rows above it can both scroll
    // the window. Only follow the top row once those moves have settled.
    let pinned = chosen && !left.current ? window.scrollY : null;
    let settling = true;
    let frame = requestAnimationFrame(() => {
      frame = requestAnimationFrame(() => {
        settling = false;
        pinned = pinned !== null && grid?.querySelector(".jump-target") ? window.scrollY : null;
        mark();
      });
    });
    const mark = () => {
      if (!verticalJumpBar(el)) return setCurrent(undefined);
      if (!settling && pinned !== null && pinned !== window.scrollY) {
        pinned = null;
        left.current = true;
      }
      if (pinned !== null) return setCurrent(chosen);
      const top = document.querySelector("[data-tv=bar]")?.getBoundingClientRect().bottom ?? 0;
      const cell = [...(grid?.querySelectorAll(".poster-grid li") ?? [])].find((li) => {
        const r = li.getBoundingClientRect();
        return r.top + r.height / 2 >= top;
      });
      // The jump's page is still loading: the letter chosen stays.
      if (chosen && !cell) return;
      let index = start + Number(cell?.getAttribute("aria-posinset") ?? 1) - 1;
      const stop = stops.find((s) => (index -= s.count) < 0);
      setCurrent(stop?.value);
    };
    mark();
    window.addEventListener("scroll", mark);
    window.addEventListener("resize", mark);
    return () => {
      cancelAnimationFrame(frame);
      window.removeEventListener("scroll", mark);
      window.removeEventListener("resize", mark);
    };
  }, [alphabet, stops, start, chosen, visible]);
  useLayoutEffect(() => {
    const el = bar.current;
    if (el && !el.contains(document.activeElement) && verticalJumpBar(el))
      el.querySelector("[aria-current]")?.scrollIntoView?.({ block: "nearest" });
  }, [current]);
  if (!visible) return null;
  function move(event: KeyboardEvent<HTMLDivElement>) {
    const el = event.currentTarget;
    const buttons = [...el.querySelectorAll<HTMLButtonElement>("button:enabled")];
    const at = buttons.indexOf(event.target as HTMLButtonElement);
    const vertical = verticalJumpBar(el);
    const key = event.key;
    if (event.altKey || event.ctrlKey || event.metaKey) return;
    let next = at;
    if (key === "Home") next = 0;
    else if (key === "End") next = buttons.length - 1;
    else if (vertical && (key === "ArrowUp" || key === "ArrowDown")) next += key === "ArrowDown" ? 1 : -1;
    else if (!vertical && (key === "ArrowLeft" || key === "ArrowRight")) next += forward(el, key) ? 1 : -1;
    else return;
    // Back from the first of a horizontal bar goes on to the sidebar.
    if (next < 0 && !vertical) return;
    event.preventDefault();
    buttons[next]?.focus();
  }
  return (
    <div
      ref={bar}
      role="group"
      aria-label={t(alphabet ? "letters" : "years")}
      className={alphabet ? "jump-bar jump-alphabet" : "jump-bar"}
      onKeyDown={move}
    >
      {stops.map(({ value, count }) => (
        <button
          key={value}
          type="button"
          disabled={!count}
          tabIndex={entry === value ? 0 : -1}
          aria-current={current === value ? "location" : undefined}
          aria-label={value === "#" ? t("otherTitles") : undefined}
          onFocus={(event) => {
            setTab(value);
            event.currentTarget.scrollIntoView?.({ inline: "nearest", block: "nearest" });
          }}
          onClick={() => {
            left.current = false;
            jump(value);
          }}
        >
          {value}
        </button>
      ))}
    </div>
  );
}

export function Earlier({
  load,
  loading,
  error,
  focus,
}: {
  load: () => void;
  loading: boolean;
  error: Error | null;
  /** Kept as whether the button has focus. */
  focus: RefObject<boolean>;
}) {
  const { t } = useTranslation("library");
  const marker = useRef<HTMLDivElement>(null);
  // Only on the way up: a jump lands beside this, and loading then would
  // push the bar and Sort out of reach.
  const up = useRef(false);
  useEffect(() => {
    const ask = () => {
      if (!up.current || loading || error || !marker.current) return;
      if (marker.current.getBoundingClientRect().bottom < -500) return;
      up.current = false;
      load();
    };
    // Gone up while something else loaded.
    ask();
    let last = window.scrollY;
    const scrolled = () => {
      up.current = window.scrollY < last;
      last = window.scrollY;
      ask();
    };
    // At the page's top already, there's no scroll to hear of.
    const pulled = (going: boolean) => {
      if (!going || window.scrollY > 0) return;
      up.current = true;
      ask();
    };
    const wheeled = (event: WheelEvent) => pulled(event.deltaY < 0 && Math.abs(event.deltaY) > Math.abs(event.deltaX));
    let touch: Touch | undefined;
    const touched = (event: TouchEvent) => (touch = event.touches[0]);
    const dragged = (event: TouchEvent) => {
      const now = event.touches[0];
      if (!touch || !now) return;
      const down = now.clientY - touch.clientY;
      pulled(down > 24 && down > 2 * Math.abs(now.clientX - touch.clientX));
    };
    window.addEventListener("scroll", scrolled, { passive: true });
    window.addEventListener("wheel", wheeled, { passive: true });
    window.addEventListener("touchstart", touched, { passive: true });
    window.addEventListener("touchmove", dragged, { passive: true });
    return () => {
      window.removeEventListener("scroll", scrolled);
      window.removeEventListener("wheel", wheeled);
      window.removeEventListener("touchstart", touched);
      window.removeEventListener("touchmove", dragged);
    };
  }, [load, loading, error]);
  return (
    <div ref={marker} className="library-earlier" data-nav-vertical="">
      {error && <Problem error={error} />}
      <Button
        kind="secondary"
        aria-disabled={loading}
        onFocus={() => (focus.current = true)}
        onBlur={() => (focus.current = false)}
        onClick={() => {
          if (!loading) load();
        }}
      >
        {t("earlier")}
      </Button>
    </div>
  );
}
