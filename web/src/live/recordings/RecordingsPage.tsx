// Recordings (DESIGN.md#live-tv, "Recordings"): a Live TV tab for a
// profile that records, with three sub-tabs and their counts. Coming up
// (by day, conflicts first: what will be missed, why, and the ways to fix
// it), Recorded (what ended: recorded, missed or failed, with Delete), and
// Rules. A member sees only its own; another's recording is "another
// recording" in a conflict. Administrators see everyone's, with whose.
// The event stream's `recording_changed` and `schedule_changed` ask it
// all again (shell/events.tsx).
import { RecordingDownload } from "../../downloads/Control";
import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";
import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { api, call } from "../../api";
import { inTurn } from "../../askedAs";
import { count, size, startOfDay, timeOfDay } from "../../format";
import { usePlay } from "../../play";
import { asError } from "../../settings/common";
import {
  AskFirst,
  BareButton,
  buttonClass,
  EmptyState,
  Icon,
  LoadMore,
  NamesLine,
  type Paged,
  pagesItems,
  prefersStill,
  Problem,
  Skeleton,
  Spinner,
} from "../../ui";
import { VirtualList } from "../../ui/VirtualList";
import { useFocusNearby } from "../../focusNearby";
import { ChannelLogo } from "../logo";
import { timeSpan } from "../player/data";
import {
  dayName,
  hasEnded,
  keepWords,
  kindWords,
  paddingWords,
  priorityWords,
  putBack,
  stopFinished,
  reasonWords,
  recordedQuery,
  recordingLine,
  recordingsKey,
  rulesQuery,
  scheduledBy,
  scheduleQuery,
  unrecord,
  type Unrecorded,
  whenWords,
  type Recording,
  type Rule,
  type Whose,
} from "./data";
import { raised } from "./priorities";
import { RecordMark } from "./Mark";
import { RuleDialog, type RuleOpening } from "./RuleDialog";
import { StopQuestion } from "./StopQuestion";

export type RecordingsTab = "coming" | "recorded" | "rules";

export function RecordingsPage(props: { tab: RecordingsTab; profile: string; admin: boolean }) {
  const { t } = useTranslation("live");
  const schedule = useQuery(scheduleQuery);
  const recorded = useInfiniteQuery(recordedQuery);
  const ended = pagesItems(recorded.data, (r) => r.id);
  const rules = useQuery(rulesQuery);
  const [said, setSaid] = useState("");
  const [done, setDone] = useState<DoneNote | null>(null);
  // What was just done shows on the tab it was done on, until another tab's opened.
  const [doneOn, setDoneOn] = useState(props.tab);
  if (doneOn !== props.tab) {
    setDoneOn(props.tab);
    setDone(null);
  }
  const note = (next: Omit<DoneNote, "id">) => setDone((was) => ({ ...next, id: (was?.id ?? 0) + 1 }));
  const [rule, setRule] = useState<RuleOpening | null>(null);
  // The recording a Stop question is about: asked here, as its row goes if it ends meanwhile.
  const [stopping, setStopping] = useState<Recording | null>(null);
  useFocusNearby(!!stopping);
  const rulesById = new Map((rules.data?.items ?? []).map((r) => [r.id, r]));
  // Whose a rule or recording is, where it isn't the profile's own: the answers name it.
  const whose = (of: Whose) => (of.profile === props.profile ? null : of.profile_name || t("rec.someone"));
  const context = {
    profile: props.profile,
    admin: props.admin,
    rulesById,
    whose,
    onSaid: setSaid,
    onDone: note,
    onStop: setStopping,
    onRule: (r: Rule) => setRule({ kind: "edit", rule: r, channel: r.channel ? { name: r.channel_name ?? "" } : null }),
  };

  const tabs: [RecordingsTab, string, string, number | undefined][] = [
    ["coming", "/live/recordings", t("rec.tabs.coming"), schedule.data?.items.length],
    ["recorded", "/live/recordings/recorded", t("rec.tabs.recorded"), recorded.data?.pages[0]?.total],
    ["rules", "/live/recordings/rules", t("rec.tabs.rules"), rules.data?.items.length],
  ];
  let body: ReactNode;
  if (props.tab === "rules") body = <Rules query={rules} context={context} schedule={schedule.data?.items ?? []} />;
  else if (props.tab === "recorded") body = <Recorded query={recorded} items={ended} context={context} />;
  else body = <ComingUp query={schedule} context={context} done={done} />;
  return (
    <>
      <nav className="section-links lv-subtabs" aria-label={t("rec.tabsLabel")}>
        {tabs.map(([key, to, label, n]) => (
          <Link key={key} to={to} aria-current={props.tab === key ? "page" : undefined}>
            {label}
            {n !== undefined && <small>{count(n)}</small>}
          </Link>
        ))}
      </nav>
      {body}
      <p className="lv-guide-foot">{props.admin ? t("rec.footAdmin") : t("rec.footMember")}</p>
      <p className="sr-only" role="status">
        {said}
      </p>
      {rule && (
        <RuleDialog
          opening={rule}
          me={{ profile: props.profile, admin: props.admin }}
          onClose={() => setRule(null)}
          onDone={(words) => {
            setRule(null);
            setSaid(words);
            note({ words });
          }}
        />
      )}
      {stopping && (
        <StopQuestion
          recording={stopping}
          onClose={() => setStopping(null)}
          onStopped={(words, back) => {
            setSaid(words);
            note({ words, undo: undoOf(stopping, back, true, context, t) });
          }}
        />
      )}
    </>
  );
}

