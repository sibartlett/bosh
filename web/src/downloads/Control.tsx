// The Download control (DESIGN.md#downloads): on a film's page between My
// List and Rate, beside a season's Mark as watched, and on each episode's
// row; its state in place, as its icon and a word or two. Choosing it opens
// its menu: the size, who it's for, audio and subtitles, then Download; or,
// once asked for, where it is and what can be done.
import { useIsMutating, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  useCallback,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
  type ReactNode,
  type RefObject,
} from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { api, call, Failure, workQuery, type CopyInfo, type WorkDetail } from "../api";
import { movedOnFrom, noteIfMovedOn, profileNow } from "../askedAs";
import { size as bytesWords, resolution } from "../format";
import { t } from "../i18n";
import { languageCode, languageName } from "../names";
import { useHeadingFocus } from "../settings/common";
import { usePreferences } from "../notices";
import { deviceId } from "../profile";
import type { EpisodeInfo } from "../shows/episodes";
import { announce, AskFirst, cx, Icon, Menu, Problem } from "../ui";
import { useAccess, useMainName } from "./access";
import { askAgain, checkIn, removeHere, useHere, type Here } from "./collector";
import {
  burnsIn,
  bytesAt,
  devicesQuery,
  downloadsQuery,
  estimate,
  keepers,
  likeMade,
  longName,
  plainName,
  rungKbps,
  screenHere,
  seen,
  shortName,
  sizesFor,
  sizeWords,
  smoothHere,
  spokenAs,
  suggest,
  toThisDevice,
  twinLine,
  whereElse,
  type Download,
  type AccountDevice,
  cancelDownload,
  usualOfSeveralQuery,
  usualSubtitles,
  type Seen,
} from "./data";
import { deviceName, apple, type CantKeep } from "./device";
import { orList } from "../format";
import type { Kept, Rung, Size } from "./kept";
import { allowPush, pushAnswer, pushPossible, refusePush } from "./push";
import { RenameDevice } from "./rename";
import { OpenAt } from "../address/Addresses";
import { elsewhereWords, wordsOf, type Words } from "./words";
import "./downloads.css";

/** The server's downloads and devices, and this device's own. */
export function useDownloads(enabled: boolean) {
  const list = useQuery({ ...downloadsQuery, enabled, retry: false });
  const devices = useQuery({ ...devicesQuery, enabled, retry: false });
  const here = useHere();
  return {
    list: list.data?.downloads,
    /** Other profiles' downloads, for one that manages. */
    others: list.data?.others,
    devices: devices.data?.devices,
    maySend: devices.data?.may_send ?? false,
    anyDevice: devices.data?.any_device,
    mayManage: devices.data?.may_manage ?? false,
    chosen: devices.data?.chosen ?? [],
    here,
  };
}

/** Where this profile may have a download go from here: this device first where it keeps them, then, sending, the others it may download to. */
export function targetsOf(
  devices: AccountDevice[] | undefined,
  here: boolean,
  maySend: boolean,
): { id: string; name: string }[] {
  const me = deviceId();
  const self = devices?.find((d) => d.id === me);
  return [
    ...(here ? [{ id: me, name: t("downloads:thisDevice", { name: self?.name ?? deviceName() }) }] : []),
    ...(maySend
      ? keepers(devices)
          .filter((d) => d.id !== me && d.may_download)
          .map((d) => ({ id: d.id, name: longName(d.id, devices) }))
      : []),
  ];
}

/**
 * Why this device isn't among them, in a line; where nowhere is, why not
 * and where it can ("Choose Download on MacBook Pro or iPad instead.").
 */
export function whyNotHere(options: {
  why: CantKeep | null;
  devices: AccountDevice[] | undefined;
  /** The profile downloads on any device, as the server says. */
  anyDevice: boolean | undefined;
  none: boolean;
  /** The main profile's name, who turns them on; null for the main profile itself. */
  main: string | null;
}): string {
  const { why, devices, none } = options;
  const me = deviceId();
  const { anyDevice, names } = whereElse(devices, options.anyDevice);
  const where = anyDevice ? t("downloads:why.anyDevice") : orList(names);
  const go = none && (anyDevice || names.length) ? ` ${t("downloads:why.instead", { where })}` : "";
  if (why === "tv") return `${t("downloads:why.tv")}${go}`;
  // Followed by the link to Bosh's address (`OpenAt`).
  if (why === "insecure") return `${t("downloads:why.insecure")}${go}`;
  if (why === "browser") return `${t("downloads:why.browser")}${go}`;
  if (why === "homeScreen") return t("downloads:why.homeScreen", { device: apple() ?? "iPhone" });
  const self = devices?.find((d) => d.id === me);
  const short = self ? shortName(self.id, devices) : (apple() ?? t("downloads:why.thisOne"));
  return `${
    none || !options.main
      ? t("downloads:why.notOn", { device: short })
      : t("downloads:why.notOnAsk", { device: short, main: options.main })
  }${go}`;
}

/** The ring a step under way draws: the track, the part done, the arrow while it comes here. */
export function DownloadIcon({ words, className }: { words: Pick<Words, "icon" | "ring">; className?: string }) {
  if (words.ring)
    return (
      <svg className={`icon dl-ring ${className ?? ""}`} viewBox="0 0 24 24" aria-hidden="true" focusable="false">
        <circle className="dl-ring-track" cx="12" cy="12" r="9" />
        <circle
          className="dl-ring-done"
          cx="12"
          cy="12"
          r="9"
          pathLength={100}
          strokeDasharray={`${words.ring.pct} 100`}
          transform="rotate(-90 12 12)"
        />
        {words.ring.arrow ? <path d="M12 8v7M9 12.5l3 3 3-3" /> : <path d="M12 12h.01" />}
      </svg>
    );
  return <Icon name={words.icon ?? "download"} className={className} />;
}

/** This device's first, where it keeps downloads; the rest as they come. */
const hereFirst = <T,>(list: T[], mine: (x: T) => boolean, keeps: boolean): T[] =>
  keeps ? [...list.filter(mine), ...list.filter((x) => !mine(x))] : list;

/**
 * Which of one device's downloads of a work shows, as this device sees
 * them (a copy kept here before the server hears of it counts as there):
 * the one there, else one under way, else a failed one.
 */
const rank = (s: Seen) => (s.shown === "on_device" ? 2 : s.shown === "failed" ? 0 : 1);

/**
 * The best of each device's downloads, as this device sees them, by
 * `key` (a device, or a device and a work): first listed where two rank
 * the same.
 */
function bestOf(list: Download[], here: Here, key: (d: Download) => string): Seen[] {
  const best = new Map<string, Seen>();
  for (const d of list) {
    const s = seen(d, here);
    // Removed here, the server still to hear of it: there no more.
    if (s.kept?.state === "removed") continue;
    const had = best.get(key(d));
    if (!had || rank(s) > rank(had)) best.set(key(d), s);
  }
  return [...best.values()];
}

/**
 * The profile's downloads of `work`, as its menu lists them: one per
 * device (the one there, else one under way, else a failed one), this
 * device's first where it keeps them.
 */
export function downloadsOf(work: string, list: Download[] | undefined, here: Here, keeps: boolean): Seen[] {
  return hereFirst(
    bestOf(
      (list ?? []).filter((d) => d.work === work),
      here,
      (d) => d.device,
    ),
    (s) => s.mine,
    keeps,
  );
}

/**
 * What the control says of a work's downloads, this device first: its own
 * under way or done; else one other device's ("On Mac"), or how many
 * ("On 2 devices", "For 2 devices" while some are still coming); else the
 * failed one's.
 */
export function controlWords(
  of: Seen[],
  devices: AccountDevice[] | undefined,
  freeHere: number | null,
): { words: Words; shown: string } | null {
  if (!of.length) return null;
  const live = of.filter((s) => s.shown !== "failed");
  const where = new Set(live.map((s) => s.download.device));
  const one = live.find((s) => s.mine) ?? (where.size === 1 ? live[0] : undefined) ?? (live.length ? null : of[0]);
  if (one) return { words: wordsOf(one, devices, freeHere), shown: one.shown };
  const all = live.every((s) => s.shown === "on_device");
  return {
    words: {
      icon: all ? "downloaded" : "device",
      ring: null,
      label: t(all ? "downloads:state.onDevices" : "downloads:state.forDevices", { count: where.size }),
      pct: null,
      line: "",
    },
    shown: all ? "on_device" : "several",
  };
}

/**
 * Where this profile may have a download go from here, as the menu has it;
 * `skip`'s devices (those it's on or coming to already) left out.
 */
