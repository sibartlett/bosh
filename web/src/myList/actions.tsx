// A work's My List and rating actions (DESIGN.md#hero-and-banner): quiet
// buttons after Play, before More. My List says whether the work is in the
// list (`aria-pressed`); the rating is one star and its number ("★ 4½"),
// or an outlined star and "Rate", and opens the five stars, a slider for
// keys, a remote and a controller as much as a pointer.
import { useQueryClient } from "@tanstack/react-query";
import {
  useEffect,
  useRef,
  useState,
  type CSSProperties,
  type KeyboardEvent,
  type MouseEvent,
  type PointerEvent,
} from "react";
import { useTranslation } from "react-i18next";
import type { WorkDetail } from "../api";
import { begunFor, movedOnFrom, noteIfMovedOn, profileNow, savedBeforeSwitching } from "../askedAs";
import { Icon, MenuButton, Unseen } from "../ui";
import {
  followedByList,
  patchWork,
  refreshList,
  refreshRating,
  setListed,
  setRating,
  starShort,
  starWords,
} from "./myList";
import "./myList.css";

/** `change`, which a switch of profile made here waits for (`savedBeforeSwitching`), and isn't made if it's refused. */
function holdSwitch<T extends { refused: Error | null }>(change: Promise<T>, left: () => boolean): Promise<T> {
  const saved = change.then(({ refused }) => {
    if (refused) throw refused;
  });
  savedBeforeSwitching(saved, left).catch(() => undefined);
  return change;
}

/** My List, for a work at the top of its tree: added, or not. */
export function ListButton({
  work,
  onProblem,
  onFollow,
}: {
  work: WorkDetail;
  onProblem: (message: string) => void;
  /**
   * For a show: called at a press, for what says that it's followed with the
   * list, or no longer is. That's read later, so a newer message can stand.
   */
  onFollow?: () => (message: string) => void;
}) {
  const { t } = useTranslation("myList");
  const client = useQueryClient();
  const latest = useRef(onProblem);
  latest.current = onProblem;
  // Whether the show was followed as the first of these presses was made.
  const followed = useRef<boolean | null | undefined>(undefined);
  const tell = useRef<((message: string) => void) | undefined>(undefined);
  const presses = useRef(0);
  // One change on its way at a time; a press meanwhile waits, and only the
  // newest waiting is sent, so the last pressed is the one kept. What was
  // last pressed shows while they're on their way, whatever a read of the
  // work in the meantime says.
  const busy = useRef(false);
  const waiting = useRef<boolean | null>(null);
  const chosen = useRef<boolean | null>(null);
  const listed = chosen.current ?? work.in_my_list;
  /**
   * Writes `to`, the server holding `held`; then the newest waiting, if it
   * differs from what it holds. What it holds then, and why the last was
   * refused, if it was. All for `whose` press it was: never sent as the next
   * profile's, who has nothing here to put right either.
   */
  const write = async (to: boolean, held: boolean, whose: string | null) => {
    let holds = held;
    let refused: Error | null = null;
    for (let next: boolean | null = to; next !== null && next !== holds;) {
      // A read on its way would put back what was there.
      await client.cancelQueries({ queryKey: ["work", work.id] });
      const sending: boolean = next;
      try {
        holds = (await begunFor(whose, () => setListed(work.id, sending))).listed;
        refused = null;
      } catch (error) {
        if (movedOnFrom(whose)) {
          if (waiting.current !== null && waiting.current !== sending) noteIfMovedOn(whose);
          break;
        }
        refused = error as Error;
        latest.current(refused.message);
      }
      next = waiting.current;
      waiting.current = null;
    }
    busy.current = false;
    waiting.current = chosen.current = null;
    return { holds, refused };
  };
  const send = async (to: boolean, held: boolean) => {
    const whose = profileNow();
    busy.current = true;
    const { holds } = await holdSwitch(write(to, held, whose), () => waiting.current !== null);
    if (movedOnFrom(whose)) return;
    patchWork(client, work.id, { in_my_list: holds });
    void refreshList(client, work.id, holds);
    if (!tell.current || followed.current == null) return;
    // The newest press speaks for them all.
    const press = presses.current;
    const said = await followedByList(client, work.id, followed.current);
    if (said && press === presses.current) tell.current(said);
  };
  const press = () => {
    const to = !listed;
    chosen.current = to;
    tell.current = onFollow?.();
    presses.current += 1;
    patchWork(client, work.id, { in_my_list: to });
    if (busy.current) waiting.current = to;
    else {
      followed.current = work.following;
      void send(to, listed);
    }
  };
  return (
    <button
      type="button"
      className="sheet-secondary list-button"
      aria-pressed={listed}
      title={listed ? t("removeFrom", { title: work.title }) : t("addTo", { title: work.title })}
      onClick={press}
    >
      <Icon name={listed ? "check" : "plus"} />
      {listed ? t("inList") : t("add")}
    </button>
  );
}

