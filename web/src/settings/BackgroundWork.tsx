// Settings → Libraries → Background work (DESIGN.md#background-work,
// specs/scanning.md#background-work): at the foot of the Libraries tab, a
// row per kind built (seek previews, for now) with what it's doing or why
// it waits, its files done and to go, the space it takes, the libraries
// it's off for and the files it couldn't make, folded, with Try again;
// quiet hours, learned or set; Make them now and Back to quiet hours. A
// line under the tab's head finds it from the top. On a library's Edit
// page, a switch per kind it can have, each saving on its own, and, with
// one off, removing what was made, which asks first.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { Trans, useTranslation } from "react-i18next";
import { Link } from "react-router";
import { api, call, Failure } from "../api";
import { andList, count, date, size, when } from "../format";
import { libraryQuery } from "../folders";
import type { components } from "../schema";
import { librariesQuery } from "../shell";
import { Button, cx, Icon, LaterBox, Problem, Spinner, Switch, type IconName } from "../ui";
import { AskFirst, asError, fieldError, SavedMark, useSay } from "./common";

type Answer = components["schemas"]["BackgroundAnswer"];
type Kind = components["schemas"]["BackgroundKind"];
type Hours = components["schemas"]["QuietHoursView"];
type Failed = components["schemas"]["BackgroundFailedFile"];
type Detail = components["schemas"]["LibraryDetailInfo"];

/** How often it's asked again while a kind is making them, and otherwise. */
const MAKING_EVERY = 5000;
const RESTING_EVERY = 30_000;

/** Background work as Settings shows it; asked for again as it goes (the server sends no event for its progress). */
export const backgroundQuery = {
  queryKey: ["settings", "background"],
  queryFn: () => call(api.GET("/api/v1/libraries/background")),
};

/** The files a kind couldn't make. */
const failedQuery = (kind: Kind["kind"]) => ({
  queryKey: ["settings", "background", kind, "failed"],
  queryFn: () => call(api.GET("/api/v1/libraries/background/{kind}/failed", { params: { path: { kind } } })),
});

function useBackground() {
  return useQuery({
    ...backgroundQuery,
    refetchInterval: (query) =>
      query.state.data?.kinds.some((k) => k.state === "making" || k.asked_now) ? MAKING_EVERY : RESTING_EVERY,
  });
}

/** An hour on the server's clock as the language shown writes it: "2:00 AM". */
export function hourOf(hour: number): string {
  return date(new Date(2000, 0, 1, hour), { hour: "numeric", minute: "2-digit" });
}

/**
 * Whether the server answered that it makes no background work (no
 * transcoder for it): taken so only before anything was read, as a
 * server stopping answers 503 too.
 */
function noneMade(error: unknown): boolean {
  return error instanceof Failure && error.status === 503 && error.code !== undefined;
}

/** The Libraries tab's line under its head, which finds the section at its foot. */
export function BackgroundSummary() {
  const { t } = useTranslation("settings");
  const background = useBackground();
  const kinds = background.data?.kinds.filter((k) => k.state !== "off") ?? [];
  if (!background.data || kinds.length === 0) return null;
  const from = hourOf(background.data.quiet_hours.from);
  const busy = kinds.find((k) => k.state !== "done");
  let what: string;
  if (!busy) {
    const failed = kinds.reduce((n, k) => n + k.failed, 0);
    what = failed
      ? t("background.summary.doneFailed", { count: failed, shown: count(failed) })
      : t("background.summary.done");
  } else {
    const name = t(`background.kinds.${busy.kind}.many`);
    const left = count(busy.to_go);
    what =
      busy.state === "making" || busy.asked_now
        ? t("background.summary.making", { name, left })
        : busy.state === "paused"
          ? t("background.summary.paused", { name, left })
          : !background.data.quiet_hours.now
            ? t("background.summary.toGo", { name, left, from })
            : !busy.waiting || busy.waiting === "queued" || busy.waiting === "quiet_hours"
              ? t("background.summary.toGoNow", { name, left })
              : t("background.summary.toGoWaiting", { name, left });
  }
  const jump = () => {
    const heading = document.getElementById("background-work");
    if (!heading) return;
    const still = globalThis.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
    heading.scrollIntoView?.({ block: "start", behavior: still ? "auto" : "smooth" });
    heading.focus({ preventScroll: true });
  };
  return (
    <p className="flex max-w-[52rem] items-start gap-2 text-sm leading-[1.5] text-ink-soft">
      <Icon name={busy ? "clock" : "check"} className="mt-0.5 size-4 shrink-0 text-muted" />
      <span>
        {t("background.summary.line", { what })}{" "}
        {/* Its target reaches past its line, without making the line taller. */}
        <button
          type="button"
          className="relative cursor-pointer font-semibold text-primary-strong underline underline-offset-3 before:absolute before:inset-x-0 before:-inset-y-3 before:content-[''] hover:text-ink"
          onClick={jump}
        >
          {t("background.summary.see")}
        </button>
      </span>
    </p>
  );
}