interface Context {
  profile: string;
  admin: boolean;
  rulesById: ReadonlyMap<string, Rule>;
  /** Whose a profile's is, in words; null for the profile's own. */
  whose: (of: Whose) => string | null;
  onSaid: (words: string) => void;
  /** What was just done, said at the top of Coming up, with Undo where it's simple. */
  onDone: (done: Omit<DoneNote, "id">) => void;
  /** Asks whether to stop one that records now. */
  onStop: (recording: Recording) => void;
  onRule: (rule: Rule) => void;
}

/** What was just done, and how to take it back, where that's simple. */
interface DoneNote {
  /** Each note's own, so its Undo starts afresh. */
  id: number;
  words: string;
  /** Nothing was done: why, as a caution. */
  refused?: boolean;
  undo?: { run: () => Promise<Undone> };
}

/** What to say once it's undone, and whether what came back will be missed all the same. */
interface Undone {
  words: string;
  missed?: boolean;
}

/**
 * How a dropped airing comes back. A one-off's rule went with it, so it's
 * made again (only the profile's own: a rule is made for the profile
 * that makes it). A series' skip or stop is put back, so its rule records
 * it again; a stopped one records the rest. None for one with nothing to
 * bring it back.
 */
function undoOf(
  r: Recording,
  back: Unrecorded,
  stopped: boolean,
  context: Context,
  t: TFunction<"live">,
): DoneNote["undo"] {
  const again = stopped ? t("rec.undoneStop", { title: r.title }) : t("rec.undoneRecord", { title: r.title });
  /** What to say of what the schedule has for it now. */
  const saidOf = (now: Recording | null): Undone => {
    // Nothing on the schedule for it (the library has it, or the schedule's still being worked out).
    if (!now) return { words: t("rec.undonePutBack", { title: r.title }) };
    if (now.state === "conflict") return { words: t("rec.undoneWillMiss", { title: r.title }), missed: true };
    return { words: again };
  };
  if (!back) return undefined;
  if (back !== "skipped") {
    if (back.profile !== context.profile) return undefined;
    return {
      run: async () => {
        const make = () =>
          call(
            api.POST("/api/v1/live/rules", {
              body: {
                kind: back.kind,
                channel: r.channel,
                start: r.program_start,
                library: back.library,
                only_this_channel: back.channel != null,
                padding_before: back.padding_before,
                padding_after: back.padding_after,
                keep: back.keep,
                keep_latest: back.keep_latest,
                priority: back.priority,
              },
            }),
          );
        const made = await inTurn([...(stopped ? [() => stopFinished(r)] : []), make]);
        return saidOf(await scheduledBy(made));
      },
    };
  }
  return { run: async () => saidOf(await putBack(r)) };
}

type ListQuery = { data?: { items: Recording[] }; error: Error | null; isPending: boolean; refetch: () => unknown };
type RecordedQuery = Paged & { data?: unknown; refetch: () => unknown };

function Loading({ query }: { query: Pick<ListQuery, "error" | "refetch"> }) {
  if (query.error) return <Problem error={query.error} retry={() => void query.refetch()} />;
  return (
    <div className="flex flex-col gap-3">
      <Skeleton className="h-16 w-full" />
      <Skeleton className="h-16 w-full" />
      <Skeleton className="h-16 w-full" />
    </div>
  );
}

