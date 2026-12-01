// What Settings' areas share (DESIGN.md#saving-on-its-own,
// #confirming-before-what-cant-be-undone): the one live region that says
// what saved, the quiet "Saved" mark, an area's heading, a section, a
// choice from a list, and the question before what can't be undone. The
// look comes from the shared components (web/src/ui).
import { useTranslation } from "react-i18next";
import { createContext, useCallback, useContext, useEffect, useRef, useState, type ReactNode } from "react";
import { Link, useLocation, useNavigate } from "react-router";
import { call, Failure } from "../api";
import { Button, cx, Dialog, Field, Icon, LaterBox, Problem } from "../ui";
import { t } from "../i18n";
import { areaLine, areaName, type AreaId } from "./areas";

/** Says a quiet change in the page's one polite live region. */
const SayContext = createContext<(words: string) => void>(() => {});

/** The live region, and what's inside it can say. */
export function Announcer({ children }: { children: ReactNode }) {
  const [said, setSaid] = useState("");
  const say = useCallback((words: string) => {
    // Cleared first, so the same words twice are said twice.
    setSaid("");
    requestAnimationFrame(() => setSaid(words));
  }, []);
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

/** "Saved", quietly, beside what saved; the live region reads it out. */
export function SavedMark({ shown }: { shown: boolean }) {
  const { t } = useTranslation(["common", "settings"]);
  if (!shown) return null;
  return (
    <span className="inline-flex items-center gap-1 text-sm text-primary-strong" aria-hidden="true">
      <Icon name="check" className="size-4" />
      {t("settings:saved")}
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

/** The failure as an `Error`, for the shared `Problem`. */
export function asError(error: unknown): Error {
  return error instanceof Error ? error : new Error(t("settings:wentWrong"));
}

/** An area's heading and its line, with the way back on phones (or to a list). */
export function AreaHead(props: {
  area: AreaId;
  title?: string;
  back?: { to: string; label: string };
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
        className={cx(
          "inline-flex min-h-11 items-center gap-1 self-start text-sm font-semibold text-ink-soft no-underline hover:text-ink",
          !props.back && "wide:hidden",
        )}
      >
        <Icon name="left" className="size-5" />
        {back.label}
      </Link>
      <div className="flex flex-wrap items-center justify-between gap-3">
        <h1 className="font-display text-heading">{props.title ?? areaName(props.area)}</h1>
        {props.action}
      </div>
      {line && <p className="max-w-[44rem] text-base text-ink-soft">{line}</p>}
    </header>
  );
}

/** What an area doesn't hold yet, that a later version brings. */
export function LaterNote({ children }: { children: ReactNode }) {
  return <LaterBox width="max-w-[44rem]">{children}</LaterBox>;
}

/** A part of an area: its heading, the "Saved" mark beside it, and what's in it. */
export function Section(props: { title: string; saved?: boolean; badge?: ReactNode; children: ReactNode; id: string }) {
  return (
    <section aria-labelledby={props.id} className="flex max-w-[44rem] flex-col gap-4 border-t border-line pt-6">
      <div className="flex flex-wrap items-center gap-3">
        <h2 id={props.id} className="font-display text-subheading">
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
  choices: { value: string; label: string }[];
  onChange: (value: string) => void;
  error?: string;
  hint?: ReactNode;
  disabled?: boolean;
}) {
  return (
    <Field label={props.label} error={props.error} hint={props.hint} className="min-w-[14rem] flex-1">
      {(control) => (
        <select
          {...control}
          value={props.value}
          disabled={props.disabled}
          onChange={(event) => props.onChange(event.target.value)}
        >
          {props.choices.map((choice) => (
            <option key={choice.value} value={choice.value}>
              {choice.label}
            </option>
          ))}
        </select>
      )}
    </Field>
  );
}

/**
 * A question before what can't be undone: a heading, what will happen,
 * the action named for what it does, and Cancel, which has focus.
 */
export function AskFirst(props: {
  title: string;
  children: ReactNode;
  confirm: string;
  busy?: string | false;
  error?: unknown;
  /** The action's look: danger, unless it can be undone (Disable, Make an administrator). */
  kind?: "danger" | "primary";
  /** Nothing's left to confirm (what it'd do can't be done now): only the way out. */
  over?: boolean;
  onConfirm: () => void;
  onCancel: () => void;
}) {
  const { t } = useTranslation(["common", "settings"]);
  // The safe choice has focus once the dialog is open (its own effect
  // opens it, before this one runs).
  const cancel = useRef<HTMLButtonElement>(null);
  // Once it's sent, it happens: Cancel and Escape wait for the answer. If
  // the browser shut the dialog all the same (a second Escape), it's shown
  // again, so the answer, or what went wrong, is seen.
  const box = useRef<HTMLDivElement>(null);
  const [shown, setShown] = useState(0);
  // And again once an answer comes back, when Cancel can be pressed again.
  useEffect(() => {
    if (!props.busy) cancel.current?.focus();
  }, [shown, props.busy]);
  const close = () => {
    if (!props.busy) {
      props.onCancel();
      return;
    }
    requestAnimationFrame(() => {
      if (box.current?.querySelector("dialog")?.open === false) setShown((n) => n + 1);
    });
  };
  return (
    <div ref={box} className="contents">
      <Dialog
        key={shown}
        open
        onClose={close}
        title={props.title}
        actions={
          <>
            {!props.over && (
              <Button kind={props.kind ?? "danger"} busy={props.busy} onClick={props.onConfirm}>
                {props.confirm}
              </Button>
            )}
            <Button kind="secondary" onClick={close} disabled={Boolean(props.busy)} ref={cancel}>
              {props.over ? t("settings:closeDialog") : t("settings:cancel")}
            </Button>
          </>
        }
      >
        <div className="flex flex-col gap-2 text-base text-ink-soft">{props.children}</div>
        {props.error != null && <Problem error={asError(props.error)} />}
      </Dialog>
    </div>
  );
}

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
  const answer = await request.catch(() => null);
  // No answer: `call` says so in its words.
  if (answer === null) return call(request);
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
