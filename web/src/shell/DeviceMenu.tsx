// Casting and remote control (specs/web.md#casting-and-remote-control;
// mockups/web/index.html, `#device-picker`): the one place for every
// playback target, in the top bar. Its list says where Play and Resume
// send things, this browser first (with "Playing in another tab" under
// it while another of its tabs plays), then what plays and the account's
// browsers used lately, then the household's devices, and under More the
// browsers idle for over a day; above it, what the chosen one plays, with
// its controls. While one is chosen, the trigger says its name.
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Suspense, useEffect, useRef, useState, type KeyboardEvent } from "react";
import { useTranslation } from "react-i18next";
import {
  destinationCommand,
  sessionWith,
  useGroups,
  useSessions,
  sessionDestination,
  selectionName,
  type Destination,
} from "../remote/groups";
import { GroupRows, SessionLine, groupLabel } from "../remote/GroupRows";
import type { Panel } from "../remote/GroupPanel";
import { chooseGroup, currentRemote } from "../remote/socket";
import { api } from "../api";
import { ago, clock } from "../format";
import { i18n, sentence, t, withWords, worded, type Sentence } from "../i18n";
import { once, onDemand } from "../onDemand";
import { away, chooseTarget, playsOn, useRemote, type Target } from "../remote/socket";
import { cx, Icon, LoadBoundary, Menu, namesInTitle, NamesLine } from "../ui";
import { BAR_BUTTON } from "./barButton";
import { entryName, entryNames, queueQuery, upcoming } from "../queue/data";
import { QIcon } from "../queue/icons";
import "../queue/queue.css";
import { castsChannels, dismissCastStop, useCastStops } from "../live/cast";

const GroupControls = onDemand(
  () => withWords(import("../live/GroupControls"), ["live", "player"]),
  (m) => m.GroupControls,
);
const GroupPanel = onDemand(
  () => import("../remote/GroupPanel"),
  (m) => m.GroupPanel,
);
const QueueView = onDemand(
  () => withWords(import("../queue/QueueView"), ["collections", "player"]),
  (m) => m.QueueView,
);

// A channel cast's rows, with its guide's words: loaded once a channel is cast.
const castNowPlaying = once(() => withWords(import("../live/CastNowPlaying"), ["live"]));
const ChannelNowPlaying = onDemand(castNowPlaying, (m) => m.ChannelNowPlaying);
const StoppedRow = onDemand(castNowPlaying, (m) => m.StoppedRow);

/** How long a browser may go unused before it's listed under More: about a day. */
export const IDLE_AFTER = 24 * 60 * 60 * 1000;

/**
 * What a target is, for the line under its name: a Jellyfin app by its own
 * name ("Swiftfin 1.3"); a browser with no name of its own, by when it was
 * last used ("Used 2 days ago"), to tell it from others of the same kind.
 */
export function kindOf(target: Target): string {
  if (target.kind === "player" && target.unnamed && target.used_at) {
    return t("shell:devices.used", { when: ago(usedAt(target)) });
  }
  if (target.kind === "jellyfin_app" && target.app) return target.app;
  const kind = `shell:devices.kinds.${target.kind}`;
  return i18n.exists(kind)
    ? t(kind as `shell:devices.kinds.${"player" | "google_cast" | "airplay" | "jellyfin_app"}`)
    : t("shell:devices.player");
}

/** A target's icon: a computer for a browser, a phone for a Jellyfin app the server doesn't say is on a TV, else a TV. */
export function iconOf(target: Target): "computer" | "phone" | "tv" {
  if (target.kind === "player") return "computer";
  if (target.kind === "jellyfin_app" && !target.on_tv) return "phone";
  return "tv";
}

/**
 * "Playing Heat", "Paused Heat", or nothing when nothing plays. A cast
 * device playing what this profile may not see says only "Playing".
 */
export function playingLine(target: Destination): string | null {
  const { state } = target;
  const title = state.title;
  switch (state.playing) {
    case "playing":
    case "buffering":
      return title ? t("shell:devices.playingTitle", { title }) : t("shell:devices.playing");
    case "paused":
      return title ? t("shell:devices.pausedTitle", { title }) : t("shell:devices.paused");
    case "starting":
      return title ? t("shell:devices.startingTitle", { title }) : t("shell:devices.starting");
    default:
      return null;
  }
}