/** A day's recordings' height before it's measured. */
const DAY_HEIGHT = 240;

/** By day of start, in order. */
function byDay(items: readonly Recording[]): [number, Recording[]][] {
  const days = new Map<number, Recording[]>();
  for (const r of items) {
    const key = startOfDay(r.start);
    days.set(key, [...(days.get(key) ?? []), r]);
  }
  return [...days];
}

// ---- Coming up ----

function ComingUp(props: { query: ListQuery; context: Context; done: DoneNote | null }) {
  const { t } = useTranslation("live");
  const { query, context } = props;
  // The conflict opened (where each is one row until opened), and
  // the one to show when its airing's "See above" is pressed.
  const [opened, setOpened] = useState<string | null>(null);
  const [shown, setShown] = useState<{ id: string } | null>(null);
  useEffect(() => {
    if (!shown) return;
    const card = document.getElementById(`lv-clash-card-${shown.id}`);
    card?.scrollIntoView?.({
      block: "start",
      behavior: prefersStill() ? "auto" : "smooth",
    });
    card?.focus({ preventScroll: true });
  }, [shown]);
  if (!query.data) return <Loading query={query} />;
  const items = query.data.items;
  const clashes = items.filter((r) => r.state === "conflict");
  if (items.length === 0)
    return (
      <>
        {props.done && <Done key={props.done.id} done={props.done} />}
        <EmptyState
          level={2}
          icon="record"
          title={t("rec.noneComing")}
          action={
            <Link className={buttonClass("secondary")} to="/live">
              {t("rec.toGuide")}
            </Link>
          }
        >
          {t("rec.noneComingLine")}
        </EmptyState>
      </>
    );
  return (
    <>
      {props.done && <Done key={props.done.id} done={props.done} />}
      {clashes.map((c) => (
        <ClashCard
          key={c.id}
          missed={c}
          schedule={items}
          context={context}
          open={opened === c.id}
          onOpen={(open) => setOpened(open ? c.id : null)}
        />
      ))}
      {byDay(items).map(([day, list]) => (
        <section key={day} className="lv-sday" aria-labelledby={`lv-sd-${day}`}>
          <h2 id={`lv-sd-${day}`}>{dayName(day)}</h2>
          <ul className="lv-slist">
            {list.map((r) => (
              <ScheduledRow
                key={r.id}
                recording={r}
                context={context}
                onSeeClash={() => {
                  setOpened(r.id);
                  setShown({ id: r.id });
                }}
              />
            ))}
          </ul>
        </section>
      ))}
    </>
  );
}

/** What was just done, with Undo; drawn anew (`key`) for each note, so each is a new chance to undo. */
function Done({ done }: { done: DoneNote }) {
  const { t } = useTranslation("live");
  const client = useQueryClient();
  const undo = useMutation({
    mutationFn: () => done.undo!.run(),
    onSettled: () => client.invalidateQueries({ queryKey: recordingsKey }),
  });
  // Undone, it goes.
  useFocusNearby(undo.isPending);
  const caution = !!undo.data?.missed || !!done.refused;
  return (
    <div className={`lv-notice ${caution ? "caution" : "good"} lv-done-note`} role="status">
      <Icon name={caution ? "alert" : "check"} className="lv-icon" />
      <span className="lv-grow">{undo.data?.words ?? done.words}</span>
      {done.undo && !undo.isSuccess && (
        <BareButton className="lv-btn quiet" disabled={undo.isPending} onClick={() => undo.mutate()}>
          {undo.isPending && <Spinner />}
          {t("rec.undo")}
        </BareButton>
      )}
      {undo.error != null && (
        <span className="lv-done-problem">
          <Problem error={asError(undo.error)} />
        </span>
      )}
    </div>
  );
}

/** A rule's words in a row: "Priya's rule", or "Series rule". */
function ruleWords(r: Recording, context: Context, t: TFunction<"live">): string | null {
  const owner = context.whose(r);
  if (owner) return t("rec.theirRule", { name: owner });
  const rule = r.rule ? context.rulesById.get(r.rule) : undefined;
  if (rule && (rule.kind === "series" || rule.kind === "new")) return t("rec.seriesRule");
  return null;
}