/** The section at the foot of the Libraries tab. */
export function BackgroundSection() {
  const { t } = useTranslation("settings");
  const background = useBackground();
  return (
    <section aria-labelledby="background-work" className="flex max-w-[64rem] flex-col gap-4 border-t border-line pt-6">
      <h2
        id="background-work"
        tabIndex={-1}
        className="font-display text-subheading focus:outline-none focus-visible:outline-2"
      >
        {t("background.title")}
      </h2>
      <p className="max-w-[44rem] text-base text-ink-soft">{t("background.line")}</p>
      {background.error && !background.data && noneMade(background.error) && (
        <p className="text-base text-muted">{t("background.none")}</p>
      )}
      {background.error && !(noneMade(background.error) && !background.data) && (
        <Problem error={background.error} retry={() => void background.refetch()} />
      )}
      {background.data && (
        <>
          <QuietHours hours={background.data.quiet_hours} />
          <ul className="flex flex-col border-b border-line">
            {background.data.kinds.map((kind) => (
              <KindRow key={kind.kind} kind={kind} hours={background.data.quiet_hours} />
            ))}
          </ul>
          <LaterBox>{t("background.later")}</LaterBox>
        </>
      )}
    </section>
  );
}

/** Quiet hours, with Change: learned from when things play, or these hours; each choice saves on its own. */
function QuietHours({ hours }: { hours: Hours }) {
  const { t } = useTranslation("settings");
  const client = useQueryClient();
  const say = useSay();
  const formId = useId();
  const [open, setOpen] = useState(false);
  const [saved, setSaved] = useState(false);
  const change = useRef<HTMLButtonElement>(null);
  const from = hourOf(hours.from);
  const to = hourOf(hours.to);
  const set = useMutation({
    mutationFn: (body: components["schemas"]["QuietHoursRequest"]) =>
      call(api.PUT("/api/v1/libraries/background/hours", { body })),
    onMutate: async (body) => {
      setSaved(false);
      // A read on its way would draw the hours from before over these.
      await client.cancelQueries({ queryKey: backgroundQuery.queryKey, exact: true });
      // Shown as chosen at once, so a second choice builds on the first.
      client.setQueryData<Answer>(backgroundQuery.queryKey, (was) =>
        was && !body.learned
          ? {
              ...was,
              quiet_hours: {
                ...was.quiet_hours,
                learned: false,
                from: body.from ?? was.quiet_hours.from,
                to: body.to ?? was.quiet_hours.to,
              },
            }
          : was,
      );
    },
    onError: () => void client.invalidateQueries({ queryKey: backgroundQuery.queryKey }),
    onSuccess: (_none, body) => {
      setSaved(true);
      void client.invalidateQueries({ queryKey: backgroundQuery.queryKey });
      say(
        body.learned
          ? t("background.hours.saidLearned")
          : t("background.hours.saidSet", { from: hourOf(body.from ?? 0), to: hourOf(body.to ?? 0) }),
      );
    },
  });
  const all = Array.from({ length: 24 }, (_, h) => h);
  const choose = (which: "from" | "to", hour: number) => {
    set.mutate({ learned: false, from: which === "from" ? hour : hours.from, to: which === "to" ? hour : hours.to });
  };
  return (
    <div className="flex flex-col gap-2">
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
        <p className="flex flex-[1_1_32ch] items-start gap-2.5 text-base text-ink-soft">
          <Icon name="clock" className="mt-0.5 size-5 shrink-0 text-muted" />
          <span>
            <Trans
              t={t}
              i18nKey={hours.learned ? "background.hours.learned" : "background.hours.set"}
              values={{ from, to }}
              components={{ b: <strong className="font-semibold text-ink tabular-nums" /> }}
            />
          </span>
        </p>
        <Button
          ref={change}
          kind="quiet"
          aria-expanded={open}
          aria-controls={formId}
          onClick={() => {
            setOpen(!open);
            if (open) change.current?.focus();
          }}
        >
          {open ? t("background.hours.done") : t("background.hours.change")}
        </Button>
        <SavedMark shown={saved} />
      </div>
      <fieldset id={formId} hidden={!open} className="flex max-w-[62ch] flex-col gap-1 wide:ml-7.5">
        <legend className="mb-1 text-sm font-semibold text-ink-soft">{t("background.hours.legend")}</legend>
        <label className="choice">
          <input
            type="radio"
            name="quiet-hours"
            checked={hours.learned}
            disabled={set.isPending}
            onChange={() => set.mutate({ learned: true })}
          />
          <span>
            {t("background.hours.learn")}
            <small className="text-muted">
              {hours.learned ? t("background.hours.learnNow", { from, to }) : t("background.hours.learnLine")}
            </small>
          </span>
        </label>
        <label className="choice">
          <input
            type="radio"
            name="quiet-hours"
            checked={!hours.learned}
            disabled={set.isPending}
            onChange={() => set.mutate({ learned: false, from: hours.from, to: hours.to })}
          />
          <span>
            {t("background.hours.these")}
            <small className="text-muted">{t("background.hours.theseLine", { zone: hours.zone })}</small>
          </span>
        </label>
        {!hours.learned && (
          <div className="ml-7 flex flex-wrap items-center gap-2 text-base">
            {(["from", "to"] as const).map((which) => (
              <label key={which} className="flex items-center gap-2">
                {t(`background.hours.${which}`)}
                <select
                  className="min-h-10 rounded-sm border border-line-control bg-raised px-2.5 py-1.5 text-ink tabular-nums"
                  value={hours[which]}
                  disabled={set.isPending}
                  onChange={(event) => choose(which, Number(event.target.value))}
                >
                  {all.map((h) => (
                    <option key={h} value={h}>
                      {hourOf(h)}
                    </option>
                  ))}
                </select>
              </label>
            ))}
          </div>
        )}
        {set.error &&
          (fieldError(set.error, "hours") ? (
            <p role="alert" className="flex items-start gap-1.5 text-sm text-danger">
              <Icon name="alert" className="mt-px size-4" />
              {fieldError(set.error, "hours")}
            </p>
          ) : (
            <Problem error={asError(set.error)} />
          ))}
      </fieldset>
    </div>
  );
}