function useTargets(devices: AccountDevice[] | undefined, skip: string[] = []) {
  const access = useAccess();
  const maySend = useQuery({ ...devicesQuery, enabled: false }).data?.may_send ?? false;
  const skipped = skip.join(" ");
  return useMemo(
    () => targetsOf(devices, access.here, maySend).filter((d) => !skipped.split(" ").includes(d.id)),
    [devices, access.here, maySend, skipped],
  );
}

/** What's picked in the chooser: null where nothing is, so what's suggested or usual shows. */
interface Picks {
  device: string | null;
  size: Size | null;
  /** The languages, each copy's own usual ones where it has none of them; "" is off. */
  audio: string | null;
  subtitles: string | null;
  /** The original's copy, once what's picked there needs it (`leaveOriginal`): it makes every size. */
  stay: string | null;
}
const nothingPicked: Picks = { device: null, size: null, audio: null, subtitles: null, stay: null };

/**
 * A control's menu: open or not, and whether the chooser stands in for its
 * list: opened with nothing asked for yet, or Download to another device
 * chosen. It stays while the download it sends comes into the list, for
 * the ask that may follow. What's picked in it is kept until the menu
 * shuts, so Back to the list loses nothing. `Gone` is what a row's trash
 * can asks about.
 */
function useControlMenu<Gone>() {
  const trigger = useRef<HTMLButtonElement>(null);
  const [open, setOpen] = useState(false);
  const isOpen = useRef(false);
  useEffect(() => {
    isOpen.current = open;
  }, [open]);
  const [choosing, setChoosing] = useState(false);
  // A device being renamed, or downloads being removed, from its row: the menu closes for the dialog.
  const [renaming, setRenaming] = useState<AccountDevice | null>(null);
  const [removing, setRemoving] = useState<Gone | null>(null);
  // Focus goes back to the menu's button once the dialog has gone: while it's open, all else is inert.
  const back = useRef(false);
  useEffect(() => {
    if (renaming || removing || !back.current) return;
    back.current = false;
    trigger.current?.focus();
  }, [renaming, removing]);
  const toAnother = useCallback(() => setChoosing(true), []);
  const [picks, setPicks] = useState(nothingPicked);
  const pick = useCallback((some: Partial<Picks>) => setPicks((now) => ({ ...now, ...some })), []);
  // The list is shown again from the chooser: focus goes to what opened it.
  const [returned, setReturned] = useState(false);
  const shut = () => {
    setOpen(false);
    setChoosing(false);
    setReturned(false);
    setPicks(nothingPicked);
  };
  /** Closed from inside it: focus goes back to its button, unless it was shut before what it did ended. */
  const close = () => {
    if (isOpen.current) trigger.current?.focus();
    shut();
  };
  return {
    trigger,
    open,
    choosing,
    shut,
    renaming,
    rename: (device: AccountDevice) => {
      shut();
      setRenaming(device);
    },
    removing,
    remove: (gone: Gone) => {
      shut();
      setRemoving(gone);
    },
    /** The dialog shut: focus goes back to the menu's button. */
    dialogDone: () => {
      back.current = true;
      setRenaming(null);
      setRemoving(null);
    },
    /** `empty`: nothing asked for yet, so it opens on the chooser. */
    toggle: (empty: boolean) => {
      if (open) return shut();
      setOpen(true);
      setChoosing(empty);
    },
    toAnother,
    picks,
    pick,
    returned,
    /** Back in the chooser: to the list, or closed where all it had has gone since. */
    back: (listed: boolean) => {
      if (!listed) return close();
      setChoosing(false);
      setReturned(true);
    },
    close,
  };
}

/** What a menu is about: a film, an episode, or a season (every episode it can download; each device's entry offers its own rest). */
interface Subject {
  kind: "film" | "episode" | "season";
  /** "Tenet", "S5 E1 · Bad Dates", "Season 5". */
  title: string;
  /** The show, for an episode or a season. */
  show?: string;
  season?: number;
  works: string[];
  durationMs: number;
  /** The work whose copies offer the sizes and tracks. */
  detail: string;
}

/** An episode's length, in ms; 0 where it isn't known. */
const msOf = (e: EpisodeInfo | undefined) => e?.duration_ms ?? e?.runtime_ms ?? 0;

/** Download, on a film's page: a quiet action between My List and Rate. */
export function FilmDownload({ work }: { work: WorkDetail }) {
  const access = useAccess();
  const { list, devices, here } = useDownloads(access.shows);
  if (!access.shows || !work.copies.some((c) => c.available)) return null;
  const of = downloadsOf(work.id, list, here, access.here);
  const subject: Subject = {
    kind: "film",
    title: work.title,
    works: [work.id],
    durationMs: work.duration_ms ?? 0,
    detail: work.id,
  };
  return (
    <div className="more-group dl-group">
      <ControlMenu subject={subject} of={of} devices={devices} here={here} className="sheet-secondary dl-control" />
    </div>
  );
}

/**
 * A finished recording's, on Live TV's Recordings: the same control and
 * menu as a film's, among the row's actions. Its copy is MPEG-TS, often
 * MPEG-2, converted like any other.
 */
export function RecordingDownload(props: { work: string; title: string; durationMs: number; className: string }) {
  const access = useAccess();
  const { list, devices, here } = useDownloads(access.shows);
  if (!access.shows) return null;
  const of = downloadsOf(props.work, list, here, access.here);
  const subject: Subject = {
    kind: "film",
    title: props.title,
    works: [props.work],
    durationMs: props.durationMs,
    detail: props.work,
  };
  return (
    <div className="more-group dl-group">
      <ControlMenu
        subject={subject}
        of={of}
        devices={devices}
        here={here}
        className={`${props.className} dl-control`}
      />
    </div>
  );
}

/** An episode's: a round button at its heading's end, its state as its icon. */
export function EpisodeDownload(props: { show: string; season: number; episode: EpisodeInfo; code: string }) {
  const access = useAccess();
  const { list, devices, here } = useDownloads(access.shows);
  const { episode } = props;
  if (!access.shows || !episode.available || episode.state === "missing" || episode.state === "to_air") return null;
  const of = downloadsOf(episode.id, list, here, access.here);
  const subject: Subject = {
    kind: "episode",
    title: `${props.code} · ${episode.title}`,
    show: props.show,
    works: [episode.id],
    durationMs: episode.duration_ms ?? episode.runtime_ms ?? 0,
    detail: episode.id,
  };
  return (
    <div className="ep-dl-group">
      <ControlMenu subject={subject} of={of} devices={devices} here={here} className="ep-dl" round />
    </div>
  );
}

/** An episode's download state in words, for its row's line, once it has one. */
export function useEpisodeDownloadWords(episode: string): { text: string; shown: string } | null {
  const access = useAccess();
  const { list, devices, here } = useDownloads(access.shows);
  if (!access.shows) return null;
  const said = controlWords(downloadsOf(episode, list, here, access.here), devices, here.free);
  if (!said) return null;
  const w = said.words;
  return { text: w.pct !== null ? `${w.label} ${w.pct}%` : w.label, shown: said.shown };
}

/** The episodes a season's Download takes: aired, in the library, the first of any two in one file. */
export function downloadable(episodes: EpisodeInfo[]): EpisodeInfo[] {
  const seconds = new Set(episodes.flatMap((e) => (e.also ?? []).map((a) => a.id)));
  return episodes.filter((e) => !seconds.has(e.id) && e.available && e.state !== "missing" && e.state !== "to_air");
}

/** A device's share of a season: its downloads of the season's episodes, one each, none failed; or, with none of those, its failed ones. */
export interface SeasonShare {
  device: string;
  /** For this device. */
  mine: boolean;
  downloads: Download[];
  /** Its failed ones, and those the browser cleared, of episodes with none under way or done there. */
  failed: Download[];
  cleared: Download[];
  /** How many are on the device, and how many still coming. */
  done: number;
  coming: number;
}

/** Failed, or cleared here by the browser, whatever the server last heard: to be downloaded again, in its place. */
const isGone = (here: Here) => (s: Seen) =>
  s.shown === "failed" || (s.mine && here.read && s.shown === "on_device" && s.kept?.state !== "on_device");

/** The downloads of `works` that asking for them again takes the place of. */
export const goneOf = (list: Download[] | undefined, works: string[], here: Here): Download[] =>
  (list ?? []).filter((d) => works.includes(d.work) && isGone(here)(seen(d, here)));

/**
 * Each device's share of a season, this device's first where it keeps
 * them, then as the server lists them, those where every one failed after.
 */