function ScheduledRow({
  recording: r,
  context,
  onSeeClash,
}: {
  recording: Recording;
  context: Context;
  onSeeClash: () => void;
}) {
  const { t } = useTranslation("live");
  const client = useQueryClient();
  const rule = r.rule ? context.rulesById.get(r.rule) : undefined;
  const oneOff = rule && (rule.kind === "program" || rule.kind === "movie");
  const drop = useMutation({
    mutationFn: () => unrecord(r, rule),
    onSuccess: async (back) => {
      const words = t("rec.unrecorded", { title: r.title });
      context.onSaid(words);
      context.onDone({ words, undo: undoOf(r, back, false, context, t) });
      await client.invalidateQueries({ queryKey: recordingsKey });
    },
    // Its time passed unheard: said above once its row has gone, and in the row till then.
    onError: async (error) => {
      if (!hasEnded(error)) return;
      await client.invalidateQueries({ queryKey: recordingsKey });
      const listed = client.getQueryData<{ items: Recording[] }>(scheduleQuery.queryKey);
      if (listed?.items.some((s) => s.id === r.id)) return;
      context.onSaid(t("rec.stopEnded"));
      context.onDone({ words: t("rec.stopEnded"), refused: true });
    },
  });
  // The row goes with its recording.
  useFocusNearby(drop.isPending);
  const now = r.state === "recording";
  const missed = r.state === "conflict";
  const line = recordingLine(r);
  let state: ReactNode;
  if (now) state = <RecordMark now>{t("rec.recordingNow")}</RecordMark>;
  else if (missed)
    state = (
      <span className="lv-will-miss">
        <Icon name="alert" className="lv-icon" />
        {t("rec.willMiss")}
        {" · "}
        <button type="button" className="lv-see-above" onClick={onSeeClash}>
          {t("rec.seeAbove")}
          <span className="sr-only">: {t("rec.seeAboveWhy", { title: r.title })}</span>
        </button>
      </span>
    );
  else if (r.moved_from != null)
    state = (
      <>
        <RecordMark now={false}>{t("rec.scheduled")}</RecordMark>
        <span className="lv-moved">{t("rec.movedFrom", { when: whenWords(r.moved_from) })}</span>
      </>
    );
  else state = <RecordMark now={false}>{t("rec.scheduled")}</RecordMark>;
  return (
    <li className={["lv-srow", now && "is-now", missed && "is-missed"].filter(Boolean).join(" ")}>
      <span className="lv-stime">
        <strong>{timeOfDay(r.start)}</strong>
        <small>{t("rec.until", { time: timeOfDay(r.stop) })}</small>
      </span>
      <span className="lv-sart">
        <ChannelLogo id={r.channel} name={r.channel_name} logo className="lv-logo" />
      </span>
      <span className="lv-swhat">
        <strong dir="auto">{r.title}</strong>
        <small>
          <NamesLine
            wraps
            text={[line, r.channel_name, ruleWords(r, context, t)].filter(Boolean).join(" · ")}
            names={[r.subtitle, r.channel_name, context.whose(r)]}
          />
        </small>
      </span>
      <span className="lv-sstate">{state}</span>
      <span className="lv-srow-acts">
        <BareButton
          className="lv-btn quiet"
          disabled={drop.isPending}
          onClick={() => {
            if (!now) return drop.mutate();
            drop.reset();
            context.onStop(r);
          }}
        >
          {drop.isPending && <Spinner />}
          {now ? t("rec.stop") : rule && !oneOff ? t("program.skip") : t("program.dontRecord")}
          <span className="sr-only">: {r.title}</span>
        </BareButton>
      </span>
      {drop.error != null && (
        <span className="col-span-full">
          <Problem error={asError(drop.error)} />
        </span>
      )}
    </li>
  );
}