/** What a kind is doing, in words, with its icon and the line under it. */
function useNow(
  kind: Kind,
  hours: Hours,
): { icon: IconName | "spinner"; line: ReactNode; under?: ReactNode; done?: boolean } {
  const { t } = useTranslation("settings");
  const from = hourOf(hours.from);
  const to = hourOf(hours.to);
  const files = count(kind.files);
  const titles = andList(kind.making.map((m) => m.title ?? t("background.aVideo")));
  if (kind.state === "off") return { icon: "minus", line: t("background.state.off") };
  if (kind.state === "paused") {
    const since = when(kind.paused?.since);
    return {
      icon: "pause",
      line: kind.paused?.by
        ? t("background.state.pausedBy", { name: kind.paused.by, when: since })
        : t("background.state.paused", { when: since }),
      under: (
        <Link to="/activity/tasks" className="font-semibold text-primary-strong underline underline-offset-3">
          {t("background.state.resume")}
        </Link>
      ),
    };
  }
  if (kind.asked_now) {
    return {
      icon: kind.state === "making" ? "spinner" : waitIcon(kind),
      line: kind.state === "making" ? t("background.state.askedMaking", { titles }) : t("background.state.asked"),
      under: t("background.state.askedUnder", { files }),
    };
  }
  if (kind.state === "making") {
    const opened = kind.making.some((m) => m.why === "opened");
    return {
      icon: "spinner",
      line: t("background.state.making", { titles }),
      under: opened ? t("background.state.whyOpened") : t("background.state.whyQuiet", { to }),
    };
  }
  if (kind.state === "done") {
    return {
      icon: "check",
      done: true,
      line: kind.failed
        ? t("background.state.doneFailed", { count: kind.failed, shown: count(kind.failed) })
        : t("background.state.done"),
    };
  }
  if (kind.state === "never_run" && (kind.waiting === "quiet_hours" || !kind.waiting) && !hours.now) {
    return { icon: "clock", line: t("background.state.never", { from }) };
  }
  switch (kind.waiting) {
    case "playback":
      return {
        icon: "pause",
        line: hours.now ? t("background.state.waitPlaybackQuiet") : t("background.state.waitPlayback", { from }),
      };
    case "busy":
      return { icon: "pause", line: t("background.state.waitBusy") };
    case "transcoder":
      return { icon: "alert", line: t("background.state.waitTranscoder") };
    case "quiet_hours":
      return { icon: "clock", line: t("background.state.waitQuiet", { from }) };
    default:
      return { icon: "clock", line: t("background.state.queued") };
  }
}