export function seasonShares(eps: EpisodeInfo[], list: Download[] | undefined, here: Here, keeps: boolean) {
  const works = new Set(eps.map((e) => e.id));
  // Each episode's best on each device, as a title's menu has it.
  const best = bestOf(
    (list ?? []).filter((d) => works.has(d.work)),
    here,
    (d) => `${d.device} ${d.work}`,
  );
  const gone = isGone(here);
  const shares = new Map<string, SeasonShare>();
  const shareOf = ({ download: { device }, mine }: Seen) => {
    const share = shares.get(device) ?? { device, mine, downloads: [], failed: [], cleared: [], done: 0, coming: 0 };
    shares.set(device, share);
    return share;
  };
  for (const s of best) {
    if (gone(s)) continue;
    const share = shareOf(s);
    share.downloads.push(s.download);
    if (s.shown === "on_device") share.done++;
    else share.coming++;
  }
  // Those with none better on their device.
  for (const s of best) if (s.shown === "failed") shareOf(s).failed.push(s.download);
  // With only what the browser cleared there, it's as if never asked for.
  for (const s of best) if (gone(s) && s.shown !== "failed") shares.get(s.download.device)?.cleared.push(s.download);
  return hereFirst([...shares.values()], (x) => x.mine, keeps);
}

/** Whether some of the season is on a share's device or coming to it, rather than all of it failed. */
const isLive = (share: SeasonShare) => share.downloads.length > 0;

/**
 * What a season's control says, this device first, as a title's: its own
 * share ("3 of 6 downloaded"); else one other device's ("3 of 6 on iPad",
 * "On iPad"), or how many; else Download failed, where all asked for did;
 * else Download season 5.
 */
export function seasonWords(every: SeasonShare[], count: number, number: number, devices: AccountDevice[] | undefined) {
  const shares = every.filter(isLive);
  // This device's share wherever the server lists it, else the one other device's.
  const first = shares.find((x) => x.mine) ?? (shares.length === 1 ? shares[0] : undefined);
  if (!shares.length)
    return {
      text: every.length ? t("downloads:state.failed") : t("downloads:season.download", { number }),
      icon: { icon: every.length ? "alert" : "download", ring: null },
      all: false,
      coming: 0,
    } as const;
  if (!first) {
    const on = shares.every((x) => x.done === count);
    return {
      text: t(on ? "downloads:state.onDevices" : "downloads:state.forDevices", { count: shares.length }),
      icon: { icon: on ? "downloaded" : "device", ring: null },
      all: on,
      coming: 0,
    } as const;
  }
  const all = first.done === count;
  const device = first.mine ? null : plainName(first.device, devices);
  let text: string;
  if (all) text = device ? t("downloads:state.on", { device }) : t("downloads:season.allHere", { number });
  else if (device) text = t("downloads:season.someOn", { done: first.done, of: count, device });
  else text = t("downloads:season.someHere", { done: first.done, of: count });
  const icon: Pick<Words, "icon" | "ring"> = all
    ? { icon: "downloaded", ring: null }
    : { icon: null, ring: { pct: Math.round((first.done / count) * 100), arrow: true } };
  return { text, icon, all, coming: first.coming };
}

/** A season's: beside Mark as watched, saying how much of it is here. */
export function SeasonDownload(props: { show: string; showId: string; season: number; episodes: EpisodeInfo[] }) {
  const { t } = useTranslation("downloads");
  const access = useAccess();
  const { list, devices, here } = useDownloads(access.shows);
  const menu = useControlMenu<Kept[]>();
  const eps = downloadable(props.episodes);
  if (!access.shows || props.season === 0 || !eps.length) return null;
  const shares = seasonShares(eps, list, here, access.here);
  const said = seasonWords(shares, eps.length, props.season, devices);
  const subject: Subject = {
    kind: "season",
    title: t("season.title", { number: props.season }),
    show: props.show,
    season: props.season,
    works: eps.map((e) => e.id),
    durationMs: eps.reduce((sum, e) => sum + (e.duration_ms ?? e.runtime_ms ?? 0), 0),
    detail: eps[0]!.id,
  };
  // Named with its season, which only Download season 5 says itself.
  const label = shares.length
    ? `${said.text}${said.coming ? t("season.comingToo", { count: said.coming }) : ""}: ${t("season.name", { number: props.season })}`
    : said.text;
  return (
    <div className="dl-group">
      <button
        ref={menu.trigger}
        type="button"
        className={cx(
          "sheet-secondary dl-control dl-season",
          said.all && "is-on_device",
          shares.length > 0 && !shares.some(isLive) && "is-failed",
        )}
        aria-haspopup="dialog"
        aria-expanded={menu.open}
        aria-label={label}
        onClick={() => menu.toggle(!shares.length)}
      >
        <DownloadIcon words={said.icon} />
        <span>{said.text}</span>
      </button>
      <Menu label={label} open={menu.open} onClose={menu.shut} trigger={menu.trigger} className="more-menu dl-menu">
        {menu.open &&
          (shares.length && !menu.choosing ? (
            <SeasonStatus
              subject={subject}
              eps={eps}
              shares={shares}
              devices={devices}
              here={here}
              onClose={menu.close}
              returned={menu.returned}
              onAnother={menu.toAnother}
              onRename={menu.rename}
              onRemove={menu.remove}
            />
          ) : (
            <Chooser
              subject={subject}
              devices={devices}
              here={here}
              picks={menu.picks}
              onPick={menu.pick}
              onBack={() => menu.back(shares.length > 0)}
              skip={shares.map((x) => x.device)}
              failed={goneOf(list, subject.works, here)}
              onShown={menu.toAnother}
              onClose={menu.close}
            />
          ))}
      </Menu>
      {menu.renaming && <RenameDevice device={menu.renaming} devices={devices} onDone={menu.dialogDone} />}
      {menu.removing && (
        <RemoveAsk
          kept={menu.removing}
          what={t("remove.season", { number: props.season })}
          reachable
          onDone={(said) => {
            menu.dialogDone();
            if (said) announce(said);
          }}
        />
      )}
    </div>
  );
}

/** A control and its menu. */
function ControlMenu(props: {
  subject: Subject;
  /** The work's downloads, this device's first. */
  of: Seen[];
  devices: AccountDevice[] | undefined;
  here: Here;
  className: string;
  round?: boolean;
}) {
  const { t } = useTranslation("downloads");
  const { subject, of } = props;
  const menu = useControlMenu<Seen>();
  const said = controlWords(of, props.devices, props.here.free);
  const w = said?.words ?? null;
  const named = subject.kind === "episode" ? `${subject.show} ${subject.title}` : subject.title;
  const label = w ? `${w.label}${w.pct !== null ? `, ${w.pct}%` : ""}: ${named}` : t("downloadThe", { title: named });
  return (
    <>
      <button
        ref={menu.trigger}
        type="button"
        className={`${props.className}${said ? ` is-${said.shown}` : ""}`}
        aria-haspopup="dialog"
        aria-expanded={menu.open}
        aria-label={label}
        title={props.round ? (w?.label ?? t("download")) : undefined}
        onClick={() => menu.toggle(!of.length)}
      >
        <DownloadIcon words={w ?? { icon: "download", ring: null }} />
        {!props.round && (
          <span>
            {w?.label ?? t("download")}
            {w?.pct != null && <span className="dl-pct"> {w.pct}%</span>}
          </span>
        )}
      </button>
      <Menu label={label} open={menu.open} onClose={menu.shut} trigger={menu.trigger} className="more-menu dl-menu">
        {menu.open &&
          (of.length && !menu.choosing ? (
            <Status
              subject={subject}
              of={of}
              devices={props.devices}
              here={props.here}
              onClose={menu.close}
              returned={menu.returned}
              onAnother={menu.toAnother}
              onRename={menu.rename}
              onRemove={menu.remove}
            />
          ) : (
            <Chooser
              subject={subject}
              devices={props.devices}
              here={props.here}
              picks={menu.picks}
              onPick={menu.pick}
              onBack={() => menu.back(of.length > 0)}
              skip={of.map((s) => s.download.device)}
              onShown={menu.toAnother}
              onClose={menu.close}
            />
          ))}
      </Menu>
      {menu.renaming && <RenameDevice device={menu.renaming} devices={props.devices} onDone={menu.dialogDone} />}
      {menu.removing && (
        <RemoveFromAsk
          subject={subject}
          seen={menu.removing}
          devices={props.devices}
          onDone={(said) => {
            menu.dialogDone();
            if (said) announce(said);
          }}
        />
      )}
    </>
  );
}