/** When a target was last used, by the server's clock, never after now on this one's; now where it doesn't say. */
function usedAt(target: Target, now = Date.now()): number {
  const used = target.used_at ? Date.parse(target.used_at) : NaN;
  return Number.isNaN(used) ? now : Math.min(used, now);
}

/** Whether a target plays, as far as this profile may see. */
function plays(target: Target): boolean {
  return target.reachable && target.state.playing !== "idle";
}

/**
 * The targets in the order the menu lists them: what plays and the
 * browsers used lately (and the one chosen), latest first; then the
 * household's devices and apps, by name; then, as `more`, the browsers
 * idle for over a day, latest first.
 */
export function ordered(
  targets: Target[],
  chosen: string | null,
  now = Date.now(),
): { first: Target[]; more: Target[] } {
  const used = (t: Target) => usedAt(t, now);
  const idle = (t: Target) => t.kind === "player" && now - used(t) > IDLE_AFTER;
  const lately = targets
    .filter((t) => plays(t) || t.id === chosen || (t.kind === "player" && !idle(t)))
    .sort((a, b) => Number(plays(b)) - Number(plays(a)) || used(b) - used(a));
  const rest = targets.filter((t) => !lately.includes(t));
  const latest = (a: Target, b: Target) => used(b) - used(a);
  return { first: [...lately, ...rest.filter((t) => !idle(t))], more: rest.filter(idle).sort(latest) };
}

/** Has the server look for cast devices, as the menu opens, and while a player offers them: it looks when its last look is over 30 seconds old. */
function lookForDevices() {
  // Only the household's accounts cast; for others it's refused, and
  // nothing changes.
  void api.GET("/api/v1/cast/devices").catch(() => undefined);
}

/** How often the server is asked to look while a player's controls show: it forgets a device not seen for 5 minutes. */
const LOOK_EVERY_MS = 60_000;
/** When it was last asked, by any player. */
let lookedAt = -LOOK_EVERY_MS;

/** Has the server look for cast devices while a player's controls, and so its cast button, are `shown`. */
export function useDevicesLookedFor(shown: boolean) {
  useEffect(() => {
    if (!shown) return;
    let again: ReturnType<typeof setTimeout>;
    const look = () => {
      const due = lookedAt + LOOK_EVERY_MS - performance.now();
      if (due <= 0) {
        lookedAt = performance.now();
        lookForDevices();
      }
      again = setTimeout(look, due <= 0 ? LOOK_EVERY_MS : due);
    };
    look();
    return () => clearTimeout(again);
  }, [shown]);
}

/** The window event that opens the cast menu: Change, in a channel's Watch ▾. */
export const OPEN_CAST_MENU_EVENT = "bosh:open-cast-menu";

const row =
  "flex min-h-[54px] w-full cursor-pointer items-center gap-3 rounded-sm px-2 text-left text-base text-ink hover:bg-well aria-disabled:cursor-default aria-disabled:text-muted aria-disabled:hover:bg-transparent";
const rowIcon = "size-[34px] rounded-sm bg-sunken p-2 text-primary-soft";