/** A conflict: which recordings need more connections than there are, which will be missed and why, and its fixes. */
function ClashCard(props: {
  missed: Recording;
  schedule: readonly Recording[];
  context: Context;
  open: boolean;
  onOpen: (open: boolean) => void;
}) {
  const { t } = useTranslation("live");
  const client = useQueryClient();
  const { missed, context } = props;
  const byId = new Map(props.schedule.map((r) => [r.id, r]));
  const rule = missed.rule ? context.rulesById.get(missed.rule) : undefined;
  const noFeed = missed.reason === "no_feed";
  const higher = rule && !noFeed ? raised(rule.priority) : null;
  const [asking, setAsking] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const dismiss = () => {
    setAsking(false);
    requestAnimationFrame(() => {
      const button = trigger.current;
      if (button?.isConnected) button.focus();
      else document.querySelector<HTMLButtonElement>(".lv-clash-sum")?.focus();
    });
  };
  const raise = useMutation({
    mutationFn: () =>
      call(api.PATCH("/api/v1/live/rules/{id}", { params: { path: { id: rule!.id } }, body: { priority: higher } })),
    onSuccess: async (changed) => {
      setAsking(false);
      const words = t("rec.raisedSaid", {
        title: changed.title,
        priority: priorityWords(changed.priority).toLowerCase(),
      });
      context.onSaid(words);
      const was = rule!.priority;
      context.onDone({
        words,
        undo: {
          run: async () => {
            await call(
              api.PATCH("/api/v1/live/rules/{id}", { params: { path: { id: changed.id } }, body: { priority: was } }),
            );
            return {
              words: t("rec.raisedUndone", { title: changed.title, priority: priorityWords(was).toLowerCase() }),
            };
          },
        },
      });
      await client.invalidateQueries({ queryKey: recordingsKey });
    },
  });
  // What it lost to: each one's own entry where the profile sees it.
  const rows = [
    {
      key: missed.id,
      out: true,
      title: missed.title,
      channel: missed.channel_name,
      at: missed as Recording | undefined,
      of: missed as Whose | null,
    },
    ...missed.conflicts.map((c, i) => {
      const own = c.recording ? byId.get(c.recording) : undefined;
      return {
        key: c.recording ?? `other-${i}`,
        out: false,
        title: c.title ?? null,
        channel: c.channel_name ?? null,
        at: own,
        of: own ?? (c.yours ? { profile: context.profile, profile_name: "" } : null),
      };
    }),
  ];
  const known = rows.flatMap((r) => (r.at ? [r.at] : []));
  const from = Math.min(...known.map((r) => r.start));
  const to = Math.max(...known.map((r) => r.stop));
  const span = Math.max(1, to - from);
  const who = (of: Whose | null) => {
    if (of === null) return t("rec.anotherProfiles");
    const owner = context.whose(of);
    return owner ? t("rec.theirs", { name: owner }) : t("rec.yours");
  };
  const shortage = missed.shortage;
  const when = upFirst(whenWords(shortage?.at ?? missed.start));
  const reason = reasonWords(missed.reason);
  const capacity =
    shortage &&
    [
      t("rec.recordingCount", { count: rows.length }),
      ...(shortage.required !== rows.length ? [t("rec.needed", { count: shortage.required })] : []),
      t("rec.connections", { count: shortage.available }),
    ].join(", ");
  return (
    <section
      id={`lv-clash-card-${missed.id}`}
      tabIndex={-1}
      className={props.open ? "lv-clash is-open" : "lv-clash"}
      aria-labelledby={`lv-clash-${missed.id}`}
    >
      <button
        type="button"
        id={`lv-clash-${missed.id}`}
        className="lv-clash-sum"
        aria-expanded={props.open}
        aria-controls={`lv-clash-body-${missed.id}`}
        onClick={() => props.onOpen(!props.open)}
      >
        <Icon name="alert" className="lv-icon" />
        <span className="lv-grow">
          {t("rec.clashSummary", { title: missed.title })}
          <small>
            {when} · {capacity ?? (rows.length > 1 ? t("rec.overlap", { count: rows.length }) : reason)}
          </small>
        </span>
        <Icon name={props.open ? "up" : "down"} className="lv-icon" />
      </button>
      <div className="lv-clash-body" id={`lv-clash-body-${missed.id}`}>
        {!noFeed && <p className="lv-clash-reason">{t("rec.noAlternative")}</p>}
        <ol className="lv-clash-list">
          {rows.map((row) => (
            <li key={row.key} className={row.out ? "is-out" : undefined}>
              {row.at ? (
                <span
                  className="lv-clash-bar"
                  aria-hidden="true"
                  style={{ "--a": (row.at.start - from) / span, "--b": (row.at.stop - from) / span } as CSSProperties}
                >
                  <i />
                </span>
              ) : (
                <span className="lv-clash-bar is-unknown" aria-hidden="true" />
              )}
              <span>
                <strong dir="auto">{row.title ?? t("rec.another")}</strong>
                <small>
                  <NamesLine
                    wraps
                    text={[
                      row.at ? timeSpan(row.at.start, row.at.stop) : null,
                      row.channel,
                      row.at?.rule && context.rulesById.get(row.at.rule)
                        ? t("rec.whoseRulePriority", {
                            whose: who(row.of),
                            priority: priorityWords(context.rulesById.get(row.at.rule)!.priority).toLowerCase(),
                          })
                        : t("rec.whoseRecording", { whose: who(row.of) }),
                    ]
                      .filter(Boolean)
                      .join(" · ")}
                    names={[row.channel, row.of && context.whose(row.of)]}
                  />
                </small>
              </span>
              {row.out ? (
                <span className="lv-will-miss">{t("rec.willMiss")}</span>
              ) : (
                <span className="lv-sched">{t("rec.willRecord")}</span>
              )}
            </li>
          ))}
        </ol>
        {rule ? (
          <div className="lv-clash-fixes">
            <p className="lv-clash-label">{t("rec.fixes")}</p>
            {higher && (
              <BareButton
                className="lv-fix"
                ref={trigger}
                disabled={raise.isPending}
                onClick={() => {
                  raise.reset();
                  setAsking(true);
                }}
              >
                <strong>{t("rec.raise", { title: rule.title })}</strong>
                <small>{t("rec.raiseLine", { priority: priorityWords(higher).toLowerCase() })}</small>
              </BareButton>
            )}
            <button type="button" className="lv-fix" onClick={() => context.onRule(rule)}>
              <strong>{t("rec.changeRule")}</strong>
              <small>
                {rule.kind === "program" || rule.kind === "movie"
                  ? t("rec.changeRuleLineOnce")
                  : rule.channel
                    ? t("rec.changeRuleLineOne")
                    : t("rec.changeRuleLine")}
              </small>
            </button>
            {!noFeed &&
              (context.admin ? (
                <Link className="lv-fix" to="/settings/live-tv">
                  <strong>{t("rec.addConnection")}</strong>
                  <small>{t("rec.addConnectionLine")}</small>
                </Link>
              ) : (
                <p className="lv-fix" role="note">
                  <strong>{t("rec.askConnection")}</strong>
                  <small>{t("rec.askConnectionLine")}</small>
                </p>
              ))}
            {asking && higher && (
              <RaisePriority
                missed={missed}
                higher={higher}
                rule={rule}
                busy={raise.isPending}
                error={raise.error}
                onConfirm={() => raise.mutate()}
                onCancel={dismiss}
                onChangeRule={() => {
                  setAsking(false);
                  context.onRule(rule);
                }}
              />
            )}
          </div>
        ) : (
          <p className="lv-clash-label">{t("rec.notYours")}</p>
        )}
      </div>
    </section>
  );
}