/** Download to another device: a secondary button under a rule, apart from the devices' rows, opening the chooser. */
function Another({ onClick, button }: { onClick: () => void; button: RefObject<HTMLButtonElement | null> }) {
  const { t } = useTranslation("downloads");
  return (
    <div className="dl-another">
      <button ref={button} type="button" className="dl-later" onClick={onClick}>
        <Icon name="download" />
        {t("another")}
      </button>
    </div>
  );
}

/** The top of a menu: Back where it was opened from the menu's list, its heading, and on phones the way out. */
function MenuTop({
  id,
  children,
  back,
  onClose,
  done,
  first,
  heading,
}: {
  id: string;
  children: ReactNode;
  back?: { button: RefObject<HTMLButtonElement | null>; go: () => void; disabled: boolean } | null;
  onClose?: () => void;
  done?: boolean;
  /** Focus starts on the heading, not on a row's trash can a second press would act on. */
  first?: boolean;
  heading?: RefObject<HTMLHeadingElement | null>;
}) {
  const { t } = useTranslation("downloads");
  return (
    <div className="menu-top">
      {back && (
        <button
          ref={back.button}
          type="button"
          className="dl-x dl-back"
          aria-label={t("back")}
          title={t("back")}
          disabled={back.disabled}
          onClick={back.go}
        >
          <Icon name="left" />
        </button>
      )}
      <h2 id={id} ref={heading} {...(first && { tabIndex: -1, "data-autofocus": true })}>
        {children}
      </h2>
      {onClose && (
        <button type="button" className="menu-done" onClick={onClose}>
          {done ? t("done") : t("cancel")}
        </button>
      )}
    </div>
  );
}

/** "See all downloads", where this device has the page. */
function SeeAll({ onClose }: { onClose: () => void }) {
  const { t } = useTranslation("downloads");
  const access = useAccess();
  if (!access.page) return null;
  return (
    <Link className="dl-all" to="/downloads" onClick={onClose}>
      {t("seeAll")}
    </Link>
  );
}

/** The icon beside why this device isn't offered: a TV, a browser, or the device. */
export const whyIcon = (why: CantKeep | null) =>
  why === "tv"
    ? ("screen" as const)
    : why === "browser" || why === "insecure"
      ? ("browser" as const)
      : ("device" as const);

/** A track's name for the menu: its language, else its title. */
const trackName = (language: string | null | undefined, title: string | null | undefined) =>
  language ? languageName(language) : (title ?? "");

/** The usual subtitles, in the menu, where they have no language of the copy's to be picked by. */
const USUAL = "usual";

