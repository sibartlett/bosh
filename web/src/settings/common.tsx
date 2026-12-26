// What Settings' areas share (DESIGN.md#saving-on-its-own,
// #confirming-before-what-cant-be-undone): the one live region that says
// what saved, the quiet "Saved" mark, an area's heading, a section and a
// choice from a list. The look comes from the shared components
// (web/src/ui).
import { useMutation, type UseMutationOptions } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type FocusEvent,
  type ReactNode,
} from "react";
import { Link, useLocation, useNavigate } from "react-router";
import { call, Failure } from "../api";
import { isDropped } from "../askedAs";
import { isRestoring } from "../shell/scrollPlace";
import { cx, Field, Icon } from "../ui";
import guides from "./guides.json";
import { areaLine, areaName, type AreaId } from "./areas";

/** Why what's above it can't be changed here: who changes it, or what outside Settings sets it. */
export function LockedLine({ children }: { children: ReactNode }) {
  return (
    <p className="flex items-start gap-2 text-sm text-muted">
      <Icon name="lock" className="mt-0.5 size-4 flex-none" />
      <span className="min-w-0">{children}</span>
    </p>
  );
}

/** A link among words: underlined, so it doesn't go by its color alone. */
export const TEXT_LINK = "font-semibold text-primary-strong underline underline-offset-3";
/** One in a note, 44px to a finger. */
export const NOTE_LINK = `tap-line ${TEXT_LINK}`;

/** The failure as an `Error`, for the shared `Problem` (the shared components' own). */
export { asError } from "../ui";

/** Says a quiet change in the page's one polite live region. */
const SayContext = createContext<(words: string) => void>(() => {});

/**
 * The live region, and what's inside it can say. A page that says something
 * as it goes on to another gives the words to the address (`said`, in its
 * state): its own region goes with it. Said once, and taken out of the
 * history entry, so Back or a reload doesn't say it again.
 */
export function Announcer({ children }: { children: ReactNode }) {
  const [said, setSaid] = useState("");
  const say = useCallback((words: string) => {
    // Cleared first, so the same words twice are said twice.
    setSaid("");
    requestAnimationFrame(() => setSaid(words));
  }, []);
  const location = useLocation();
  const navigate = useNavigate();
  useEffect(() => {
    const { said: words, ...state } = (location.state ?? {}) as { said?: string };
    if (!words) return;
    say(words);
    void navigate(location, { replace: true, state: Object.keys(state).length > 0 ? state : null });
  }, [location, navigate, say]);
  return (
    <SayContext.Provider value={say}>
      {children}
      <p className="sr-only" role="status" aria-live="polite">
        {said}
      </p>
    </SayContext.Provider>
  );
}

export function useSay() {
  return useContext(SayContext);
}

/**
 * A part's change, saved as it's made, and its "Saved" mark: hidden as a
 * change starts, shown once one is answered and none is on its way.
 * `said` takes the answer (doing whatever else it asks) and gives what the
 * live region reads out.
 */
export function useSaving<Answer, Sent>(
  options: Omit<UseMutationOptions<Answer, Error, Sent>, "onMutate" | "onSuccess"> & {
    said: (answer: Answer, sent: Sent) => string;
  },
) {
  const { said, ...rest } = options;
  const say = useSay();
  const [saved, setSaved] = useState(false);
  const mutation = useMutation({
    ...rest,
    onMutate: () => setSaved(false),
    onSuccess: (answer, sent) => {
      const words = said(answer, sent);
      setSaved(true);
      say(words);
    },
  });
  return { ...mutation, saved: saved && !mutation.isPending && !mutation.error };
}

/** "Saved" (or other words), quietly, beside what saved; the live region reads it out. */
export function SavedMark({ shown, children }: { shown: boolean; children?: ReactNode }) {
  const { t } = useTranslation(["common", "settings"]);
  if (!shown) return null;
  return (
    <span className="inline-flex items-center gap-1 text-sm text-primary-strong" aria-hidden="true">
      <Icon name="check" className="size-4" />
      {children ?? t("settings:saved")}
    </span>
  );
}

/** What the server said about one field, if it failed on it. */
export function fieldError(error: unknown, field: string): string | undefined {
  return error instanceof Failure ? error.fields[field] : undefined;
}