/** Only simulate a rule when the viewer asks. Reopening checks the latest plan. */
function RaisePriority(props: {
  missed: Recording;
  higher: Rule["priority"];
  rule: Rule;
  busy: boolean;
  error: unknown;
  onChangeRule: () => void;
  onConfirm: () => void;
  onCancel: () => void;
}) {
  const { t } = useTranslation("live");
  const { missed, higher } = props;
  const detail = useQuery({
    queryKey: [...recordingsKey, "preview", missed.id, higher],
    queryFn: () => call(api.GET("/api/v1/live/recordings/{id}", { params: { path: { id: missed.id } } })),
    retry: false,
    staleTime: 0,
    gcTime: 0,
  });
  const preview = detail.data?.priority_preview;
  const changed =
    detail.data &&
    (detail.data.rule !== missed.rule ||
      detail.data.state !== "conflict" ||
      detail.data.reason !== missed.reason ||
      detail.data.start !== missed.start ||
      (preview && preview.priority !== higher));
  return (
    <AskFirst
      title={t("rec.previewTitle", { title: props.rule.title, priority: priorityWords(higher).toLowerCase() })}
      kind="primary"
      preferred={preview && !preview.records ? { label: t("rec.changeRule"), run: props.onChangeRule } : undefined}
      confirm={t("rec.confirmRaise")}
      over={detail.isPending || detail.isFetching || !!changed || !!detail.error}
      busy={props.busy && t("rec.raising")}
      error={props.error}
      onConfirm={props.onConfirm}
      onCancel={props.onCancel}
    >
      {detail.isPending || detail.isFetching ? (
        <p role="status">{t("rec.checking")}</p>
      ) : detail.error ? (
        <Problem error={asError(detail.error)} retry={() => void detail.refetch()} />
      ) : changed ? (
        <p>{t("rec.planChanged")}</p>
      ) : preview ? (
        <>
          <p>
            {preview.records
              ? t("rec.willRecordTitle", { title: missed.title })
              : t("rec.stillMissed", { title: missed.title })}
          </p>
          {preview.displaced.map((title, i) => (
            <p key={i}>{t("rec.displaced", { title })}</p>
          ))}
          {preview.anonymous > 0 && <p>{t("rec.displacedOther", { count: preview.anonymous })}</p>}
          {!preview.displaced.length && !preview.anonymous && <p>{t("rec.noLoss")}</p>}
        </>
      ) : (
        <p>{t("rec.unknownImpact")}</p>
      )}
    </AskFirst>
  );
}