/** Choosing a download: the size, who it's for, audio and subtitles, then Download. */
function Chooser(props: {
  subject: Subject;
  devices: AccountDevice[] | undefined;
  here: Here;
  /** The devices it's on or coming to already, left out of For; with any, it was opened from the menu's list. */
  skip?: string[];
  /** The profile's failed downloads of a season's episodes, and those cleared here by the browser, on any device: those on the one chosen go once it's asked for again. */
  failed?: Download[];
  /** What's picked, kept by the menu while its list is shown. */
  picks: Picks;
  onPick: (some: Partial<Picks>) => void;
  /** Back to the menu's list, where it was opened from it. */
  onBack: () => void;
  /** Shown: the menu keeps it, as what it sends comes into the list (for the ask that may follow). */
  onShown?: () => void;
  onClose: () => void;
}) {
  const { t } = useTranslation(["downloads", "common"]);
  const { subject } = props;
  const access = useAccess();
  const shown = props.onShown;
  useEffect(() => shown?.(), [shown]);
  const client = useQueryClient();
  const heading = useId();
  const detail = useQuery({ ...workQuery(subject.detail) });
  const me = deviceId();
  // Refused by the server since the menu was drawn: why, said at its head, and For drawn again with what's left.
  const [refusal, setRefusal] = useState<string | null>(null);
  // For: this device where it keeps this profile's downloads, then, sending, the others it may download to. Never "any device".
  // As it opened: downloads arriving meanwhile (its own, once sent) don't change For under it.
  // Where it's on or coming to, as now: but not the device it has just sent one to, so For holds still under the ask.
  const [sentTo, setSentTo] = useState<string | null>(null);
  const skip = (props.skip ?? []).filter((x) => x !== sentTo);
  const targets = useTargets(props.devices, skip);
  // Opened in place of the menu's list: focus goes to the size chosen, as when a menu opens.
  const form = useRef<HTMLFormElement>(null);
  const [fromList] = useState(() => (props.skip ?? []).length > 0);
  // Once the copy's sizes are known, so the size focused isn't one that then goes.
  // Back has it until then, and where no device is left to choose.
  const loaded = !detail.isPending;
  const back = useRef<HTMLButtonElement>(null);
  const some = targets.length > 0;
  useEffect(() => {
    const now = document.activeElement;
    if (!fromList || (now !== document.body && now !== back.current)) return;
    ((loaded && form.current?.querySelector<HTMLElement>("input:checked")) || back.current)?.focus();
  }, [fromList, loaded, some]);
  const { device: pickedDevice, size: pickedSize, audio: pickedAudio, subtitles: pickedSubs, stay } = props.picks;
  const pick = props.onPick;
  const device = targets.find((d) => d.id === pickedDevice)?.id ?? targets[0]?.id ?? me;
  const keeps = access.here;
  const mainName = useMainName();
  const anyDevice = useQuery({ ...devicesQuery, enabled: false }).data?.any_device;
  // Each size the server makes it at, with the copy it takes for it: which can differ from one size to another.
  const copies = detail.data?.copies ?? [];
  // None of them can be downloaded: the sizes of the first there, and the server says why once it's asked.
  const first = copies.find((c) => c.available) ?? null;
  const sizes: { size: Size; copy?: string; kbps: number }[] = detail.data?.downloads.length
    ? detail.data.downloads
    : sizesFor(first?.width, first?.height).map((size) => ({ size, copy: first?.id, kbps: rungKbps(size) }));
  // The original's copy, once what's picked there needs it, is named in the ask. Kept to from then on, so the
  // languages listed stay whichever is picked next.
  const stayed = copies.find((c) => c.id === stay) ?? null;
  const copyFor = (size: Size) =>
    stayed ?? copies.find((c) => c.id === sizes.find((x) => x.size === size)?.copy) ?? null;
  const rungs = sizes.flatMap(({ size }) => (size === "original" ? [] : [size]));
  const [smooth, setSmooth] = useState<Set<Rung> | null>(null);
  useEffect(() => {
    if (keeps && typeof navigator.mediaCapabilities?.decodingInfo === "function") void smoothHere().then(setSmooth);
  }, [keeps]);
  const otherName = props.devices?.find((d) => d.id === device)?.name;
  const suggested = suggest({
    offered: rungs,
    screen: device === me ? screenHere() : null,
    smooth: device === me ? smooth : null,
    free: device === me ? props.here.free : null,
    durationMs: subject.durationMs,
    name: otherName,
  });
  const subsOn = (copy: CopyInfo | null) => pickedSubs && spokenAs(pickedSubs, copy?.download_subtitles ?? []);
  const audioOn = (copy: CopyInfo | null) => pickedAudio && spokenAs(pickedAudio, copy?.audio_tracks ?? []);
  // The copy's own video first, where it can be copied as it is: never suggested. Not while the subtitles
  // it would have are pictures in it. A pick the size shown doesn't have counts for nothing.
  const originalCopy = copyFor("original");
  const shownCopy = copyFor(pickedSize ?? suggested);
  const onOriginal = (on: typeof subsOn) => (on(shownCopy) === null ? null : on(originalCopy));
  const original = originalCopy !== null && !burnsIn(originalCopy, onOriginal(subsOn), onOriginal(audioOn));
  const offered = original ? sizes : sizes.filter(({ size }) => size !== "original");
  const chosen = pickedSize && offered.some(({ size }) => size === pickedSize) ? pickedSize : suggested;
  // The tracks are those of the copy the size chosen is made of.
  const best = copyFor(chosen);
  const audio = audioOn(best);
  const subs = subsOn(best);
  // The usual audio: the copy's default audio's language.
  const audios = [
    ...new Map((best?.audio_tracks ?? []).filter((a) => a.language).map((a) => [a.language!, a])).values(),
  ];
  const usualAudio = best?.audio_tracks.find((a) => a.id === best.audio)?.language ?? audios[0]?.language ?? "";
  // The usual subtitles over the audio chosen, as the server says; for a season whose first episode has none,
  // another episode's, so the menu says Off only where none of them comes with any.
  const firstSubs = best && usualSubtitles(best, audio);
  const others = useQuery({
    ...usualOfSeveralQuery(subject.works, chosen, audio),
    enabled: subject.works.length > 1 && best !== null && !firstSubs,
  });
  const usualSubs = firstSubs ?? others.data?.subtitles ?? null;
  // Shown as the copy's own of that name, where it has them; forced ones aren't all of a language's.
  const usualName =
    usualSubs &&
    [
      usualSubs.language ? languageName(usualSubs.language) : t("unknown"),
      ...(usualSubs.forced ? [t("common:subtitles.forced")] : []),
    ].join(" · ");
  const usualNamed = best?.download_subtitles.find((s) => languageName(s.language) === usualName)?.language;
  // Pictures come with what's picked, so no longer the original: a size chosen after it, not it again. The audio
  // and subtitles picked there stay: where a size comes of a copy without them, all are made of the original's copy,
  // or, for several works, whose copies the server chooses, it's a size whose copy has them, whatever's suggested
  // next: the audio alone where none has both, else the subtitles alone.
  const leaveOriginal = (language: string | null, over: string | null) => {
    if (chosen !== "original" || !best || !burnsIn(best, language === USUAL ? null : language, over)) return;
    const speaks = (size: Size) => !over || spokenAs(over, copyFor(size)?.audio_tracks ?? []) !== null;
    const usualOf = (copy: CopyInfo | null) => {
      const usual = copy && usualSubtitles(copy, over && spokenAs(over, copy.audio_tracks));
      return usual && `${languageCode(usual.language ?? "")} ${usual.forced}`;
    };
    const shows = (size: Size) => {
      const copy = copyFor(size);
      if (language === USUAL) return usualOf(copy) === usualOf(best);
      return !language || spokenAs(language, copy?.download_subtitles ?? []) !== null;
    };
    const both = (size: Size) => speaks(size) && shows(size);
    if (rungs.every(both)) pick({ size: null });
    else if (subject.works.length > 1) {
      const nearest = [suggested, ...rungs];
      pick({ size: nearest.find(both) ?? nearest.find(speaks) ?? nearest.find(shows) ?? null });
    } else pick({ stay: best.id, size: null });
  };
  const [problem, setProblem] = useState<Error | null>(null);
  const [busy, setBusy] = useState(false);
  const [asking, setAsking] = useState<string | null>(null);
  const free =
    device === me
      ? props.here.free !== null
        ? t("free.here", { free: bytesWords(props.here.free) })
        : null
      : t("free.other", { device: shortName(device, props.devices) });
  const why = access.here
    ? null
    : whyNotHere({ why: access.why, devices: props.devices, anyDevice, none: !targets.length, main: mainName });
  const count = subject.works.length;

  const submit = async () => {
    setBusy(true);
    setProblem(null);
    try {
      await call(
        api.POST("/api/v1/conversions", {
          body: {
            works: subject.works,
            ...(stayed && { copy: stayed.id }),
            size: chosen,
            // Those picked; else left to the server, which follows the
            // profile work by work, as the first's usual are for it.
            audio: audio || null,
            // Off shown because the server couldn't say is Off too.
            ...(subs === null && (usualSubs || !others.isError) ? {} : { subtitles: subs ? [subs] : [] }),
            device,
            from: me,
          },
        }),
      );
      setSentTo(device);
      await clearReplaced((props.failed ?? []).filter((d) => d.device === device));
      await client.invalidateQueries({ queryKey: ["downloads"] });
      if (device === me) void checkIn();
      const whom = device === me ? t("forThis") : shortName(device, props.devices);
      const done =
        subject.kind === "season"
          ? t("queued.episodes", { count, device: whom })
          : t("queued.one", {
              title: subject.kind === "episode" ? subject.title.split(" · ").pop() : subject.title,
              device: whom,
            });
      // The first download to this device asks, here, whether to be told when downloads are ready.
      if (device === me && pushPossible() && pushAnswer() === "unasked") {
        setAsking(done);
        announce(done);
        return;
      }
      props.onClose();
      announce(done);
    } catch (error) {
      // The profile's permissions changed since the menu was drawn: why, and For again with what's left.
      if (
        error instanceof Failure &&
        error.status === 403 &&
        (error.reason === "not_there" || error.reason === "not_sent")
      ) {
        const left = await client
          .fetchQuery({ ...devicesQuery, staleTime: 0 })
          .then((answer) => {
            // This device too may have been left out since: as the answer has it, not as drawn.
            const self = answer.devices.find((d) => d.id === deviceId());
            const here = access.keeps === true && (self ? self.may_download : true);
            return targetsOf(answer.devices, here, answer.may_send).filter((d) => !skip.includes(d.id));
          })
          .catch(() => targets.filter((d) => d.id !== device));
        const words = `${
          error.reason === "not_there"
            ? t("refused.device", { device: longName(device, props.devices) })
            : t("refused.send")
        } ${left.length ? t("refused.chooseAgain") : t("refused.nothing")}`;
        setRefusal(words);
        announce(words);
      } else setProblem(error as Error);
    } finally {
      setBusy(false);
    }
  };

  if (asking)
    return (
      <PushAsk
        done={asking}
        onAnswer={(said) => {
          props.onClose();
          announce(said);
        }}
      />
    );
  const select = (
    id: string,
    label: string,
    value: string,
    options: { value: string; label: string }[],
    set: (v: string) => void,
  ) => (
    <div className="dl-field">
      <label htmlFor={id}>{label}</label>
      <div className="dl-select">
        <select id={id} value={value} onChange={(event) => set(event.target.value)}>
          {options.map((o) => (
            <option key={o.value} value={o.value}>
              {o.label}
            </option>
          ))}
        </select>
        <Icon name="down" />
      </div>
    </div>
  );
  const title =
    subject.kind === "film"
      ? t("menu.film", { title: subject.title })
      : subject.kind === "season"
        ? t("menu.season", { number: subject.season })
        : t("menu.episode");
  const head = (
    <>
      <MenuTop
        id={heading}
        back={fromList ? { button: back, go: props.onBack, disabled: busy } : null}
        onClose={props.onClose}
        done={!targets.length}
      >
        {title}
      </MenuTop>
      {subject.kind !== "film" && (
        <p className="dl-subject">
          {subject.show}
          {subject.kind === "episode" && ` · ${subject.title}`}
        </p>
      )}
      {refusal && (
        <p className="dl-refused">
          <Icon name="alert" />
          <span>{refusal}</span>
        </p>
      )}
    </>
  );
  // Escape, and a TV's Back, go back a step too, rather than closing the menu.
  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key !== "Escape" || !fromList || busy) return;
    event.preventDefault();
    props.onBack();
  };
  // Nowhere this profile may download from here: why, and where it can.
  if (!targets.length)
    return (
      <div role="group" aria-labelledby={heading} onKeyDown={onKeyDown}>
        {head}
        <div className="dl-nowhere">
          <Icon name={whyIcon(access.why)} />
          <p>
            {why}
            {access.why === "insecure" && (
              <>
                {" "}
                <OpenAt />
              </>
            )}
          </p>
        </div>
        <SeeAll onClose={props.onClose} />
      </div>
    );
  return (
    <div role="group" aria-labelledby={heading} onKeyDown={onKeyDown}>
      {head}
      <form
        ref={form}
        className="dl-form"
        onSubmit={(event) => {
          event.preventDefault();
          if (!busy) void submit();
        }}
      >
        <fieldset className="dl-sizes">
          <legend>
            {t("size")}
            {subject.kind === "season" && <span> · {t("episodes", { count })}</span>}
          </legend>
          {offered.map(({ size, kbps }) => (
            <label key={size} className="dl-opt">
              <input
                type="radio"
                name="dl-size"
                value={size}
                checked={chosen === size}
                // Picks this size's copy hadn't are gone, as shown, rather than back with another size.
                onChange={() =>
                  pick({ size, ...(audio === null && { audio: null }), ...(subs === null && { subtitles: null }) })
                }
              />
              <span className="dl-opt-mark">
                <Icon name="check" />
              </span>
              <span className="dl-opt-name">
                {sizeWords(size, resolution(copyFor(size)?.width, copyFor(size)?.height))}
                {size === suggested && <span className="dl-suggest">{t("suggested")}</span>}
              </span>
              <span className="dl-opt-size">
                {subject.durationMs > 0 ? bytesWords(bytesAt(kbps, subject.durationMs)) : ""}
              </span>
            </label>
          ))}
        </fieldset>
        {targets.length === 1 ? (
          // One device alone is said, not chosen.
          <div className="dl-field">
            <span className="dl-label" id={`${heading}-for`}>
              {t("for")}
            </span>
            <p className="dl-for-one" aria-labelledby={`${heading}-for`}>
              {targets[0]!.name}
            </p>
          </div>
        ) : (
          select(
            `${heading}-for`,
            t("for"),
            device,
            targets.map((d) => ({ value: d.id, label: d.name })),
            (device) => pick({ device }),
          )
        )}
        {why && (
          <p className="dl-why">
            <Icon name={whyIcon(access.why)} />
            <span>
              {why}
              {access.why === "insecure" && (
                <>
                  {" "}
                  <OpenAt />
                </>
              )}
              {access.why === "homeScreen" && (
                <>
                  {" "}
                  <Link to="/downloads" state={toThisDevice} onClick={props.onClose}>
                    {t("why.how")}
                  </Link>
                </>
              )}
            </span>
          </p>
        )}
        <div className="dl-pair">
          {select(
            `${heading}-audio`,
            t("audio"),
            audio ?? usualAudio,
            audios.length
              ? audios.map((a) => ({ value: a.language!, label: trackName(a.language, a.title) }))
              : [{ value: "", label: t("usualAudio") }],
            (language) => {
              pick({ audio: language });
              leaveOriginal(subs, language);
            },
          )}
          {select(
            `${heading}-subtitles`,
            t("subtitles"),
            subs ?? usualNamed ?? (usualSubs ? USUAL : ""),
            [
              { value: "", label: t("off") },
              ...(best?.download_subtitles ?? []).map((s) => ({
                value: s.language,
                label: trackName(s.language, null),
              })),
              ...(usualSubs && !usualNamed ? [{ value: USUAL, label: usualName! }] : []),
            ],
            (value) => {
              pick({ subtitles: value === USUAL ? null : value });
              leaveOriginal(value, audio);
            },
          )}
        </div>
        {free && <p className="dl-free">{free}</p>}
        {problem && <Problem error={problem} />}
        <button
          type="submit"
          className="dl-go"
          disabled={busy || detail.isPending || (subs === null && others.isFetching)}
        >
          <Icon name="download" />
          {subject.kind === "season" ? t("downloadEpisodes", { count }) : t("download")}
        </button>
      </form>
      <SeeAll onClose={props.onClose} />
    </div>
  );
}