/** Whether a failure is about fields, which say so beside themselves. */
export function aboutFields(error: unknown): boolean {
  return error instanceof Failure && Object.keys(error.fields).length > 0;
}

/** An area's heading and its line, with the way back on phones (or to a list). */
export function AreaHead(props: {
  area: AreaId;
  guide?: keyof typeof guides;
  title?: string;
  back?: { to: string; label: string; state?: unknown };
  line?: ReactNode;
  action?: ReactNode;
}) {
  const { t } = useTranslation(["common", "settings"]);
  const back = props.back ?? { to: "/settings", label: t("settings:title") };
  const line = props.line ?? (props.title ? undefined : areaLine(props.area));
  return (
    <header className="flex flex-col gap-2">
      <Link
        to={back.to}
        state={props.back?.state}
        className={cx(
          "inline-flex min-h-11 items-center gap-1 self-start text-sm font-semibold text-ink-soft no-underline hover:text-ink",
          !props.back && "wide:hidden",
        )}
      >
        <Icon name="left" className="size-5" />
        {back.label}
      </Link>
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex min-w-0 flex-wrap items-center gap-x-4">
          <h1 className="font-display text-heading [overflow-wrap:anywhere]">{props.title ?? areaName(props.area)}</h1>
          <a
            href={`https://bosh.media/docs/${guides[props.guide ?? props.area]}`}
            aria-label={`${t("settings:guide")} ${t("settings:newTab")}`}
            target="_blank"
            rel="noopener noreferrer"
            className="inline-flex min-h-11 items-center gap-1 text-sm font-semibold text-ink-soft no-underline hover:text-ink hover:underline"
          >
            {t("settings:guide")}
            <Icon name="external" className="size-4" />
          </a>
        </div>
        {props.action}
      </div>
      {line && <p className="max-w-[44rem] text-base text-ink-soft">{line}</p>}
    </header>
  );
}

/**
 * Keeps focus in a part whose controls come and go by themselves: when the
 * one that had it is gone, its heading takes it, without scrolling. For
 * `Section`'s `focus`.
 */
export function useHeadingFocus() {
  const heading = useRef<HTMLHeadingElement>(null);
  const last = useRef<Element | null>(null);
  useLayoutEffect(() => {
    const lost = last.current && !last.current.isConnected;
    if (lost && document.activeElement === document.body) heading.current?.focus({ preventScroll: true });
    if (lost) last.current = null;
  });
  return {
    heading,
    onFocus: (event: FocusEvent) => {
      last.current = event.target;
    },
    onBlur: (event: FocusEvent) => {
      // Moved to another control, or left for the page itself (a click on it) while still there: let go.
      // Not for another window, nor a control taken away or disabled (looked at once that's done).
      const el = event.target;
      if (event.relatedTarget) last.current = null;
      else
        setTimeout(() => {
          const left = document.hasFocus() && el.isConnected && !el.matches(":disabled");
          if (left && document.activeElement !== el && last.current === el) last.current = null;
        }, 0);
    },
  };
}

/**
 * Arriving at a part of a page by its address: `show` brings it into view
 * once they've `arrived`, after the page's own scroll to the top. Not where
 * a page drawn afresh by a switch of profile says at the top that a change
 * wasn't saved, nor on the way back to the place they left.
 */
export function useArrived(arrived: boolean, show: () => void) {
  const { key } = useLocation();
  // Known as the page is shown, though what's arrived at may be drawn once it's back there.
  const back = useRef(false);
  useEffect(() => {
    const frame = requestAnimationFrame(() => (back.current = isRestoring()));
    return () => cancelAnimationFrame(frame);
  }, [key]);
  useEffect(() => {
    if (!arrived) return;
    const frame = requestAnimationFrame(() => {
      if (!isDropped() && !back.current) show();
    });
    return () => cancelAnimationFrame(frame);
  }, [arrived, key]);
}

/** Arriving at a section (`/settings/server#quiet-hours`), once it's `drawn`. */
export function useArrivedAt(id: string, drawn: boolean) {
  const { hash } = useLocation();
  useArrived(drawn && hash === `#${id}`, () => document.getElementById(id)?.scrollIntoView?.({ block: "start" }));
}