function waitIcon(kind: Kind): IconName {
  return kind.waiting === "playback" || kind.waiting === "busy" ? "pause" : "clock";
}

/** A kind's row: its name and what it gives; what it's doing, the bar and counts; one action. */
function KindRow({ kind, hours }: { kind: Kind; hours: Hours }) {
  const { t } = useTranslation("settings");
  const client = useQueryClient();
  const say = useSay();
  const now = useNow(kind, hours);
  const name = t(`background.kinds.${kind.kind}.name`);
  const off = kind.state === "off";
  // Focus moves from Make them now to Back to quiet hours, and back, as one replaces the other.
  // Once the server has said what's offered now: where nothing is (it waits
  // on playback), the row's heading takes it, so it isn't lost.
  const [focusTo, setFocusTo] = useState<"now" | "quiet" | null>(null);
  const nowButton = useRef<HTMLButtonElement>(null);
  const quietButton = useRef<HTMLButtonElement>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    if (!focusTo) return;
    // A frame on, once the row has drawn the server's answer: once, whatever it said.
    const frame = requestAnimationFrame(() => {
      const button = focusTo === "now" ? nowButton.current : quietButton.current;
      (button ?? heading.current)?.focus();
      setFocusTo(null);
    });
    return () => cancelAnimationFrame(frame);
  }, [focusTo]);
  // Files tried again, kept here so their list stays while the count of
  // failures falls (the server forgets one as it takes the try).
  const [trying, setTrying] = useState<ReadonlyMap<string, Tried>>(new Map());
  const patch = (changes: Partial<Kind>) =>
    client.setQueryData<Answer>(backgroundQuery.queryKey, (was) =>
      was ? { ...was, kinds: was.kinds.map((k) => (k.kind === kind.kind ? { ...k, ...changes } : k)) } : was,
    );
  const makeNow = useMutation({
    mutationFn: () =>
      call(api.POST("/api/v1/libraries/background/{kind}/now", { params: { path: { kind: kind.kind } } })),
    onSuccess: async () => {
      patch({ asked_now: true, can_make_now: false });
      await client.refetchQueries({ queryKey: backgroundQuery.queryKey, exact: true });
      setFocusTo("quiet");
      say(t("background.saidNow", { name: t(`background.kinds.${kind.kind}.many`) }));
    },
  });
  const backToQuiet = useMutation({
    mutationFn: () =>
      call(api.DELETE("/api/v1/libraries/background/{kind}/now", { params: { path: { kind: kind.kind } } })),
    onSuccess: async () => {
      patch({ asked_now: false });
      await client.refetchQueries({ queryKey: backgroundQuery.queryKey, exact: true });
      setFocusTo("now");
      say(t("background.saidQuiet", { from: hourOf(hours.from) }));
    },
  });
  const unit = (n: number) => t(`background.kinds.${kind.kind}.files`, { count: n, shown: count(n) });
  const left = kind.to_go > 0 && kind.state !== "done";
  const counts = [
    t("background.counts", { done: count(kind.done), files: unit(kind.files) }),
    left &&
      (kind.nights_left
        ? t("background.toGoNights", { left: count(kind.to_go), count: kind.nights_left })
        : t("background.toGo", { left: count(kind.to_go) })),
  ]
    .filter(Boolean)
    .join(" · ");
  const headingId = `background-${kind.kind}`;
  return (
    <li
      aria-labelledby={headingId}
      className="grid grid-cols-1 items-start gap-x-8 gap-y-2 border-t border-line py-4 wide:grid-cols-[minmax(180px,240px)_minmax(0,1fr)_minmax(156px,auto)] wide:py-5"
    >
      <div>
        <h3
          id={headingId}
          ref={heading}
          tabIndex={-1}
          className={cx("text-base font-semibold focus:outline-none focus-visible:outline-2", off && "text-muted")}
        >
          {name}
        </h3>
        <p className="mt-0.5 text-sm text-muted wide:max-w-[32ch]">{t(`background.kinds.${kind.kind}.what`)}</p>
      </div>
      <div className="flex min-w-0 flex-col">
        <p className={cx("flex max-w-[64ch] items-start gap-2.5 text-base", off ? "text-muted" : "text-ink")}>
          {now.icon === "spinner" ? (
            <Spinner className="mt-0.5 size-5 text-ink-soft" />
          ) : (
            <Icon
              name={now.icon}
              className={cx("mt-0.5 size-5 shrink-0", now.done ? "text-primary" : "text-ink-soft")}
            />
          )}
          <span className="flex flex-col gap-0.5">
            <span>{now.line}</span>
            {now.under && <span className="text-sm text-muted">{now.under}</span>}
          </span>
        </p>
        {!off && (
          <>
            {/* In a block of its own: progress grows along a flex row, and would shrink to nothing down a column. */}
            <div className="mt-3 mb-1.5 flex max-w-[520px]">
              <progress
                className={cx("scan-bar", kind.state === "done" && "is-done")}
                max={Math.max(1, kind.files)}
                value={kind.done}
                aria-label={t("background.bar", { name, done: count(kind.done), files: unit(kind.files) })}
              />
            </div>
            <p className="flex max-w-[520px] flex-wrap justify-between gap-x-3 text-sm text-muted tabular-nums">
              <span>{counts}</span>
              {kind.bytes > 0 && <span>{size(kind.bytes)}</span>}
            </p>
          </>
        )}
        {!off && kind.off_for.length > 0 && (
          <p className="mt-1.5 text-sm text-ink-soft">
            {t("background.offFor", { names: andList(kind.off_for.map((l) => l.name)) })}
          </p>
        )}
        {(kind.failed > 0 || trying.size > 0) && !off && (
          <FailedFiles kind={kind} trying={trying} setTrying={setTrying} />
        )}
        {makeNow.error && <Problem error={asError(makeNow.error)} />}
        {backToQuiet.error && <Problem error={asError(backToQuiet.error)} />}
      </div>
      <div className="flex wide:justify-end">
        {kind.asked_now && kind.to_go > 0 ? (
          <Button
            ref={quietButton}
            kind="quiet"
            busy={backToQuiet.isPending && t("background.asking")}
            onClick={() => backToQuiet.mutate()}
          >
            {t("background.backToQuiet")}
          </Button>
        ) : kind.can_make_now ? (
          <Button
            ref={nowButton}
            kind="secondary"
            busy={makeNow.isPending && t("background.asking")}
            onClick={() => makeNow.mutate()}
          >
            {t("background.makeNow")}
          </Button>
        ) : null}
      </div>
    </li>
  );
}