/** After a first download to this device: whether to be told when downloads are ready. */
function PushAsk({ done, onAnswer }: { done: string; onAnswer: (said: string) => void }) {
  const { t } = useTranslation("downloads");
  const heading = useId();
  const question = useId();
  const allow = useRef<HTMLButtonElement>(null);
  const { change } = usePreferences(false);
  useEffect(() => allow.current?.focus(), []);
  return (
    <div role="group" aria-labelledby={heading}>
      <MenuTop id={heading}>{done}</MenuTop>
      <div className="dl-ask">
        <Icon name="bell" className="dl-ask-icon" />
        <p id={question}>{t("ask.question")}</p>
      </div>
      <div className="dl-ask-actions" role="group" aria-labelledby={question}>
        <button
          ref={allow}
          type="button"
          className="dl-go"
          onClick={() =>
            void allowPush().then((on) => {
              if (on === "switched") return;
              // The profile may have turned them off on another device.
              if (on === "on") change("download_ready", "push", true);
              onAnswer(on === "on" ? t("ask.on") : on === "refused" ? t("ask.refused") : t("ask.off"));
            })
          }
        >
          {t("ask.allow")}
        </button>
        <button type="button" className="dl-later" onClick={() => void refusePush().then(() => onAnswer(t("ask.off")))}>
          {t("ask.notNow")}
        </button>
      </div>
    </div>
  );
}

/**
 * A menu's title once it has downloads, as the control words it: "Tenet ·
 * on 3 devices", "… for 2 devices" while some are still coming, "… on
 * Mac", "… on this device"; the title alone where every one failed.
 */
export function menuTitle(
  title: string,
  live: { device: string; mine: boolean; done: boolean }[],
  devices: AccountDevice[] | undefined,
): string {
  const one = live[0];
  if (!one) return title;
  const where =
    live.length > 1
      ? t("downloads:menu.devices", { count: live.length })
      : one.mine
        ? t("downloads:menu.thisDevice")
        : plainName(one.device, devices);
  return t(live.every((x) => x.done) ? "downloads:menu.on" : "downloads:menu.for", { title, where });
}

/** Rename, from a row, for a profile that may: one that manages the account's downloads. */
function useRenaming(onRename: (device: AccountDevice) => void) {
  const may = useQuery({ ...devicesQuery, enabled: false }).data?.may_manage ?? false;
  return may ? onRename : undefined;
}

/**
 * A menu with downloads: its title saying where, a row for each device,
 * this device's first; then Download to another device, where one is
 * left, and See all downloads.
 */
function StatusFrame(props: {
  /** "Tenet", "Slow Horses · S5 E1 · Bad Dates", "Season 5". */
  title: string;
  live: { device: string; mine: boolean; done: boolean }[];
  /** The devices it's on or coming to, failed ones' too. */
  taken: string[];
  devices: AccountDevice[] | undefined;
  onClose: () => void;
  /** Shown again by Back in the chooser: focus goes to what opened it. */
  returned: boolean;
  onAnother: () => void;
  onRename: (device: AccountDevice) => void;
  /** The rows, told which devices it could be asked for again on now, and Rename where the profile may. */
  children: (row: { askable: (device: string) => boolean; onRename?: (device: AccountDevice) => void }) => ReactNode;
}) {
  const heading = useId();
  const targets = useTargets(props.devices);
  const onRename = useRenaming(props.onRename);
  // A row's button goes with what it was for: some of a season asked for again, say.
  const { heading: top, ...focus } = useHeadingFocus();
  const another = useRef<HTMLButtonElement>(null);
  const [returned] = useState(props.returned);
  useEffect(() => {
    if (returned) (another.current ?? top.current)?.focus();
  }, [returned, top]);
  return (
    <div role="group" aria-labelledby={heading} {...focus}>
      <MenuTop id={heading} heading={top} onClose={props.onClose} done first>
        {menuTitle(props.title, props.live, props.devices)}
      </MenuTop>
      {props.children({ askable: (device) => targets.some((x) => x.id === device), onRename })}
      {targets.some((x) => !props.taken.includes(x.id)) && <Another button={another} onClick={props.onAnother} />}
      <SeeAll onClose={props.onClose} />
    </div>
  );
}

/** A work with downloads: a row for each device it's on or coming to, with its state and what can be done. */
function Status(props: {
  subject: Subject;
  of: Seen[];
  devices: AccountDevice[] | undefined;
  here: Here;
  onClose: () => void;
  returned: boolean;
  onAnother: () => void;
  onRename: (device: AccountDevice) => void;
  /** Asks before another device's copy goes, the menu closing for it. */
  onRemove: (seen: Seen) => void;
}) {
  const { subject } = props;
  return (
    <StatusFrame
      {...props}
      title={subject.kind === "episode" ? `${subject.show} · ${subject.title}` : subject.title}
      live={props.of
        .filter((s) => s.shown !== "failed")
        .map((s) => ({ device: s.download.device, mine: s.mine, done: s.shown === "on_device" }))}
      taken={props.of.map((s) => s.download.device)}
    >
      {(row) =>
        props.of.map((s) => (
          <Entry
            key={s.download.id}
            subject={subject}
            seen={s}
            devices={props.devices}
            here={props.here}
            askable={row.askable(s.download.device)}
            onClose={props.onClose}
            onRename={row.onRename}
            onRemove={props.onRemove}
          />
        ))
      }
    </StatusFrame>
  );
}

/** What went wrong, in a failed download's line, behind the alert icon. */
export function Went({ children }: { children: ReactNode }) {
  return (
    <>
      <Icon name="alert" className="dl-went" />
      {children}
    </>
  );
}

/**
 * One device's row in a menu: its name in bold, its state in the line
 * under it, its actions at its end. Where another device has its name, a
 * line of its own says when it last opened Bosh, with Rename for one who
 * may.
 */
