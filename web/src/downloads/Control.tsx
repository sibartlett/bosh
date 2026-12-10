// The Download control (DESIGN.md#downloads): on a film's page between My
// List and Rate, beside a season's Mark as watched, and on each episode's
// row; its state in place, as its icon and a word or two. Choosing it opens
// its menu: the size, who it's for, audio and subtitles, then Download; or,
// once asked for, where it is and what can be done.
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useMemo, useRef, useState, type ReactNode } from "react";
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
  forHere,
  keepers,
  longName,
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
import { wordsOf, type Words } from "./words";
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

/** The download of `work` the control shows: this device's first, else another's; ended ones last. */
export function downloadOf(work: string, list: Download[] | undefined, keeps: boolean): Download | null {
  const of = (list ?? []).filter((d) => d.work === work);
  const live = (d: Download) => d.state !== "failed";
  return (
    of.find((d) => keeps && forHere(d) && live(d)) ??
    of.find(live) ??
    of.find((d) => keeps && forHere(d)) ??
    of[0] ??
    null
  );
}

/** What a menu is about: a film, an episode, or a season's episodes still to download. */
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
  const d = downloadOf(work.id, list, access.here);
  const s = d ? seen(d, here) : null;
  const subject: Subject = {
    kind: "film",
    title: work.title,
    works: [work.id],
    durationMs: work.duration_ms ?? 0,
    detail: work.id,
  };
  return (
    <div className="more-group dl-group">
      <ControlMenu subject={subject} seen={s} devices={devices} here={here} className="sheet-secondary dl-control" />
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
  const d = downloadOf(props.work, list, access.here);
  const s = d ? seen(d, here) : null;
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
        seen={s}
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
  const d = downloadOf(episode.id, list, access.here);
  const s = d ? seen(d, here) : null;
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
      <ControlMenu subject={subject} seen={s} devices={devices} here={here} className="ep-dl" round />
    </div>
  );
}

/** An episode's download state in words, for its row's line, once it has one. */
export function useEpisodeDownloadWords(episode: string): { text: string; shown: string } | null {
  const access = useAccess();
  const { list, devices, here } = useDownloads(access.shows);
  if (!access.shows) return null;
  const d = downloadOf(episode, list, access.here);
  if (!d) return null;
  const s = seen(d, here);
  const w = wordsOf(s, devices, here.free);
  return { text: w.pct !== null ? `${w.label} ${w.pct}%` : w.label, shown: s.shown };
}

/** The episodes a season's Download takes: aired, in the library, the first of any two in one file. */
export function downloadable(episodes: EpisodeInfo[]): EpisodeInfo[] {
  const seconds = new Set(episodes.flatMap((e) => (e.also ?? []).map((a) => a.id)));
  return episodes.filter((e) => !seconds.has(e.id) && e.available && e.state !== "missing" && e.state !== "to_air");
}

/** A season's: beside Mark as watched, saying how much of it is here. */
export function SeasonDownload(props: { show: string; showId: string; season: number; episodes: EpisodeInfo[] }) {
  const { t } = useTranslation("downloads");
  const access = useAccess();
  const { list, devices, here } = useDownloads(access.shows);
  const trigger = useRef<HTMLButtonElement>(null);
  const [open, setOpen] = useState(false);
  const eps = downloadable(props.episodes);
  if (!access.shows || props.season === 0 || !eps.length) return null;
  const keeps = access.here;
  // What a season counts: this device's downloads, or, where this device keeps none of its (a TV), every device's.
  const counted = (d: Download) => d.state !== "failed" && (keeps ? forHere(d) : true);
  const mine = eps.map((e) => (list ?? []).find((d) => d.work === e.id && counted(d)) ?? null);
  const done = mine.filter((d) => d && seen(d, here).shown === "on_device").length;
  const coming = mine.filter((d) => d && seen(d, here).shown !== "on_device").length;
  const rest = eps.filter((_, i) => !mine[i]);
  const all = done === eps.length;
  const subject: Subject = {
    kind: "season",
    title: t("season.title", { number: props.season }),
    show: props.show,
    season: props.season,
    works: rest.map((e) => e.id),
    durationMs: rest.reduce((sum, e) => sum + (e.duration_ms ?? e.runtime_ms ?? 0), 0),
    detail: (rest[0] ?? eps[0])!.id,
  };
  const any = mine.some(Boolean);
  const text = !any
    ? t("season.download", { number: props.season })
    : all
      ? t("season.allHere", { number: props.season })
      : t("season.someHere", { done, of: eps.length });
  const pct = Math.round((done / eps.length) * 100);
  const like = mine.find(Boolean) ?? null;
  return (
    <div className="dl-group">
      <button
        ref={trigger}
        type="button"
        className={cx("sheet-secondary dl-control dl-season", all && "is-on_device")}
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-label={
          any
            ? `${text}${coming ? t("season.comingToo", { count: coming }) : ""}: ${t("season.name", { number: props.season })}`
            : text
        }
        onClick={() => setOpen(!open)}
      >
        <DownloadIcon
          words={
            any
              ? all
                ? { icon: "downloaded", ring: null }
                : { icon: null, ring: { pct, arrow: true } }
              : { icon: "download", ring: null }
          }
        />
        <span>{text}</span>
      </button>
      <Menu label={text} open={open} onClose={() => setOpen(false)} trigger={trigger} className="more-menu dl-menu">
        {open &&
          (any ? (
            <SeasonStatus
              subject={subject}
              total={eps.length}
              done={done}
              coming={coming}
              like={like}
              mine={mine.filter((d): d is Download => !!d)}
              here={here}
              keeps={keeps}
              onClose={() => {
                setOpen(false);
                trigger.current?.focus();
              }}
            />
          ) : (
            <Chooser
              subject={subject}
              devices={devices}
              here={here}
              onClose={() => {
                setOpen(false);
                trigger.current?.focus();
              }}
            />
          ))}
      </Menu>
    </div>
  );
}

