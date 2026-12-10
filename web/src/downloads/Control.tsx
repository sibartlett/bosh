// The Download control (DESIGN.md#downloads): on a film's page between My
// List and Rate, beside a season's Mark as watched, and on each episode's
// row; its state in place, as its icon and a word or two. Choosing it opens
// its menu: the size, who it's for, audio and subtitles, then Download; or,
// once asked for, where it is and what can be done.
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useId, useMemo, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { api, call, Failure, workQuery, type WorkDetail } from "../api";
import { size as bytesWords } from "../format";
import { t } from "../i18n";
import { languageName } from "../names";
import { deviceId } from "../profile";
import type { EpisodeInfo } from "../shows/episodes";
import { announce, AskFirst, cx, Icon, Menu, Problem } from "../ui";
import { useAccess, useMainName } from "./access";
import { askAgain, checkIn, removeHere, useHere, type Here } from "./collector";
import {
  devicesQuery,
  downloadsQuery,
  estimate,
  keepers,
  longName,
  plainName,
  screenHere,
  seen,
  shortName,
  sizesFor,
  smoothHere,
  suggest,
  whereElse,
  type Download,
  type DownloadDevice,
  type Seen,
} from "./data";
import { deviceName, apple, type CantKeep } from "./device";
import { orList } from "../format";
import type { Size } from "./kept";
import { allowPush, pushAnswer, pushPossible, refusePush } from "./push";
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
    mayManage: devices.data?.may_manage ?? false,
    chosen: devices.data?.chosen ?? [],
    here,
  };
}