// ---- Recorded ----

/** What ended, a page at a time as the list's end comes near. */
function Recorded({ query, items, context }: { query: RecordedQuery; items: Recording[]; context: Context }) {
  const { t } = useTranslation("live");
  if (!query.data) return <Loading query={query} />;
  if (items.length === 0)
    return (
      <EmptyState level={2} icon="record" title={t("rec.noneRecorded")}>
        {t("rec.noneRecordedLine")}
      </EmptyState>
    );
  return (
    <>
      <VirtualList
        as="div"
        items={byDay(items)}
        itemKey={([day]) => String(day)}
        estimate={DAY_HEIGHT}
        place="recorded"
      >
        {([day, list]) => (
          <section className="lv-sday" aria-labelledby={`lv-rd-${day}`}>
            <h2 id={`lv-rd-${day}`}>{dayName(day)}</h2>
            <ul className="lv-slist is-recorded">
              {list.map((r) => (
                <RecordedRow key={r.id} recording={r} context={context} />
              ))}
            </ul>
          </section>
        )}
      </VirtualList>
      <LoadMore list={query} />
    </>
  );
}

/** What's wrong with a recording, or a rule. */
const FailedMark = ({ children }: { children: ReactNode }) => (
  <span className="lv-failed">
    <Icon name="alert" className="lv-icon" />
    {children}
  </span>
);

function RecordedRow({ recording: r, context }: { recording: Recording; context: Context }) {
  const { t } = useTranslation("live");
  const client = useQueryClient();
  const [asking, setAsking] = useState(false);
  const remove = useMutation({
    mutationFn: () =>
      call(api.DELETE("/api/v1/live/recordings/{id}", { params: { path: { id: r.id }, query: { ended: true } } })),
    onSuccess: async () => {
      setAsking(false);
      context.onSaid(t("rec.deleted", { title: r.title }));
      await client.invalidateQueries({ queryKey: recordingsKey });
    },
  });
  const line = recordingLine(r);
  const owner = context.whose(r);
  // The recording's own copy, from its start, by the player every work plays in.
  const play = usePlay(r.work ?? "");
  let state: ReactNode;
  if (r.state === "recorded")
    state = (
      <>
        <span className="lv-done">
          <Icon name="check" className="lv-icon" />
          {r.incomplete ? t("rec.recordedPart") : t("rec.recorded")}
        </span>
        {r.size != null && <small>{size(r.size)}</small>}
      </>
    );
  else
    state = (
      <>
        <FailedMark>{r.state === "missed" ? t("rec.missed") : t("rec.failed")}</FailedMark>
        <small>{reasonWords(r.reason)}</small>
      </>
    );
  const title = <strong dir="auto">{r.title}</strong>;
  return (
    <li className={r.state === "recorded" ? "lv-srow" : "lv-srow is-missed"}>
      <span className="lv-stime">
        <strong>{timeOfDay(r.start)}</strong>
        <small>{t("rec.until", { time: timeOfDay(r.stop) })}</small>
      </span>
      <span className="lv-sart">
        <ChannelLogo id={r.channel} name={r.channel_name} logo className="lv-logo" />
      </span>
      <div className="lv-srest">
        <span className="lv-swhat">
          {r.state === "recorded" && r.work ? <Link to={`/works/${r.work}`}>{title}</Link> : title}
          <small>
            <NamesLine
              wraps
              text={[line, r.channel_name, owner ? t("rec.theirs", { name: owner }) : null].filter(Boolean).join(" · ")}
              names={[r.subtitle, r.channel_name, owner]}
            />
          </small>
        </span>
        <span className="lv-sstate">{state}</span>
        <span className="lv-srow-acts">
          {r.state === "recorded" && r.work && r.copy && (
            <button
              type="button"
              className="lv-btn secondary"
              onClick={() => play({ title: r.title, copy: r.copy!, start_ms: 0 })}
            >
              <Icon name="play" className="lv-icon" />
              {t("rec.play")}
              <span className="sr-only">: {r.title}</span>
            </button>
          )}
          {r.state === "recorded" && r.work && r.copy && (
            <RecordingDownload
              work={r.work}
              title={r.title}
              durationMs={Math.max(0, r.stop - r.start)}
              className="lv-btn secondary"
            />
          )}
          <button type="button" className="lv-btn quiet" onClick={() => setAsking(true)}>
            {t("rec.delete")}
            <span className="sr-only">: {r.title}</span>
          </button>
        </span>
      </div>
      {asking && (
        <AskFirst
          title={t("rec.deleteTitle", { title: r.title })}
          confirm={t("rec.deleteYes")}
          busy={remove.isPending && t("rec.deleting")}
          error={remove.error}
          onConfirm={() => remove.mutate()}
          onCancel={() => setAsking(false)}
        >
          <p>{r.state === "recorded" ? t("rec.deleteLine") : t("rec.deleteMissedLine")}</p>
        </AskFirst>
      )}
    </li>
  );
}