export function DeviceMenu() {
  const remote = useRemote();
  const { t } = useTranslation(["shell", "queue"]);
  const [open, setOpen] = useState(false);
  // Worded as it's drawn, so a change of language redraws it.
  const [note, setNote] = useState<Sentence | null>(null);
  // Whether the browsers idle for over a day are shown.
  const [showMore, setShowMore] = useState(false);
  // A device's queue, shown in the menu in place of the list, by the target's id.
  const [queueOf, setQueueOf] = useState<string | null>(null);
  // Said to screen readers from the queue's view.
  const [said, setSaid] = useState({ text: "", n: 0 });
  const trigger = useRef<HTMLButtonElement>(null);
  const on = playsOn(remote);
  const missing = away(remote);
  const [panel, setPanel] = useState<Panel>();
  const opener = useRef("new");
  const groups = useGroups(open || !!remote.group?.saved, open);
  const playingRemote = remote.targets.some((d) => d.reachable && d.state.work);
  const {
    sessions,
    error: sessionError,
    refetch,
  } = useSessions(remote.self, open || !!remote.group || playingRemote || !!remote.own?.state.work);
  useEffect(() => {
    if (!groups.data && panel) setPanel(undefined);
  }, [groups.data, panel]);
  const rows = sessions.map((s) => sessionDestination(s, remote));
  const inSession = (id: string) => sessionWith(sessions, id);
  const goesTo = remote.group ? selectionName(remote.group) : on?.name;
  useEffect(() => {
    if (!remote.group || currentRemote().group !== remote.group) return;
    const { saved } = remote.group;
    const current = groups.data?.groups.find((g) => g.id === saved?.id);
    if (saved && groups.data && !current) {
      chooseGroup();
      setNote(sentence((t) => t("shell:groups.deleted")));
    } else if (saved && current && current.version !== saved.version) {
      setNote(sentence((t) => t("shell:groups.changed")));
    }
  }, [remote.group, groups.data]);
  // This browser's other tab playing counts, though it isn't listed.
  const playing = [...remote.targets, ...(remote.elsewhere ? [remote.elsewhere] : [])].filter(
    (t) => t.reachable && playingLine(t),
  ).length;
  const say = (text: string) => setSaid((was) => ({ text, n: was.n + 1 }));
  const queued = rows.find((r) => r.id === queueOf) ?? (on?.id === queueOf && !inSession(on.id) ? on : null);
  const showingQueue = queued?.queue ? queued : null;
  useEffect(() => {
    if (queueOf && !showingQueue) {
      setQueueOf(null);
      document.querySelector<HTMLElement>('[data-group="here"]')?.focus();
    }
  }, [queueOf, showingQueue]);
  const openPanel = (next: Panel, key: string) => {
    opener.current = key;
    setPanel(next);
    setNote(null);
  };
  const finish = (focus = opener.current, message?: string) => {
    setPanel(undefined);
    if (message) {
      say(message);
      setNote(null);
    }
    setTimeout(
      () =>
        (
          document.querySelector<HTMLElement>(`[data-group="${focus}"]`) ??
          document.querySelector<HTMLElement>('[data-group="new"]')
        )?.focus(),
      0,
    );
  };
  // Channels this profile cast, each with its remote (the server shows a channel cast to its caster alone).
  const channels = remote.targets.filter(
    (d) => !inSession(d.id) && d.reachable && castsChannels(d) && d.state.channel && d.state.playing !== "idle",
  );
  const stops = useCastStops();
  // A device playing again drops its stopped row: once it's been seen stopped, as the
  // stop's event may come before the device's state does.
  const seenIdle = useRef(new Set<string>());
  useEffect(() => {
    for (const target of remote.targets) {
      if (!stops.has(target.id)) {
        seenIdle.current.delete(target.id);
        continue;
      }
      const idle = target.state.playing === "idle" || target.state.playing === undefined;
      if (idle) seenIdle.current.add(target.id);
      else if (seenIdle.current.has(target.id)) dismissCastStop(target.id);
    }
  }, [remote.targets, stops]);
  const stopped = [...stops.values()].filter((s) => !channels.some((d) => d.id === s.device));
  const closeMenu = () => {
    setOpen(false);
    setPanel(undefined);
    setQueueOf(null);
    setShowMore(false);
  };
  const { first, more } = ordered(remote.targets, on?.id ?? null);
  /** Back to Casting, focus on the line that opened the queue. */
  const backToList = () => {
    const was = queueOf;
    setQueueOf(null);
    setTimeout(() => document.querySelector<HTMLElement>(`[data-cast-queue="${was}"]`)?.focus(), 0);
  };
  useEffect(() => {
    const opening = () => {
      lookForDevices();
      setQueueOf(null);
      setPanel(undefined);
      setOpen(true);
    };
    globalThis.addEventListener(OPEN_CAST_MENU_EVENT, opening);
    return () => globalThis.removeEventListener(OPEN_CAST_MENU_EVENT, opening);
  }, []);
  const label = goesTo ? t("devices.labelGoesTo", { name: goesTo }) : t("devices.label");
  const choose = (target: Target | null) => {
    if (target && !target.reachable) {
      const name = target.name;
      setNote(sentence((t) => t("shell:devices.onAnotherProfileNote", { name })));
      return;
    }
    setNote(null);
    // The chosen one again goes back to here.
    chooseTarget(target && target.id !== on?.id ? target : null);
  };
  return (
    <div className="relative">
      <button
        ref={trigger}
        type="button"
        aria-label={label}
        title={goesTo ? t("devices.titleGoesTo", { name: goesTo }) : t("devices.label")}
        aria-expanded={open}
        onClick={() => {
          if (!open) lookForDevices();
          setPanel(undefined);
          setOpen(!open);
          setQueueOf(null);
        }}
        className={cx(
          BAR_BUTTON,
          goesTo && "bg-tint-soft text-primary-strong wide:grid-flow-col wide:gap-2 wide:pr-4 wide:pl-[11px]",
        )}
      >
        <Icon name="cast" className="size-6 -translate-y-px stroke-[1.7]" />
        {goesTo && (
          <span className="hidden max-w-[14rem] truncate text-sm font-medium wide:inline" dir="auto">
            {goesTo}
          </span>
        )}
        {(playing > 0 || rows.length > 0) && (
          <span
            aria-hidden="true"
            className="absolute top-[7px] right-[6px] size-2.5 rounded-full bg-accent shadow-[0_0_0_2px_var(--color-paper)]"
          />
        )}
      </button>
      <Menu
        label={showingQueue ? t("queue:queueOn", { name: showingQueue.name }) : t("devices.label")}
        labelledBy={panel && groups.data ? "group-heading" : undefined}
        title={showingQueue || (panel && groups.data) ? undefined : t("devices.casting")}
        open={open}
        onClose={closeMenu}
        trigger={trigger}
        className={cx("wide:top-full wide:right-0 wide:mt-2", showingQueue ? "wide:w-[25rem]" : "wide:w-[22rem]")}
      >
        {panel && groups.data ? (
          <LoadBoundary what={t("devices.casting")}>
            <Suspense
              fallback={
                <p id="group-heading" role="status">
                  {t("groups.loading")}
                </p>
              }
            >
              <GroupPanel
                key={panel.page}
                panel={panel}
                listing={groups.data}
                sessions={sessions}
                finish={finish}
                done={() => {
                  closeMenu();
                  trigger.current?.focus();
                }}
                edit={(group) => openPanel({ page: "edit", group }, "edit-" + group.id)}
              />
            </Suspense>
          </LoadBoundary>
        ) : showingQueue ? (
          <CastQueue
            target={showingQueue}
            onBack={backToList}
            onDone={() => {
              closeMenu();
              trigger.current?.focus();
            }}
            say={say}
          />
        ) : (
          <>
            <h2 className="hidden px-2 pt-1 font-display text-subheading wide:block">{t("devices.casting")}</h2>
            <div id="remote" aria-live="polite">
              {rows.map((target) => (
                <NowPlaying
                  key={target.id}
                  target={target}
                  onQueue={() => setQueueOf(target.id)}
                  onDevices={() => openPanel({ page: "session", session: target.session! }, target.id)}
                />
              ))}
              {on && !inSession(on.id) && !channels.some((d) => d.id === on.id) && (
                <NowPlaying key={on.id} target={on} onQueue={() => setQueueOf(on.id)} />
              )}
              <LoadBoundary what={t("devices.casting")}>
                <Suspense fallback={null}>
                  {channels.map((target) => (
                    <ChannelNowPlaying key={target.id} target={target} onRemote={closeMenu} say={say} />
                  ))}
                  {stopped.map((s) => (
                    <StoppedRow
                      key={s.device}
                      stopped={s}
                      onDismissed={() =>
                        setTimeout(
                          () => document.querySelector<HTMLElement>('#device-list [aria-pressed="true"]')?.focus(),
                          0,
                        )
                      }
                    />
                  ))}
                </Suspense>
              </LoadBoundary>
              {missing && <p className="px-2.5 pt-1 pb-2 text-sm text-muted">{missing}</p>}
            </div>
            <div className="flex items-center justify-between gap-1">
              <p className={groupLabel}>{t("devices.goTo")}</p>
              {remote.self && (
                <button
                  type="button"
                  data-group="new"
                  className="min-h-11 cursor-pointer rounded-sm px-2 text-sm font-medium text-accent hover:bg-well"
                  aria-label={t("groups.selectDevices")}
                  onClick={() => openPanel({ page: "new" }, "new")}
                >
                  {t("groups.select")}
                </button>
              )}
            </div>
            {remote.self && (groups.error || sessionError) && (
              <p role="alert" className="px-2 text-sm text-danger">
                {(groups.error ?? sessionError)?.message}{" "}
                <button
                  type="button"
                  className="link-button"
                  onClick={() => {
                    void groups.refetch();
                    void refetch();
                  }}
                >
                  {t("groups.try")}
                </button>
              </p>
            )}
            <div
              id="device-list"
              className={cx("flex flex-col gap-0.5", remote.self && "[&_button[aria-pressed=true]]:bg-tint-soft")}
            >
              <button
                type="button"
                data-group="here"
                aria-pressed={!remote.chosen && !remote.group}
                className={row}
                onClick={() => choose(null)}
              >
                <Icon name="computer" className={rowIcon} />
                <span className="flex min-w-0 flex-1 flex-col">
                  {t("devices.thisBrowser")}
                  <small className="text-xs text-muted">
                    {remote.own && inSession(remote.own.id)
                      ? remote.elsewhere
                        ? t("devices.anotherTab")
                        : playingLine(remote.own)
                      : t("devices.playsHere")}
                  </small>
                </span>
                {!remote.chosen && !remote.group && <Icon name="check" className="size-5 text-accent" />}
              </button>
              {remote.elsewhere && !inSession(remote.elsewhere.id) && <ElsewhereRow target={remote.elsewhere} />}
              {groups.data && (
                <GroupRows listing={groups.data} open={openPanel} finish={finish} row={row} icon={rowIcon} />
              )}
              {first.map((target) => (
                <TargetRow key={target.id} target={target} chosen={on?.id === target.id} onChoose={choose} />
              ))}
              {more.length > 0 && (
                <button type="button" aria-expanded={showMore} className={row} onClick={() => setShowMore(!showMore)}>
                  <Icon name={showMore ? "up" : "down"} className={rowIcon} />
                  <span className="flex min-w-0 flex-1 flex-col">
                    {t("devices.more")}
                    <small className="truncate text-xs text-muted">
                      {t("devices.moreLine", { count: more.length })}
                    </small>
                  </span>
                </button>
              )}
              {showMore &&
                more.map((target) => (
                  <TargetRow key={target.id} target={target} chosen={on?.id === target.id} onChoose={choose} />
                ))}
            </div>
            {!remote.online ? (
              <p className="px-2.5 pt-1 pb-2 text-sm text-muted">{t("devices.offline")}</p>
            ) : remote.targets.length === 0 ? (
              <p className="px-2.5 pt-1 pb-2 text-sm text-muted">{t("devices.none")}</p>
            ) : null}
            <p role="status" className="px-2.5 text-sm text-muted empty:hidden">
              {note && worded(note)}
            </p>
          </>
        )}
        <p className="sr-only" aria-live="polite">
          <span key={said.n}>{said.text}</span>
        </p>
      </Menu>
    </div>
  );
}