/** A part of an area: its heading, the "Saved" mark beside it, and what's in it. */
export function Section(props: {
  title: string;
  saved?: boolean;
  badge?: ReactNode;
  children: ReactNode;
  id: string;
  /** Its heading can take focus: from `useHeadingFocus`, or a ref alone where something else puts it there. */
  focus?: Pick<ReturnType<typeof useHeadingFocus>, "heading"> & Partial<ReturnType<typeof useHeadingFocus>>;
}) {
  const { heading, ...kept } = props.focus ?? {};
  return (
    <section
      {...kept}
      aria-labelledby={props.id}
      className="flex max-w-[44rem] flex-col gap-4 border-t border-line pt-6"
    >
      <div className="flex flex-wrap items-center gap-3">
        <h2
          ref={heading}
          id={props.id}
          tabIndex={props.focus ? -1 : undefined}
          className="scroll-mt-24 font-display text-subheading"
        >
          {props.title}
        </h2>
        {props.badge}
        <SavedMark shown={Boolean(props.saved)} />
      </div>
      {props.children}
    </section>
  );
}

/** A choice from a list, saved as it changes. */
export function Choose(props: {
  label: string;
  value: string;
  /** Choices set apart from the rest by a line above them (an `<hr>`, which a
   * browser that doesn't draw it leaves out). */
  leading?: Choice[];
  choices: Choice[];
  onChange: (value: string) => void;
  error?: string;
  hint?: ReactNode;
  disabled?: boolean;
}) {
  const leading = props.leading ?? [];
  const option = (choice: Choice) => (
    <option key={choice.value} value={choice.value}>
      {choice.label}
    </option>
  );
  return (
    <Field label={props.label} error={props.error} hint={props.hint} className="min-w-[14rem] flex-1">
      {(control) => (
        <select
          {...control}
          value={props.value}
          disabled={props.disabled}
          onChange={(event) => props.onChange(event.target.value)}
        >
          {leading.map(option)}
          {leading.length > 0 && props.choices.length > 0 && <hr />}
          {props.choices.map(option)}
        </select>
      )}
    </Field>
  );
}

type Choice = { value: string; label: string };

/** What a page that sent you here said ("Added Movies."), once: kept while
 * the page is open, and taken out of the history entry, so Back or a
 * reload doesn't say it again. */
export function useFlash(): string | null {
  const location = useLocation();
  const navigate = useNavigate();
  const [flash] = useState(() => (location.state as { flash?: string } | null)?.flash ?? null);
  useEffect(() => {
    if ((location.state as { flash?: string } | null)?.flash) {
      navigate(location.pathname + location.search, { replace: true, state: null });
    }
  }, [location, navigate]);
  return flash;
}

/** Why a call failed, as the key the server gives (`details.reason`). */
const reasons = new WeakMap<Failure, string>();

export function reasonOf(error: unknown): string | undefined {
  return error instanceof Failure ? reasons.get(error) : undefined;
}

/** `call`, keeping the reason the server gave for a failure. */
export async function callWithReason<T>(
  request: Promise<{ data?: T; error?: unknown; response: Response }>,
): Promise<T> {
  // Now, as it's sent: `call` notes whether there was a connection.
  const heard = call(request);
  heard.catch(() => undefined);
  const answer = await request.catch(() => null);
  // No answer: `call` says so in its words.
  if (answer === null) return heard;
  try {
    return await call(Promise.resolve(answer));
  } catch (error) {
    const reason = (answer.error as { details?: { reason?: unknown } } | undefined)?.details?.reason;
    if (error instanceof Failure && typeof reason === "string") reasons.set(error, reason);
    throw error;
  }
}

/**
 * Text being edited from a saved value: it follows the saved value while
 * what's typed is that value (or the one being sent), so a change from
 * elsewhere shows; once it differs, what's typed is kept, so an earlier
 * save's answer never wipes what came after.
 */
export function useEdited(saved: string, sending?: string): [string, (text: string) => void] {
  const [text, setText] = useState(saved);
  const typed = useRef(saved);
  const edited = useRef(false);
  const target = useRef(sending ?? saved);
  target.current = sending ?? saved;
  useEffect(() => {
    if (!edited.current) {
      typed.current = saved;
      setText(saved);
    } else if (typed.current.trim() === saved) edited.current = false;
  }, [saved]);
  const edit = useCallback((next: string) => {
    edited.current = next.trim() !== target.current;
    typed.current = next;
    setText(next);
  }, []);
  return [text, edit];
}