// ---- Rules ----

function Rules(props: {
  query: { data?: { items: Rule[] }; error: Error | null; isPending: boolean; refetch: () => unknown };
  context: Context;
  schedule: readonly Recording[];
}) {
  const { t } = useTranslation("live");
  const { query, context } = props;
  if (query.error) return <Problem error={query.error} retry={() => void query.refetch()} />;
  if (!query.data) return <Loading query={query} />;
  const items = query.data.items;
  if (items.length === 0)
    return (
      <EmptyState
        level={2}
        icon="series"
        title={t("rec.noRules")}
        action={
          <Link className={buttonClass("secondary")} to="/live">
            {t("rec.toGuide")}
          </Link>
        }
      >
        {t("rec.noRulesLine")}
      </EmptyState>
    );
  const recordingNow = new Set(props.schedule.filter((r) => r.state === "recording" && r.rule).map((r) => r.rule!));
  return (
    <>
      <ul className="lv-rules">
        {items.map((rule) => {
          const owner = context.whose(rule);
          const channel = rule.channel ? (rule.channel_name ?? t("rule.oneChannel")) : t("rule.anyChannel");
          return (
            <li key={rule.id}>
              <button type="button" className="lv-rmain" onClick={() => context.onRule(rule)}>
                <span className="lv-swhat">
                  <strong dir="auto">{rule.title}</strong>
                  <small>{[kindWords(rule.kind), channel].join(" · ")}</small>
                  <small>
                    {[paddingWords(rule), keepWords(rule), owner ? t("rec.theirs", { name: owner }) : null]
                      .filter(Boolean)
                      .join(" · ")}
                  </small>
                </span>
                <span className={`lv-rpri pri-${rule.priority}`}>
                  {rule.priority !== "normal" && <Icon name="priority" className="lv-icon" />}
                  {priorityWords(rule.priority)}
                </span>
                <span className="lv-rnext">
                  {recordingNow.has(rule.id) ? (
                    <>
                      <small>{t("rec.nowLabel")}</small>
                      <RecordMark now>{t("rec.recordingNow")}</RecordMark>
                    </>
                  ) : rule.reason === "library_gone" ? (
                    <>
                      <small>{t("rec.recordsNothing")}</small>
                      <FailedMark>{t("rec.libraryGone")}</FailedMark>
                    </>
                  ) : (
                    <>
                      <small>{t("rec.next")}</small>
                      {rule.next != null
                        ? t("rec.nextAt", { day: dayName(rule.next), time: timeOfDay(rule.next) })
                        : t("rec.notInGuide")}
                    </>
                  )}
                </span>
                <Icon name="right" className="lv-go" />
              </button>
            </li>
          );
        })}
      </ul>
      <p className="lv-guide-foot">{t("rec.rulesFoot")}</p>
    </>
  );
}

/** "Tonight at 9:00 PM" for a heading: whenWords starts lower case for use mid-sentence. */
function upFirst(words: string): string {
  return words.charAt(0).toLocaleUpperCase() + words.slice(1);
}