/** A target to send Play to: its name, what it is or plays, and a tick while it's the one chosen. */
function TargetRow(props: { target: Target; chosen: boolean; onChoose: (target: Target) => void }) {
  const { t } = useTranslation("shell");
  const { target, chosen } = props;
  const line = playingLine(target);
  return (
    <button
      type="button"
      aria-pressed={chosen}
      aria-disabled={!target.reachable || undefined}
      className={row}
      onClick={() => props.onChoose(target)}
    >
      <Icon name={iconOf(target)} className={rowIcon} />
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="truncate text-left" dir="auto">
          {target.name}
        </span>
        <small className="truncate text-xs text-muted">
          {target.reachable ? (
            line ? (
              <NamesLine
                text={t("devices.kindAndLine", { kind: kindOf(target), line })}
                names={namesInTitle(target.state.title)}
              />
            ) : (
              kindOf(target)
            )
          ) : (
            t("devices.onAnotherProfile")
          )}
        </small>
        {target.reachable && target.problem && !line && (
          <small className="truncate text-xs text-danger">{target.problem}</small>
        )}
      </span>
      {chosen && <Icon name="check" className="size-5 text-accent" />}
    </button>
  );
}

/**
 * Under This browser, while another of its tabs plays and this one doesn't:
 * "Playing in another tab", what plays, and Pause or Resume and Stop, which
 * reach that tab.
 */