/** Where this profile may have a download go from here: this device first where it keeps them, then, sending, the others it may download to. */
export function targetsOf(
  devices: DownloadDevice[] | undefined,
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
  devices: DownloadDevice[] | undefined;
  none: boolean;
  /** The main profile's name, who turns them on; null for the main profile itself. */
  main: string | null;
}): string {
  const { why, devices, none } = options;
  const me = deviceId();
  const { anyDevice, names } = whereElse(devices);
  const where = anyDevice ? t("downloads:why.anyDevice") : orList(names);
  const go = none && (anyDevice || names.length) ? ` ${t("downloads:why.instead", { where })}` : "";
  if (why === "tv") return `${t("downloads:why.tv")}${go}`;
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
  devices: DownloadDevice[] | undefined,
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
function useTargets(devices: DownloadDevice[] | undefined, skip: string[] = []) {
  const access = useAccess();
  const maySend = useQuery({ ...devicesQuery, enabled: false }).data?.may_send ?? false;
  const skipped = skip.join(" ");
  return useMemo(
    () => targetsOf(devices, access.here, maySend).filter((d) => !skipped.split(" ").includes(d.id)),
    [devices, access.here, maySend, skipped],
  );
}

/**
 * A control's menu: open or not, and whether the chooser stands in for its
 * list: opened with nothing asked for yet, or Download to another device
 * chosen. It stays while the download it sends comes into the list, for
 * the ask that may follow.
 */
function useControlMenu() {
  const trigger = useRef<HTMLButtonElement>(null);
  const [open, setOpen] = useState(false);
  const [choosing, setChoosing] = useState(false);
  const toAnother = useCallback(() => setChoosing(true), []);
  const shut = () => {
    setOpen(false);
    setChoosing(false);
  };
  return {
    trigger,
    open,
    choosing,
    shut,
    /** `empty`: nothing asked for yet, so it opens on the chooser. */
    toggle: (empty: boolean) => {
      if (open) return shut();
      setOpen(true);
      setChoosing(empty);
    },
    toAnother,
    /** Closed from inside it: focus goes back to its button. */
    close: () => {
      shut();
      trigger.current?.focus();
    },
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

/** A device's share of a season: its downloads of the season's episodes, one each, none failed. */
export interface SeasonShare {
  device: string;
  /** For this device. */
  mine: boolean;
  downloads: Download[];
  /** Its failed ones, of episodes with none under way or done there: replaced by Download the other N. */
  failed: Download[];
  /** How many are on the device, and how many still coming. */
  done: number;
  coming: number;
}

/** Each device's share of a season, this device's first where it keeps them, then as the server lists them. */
export function seasonShares(eps: EpisodeInfo[], list: Download[] | undefined, here: Here, keeps: boolean) {
  const works = new Set(eps.map((e) => e.id));
  // Each episode's best on each device, as a title's menu has it.
  const best = bestOf(
    (list ?? []).filter((d) => works.has(d.work)),
    here,
    (d) => `${d.device} ${d.work}`,
  );
  const shares = new Map<string, SeasonShare>();
  for (const s of best) {
    const d = s.download;
    if (s.shown === "failed") continue;
    const share = shares.get(d.device) ?? {
      device: d.device,
      mine: s.mine,
      downloads: [],
      failed: [],
      done: 0,
      coming: 0,
    };
    share.downloads.push(d);
    if (s.shown === "on_device") share.done++;
    else share.coming++;
    shares.set(d.device, share);
  }
  // A failed one with none better on its device goes when the rest are asked for there.
  for (const s of best) if (s.shown === "failed") shares.get(s.download.device)?.failed.push(s.download);
  return hereFirst([...shares.values()], (x) => x.mine, keeps);
}

/**
 * What a season's control says, this device first, as a title's: its own
 * share ("3 of 6 downloaded"); else one other device's ("3 of 6 on iPad",
 * "On iPad"), or how many; else Download season 5.
 */
export function seasonWords(
  shares: SeasonShare[],
  count: number,
  number: number,
  devices: DownloadDevice[] | undefined,
) {
  // This device's share wherever the server lists it, else the one other device's.
  const first = shares.find((x) => x.mine) ?? (shares.length === 1 ? shares[0] : undefined);
  if (!shares.length)
    return {
      text: t("downloads:season.download", { number }),
      icon: { icon: "download", ring: null },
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
  const menu = useControlMenu();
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
  return (
    <div className="dl-group">
      <button
        ref={menu.trigger}
        type="button"
        className={cx("sheet-secondary dl-control dl-season", said.all && "is-on_device")}
        aria-haspopup="dialog"
        aria-expanded={menu.open}
        aria-label={
          shares.length
            ? `${said.text}${said.coming ? t("season.comingToo", { count: said.coming }) : ""}: ${t("season.name", { number: props.season })}`
            : said.text
        }
        onClick={() => menu.toggle(!shares.length)}
      >
        <DownloadIcon words={said.icon} />
        <span>{said.text}</span>
      </button>
      <Menu label={said.text} open={menu.open} onClose={menu.shut} trigger={menu.trigger} className="more-menu dl-menu">
        {menu.open &&
          (shares.length && !menu.choosing ? (
            <SeasonStatus
              subject={subject}
              eps={eps}
              shares={shares}
              devices={devices}
              here={here}
              onClose={menu.close}
              onAnother={menu.toAnother}
            />
          ) : (
            <Chooser
              subject={subject}
              devices={devices}
              here={here}
              skip={shares.map((x) => x.device)}
              onShown={menu.toAnother}
              onClose={menu.close}
            />
          ))}
      </Menu>
    </div>
  );
}

/** A control and its menu. */
function ControlMenu(props: {
  subject: Subject;
  /** The work's downloads, this device's first. */
  of: Seen[];
  devices: DownloadDevice[] | undefined;
  here: Here;
  className: string;
  round?: boolean;
}) {
  const { t } = useTranslation("downloads");
  const { subject, of } = props;
  const menu = useControlMenu();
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
              onAnother={menu.toAnother}
            />
          ) : (
            <Chooser
              subject={subject}
              devices={props.devices}
              here={props.here}
              skip={of.map((s) => s.download.device)}
              onShown={menu.toAnother}
              onClose={menu.close}
            />
          ))}
      </Menu>
    </>
  );
}

/** Download to another device: a menu row under the downloads listed, opening the chooser. */
function Another({ onClick }: { onClick: () => void }) {
  const { t } = useTranslation("downloads");
  return (
    <div className="dl-actions dl-another">
      <button type="button" className="dl-action" onClick={onClick}>
        <Icon name="download" />
        <span>{t("another")}</span>
      </button>
    </div>
  );
}