/** A control and its menu. */
function ControlMenu(props: {
  subject: Subject;
  seen: Seen | null;
  devices: DownloadDevice[] | undefined;
  here: Here;
  className: string;
  round?: boolean;
}) {
  const { t } = useTranslation("downloads");
  const { subject, seen: s } = props;
  const trigger = useRef<HTMLButtonElement>(null);
  const [open, setOpen] = useState(false);
  const w = s ? wordsOf(s, props.devices, props.here.free) : null;
  const named = subject.kind === "episode" ? `${subject.show} ${subject.title}` : subject.title;
  const label = w ? `${w.label}${w.pct !== null ? `, ${w.pct}%` : ""}: ${named}` : t("downloadThe", { title: named });
  const close = () => {
    setOpen(false);
    trigger.current?.focus();
  };
  return (
    <>
      <button
        ref={trigger}
        type="button"
        className={`${props.className}${s ? ` is-${s.shown}` : ""}`}
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-label={label}
        title={props.round ? (w?.label ?? t("download")) : undefined}
        onClick={() => setOpen(!open)}
      >
        <DownloadIcon words={w ?? { icon: "download", ring: null }} />
        {!props.round && (
          <span>
            {w?.label ?? t("download")}
            {w?.pct != null && <span className="dl-pct"> {w.pct}%</span>}
          </span>
        )}
      </button>
      <Menu label={label} open={open} onClose={() => setOpen(false)} trigger={trigger} className="more-menu dl-menu">
        {open &&
          (s && w ? (
            <Status subject={subject} seen={s} words={w} devices={props.devices} here={props.here} onClose={close} />
          ) : (
            <Chooser subject={subject} devices={props.devices} here={props.here} onClose={close} />
          ))}
      </Menu>
    </>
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
function Chooser(props: { subject: Subject; devices: DownloadDevice[] | undefined; here: Here; onClose: () => void }) {
  const { t } = useTranslation("downloads");
  const { subject } = props;
  const access = useAccess();
  const client = useQueryClient();
  const heading = useId();
  const detail = useQuery({ ...workQuery(subject.detail) });
  const devicesInfo = useQuery({ ...devicesQuery, enabled: false }).data;
  const me = deviceId();
  // Refused by the server since the menu was drawn: why, said at its head, and For drawn again with what's left.
  const [refusal, setRefusal] = useState<string | null>(null);
  // For: this device where it keeps this profile's downloads, then, sending, the others it may download to. Never "any device".
  const targets = useMemo(
    () => targetsOf(props.devices, access.here, devicesInfo?.may_send ?? false),
    [props.devices, access.here, devicesInfo?.may_send],
  );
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
            return targetsOf(answer.devices, here, answer.may_send);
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

/** A download under way or done: where it is, then what can be done. */
function Status(props: {
  subject: Subject;
  seen: Seen;
  words: Words;
  devices: DownloadDevice[] | undefined;
  here: Here;
  onClose: () => void;
}) {
  const { t } = useTranslation("downloads");
  const { seen: s, words: w } = props;
  const d = s.download;
  const client = useQueryClient();
  const heading = useId();
  const [problem, setProblem] = useState<Error | null>(null);
  const [busy, setBusy] = useState(false);
  const act = async (what: () => Promise<unknown>, said: string) => {
    setBusy(true);
    setProblem(null);
    try {
      await what();
      await client.invalidateQueries({ queryKey: ["downloads"] });
      props.onClose();
      announce(said);
    } catch (error) {
      setProblem(error as Error);
    } finally {
      setBusy(false);
    }
  };
  const cancel = () => call(api.DELETE("/api/v1/conversions/{id}", { params: { path: { id: d.id } } }));
  const again = () => askAgain(d, s.kept);
  const name = props.subject.kind === "episode" ? props.subject.title.split(" · ").pop()! : props.subject.title;
  const access = useAccess();
  const info = useQuery({ ...devicesQuery, enabled: false }).data;
  // Asked again only where one could be asked for now.
  const askable = targetsOf(props.devices, access.here, info?.may_send ?? false).some((x) => x.id === d.device);
  const where = s.mine ? null : t("forDevice", { device: longName(d.device, props.devices) });
  const bytes = d.bytes ?? s.kept?.bytes ?? null;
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
        <Icon name="close" />
        <span>{t("removeHere")}</span>
      </button>,
    );
  } else if (s.shown === "failed") {
    if (askable)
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
        disabled={busy}
        onClick={() =>
          void act(cancel, t("said.removedFrom", { title: name, device: shortName(d.device, props.devices) }))
        }
      >
        <Icon name="close" />
        <span>{t("removeFrom", { device: shortName(d.device, props.devices) })}</span>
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
    <div role="group" aria-labelledby={heading}>
      <MenuTop id={heading} onClose={props.onClose} done>
        {props.subject.kind === "episode" ? `${props.subject.show} · ${props.subject.title}` : props.subject.title}
      </MenuTop>
      <div className={`dl-state is-${s.shown}`}>
        <p className="dl-state-line">{w.line}</p>
        {w.pct !== null && (
          <progress
            className="dl-bar"
            max={100}
            value={w.pct}
            aria-label={s.shown === "converting" ? t("convertedSoFar") : t("downloadedSoFar")}
          />
        )}
        {where && (
          <p className="dl-state-for">
            {where} · {d.size}
            {bytes !== null && ` · ${bytesWords(bytes)}`}
          </p>
        )}
      </div>
      {problem && <Problem error={problem} />}
      <div className="dl-actions">{actions}</div>
      <SeeAll onClose={props.onClose} />
    </div>
  );
}

/** A season with some of it asked for: how much is here, and the rest offered. */
function SeasonStatus(props: {
  subject: Subject;
  total: number;
  done: number;
  coming: number;
  like: Download | null;
  mine: Download[];
  here: Here;
  keeps: boolean;
  onClose: () => void;
}) {
  const { t } = useTranslation("downloads");
  const { subject } = props;
  const client = useQueryClient();
  const heading = useId();
  const [problem, setProblem] = useState<Error | null>(null);
  const [busy, setBusy] = useState(false);
  const [asking, setAsking] = useState(false);
  const here = props.mine.map((d) => seen(d, props.here)).filter((s) => s.shown === "on_device" && s.mine && s.kept);
  const bytes = here.reduce((sum, s) => sum + (s.kept?.bytes ?? 0), 0);
  const size = props.like?.size ?? "720p";
  // As the season's others were asked for, else this device.
  const device = props.like?.device ?? deviceId();
  const rest = subject.works.length;
  const downloadRest = async () => {
    setBusy(true);
    setProblem(null);
    try {
      await call(
        api.POST("/api/v1/conversions", {
          body: { works: subject.works, size, device, from: deviceId(), subtitles: [] },
        }),
      );
      await client.invalidateQueries({ queryKey: ["downloads"] });
      if (device === deviceId()) void checkIn();
      props.onClose();
      announce(t("said.restQueued"));
    } catch (error) {
      setProblem(error as Error);
    } finally {
      setBusy(false);
    }
  };
  return (
    <div role="group" aria-labelledby={heading}>
      <MenuTop id={heading} onClose={props.onClose} done>
        {subject.title}
      </MenuTop>
      <div className="dl-state">
        <p className="dl-state-line">
          {props.keeps
            ? t("season.hereLine", { done: props.done, count: props.total, size: bytesWords(bytes) })
            : t("season.downloadedLine", { done: props.done, count: props.total })}
          {props.coming > 0 && `. ${t("season.moreComing", { count: props.coming })}`}
        </p>
        <progress className="dl-bar" max={props.total} value={props.done} aria-label={t("season.onThisDevice")} />
      </div>
      {problem && <Problem error={problem} />}
      <div className="dl-actions">
        {rest > 0 && (
          <button type="button" className="dl-action" disabled={busy} onClick={() => void downloadRest()}>
            <Icon name="download" />
            <span>
              {t("season.downloadOther", { count: rest })}
              <small>
                {t("season.atSize", { size: bytesWords(estimate(size, subject.durationMs)), quality: size })}
              </small>
            </span>
          </button>
        )}
        {here.length > 0 && props.keeps && (
          <button type="button" className="dl-action dl-remove" onClick={() => setAsking(true)}>
            <Icon name="close" />
            <span>{t("season.remove", { number: subject.season })}</span>
          </button>
        )}
      </div>
      <SeeAll onClose={props.onClose} />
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