function ElsewhereRow({ target }: { target: Target }) {
  const { t } = useTranslation("shell");
  const [problem, setProblem] = useState("");
  const line = playingLine(target);
  if (!line) return null;
  return (
    // Indented to the rows' names: past `row`'s padding, its icon and its gap.
    <div className="flex min-h-[54px] items-center gap-1.5 pr-2 pl-[calc(34px+--spacing(5))]">
      <p className="min-w-0 flex-1 text-base">
        <span className="block truncate">{t("devices.anotherTab")}</span>
        <small className="block truncate text-xs text-muted">
          <NamesLine text={line} names={namesInTitle(target.state.title)} />
        </small>
        {problem && (
          <small role="alert" className="block text-xs text-danger">
            {problem}
          </small>
        )}
      </p>
      <PlayControls target={target} name={t("devices.anotherTabName")} onProblem={setProblem} />
    </div>
  );
}

/** Pause or Resume, and Stop, for what `target` plays, named `name` to screen readers; a refusal goes to `onProblem`. */
function PlayControls(props: { target: Destination; name: string; onProblem: (problem: string) => void }) {
  const { t } = useTranslation("shell");
  const { target, name, onProblem } = props;
  const paused = target.state.playing === "paused";
  const title = target.state.title ?? t("devices.whatPlays");
  const client = useQueryClient();
  const send = (type: "pause" | "resume" | "stop") => {
    onProblem("");
    destinationCommand(client, target, type).catch((failed: Error) => onProblem(failed.message));
  };
  const round = "tap-room grid size-9 shrink-0 cursor-pointer place-items-center rounded-full bg-well hover:bg-tint";
  return (
    <>
      {target.can.includes("pause") && (
        <button
          type="button"
          aria-label={paused ? t("devices.resumeOn", { title, name }) : t("devices.pauseOn", { title, name })}
          title={paused ? t("devices.resume") : t("devices.pause")}
          onClick={() => send(paused ? "resume" : "pause")}
          className={round}
        >
          <Icon name={paused ? "play" : "pause"} className="size-4 stroke-[2.2]" />
        </button>
      )}
      {target.can.includes("stop") && (
        <button
          type="button"
          aria-label={t("devices.stopOn", { title, name })}
          title={t("devices.stop")}
          onClick={() => send("stop")}
          className={round}
        >
          <Icon name="stop" className="size-4 stroke-[2.2]" />
        </button>
      )}
    </>
  );
}