function Row(props: {
  device: string;
  mine: boolean;
  devices: AccountDevice[] | undefined;
  /** The state, for its look: a failed one's line in `danger`. */
  state?: string;
  line: ReactNode;
  bar?: ReactNode;
  /** Its icon buttons, and Try again. */
  end?: ReactNode;
  /** What goes under it: a season's Download the other N. */
  under?: ReactNode;
  problem: Error | null;
  /** Rename, where the profile may. */
  onRename?: (device: AccountDevice) => void;
}) {
  const { t } = useTranslation("downloads");
  const named = useId();
  const told = useId();
  const d = props.devices?.find((x) => x.id === props.device);
  const twin = props.mine ? null : twinLine(props.device, props.devices);
  return (
    <div
      className={cx("dl-where", props.state && `is-${props.state}`)}
      role="group"
      aria-labelledby={twin ? `${named} ${told}` : named}
    >
      <div className="dl-where-main">
        <div className="dl-where-text">
          <h3 id={named} className="dl-where-name">
            {props.mine ? t("entry.here") : (d?.name ?? t("entry.another"))}
          </h3>
          <p className="dl-where-line">{props.line}</p>
          {twin && (
            <p className="dl-where-twin">
              <span id={told}>{twin}</span>
              {props.onRename && d && (
                <button
                  type="button"
                  className="dl-rename-link"
                  aria-label={t("menu.rename", { device: longName(d.id, props.devices) })}
                  onClick={() => props.onRename?.(d)}
                >
                  {t("device.rename")}
                </button>
              )}
            </p>
          )}
        </div>
        {props.end && <div className="dl-where-end">{props.end}</div>}
      </div>
      {props.bar}
      {props.under}
      {props.problem && <Problem error={props.problem} />}
    </div>
  );
}

/** A row's end button, in the menu and on the Downloads page: the trash can where it removes a copy that's on a device, × where it cancels or clears one. */
export function EndButton(props: {
  icon: "trash" | "close";
  label: string;
  title: string;
  busy?: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      className="dl-x"
      aria-label={props.label}
      title={props.title}
      disabled={props.busy}
      onClick={props.onClick}
    >
      <Icon name={props.icon} />
    </button>
  );
}

/** A failed download's end buttons: Try again, where it could be asked for now, then ×. */
function FailedEnd(props: {
  named: { title: string; device: string };
  askable: boolean;
  busy: boolean;
  onAgain: () => void;
  onClear: () => void;
}) {
  const { t } = useTranslation("downloads");
  return (
    <>
      {props.askable && (
        <button
          type="button"
          className="dl-small-button"
          aria-label={t("end.againFor", props.named)}
          disabled={props.busy}
          onClick={props.onAgain}
        >
          {t("tryAgain")}
        </button>
      )}
      <EndButton
        icon="close"
        title={t("row.clear")}
        label={t("end.clearFor", props.named)}
        busy={props.busy}
        onClick={props.onClear}
      />
    </>
  );
}

/** Acting on a row: busy meanwhile, the menu closed and what happened said once done, the problem kept if not. */
function useAct(onClose: () => void) {
  const client = useQueryClient();
  const [problem, setProblem] = useState<Error | null>(null);
  const [busy, setBusy] = useState(false);
  const act = async (what: () => Promise<unknown>, said: string) => {
    setBusy(true);
    setProblem(null);
    const by = profileNow();
    try {
      await what();
      // Closed first: the list refreshed under an open menu would draw the chooser for a moment.
      onClose();
      if (!movedOnFrom(by)) announce(said);
      await client.invalidateQueries({ queryKey: ["downloads"] });
    } catch (error) {
      setProblem(error as Error);
    } finally {
      setBusy(false);
    }
  };
  return { problem, busy, act };
}

/** One download in a title's menu: its device's row, its state, and what can be done with it. */
function Entry(props: {
  subject: Subject;
  seen: Seen;
  devices: AccountDevice[] | undefined;
  here: Here;
  /** It could be asked for again now. */
  askable: boolean;
  onClose: () => void;
  onRename?: (device: AccountDevice) => void;
  onRemove: (seen: Seen) => void;
}) {
  const { t } = useTranslation("downloads");
  const { seen: s } = props;
  const d = s.download;
  const w = wordsOf(s, props.devices, props.here.free);
  const { problem, busy, act } = useAct(props.onClose);
  const cancel = () => cancelDownload(d);
  const title = props.subject.kind === "episode" ? props.subject.title.split(" · ").pop()! : props.subject.title;
  const device = s.mine ? t("menu.thisDevice") : longName(d.device, props.devices);
  const bytes = d.bytes ?? s.kept?.bytes ?? null;
  // This device's state in full; another's as Other devices says it, with its quality while it's on its way.
  let line = w.line;
  if (s.shown === "on_device") line = t("there.here", { quality: sizeWords(d.size), size: bytesWords(bytes ?? 0) });
  else if (!s.mine) line = s.shown === "failed" ? elsewhereWords(s) : `${elsewhereWords(s)} · ${sizeWords(d.size)}`;
  const end: ReactNode[] = [];
  if (s.shown === "on_device")
    end.push(
      <EndButton
        key="remove"
        icon="trash"
        title={t("row.remove")}
        label={t("end.removeFrom", { title, device })}
        busy={busy}
        onClick={() =>
          s.mine
            ? void act(s.kept ? () => removeHere(s.kept!, true) : cancel, t("said.removed", { title }))
            : props.onRemove(s)
        }
      />,
    );
  else if (s.shown === "failed")
    end.push(
      <FailedEnd
        key="failed"
        named={{ title, device }}
        askable={props.askable}
        busy={busy}
        onAgain={() => void act(() => askAgain(d), t("said.again", { title }))}
        onClear={() => void act(cancel, t("said.cleared", { title }))}
      />,
    );
  else
    end.push(
      <EndButton
        key="cancel"
        icon="close"
        title={t("row.cancel")}
        label={t("end.cancelFor", { title, device })}
        busy={busy}
        onClick={() => void act(cancel, t("said.canceled", { title }))}
      />,
    );
  return (
    <Row
      device={d.device}
      mine={s.mine}
      devices={props.devices}
      state={s.shown}
      line={s.shown === "failed" ? <Went>{line}</Went> : line}
      bar={
        w.pct !== null && (
          <progress
            className="dl-bar"
            max={100}
            value={w.pct}
            aria-label={s.shown === "converting" ? t("convertedSoFar") : t("downloadedSoFar")}
          />
        )
      }
      end={end}
      problem={problem}
      onRename={props.onRename}
    />
  );
}

/** A season with some of it asked for: each device's row, its share of it. */
function SeasonStatus(props: {
  subject: Subject;
  eps: EpisodeInfo[];
  shares: SeasonShare[];
  devices: AccountDevice[] | undefined;
  here: Here;
  onClose: () => void;
  returned: boolean;
  onAnother: () => void;
  onRename: (device: AccountDevice) => void;
  /** Asks before this device's kept ones go, the menu closing for it. */
  onRemove: (kept: Kept[]) => void;
}) {
  const total = props.eps.length;
  return (
    <StatusFrame
      {...props}
      title={props.subject.title}
      live={props.shares.filter(isLive).map((x) => ({ device: x.device, mine: x.mine, done: x.done === total }))}
      taken={props.shares.map((x) => x.device)}
    >
      {(row) =>
        props.shares.map((share) => (
          <SeasonEntry
            key={share.device}
            {...props}
            share={share}
            askable={row.askable(share.device)}
            onRename={row.onRename}
          />
        ))
      }
    </StatusFrame>
  );
}

/** Ends a download, one gone already (cleared or removed in another tab) as well. */
const endDownload = (d: Download) =>
  cancelDownload(d).catch((error: unknown) => {
    if (!(error instanceof Failure && error.status === 404)) throw error;
  });

/** The profile's failed downloads, and those the browser cleared, that new ones were just asked for in place of: they go, as Try again's do. */
const clearReplaced = (failed: Download[]) => Promise.all(failed.map((d) => cancelDownload(d).catch(() => undefined)));

/**
 * One device's share of a season: how much is there, the rest offered
 * under it, and this device's removed; or, where every one failed, how
 * many, with Try again and × as a title's failed one has.
 */