/** The stars a rating fills: each star's share, 0, 50 or 100. */
function fills(rating: number): number[] {
  return [0, 1, 2, 3, 4].map((star) => Math.max(0, Math.min(2, rating - star * 2)) * 50);
}

/**
 * The rating a press at `x` on star `star` gives: its left half one point,
 * its right half two (the other way round right to left).
 */
function pointAt(star: HTMLElement, index: number, x: number): number {
  const box = star.getBoundingClientRect();
  const rtl = getComputedStyle(star).direction === "rtl";
  const first = rtl ? x > box.left + box.width / 2 : x < box.left + box.width / 2;
  return index * 2 + (first ? 1 : 2);
}

/**
 * Writes ratings one after another, the latest last: a rating chosen
 * while another is on its way waits for it, and only the newest of those
 * waiting is sent.
 */
function useWriter(work: string, onProblem: (message: string) => void) {
  const client = useQueryClient();
  const busy = useRef(false);
  // The latest chosen while writes are on their way, which a read of the
  // work in the meantime mustn't step back from.
  const chosen = useRef<number | null | undefined>(undefined);
  const waiting = useRef<{ rating: number | null } | null>(null);
  const latest = useRef(onProblem);
  latest.current = onProblem;
  /** All for `whose` choice it was, as `ListButton`'s are. */
  const send = async (rating: number | null, whose: string | null) => {
    let refused: Error | null = null;
    for (let next: { rating: number | null } | null = { rating }; next;) {
      const sending = next;
      try {
        await begunFor(whose, () => setRating(work, sending.rating));
        refused = null;
      } catch (error) {
        if (movedOnFrom(whose)) {
          if (waiting.current && waiting.current.rating !== sending.rating) noteIfMovedOn(whose);
          busy.current = false;
          waiting.current = null;
          chosen.current = undefined;
          return { refused };
        }
        refused = error as Error;
        latest.current(refused.message);
      }
      next = waiting.current;
      waiting.current = null;
      if (next) patchWork(client, work, { rating: next.rating });
    }
    busy.current = false;
    // A read in the meantime may have left an earlier rating: the last
    // chosen, kept, stands until the work is read again.
    if (!refused) patchWork(client, work, { rating: chosen.current ?? null });
    chosen.current = undefined;
    void refreshRating(client, work);
    return { refused };
  };
  const write = (rating: number | null) => {
    chosen.current = rating;
    patchWork(client, work, { rating });
    if (busy.current) waiting.current = { rating };
    else {
      busy.current = true;
      void holdSwitch(send(rating, profileNow()), () => waiting.current !== null);
    }
  };
  /** The rating last chosen, while it's being written; else none. */
  const pending = () => chosen.current;
  return { write, pending };
}

/** Writes a work's rating; what's been chosen shows at once. */
export const useRatingWriter = useWriter;

/**
 * The five stars, a slider for keys, a remote and a controller as much as
 * a pointer; then the rating in words and Clear. Choosing a star, or
 * Enter, calls `onChosen`.
 */