/** Why a file couldn't be made, in plain words, from the server's reason. */
function reasonWords(reason: string) {
  switch (reason) {
    case "unreadable":
      return "background.failed.unreadable" as const;
    case "refused":
      return "background.failed.refused" as const;
    case "answer_unreadable":
      return "background.failed.answerUnreadable" as const;
    default:
      return "background.failed.other" as const;
  }
}

/** A file tried again: as it was listed, and when. */
interface Tried {
  was: Failed;
  at: number;
}

/** How long a try's outcome is looked for: it waits while anything plays, and the server says nothing of it but a new failure. */
const TRY_LOOKED_FOR_MS = 120_000;

/**
 * The files a kind couldn't make, folded: they play, so it's no problem
 * notice. Open, a row per file with its reason, the transcoder's own words
 * and Try again. A try that fails again shows its new reason in the row;
 * the server forgets a failure as it takes the try and says nothing of a
 * file made, so a try's row says it's being tried, never that it's made.
 */
function FailedFiles({
  kind,
  trying,
  setTrying,
}: {
  kind: Kind;
  trying: ReadonlyMap<string, Tried>;
  setTrying: (change: (was: ReadonlyMap<string, Tried>) => ReadonlyMap<string, Tried>) => void;
}) {
  const { t } = useTranslation("settings");
  const say = useSay();
  const [open, setOpen] = useState(false);
  // The row whose Try again went, to take focus from it; and the rows' order as last drawn, kept.
  const focusRow = useRef<string | null>(null);
  const order = useRef<string[]>([]);
  // Looked for while a try is recent, open or not.
  const [now, setNow] = useState(() => Date.now());
  const looking = [...trying.values()].some((f) => now - f.at < TRY_LOOKED_FOR_MS);
  useEffect(() => {
    if (!looking) return;
    const tick = setInterval(() => setNow(Date.now()), MAKING_EVERY);
    return () => clearInterval(tick);
  }, [looking]);
  // While a try is out, it's read again: often at first, then as Settings
  // reads the rest, as a try waits while anything plays.
  const failed = useQuery({
    ...failedQuery(kind.kind),
    enabled: open || trying.size > 0,
    refetchInterval: looking ? MAKING_EVERY : trying.size > 0 ? RESTING_EVERY : false,
  });
  const answer = failed.data;
  // And whenever the count of failures rises, a try may have failed again.
  const { refetch } = failed;
  const before = useRef(kind.failed);
  useEffect(() => {
    if (kind.failed > before.current && (open || trying.size > 0)) void refetch();
    before.current = kind.failed;
  }, [kind.failed, open, trying.size, refetch]);
  // A try long past that isn't listed again is let go: likely made, and nothing says otherwise.
  useEffect(() => {
    if (!answer) return;
    const gone = [...trying].filter(
      ([file, f]) => now - f.at >= TRY_LOOKED_FOR_MS && !answer.items.some((i) => i.file === file),
    );
    if (gone.length === 0) return;
    setTrying((was) => {
      const still = new Map(was);
      for (const [file] of gone) still.delete(file);
      return still;
    });
  });
  const retry = useMutation({
    mutationFn: (file: Failed) =>
      call(
        api.POST("/api/v1/libraries/background/{kind}/failed/{file}/retry", {
          params: { path: { kind: kind.kind, file: file.file } },
        }),
      ),
    onSuccess: (_none, file) => {
      const at = Date.now();
      setNow(at);
      focusRow.current = file.file;
      setTrying((was) => new Map(was).set(file.file, { was: file, at }));
      say(t("background.failed.tryingSaid"));
    },
  });
  // A try listed again with a newer failure: its new reason shows in its row.
  useEffect(() => {
    if (!answer) return;
    const again = [...trying.keys()].filter((file) => {
      const found = answer.items.find((i) => i.file === file);
      return found && found.failed !== trying.get(file)?.was.failed;
    });
    if (again.length === 0) return;
    setTrying((was) => {
      const still = new Map(was);
      for (const file of again) still.delete(file);
      return still;
    });
    say(t("background.failed.againSaid"));
  }, [answer, trying, setTrying, say, t]);
  const items = answer?.items ?? [];
  const rows = [...items, ...[...trying.values()].map((f) => f.was)].filter(
    (f, n, all) => all.findIndex((g) => g.file === f.file) === n,
  );
  const place = (file: string) => {
    const n = order.current.indexOf(file);
    return n === -1 ? Number.MAX_SAFE_INTEGER : n;
  };
  rows.sort((a, b) => place(a.file) - place(b.file));
  useEffect(() => {
    order.current = rows.map((f) => f.file);
    if (focusRow.current) {
      document.getElementById(`tried-${focusRow.current}`)?.focus();
      focusRow.current = null;
    }
  });
  const left = Math.max(kind.failed, items.length);
  return (
    <details className="group mt-3 max-w-[640px]" open={open} onToggle={(event) => setOpen(event.currentTarget.open)}>
      <summary className="flex min-h-10 cursor-pointer list-none items-center gap-2.5 rounded-xs text-base font-medium text-ink-soft [&::-webkit-details-marker]:hidden">
        <Icon name="alert" className="size-5 shrink-0 text-caution" />
        <span>
          {left > 0
            ? t("background.failed.summary", { count: left, shown: count(left) })
            : t("background.failed.summaryTried")}
        </span>
        <Icon
          name="down"
          className="size-4 text-ink-soft transition-transform group-open:rotate-180 motion-reduce:transition-none"
        />
      </summary>
      <p className="mt-0.5 mb-2 text-sm text-muted wide:ml-7.5">{t("background.failed.line")}</p>
      {failed.error && <Problem error={failed.error} retry={() => void failed.refetch()} />}
      {failed.isPending && open && <p className="text-sm text-muted wide:ml-7.5">{t("background.failed.reading")}</p>}
      {rows.length > 0 && (
        <ul className="flex flex-col wide:ml-7.5">
          {rows.map((file) => {
            const isTrying = trying.has(file.file);
            const sending = retry.isPending && retry.variables?.file === file.file;
            return (
              <li
                key={file.file}
                className="grid grid-cols-1 items-center gap-x-3 gap-y-0.5 border-t border-line py-2.5 wide:grid-cols-[minmax(0,1fr)_auto]"
              >
                <p className="font-mono text-sm [overflow-wrap:anywhere]">{file.path}</p>
                <div className="text-sm text-muted wide:col-start-1">
                  {isTrying ? (
                    <p
                      id={`tried-${file.file}`}
                      tabIndex={-1}
                      className="text-ink-soft focus:outline-none focus-visible:outline-2"
                    >
                      {t("background.failed.trying")}
                    </p>
                  ) : (
                    <>
                      <p>{t(reasonWords(file.reason))}</p>
                      {file.said && (
                        <p className="mt-0.5 font-mono text-xs [overflow-wrap:anywhere]">
                          {t("background.failed.said", { said: file.said })}
                        </p>
                      )}
                    </>
                  )}
                </div>
                {/* Tried, the server has forgotten its failure: there's nothing to try again until it fails again. */}
                {!isTrying && (
                  <div className="-ml-2 wide:col-start-2 wide:row-span-2 wide:row-start-1 wide:ml-0">
                    <Button
                      kind="quiet"
                      aria-label={t("background.failed.tryAgainNamed", { path: file.path })}
                      busy={sending && t("background.failed.tryingShort")}
                      onClick={() => retry.mutate(file)}
                    >
                      {t("background.failed.tryAgain")}
                    </Button>
                  </div>
                )}
              </li>
            );
          })}
        </ul>
      )}
      {answer && answer.total > answer.items.length && (
        <p className="mt-2 text-sm text-muted wide:ml-7.5">
          {t("background.failed.more", { shown: count(answer.items.length), total: count(answer.total) })}
        </p>
      )}
      {retry.error && <Problem error={asError(retry.error)} />}
    </details>
  );
}