function SeasonEntry(props: {
  subject: Subject;
  eps: EpisodeInfo[];
  share: SeasonShare;
  devices: AccountDevice[] | undefined;
  here: Here;
  askable: boolean;
  onClose: () => void;
  onRename?: (device: AccountDevice) => void;
  onRemove: (kept: Kept[]) => void;
}) {
  const { t } = useTranslation("downloads");
  const { subject, share } = props;
  const { problem, busy: acting, act } = useAct(props.onClose);
  const client = useQueryClient();
  const total = props.eps.length;
  // Nothing of it there nor coming: what failed is asked for again by itself, apart from the rest.
  const failed = isLive(share) ? [] : props.eps.flatMap((e) => share.failed.filter((d) => d.work === e.id));
  const here = share.downloads.flatMap((d) => seen(d, props.here).kept ?? []).filter((k) => k.state === "on_device");
  const bytes = share.mine
    ? here.reduce((sum, k) => sum + k.bytes, 0)
    : share.downloads.reduce((sum, d) => sum + (d.state === "on_device" ? (d.bytes ?? 0) : 0), 0);
  // An original season, some of whose episodes fell back to the ladder, keeps asking for the original.
  const asked = failed.length ? failed : share.downloads;
  const size = asked.some((d) => d.size === "original") ? "original" : (asked[0]?.size ?? "720p");
  // The episodes not on this device nor coming to it.
  const rest = props.eps.filter((e) => !asked.some((d) => d.work === e.id));
  const canRest = rest.length > 0 && props.askable;
  const canRemove = here.length > 0 && share.mine;
  const restMs = rest.reduce((sum, e) => sum + msOf(e), 0);
  // At the original, the rest is as large, a millisecond, as those made so far; before any is made, it isn't said.
  const made = share.downloads.filter(
    (d) => d.size === "original" && d.bytes && msOf(props.eps.find((e) => e.id === d.work)) > 0,
  );
  const restBytes =
    size === "original"
      ? likeMade(
          made.reduce((sum, d) => sum + d.bytes!, 0),
          made.reduce((sum, d) => sum + msOf(props.eps.find((e) => e.id === d.work)), 0),
          restMs,
        )
      : estimate(size, restMs);
  const restSize =
    restBytes === null
      ? sizeWords(size)
      : t("season.atSize", { size: bytesWords(restBytes), quality: sizeWords(size) });
  const downloadRest = async () => {
    await call(
      api.POST("/api/v1/conversions", {
        // Their audio and subtitles as the profile has them, episode by episode.
        body: { works: rest.map((e) => e.id), size, device: share.device, from: deviceId() },
      }),
    );
    await clearReplaced([...share.failed, ...share.cleared].filter((d) => rest.some((e) => e.id === d.work)));
    if (share.device === deviceId()) void checkIn();
  };
  // Each by itself, as on the Downloads page: one refused stays as it was, and why is said, the others going on.
  const eachFailed = async (what: (d: Download) => Promise<unknown>) => {
    const by = profileNow();
    const refused: unknown[] = [];
    for (const d of failed) {
      if (movedOnFrom(by)) return noteIfMovedOn(by);
      await what(d).catch((error: unknown) => refused.push(error));
    }
    if (!refused.length) return;
    // Those that went through show.
    await client.invalidateQueries({ queryKey: ["downloads"] });
    throw refused[0];
  };
  // They go on with the menu shut: opened again, its buttons wait for them.
  const mutationKey = ["season-failed", share.device, subject.works[0]];
  const each = useMutation({ mutationKey, networkMode: "always", mutationFn: eachFailed });
  const underWay = useIsMutating({ mutationKey }) > 0;
  const busy = acting || underWay;
  const named = {
    title: subject.title,
    device: share.mine ? t("menu.thisDevice") : longName(share.device, props.devices),
  };
  return (
    <>
      <Row
        device={share.device}
        mine={share.mine}
        devices={props.devices}
        state={failed.length ? "failed" : undefined}
        line={
          failed.length ? (
            <Went>{t("season.failed", { count: failed.length })}</Went>
          ) : (
            <>
              {bytes > 0
                ? t("season.doneLine", { done: share.done, count: total, size: bytesWords(bytes) })
                : t("season.downloadedLine", { done: share.done, count: total })}
              {share.coming > 0 && ` · ${t("season.moreComing", { count: share.coming })}`}
            </>
          )
        }
        bar={
          // While some are still to come: a share all there says so in its line.
          !failed.length &&
          share.done < total && (
            <progress
              className="dl-bar"
              max={total}
              value={share.done}
              aria-label={
                share.mine
                  ? t("season.onThisDevice")
                  : t("season.onDevice", { device: plainName(share.device, props.devices) })
              }
            />
          )
        }
        end={
          failed.length ? (
            <FailedEnd
              named={named}
              askable={props.askable}
              busy={busy}
              onAgain={() => void act(() => each.mutateAsync(askAgain), t("said.again", { title: subject.title }))}
              onClear={() => void act(() => each.mutateAsync(endDownload), t("said.cleared", { title: subject.title }))}
            />
          ) : (
            canRemove && (
              <EndButton
                icon="trash"
                title={t("row.remove")}
                label={t("season.remove", { number: subject.season })}
                busy={busy}
                onClick={() => props.onRemove(here)}
              />
            )
          )
        }
        under={
          canRest && (
            <p className="dl-rest">
              <button
                type="button"
                className="dl-rest-button"
                aria-label={t("season.otherTo", {
                  what: t("season.downloadOther", { count: rest.length }),
                  size: restSize,
                  device: share.mine ? t("forThis") : longName(share.device, props.devices),
                })}
                disabled={busy}
                onClick={() => void act(downloadRest, t("said.restQueued"))}
              >
                <Icon name="download" />
                {t("season.downloadOther", { count: rest.length })}
              </button>
              <span className="dl-rest-size">{restSize}</span>
            </p>
          )
        }
        problem={problem}
        onRename={props.onRename}
      />
    </>
  );
}

/**
 * Removing a title's copy from another device asks first: its file goes
 * once Bosh opens there, and nothing here brings it back.
 */
function RemoveFromAsk(props: {
  subject: Subject;
  seen: Seen;
  devices: AccountDevice[] | undefined;
  onDone: (said: string | null) => void;
}) {
  const { t } = useTranslation("downloads");
  const { subject, devices } = props;
  const d = props.seen.download;
  const client = useQueryClient();
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<Error | null>(null);
  const [code, name] = subject.title.split(" · ");
  const episode = subject.kind === "episode";
  const remove = async () => {
    setBusy(true);
    setProblem(null);
    const by = profileNow();
    try {
      await endDownload(d);
      // Closed first, as `useAct` does: what it's drawn in may go as the list refreshes.
      props.onDone(
        movedOnFrom(by)
          ? null
          : t("said.removedFrom", { title: episode ? name : subject.title, device: shortName(d.device, devices) }),
      );
      await client.invalidateQueries({ queryKey: ["downloads"] });
    } catch (error) {
      setProblem(error as Error);
      setBusy(false);
    }
  };
  return (
    <AskFirst
      title={t("remove.titleFrom", {
        what: episode ? `${subject.show} ${code}` : subject.title,
        device: longName(d.device, devices),
      })}
      confirm={t("remove.it")}
      kind="danger-fill"
      busy={busy ? t("remove.removing") : false}
      error={problem}
      onCancel={() => props.onDone(null)}
      onConfirm={() => void remove()}
    >
      <p>
        {t("remove.goesFrom", { device: plainName(d.device, devices) })} {t("remove.again", { count: 1 })}
      </p>
    </AskFirst>
  );
}

/** Removing a season, or everything, asks first: the files go from this device. */
export function RemoveAsk(props: {
  kept: NonNullable<Seen["kept"]>[];
  what: string;
  /** Whose they are, where more than one profile's: "6 of yours and 2 of Alex’s". */
  split?: string | null;
  reachable: boolean;
  onDone: (said: string | null) => void;
}) {
  const { t } = useTranslation("downloads");
  const [busy, setBusy] = useState(false);
  const client = useQueryClient();
  const count = props.kept.length;
  const bytes = props.kept.reduce((sum, k) => sum + k.bytes, 0);
  return (
    <AskFirst
      title={t("remove.title", { what: props.what })}
      confirm={count === 1 ? t("remove.it") : t("remove.count", { count })}
      kind="danger-fill"
      busy={busy ? t("remove.removing") : false}
      onCancel={() => props.onDone(null)}
      onConfirm={() => {
        setBusy(true);
        const by = profileNow() ?? undefined;
        void (async () => {
          for (const k of props.kept) await removeHere(k, props.reachable, by).catch(() => undefined);
          // Closed first, as `useAct` does: what it's drawn in may go as the list refreshes.
          setBusy(false);
          props.onDone(t("said.removedCount", { count }));
          if (props.reachable) await client.invalidateQueries({ queryKey: ["downloads"] });
        })();
      }}
    >
      <p>
        {props.split
          ? t("remove.freesSplit", { size: bytesWords(bytes), whose: props.split })
          : t("remove.frees", { size: bytesWords(bytes) })}{" "}
        {props.reachable ? t("remove.again", { count }) : t("remove.againOnline", { count })}
      </p>
    </AskFirst>
  );
}