export function RatingStars({
  rating,
  rate,
  onChosen,
  autoFocus = false,
}: {
  rating: number;
  rate: (to: number) => void;
  onChosen: () => void;
  autoFocus?: boolean;
}) {
  const { t } = useTranslation("myList");
  const stars = useRef<HTMLDivElement>(null);
  const [hover, setHover] = useState<number | null>(null);
  // The stars take focus as they open: Left and Right move at once.
  useEffect(() => {
    if (autoFocus) stars.current?.focus();
  }, [autoFocus]);
  const keys = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key === "Enter") {
      event.preventDefault();
      setHover(null);
      onChosen();
      return;
    }
    const rtl = getComputedStyle(event.currentTarget).direction === "rtl";
    const step: Record<string, number> = {
      ArrowRight: rtl ? -1 : 1,
      ArrowUp: 1,
      ArrowLeft: rtl ? 1 : -1,
      ArrowDown: -1,
    };
    let to: number | null = null;
    if (event.key in step) to = Math.max(0, Math.min(10, rating + (step[event.key] ?? 0)));
    else if (["Home", "0", "Delete", "Backspace"].includes(event.key)) to = 0;
    else if (event.key === "End") to = 10;
    else if (/^[1-5]$/.test(event.key)) to = Number(event.key) * 2;
    if (to === null) return;
    event.preventDefault();
    setHover(null);
    if (to !== rating) rate(to);
  };
  const hovered = (event: PointerEvent<HTMLDivElement>) => {
    const star = (event.target as HTMLElement).closest<HTMLElement>(".star");
    const index = star ? [...(stars.current?.querySelectorAll(".star") ?? [])].indexOf(star) : -1;
    setHover(star && index >= 0 ? pointAt(star, index, event.clientX) : null);
  };
  const pressed = (event: MouseEvent<HTMLDivElement>) => {
    const star = (event.target as HTMLElement).closest<HTMLElement>(".star");
    const index = star ? [...(stars.current?.querySelectorAll(".star") ?? [])].indexOf(star) : -1;
    if (!star || index < 0) return;
    const to = pointAt(star, index, event.clientX);
    // Clicking the rating it has clears it.
    rate(to === rating ? 0 : to);
    setHover(null);
    onChosen();
  };
  const shown = hover ?? rating;
  return (
    <>
      <div
        ref={stars}
        className={["my-stars", hover !== null && "is-hover"].filter(Boolean).join(" ")}
        role="slider"
        tabIndex={0}
        data-autofocus={autoFocus || undefined}
        aria-label={t("rating.name")}
        aria-valuemin={0}
        aria-valuemax={10}
        aria-valuenow={rating}
        aria-valuetext={starWords(rating)}
        onKeyDown={keys}
        onPointerMove={hovered}
        onPointerLeave={() => setHover(null)}
        onClick={pressed}
      >
        {fills(shown).map((fill, star) => (
          <span key={star} className="star" style={{ "--f": fill } as CSSProperties}>
            <Icon name="star" />
            <span className="star-fill">
              <Icon name="star" />
            </span>
          </span>
        ))}
      </div>
      <p className="rate-value" aria-hidden="true">
        {shown ? starWords(shown) : t("rating.notRatedYet")}
      </p>
      {rating > 0 && (
        <button
          type="button"
          onClick={() => {
            rate(0);
            stars.current?.focus();
          }}
        >
          <Icon name="close" />
          <span>{t("rating.clear")}</span>
        </button>
      )}
    </>
  );
}

/** The profile's own rating of a work, and its menu of five stars. */
export function RatingButton({ work, onProblem }: { work: WorkDetail; onProblem: (message: string) => void }) {
  const { t } = useTranslation("myList");
  const [open, setOpen] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const writer = useWriter(work.id, onProblem);
  const pending = writer.pending();
  const rating = (pending === undefined ? work.rating : pending) ?? 0;
  const rate = (to: number) => writer.write(to > 0 ? to : null);
  const close = () => {
    setOpen(false);
    trigger.current?.focus();
  };
  return (
    <div className="more-group rate-group">
      <MenuButton
        open={open}
        onOpenChange={setOpen}
        trigger={trigger}
        buttonClassName={["sheet-secondary rate-chip", rating && "is-rated"].filter(Boolean).join(" ")}
        buttonTitle={t("rating.name")}
        button={
          <>
            <Icon name="star" />
            {rating ? <b>{starShort(rating)}</b> : t("rating.rate")}
            <Unseen>{t("rating.chip", { value: starWords(rating) })}</Unseen>
          </>
        }
        label={t("rating.for", { title: work.title })}
        title={t("rating.name")}
        menuClassName="more-menu rate-menu"
      >
        <p className="menu-head">{t("rating.name")}</p>
        <RatingStars rating={rating} rate={rate} onChosen={close} autoFocus={open} />
      </MenuButton>
    </div>
  );
}