/** What the chosen target plays, with Pause or Resume, and Stop; and what's next there, opening its queue. */
function NowPlaying({
  target,
  onQueue,
  onDevices,
}: {
  target: Destination;
  onQueue: () => void;
  onDevices?: () => void;
}) {
  const [problem, setProblem] = useState("");
  const { t } = useTranslation("shell");
  const line = playingLine(target);
  if (!line) return null;
  const { state } = target;
  const place =
    typeof state.position_ms === "number" && state.duration_ms
      ? t("devices.place", { position: clock(state.position_ms), duration: clock(state.duration_ms) })
      : null;
  return (
    <div className="mb-2 border-b border-line pb-2">
      <p className={groupLabel}>{t("devices.nowPlaying")}</p>
      <div className="flex items-center gap-1.5 py-1.5 pl-2.5">
        <p className="min-w-0 flex-1">
          <strong className="block text-left font-semibold wrap-anywhere" dir="auto">
            {target.name}
          </strong>
          <small className="block truncate text-xs text-muted">
            <NamesLine
              text={place ? t("devices.kindAndLine", { kind: line, line: place }) : line}
              names={namesInTitle(state.title)}
            />
          </small>
        </p>
        <PlayControls target={target} name={target.name} onProblem={setProblem} />
      </div>
      {target.session?.live && (
        <Suspense>
          <GroupControls session={target.session} problem={setProblem} />
        </Suspense>
      )}
      {target.session && onDevices && <SessionLine name={target.name} session={target.session} onOpen={onDevices} />}
      {target.queue && <NextLine target={target} onOpen={onQueue} />}
      {problem && (
        <p role="alert" className="px-2.5 text-sm text-danger">
          {problem}
        </p>
      )}
    </div>
  );
}

/** A device's queue, read again as its version moves while the menu shows it. */
function useTargetQueue(target: Destination) {
  const session = target.queue?.session ?? "";
  const queue = useQuery({ ...queueQuery(session), enabled: !!target.queue, retry: false });
  const version = target.queue?.version;
  useEffect(() => {
    if (queue.data && version !== undefined && version !== queue.data.version) void queue.refetch();
  }, [version, queue.data?.version]);
  return queue;
}