/** Whether a library of `kind` can have seek previews: videos only. */
export function canHavePreviews(kind: string): boolean {
  return kind === "movies" || kind === "shows" || kind === "videos";
}

/**
 * A library's own kinds, on its Edit page: a switch for each it can have,
 * saving on its own. Off, what was made is kept, and can be removed after
 * a question.
 */
export function LibraryBackground({ library }: { library: Detail }) {
  const { t } = useTranslation("settings");
  const client = useQueryClient();
  const say = useSay();
  const [saved, setSaved] = useState(false);
  const [removing, setRemoving] = useState(false);
  const switchRef = useRef<HTMLDivElement>(null);
  const background = library.background;
  const key = libraryQuery(library.id).queryKey;
  const toggle = useMutation({
    scope: { id: `library-${library.id}` },
    mutationFn: (previews: boolean) =>
      call(
        api.PATCH("/api/v1/libraries/{id}", {
          params: { path: { id: library.id } },
          body: { background: { previews } },
        }),
      ),
    onMutate: () => setSaved(false),
    onSuccess: (answer: Detail, previews) => {
      client.setQueryData(key, answer);
      void client.invalidateQueries({ queryKey: backgroundQuery.queryKey });
      setSaved(true);
      say(
        previews
          ? t("background.library.saidOn", { name: library.name })
          : t("background.library.saidOff", { name: library.name }),
      );
    },
  });
  const remove = useMutation({
    mutationFn: () =>
      call(
        api.DELETE("/api/v1/libraries/{id}/background/{kind}", {
          params: { path: { id: library.id, kind: "previews" } },
        }),
      ),
    onSuccess: (answer) => {
      setRemoving(false);
      client.setQueryData<Detail>(key, (was) =>
        was?.background ? { ...was, background: { ...was.background, previews_bytes: 0 } } : was,
      );
      void client.invalidateQueries({ queryKey: key });
      void client.invalidateQueries({ queryKey: librariesQuery.queryKey });
      void client.invalidateQueries({ queryKey: backgroundQuery.queryKey });
      setSaved(true);
      switchRef.current?.querySelector<HTMLButtonElement>("[role=switch]")?.focus();
      say(t("background.library.removedSaid", { size: size(answer.bytes) }));
    },
  });
  if (!background || !canHavePreviews(library.kind)) return null;
  const on = toggle.isPending ? Boolean(toggle.variables) : background.previews;
  const kept = background.previews_bytes;
  const hint = on
    ? t("background.library.on")
    : kept > 0
      ? t("background.library.offKept", { size: size(kept) })
      : t("background.library.offNone", { name: library.name });
  return (
    <section
      aria-labelledby="library-background"
      className="flex max-w-[44rem] flex-col gap-4 border-t border-line pt-6"
    >
      <div className="flex flex-wrap items-center gap-3">
        <h2 id="library-background" className="font-display text-subheading">
          {t("background.title")}
        </h2>
        <SavedMark shown={saved && !toggle.error} />
      </div>
      <p className="text-base text-ink-soft">
        {t("background.library.line", { name: library.name })}{" "}
        <Link to="/settings/libraries" className="font-semibold text-primary-strong underline underline-offset-3">
          {t("background.library.see")}
        </Link>
      </p>
      <div ref={switchRef} className="flex flex-col gap-2">
        <Switch
          label={t("background.kinds.previews.name")}
          checked={on}
          disabled={toggle.isPending}
          hint={hint}
          onChange={(checked) => toggle.mutate(checked)}
        />
        {!on && kept > 0 && (
          <Button kind="danger" className="self-start" onClick={() => setRemoving(true)}>
            {t("background.library.remove", { size: size(kept) })}
          </Button>
        )}
        {toggle.error && <Problem error={asError(toggle.error)} />}
      </div>
      {removing && (
        <AskFirst
          title={t("background.library.ask.title", { name: library.name })}
          confirm={t("background.library.ask.confirm", { size: size(kept) })}
          busy={remove.isPending && t("background.library.ask.busy")}
          error={remove.error}
          onConfirm={() => remove.mutate()}
          onCancel={() => {
            setRemoving(false);
            remove.reset();
          }}
        >
          <p>{t("background.library.ask.frees", { size: size(kept) })}</p>
          <p>{t("background.library.ask.without")}</p>
        </AskFirst>
      )}
    </section>
  );
}