/** The top of a menu: its heading, and on phones the way out. */
function MenuTop({
  id,
  children,
  onClose,
  done,
}: {
  id: string;
  children: ReactNode;
  onClose?: () => void;
  done?: boolean;
}) {
  const { t } = useTranslation("downloads");
  return (
    <div className="menu-top">
      <h2 id={id}>{children}</h2>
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
  why === "tv" ? ("screen" as const) : why === "browser" ? ("browser" as const) : ("device" as const);

/** A track's name for the menu: its language, else its title. */
const trackName = (language: string | null | undefined, title: string | null | undefined) =>
  language ? languageName(language) : (title ?? "");

/** Choosing a download: the size, who it's for, audio and subtitles, then Download. */
function Chooser(props: {
  subject: Subject;
  devices: DownloadDevice[] | undefined;
  here: Here;
  /** The devices it's on or coming to already, left out of For; with any, it was opened from the menu's list. */
  skip?: string[];
  /** Shown: the menu keeps it, as what it sends comes into the list (for the ask that may follow). */
  onShown?: () => void;
  onClose: () => void;
}) {
  const { t } = useTranslation("downloads");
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
  const loaded = !detail.isPending;
  useEffect(() => {
    if (fromList && loaded) form.current?.querySelector<HTMLElement>("input:checked")?.focus();
  }, [fromList, loaded]);
  const [pickedDevice, setDevice] = useState<string | null>(null);
  const device = targets.find((d) => d.id === pickedDevice)?.id ?? targets[0]?.id ?? me;
  const keeps = access.here;
  const mainName = useMainName();
  const copies = (detail.data?.copies ?? []).filter((c) => c.available);
  // The sizes and tracks offered: the first reachable copy's. The server chooses the copy
  // itself, passing over one it can't convert (in parts, or behind an address).
  const best = copies[0] ?? null;
  const offered = sizesFor(best?.width, best?.height);
  const [smooth, setSmooth] = useState<Set<Size> | null>(null);
  useEffect(() => {
    if (keeps && typeof navigator.mediaCapabilities?.decodingInfo === "function") void smoothHere().then(setSmooth);
  }, [keeps]);
  const otherName = props.devices?.find((d) => d.id === device)?.name;
  const suggested = suggest({
    offered,
    screen: device === me ? screenHere() : null,
    smooth: device === me ? smooth : null,
    free: device === me ? props.here.free : null,
    durationMs: subject.durationMs,
    name: otherName,
  });
  const [pickedSize, setPicked] = useState<Size | null>(null);
  const chosen = pickedSize && offered.includes(pickedSize) ? pickedSize : suggested;
  // The usual audio and subtitles: the copy's default audio's language, and the subtitles that show unless others are asked for.
  const audios = [
    ...new Map((best?.audio_tracks ?? []).filter((a) => a.language).map((a) => [a.language!, a])).values(),
  ];
  const texts = [
    ...new Map(
      (best?.subtitle_tracks ?? []).filter((s) => s.language && !s.external).map((s) => [s.language!, s]),
    ).values(),
  ];
  const usualAudio = best?.audio_tracks.find((a) => a.id === best.audio)?.language ?? audios[0]?.language ?? "";
  const usualSubs = best?.subtitle_tracks.find((s) => s.id === best.subtitles)?.language ?? "";
  const [audio, setAudio] = useState<string | null>(null);
  const [subs, setSubs] = useState<string | null>(null);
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
    : whyNotHere({ why: access.why, devices: props.devices, none: !targets.length, main: mainName });
  const count = subject.works.length;

  const submit = async () => {
    setBusy(true);
    setProblem(null);
    try {
      await call(
        api.POST("/api/v1/conversions", {
          body: {
            works: subject.works,
            size: chosen,
            audio: (audio ?? usualAudio) || null,
            subtitles: (subs ?? usualSubs) ? [(subs ?? usualSubs)!] : [],
            device,
            from: me,
          },
        }),
      );
      setSentTo(device);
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
      <MenuTop id={heading} onClose={props.onClose} done={!targets.length}>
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
  // Nowhere this profile may download from here: why, and where it can.
  if (!targets.length)
    return (
      <div role="group" aria-labelledby={heading}>
        {head}
        <div className="dl-nowhere">
          <Icon name={whyIcon(access.why)} />
          <p>{why}</p>
        </div>
        <SeeAll onClose={props.onClose} />
      </div>
    );
  return (
    <div role="group" aria-labelledby={heading}>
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
          {offered.map((size) => (
            <label key={size} className="dl-opt">
              <input
                type="radio"
                name="dl-size"
                value={size}
                checked={chosen === size}
                onChange={() => setPicked(size)}
              />
              <span className="dl-opt-mark">
                <Icon name="check" />
              </span>
              <span className="dl-opt-name">
                {size}
                {size === suggested && <span className="dl-suggest">{t("suggested")}</span>}
              </span>
              <span className="dl-opt-size">
                {subject.durationMs > 0 ? bytesWords(estimate(size, subject.durationMs)) : ""}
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
            setDevice,
          )
        )}
        {why && (
          <p className="dl-why">
            <Icon name={whyIcon(access.why)} />
            <span>
              {why}
              {access.why === "homeScreen" && (
                <>
                  {" "}
                  <Link to="/downloads" onClick={props.onClose}>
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
            setAudio,
          )}
          {select(
            `${heading}-subtitles`,
            t("subtitles"),
            subs ?? usualSubs,
            [
              { value: "", label: t("off") },
              ...texts.map((s) => ({ value: s.language!, label: trackName(s.language, s.title) })),
            ],
            setSubs,
          )}
        </div>
        {free && <p className="dl-free">{free}</p>}
        {problem && <Problem error={problem} />}
        <button type="submit" className="dl-go" disabled={busy || detail.isPending}>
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
            void allowPush().then((on) =>
              onAnswer(on === "on" ? t("ask.on") : on === "refused" ? t("ask.refused") : t("ask.off")),
            )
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
 * A work with downloads: each, by the device it's for, this device first,
 * with its state and what can be done; then Download to another device,
 * where one is left.
 */
function Status(props: {
  subject: Subject;
  of: Seen[];
  devices: DownloadDevice[] | undefined;
  here: Here;
  onClose: () => void;
  onAnother: () => void;
}) {
  const heading = useId();
  const targets = useTargets(props.devices);
  const left = useTargets(
    props.devices,
    props.of.map((s) => s.download.device),
  );
  return (
    <div role="group" aria-labelledby={heading}>
      <MenuTop id={heading} onClose={props.onClose} done>
        {props.subject.kind === "episode" ? `${props.subject.show} · ${props.subject.title}` : props.subject.title}
      </MenuTop>
      {props.of.map((s) => (
        <Entry
          key={s.download.id}
          subject={props.subject}
          seen={s}
          devices={props.devices}
          here={props.here}
          askable={targets.some((x) => x.id === s.download.device)}
          onClose={props.onClose}
        />
      ))}
      {left.length > 0 && <Another onClick={props.onAnother} />}
      <SeeAll onClose={props.onClose} />
    </div>
  );
}

/** The device a download in the menu is for: "This device", else its name as the Downloads page heads it. */
function EntryName({
  id,
  device,
  mine,
  devices,
}: {
  id: string;
  device: string;
  mine: boolean;
  devices: DownloadDevice[] | undefined;
}) {
  const { t } = useTranslation("downloads");
  return (
    <h3 id={id} className="dl-entry-name">
      {mine ? t("entry.here") : longName(device, devices)}
    </h3>
  );
}

/** One download in the menu: the device, where it is, then what can be done. */
function Entry(props: {
  subject: Subject;
  seen: Seen;
  devices: DownloadDevice[] | undefined;
  here: Here;
  /** It could be asked for again now. */
  askable: boolean;
  onClose: () => void;
}) {
  const { t } = useTranslation("downloads");
  const { seen: s } = props;
  const d = s.download;
  const w = wordsOf(s, props.devices, props.here.free);
  const client = useQueryClient();
  const [problem, setProblem] = useState<Error | null>(null);
  const [busy, setBusy] = useState(false);
  const act = async (what: () => Promise<unknown>, said: string) => {
    setBusy(true);
    setProblem(null);
    try {
      await what();
      // Closed first: the list refreshed under an open menu would draw the chooser for a moment.
      props.onClose();
      announce(said);
      await client.invalidateQueries({ queryKey: ["downloads"] });
    } catch (error) {
      setProblem(error as Error);
    } finally {
      setBusy(false);
    }
  };
  const cancel = () => call(api.DELETE("/api/v1/conversions/{id}", { params: { path: { id: d.id } } }));
  const again = () => askAgain(d, s.kept);
  const name = props.subject.kind === "episode" ? props.subject.title.split(" · ").pop()! : props.subject.title;
  const bytes = d.bytes ?? s.kept?.bytes ?? null;
  // Under its device's name, its state as the Downloads page's Other devices says it; this device's in full.
  let line = w.line;
  if (!s.mine) line = elsewhereWords(s);
  else if (s.shown === "on_device") line = t("there.here", { quality: d.size, size: bytesWords(bytes ?? 0) });
  const sized = !s.mine && s.shown !== "on_device" && s.shown !== "failed";
  const named = useId();
  const actions: ReactNode[] = [];
  if (s.shown === "on_device" && s.mine && s.kept) {
    actions.push(
      <Link key="play" to={`/play/${d.work}`} onClick={props.onClose} className="dl-action">
        <Icon name="play" />
        <span>{t("play")}</span>
      </Link>,
      <button
        key="remove"
        type="button"
        className="dl-action dl-remove"
        disabled={busy}
        onClick={() => void act(() => removeHere(s.kept!, true), t("said.removed", { title: name }))}
      >
        <Icon name="trash" />
        <span>{t("removeHere")}</span>
      </button>,
    );
  } else if (s.shown === "failed") {
    if (props.askable)
      actions.push(
        <button
          key="again"
          type="button"
          className="dl-action"
          disabled={busy}
          onClick={() => void act(again, t("said.again", { title: name }))}
        >
          <Icon name="again" />
          <span>{t("tryAgain")}</span>
        </button>,
      );
    actions.push(
      <button
        key="remove"
        type="button"
        className="dl-action dl-remove"
        disabled={busy}
        onClick={() => void act(cancel, t("said.removed", { title: name }))}
      >
        <Icon name="close" />
        <span>{t("removeIt")}</span>
      </button>,
    );
  } else if (s.shown === "room" && s.mine) {
    actions.push(
      <Link key="see" to="/downloads" onClick={props.onClose} className="dl-action">
        <Icon name="room" />
        <span>{t("seeWhatsHere")}</span>
      </Link>,
      <button
        key="cancel"
        type="button"
        className="dl-action dl-remove"
        disabled={busy}
        onClick={() => void act(cancel, t("said.canceled", { title: name }))}
      >
        <Icon name="close" />
        <span>{t("cancelDownload")}</span>
      </button>,
    );
  } else if (s.shown === "on_device") {
    actions.push(
      <button
        key="remove"
        type="button"
        className="dl-action dl-remove"
        aria-label={t("removeFrom", { device: longName(d.device, props.devices) })}
        disabled={busy}
        onClick={() =>
          void act(cancel, t("said.removedFrom", { title: name, device: shortName(d.device, props.devices) }))
        }
      >
        <Icon name="trash" />
        <span>{t("removeFrom", { device: plainName(d.device, props.devices) })}</span>
      </button>,
    );
  } else {
    actions.push(
      <button
        key="cancel"
        type="button"
        className="dl-action dl-remove"
        disabled={busy}
        onClick={() => void act(cancel, t("said.canceled", { title: name }))}
      >
        <Icon name="close" />
        <span>{t("cancelDownload")}</span>
      </button>,
    );
  }
  return (
    <div className="dl-entry" role="group" aria-labelledby={named}>
      <div className={`dl-state is-${s.shown}`}>
        <EntryName id={named} device={d.device} mine={s.mine} devices={props.devices} />
        <p className="dl-state-line">{line}</p>
        {w.pct !== null && (
          <progress
            className="dl-bar"
            max={100}
            value={w.pct}
            aria-label={s.shown === "converting" ? t("convertedSoFar") : t("downloadedSoFar")}
          />
        )}
        {sized && (
          <p className="dl-state-for">
            {d.size}
            {bytes !== null && ` · ${bytesWords(bytes)}`}
          </p>
        )}
      </div>
      {problem && <Problem error={problem} />}
      <div className="dl-actions">{actions}</div>
    </div>
  );
}

/** A season with some of it asked for: each device's share, this device's first, then Download to another device. */
function SeasonStatus(props: {
  subject: Subject;
  eps: EpisodeInfo[];
  shares: SeasonShare[];
  devices: DownloadDevice[] | undefined;
  here: Here;
  onClose: () => void;
  onAnother: () => void;
}) {
  const heading = useId();
  const targets = useTargets(props.devices);
  const left = useTargets(
    props.devices,
    props.shares.map((x) => x.device),
  );
  return (
    <div role="group" aria-labelledby={heading}>
      <MenuTop id={heading} onClose={props.onClose} done>
        {props.subject.title}
      </MenuTop>
      {props.shares.map((share) => (
        <SeasonEntry key={share.device} {...props} share={share} askable={targets.some((x) => x.id === share.device)} />
      ))}
      {left.length > 0 && <Another onClick={props.onAnother} />}
      <SeeAll onClose={props.onClose} />
    </div>
  );
}

/** One device's share of a season: how much is there, the rest offered, and this device's removed. */
function SeasonEntry(props: {
  subject: Subject;
  eps: EpisodeInfo[];
  share: SeasonShare;
  devices: DownloadDevice[] | undefined;
  here: Here;
  askable: boolean;
  onClose: () => void;
}) {
  const { t } = useTranslation("downloads");
  const { subject, share } = props;
  const named = useId();
  const client = useQueryClient();
  const [problem, setProblem] = useState<Error | null>(null);
  const [busy, setBusy] = useState(false);
  const [asking, setAsking] = useState(false);
  const total = props.eps.length;
  const here = share.downloads
    .map((d) => seen(d, props.here))
    .filter((s) => s.shown === "on_device" && s.mine && s.kept);
  const bytes = share.mine
    ? here.reduce((sum, s) => sum + (s.kept?.bytes ?? 0), 0)
    : share.downloads.reduce((sum, d) => sum + (d.state === "on_device" ? (d.bytes ?? 0) : 0), 0);
  const size = share.downloads[0]?.size ?? "720p";
  // The episodes not on this device nor coming to it.
  const rest = props.eps.filter((e) => !share.downloads.some((d) => d.work === e.id));
  const canRest = rest.length > 0 && props.askable;
  const canRemove = here.length > 0 && share.mine;
  const restMs = rest.reduce((sum, e) => sum + (e.duration_ms ?? e.runtime_ms ?? 0), 0);
  const downloadRest = async () => {
    setBusy(true);
    setProblem(null);
    try {
      await call(
        api.POST("/api/v1/conversions", {
          body: { works: rest.map((e) => e.id), size, device: share.device, from: deviceId(), subtitles: [] },
        }),
      );
      // The failed ones they replace go, as Try again's do.
      await Promise.all(
        share.failed.map((d) =>
          call(api.DELETE("/api/v1/conversions/{id}", { params: { path: { id: d.id } } })).catch(() => undefined),
        ),
      );
      await client.invalidateQueries({ queryKey: ["downloads"] });
      if (share.device === deviceId()) void checkIn();
      props.onClose();
      announce(t("said.restQueued"));
    } catch (error) {
      setProblem(error as Error);
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="dl-entry" role="group" aria-labelledby={named}>
      <div className="dl-state">
        <EntryName id={named} device={share.device} mine={share.mine} devices={props.devices} />
        <p className="dl-state-line">
          {bytes > 0
            ? t("season.doneLine", { done: share.done, count: total, size: bytesWords(bytes) })
            : t("season.downloadedLine", { done: share.done, count: total })}
          {share.coming > 0 && `. ${t("season.moreComing", { count: share.coming })}`}
        </p>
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
      </div>
      {problem && <Problem error={problem} />}
      {canRest || canRemove ? (
        <div className="dl-actions">
          {canRest && (
            <button
              type="button"
              className="dl-action"
              aria-label={t("season.otherTo", {
                what: t("season.downloadOther", { count: rest.length }),
                size: t("season.atSize", { size: bytesWords(estimate(size, restMs)), quality: size }),
                device: share.mine ? t("forThis") : longName(share.device, props.devices),
              })}
              disabled={busy}
              onClick={() => void downloadRest()}
            >
              <Icon name="download" />
              <span>
                {t("season.downloadOther", { count: rest.length })}
                <small>{t("season.atSize", { size: bytesWords(estimate(size, restMs)), quality: size })}</small>
              </span>
            </button>
          )}
          {canRemove && (
            <button type="button" className="dl-action dl-remove" disabled={busy} onClick={() => setAsking(true)}>
              <Icon name="trash" />
              <span>{t("season.remove", { number: subject.season })}</span>
            </button>
          )}
        </div>
      ) : null}
      {asking && (
        <RemoveAsk
          kept={here.map((s) => s.kept!)}
          what={t("remove.season", { number: subject.season })}
          reachable
          onDone={(said) => {
            setAsking(false);
            props.onClose();
            if (said) announce(said);
          }}
        />
      )}
    </div>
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
        void (async () => {
          for (const k of props.kept) await removeHere(k, props.reachable).catch(() => undefined);
          if (props.reachable) await client.invalidateQueries({ queryKey: ["downloads"] });
          setBusy(false);
          props.onDone(t("said.removedCount", { count }));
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