/** "Next: The Holdovers · 2 more" (or "Nothing next"), under what a device plays, opening its queue. */
function NextLine({ target, onOpen }: { target: Destination; onOpen: () => void }) {
  const { t } = useTranslation("queue");
  const queue = useTargetQueue(target);
  const info = target.queue!;
  const read = !queue.error && queue.data && queue.data.session === info.session ? queue.data : null;
  const coming = read ? upcoming(read) : info.first ? { entry: info.first, fromSource: false } : null;
  const count = read ? read.next.length : info.count;
  // The count keeps its room; the title gives way.
  const more = Math.max(0, count - (coming && !coming.fromSource ? 1 : 0));
  const what = coming ? t("next", { title: entryName(coming.entry, read?.now?.show) }) : t("nothingNextShort");
  return (
    <button
      type="button"
      data-cast-queue={target.id}
      aria-label={t("queueOnLabel", {
        name: target.name,
        line: more
          ? t("nextMore", { title: coming ? entryName(coming.entry, read?.now?.show) : "", count: more })
          : what,
      })}
      onClick={onOpen}
      className="mt-0.5 flex w-full cursor-pointer items-center gap-2 rounded-sm px-2.5 py-2 text-left text-sm text-ink-soft hover:bg-well"
    >
      <QIcon name="queue" className="q-menu-icon size-4 shrink-0" />
      <span className="min-w-0 flex-1 truncate">
        <NamesLine text={what} names={coming ? entryNames(coming.entry) : []} />
      </span>
      {more > 0 && <small className="shrink-0 text-xs text-muted">{t("moreCount", { count: more })}</small>}
      <QIcon name="go" className="q-menu-icon size-4 shrink-0 text-muted" />
    </button>
  );
}

/**
 * A device's queue in the menu itself (DESIGN.md#the-queue): Back and
 * "Queue on Kitchen TV" at the top (Done too, on phones), then the
 * queue's sections on paper. Escape or Back returns to Casting.
 */
function CastQueue(props: {
  target: Destination;
  onBack: () => void;
  onDone: () => void;
  say: (text: string) => void;
}) {
  const { t } = useTranslation(["queue", "ui"]);
  const { target } = props;
  const queue = useTargetQueue(target);
  const back = useRef<HTMLButtonElement>(null);
  useEffect(() => back.current?.focus(), []);
  const paused = target.state.playing === "paused";
  return (
    <div
      className="q-paper flex min-h-0 shrink flex-col"
      aria-labelledby="cq-title"
      onKeyDown={(event: KeyboardEvent) => {
        if (event.key !== "Escape") return;
        // Back to Casting, rather than closing the menu.
        event.preventDefault();
        props.onBack();
      }}
    >
      <div className="mb-2.5 flex items-center gap-2">
        <button
          ref={back}
          type="button"
          aria-label={t("back")}
          title={t("back")}
          onClick={props.onBack}
          className="tap-room -ml-1.5 grid size-9 shrink-0 cursor-pointer place-items-center rounded-full hover:bg-well pointer-coarse:size-11"
        >
          <QIcon name="back" className="q-menu-icon size-5" />
        </button>
        <h2 id="cq-title" className="min-w-0 flex-1 truncate font-display text-subheading">
          <NamesLine text={t("queueOn", { name: target.name })} names={[target.name]} />
        </h2>
        <button
          type="button"
          className="min-h-11 cursor-pointer px-2 text-sm font-semibold text-primary-strong wide:hidden"
          onClick={props.onDone}
        >
          {t("ui:menu.done")}
        </button>
      </div>
      <div className="-mx-1.5 max-h-[min(62vh,560px)] overflow-auto overscroll-contain px-1.5 max-wide:max-h-none">
        {!queue.error && queue.data ? (
          <LoadBoundary what={t("queueOn", { name: target.name })}>
            <Suspense fallback={<div className="min-h-32" aria-busy="true" />}>
              <QueueView
                queue={queue.data}
                id="cq"
                nowLine={paused ? t("paused") : t("playing")}
                ownDevice={target.name}
                say={props.say}
              />
            </Suspense>
          </LoadBoundary>
        ) : queue.error ? (
          <p role="alert" className="px-1 text-sm text-danger">
            {queue.error.message}
          </p>
        ) : (
          <div className="min-h-32" aria-busy="true" />
        )}
      </div>
    </div>
  );
}
