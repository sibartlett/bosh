// The Download control (DESIGN.md#downloads): on a film's page between My
// List and Rate, beside a season's Mark as watched, and on each episode's
// row; its state in place, as its icon and a word or two. Choosing it opens
// its menu: the size, who it's for, audio and subtitles, then Download; or,
// once asked for, where it is and what can be done.
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  useCallback,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type ReactNode,
  type RefObject,
} from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { api, call, Failure, workQuery, type CopyInfo, type WorkDetail } from "../api";
import { inTurn, isSwitching, onSwitching, profileNow } from "../askedAs";
import { size as bytesWords, resolution } from "../format";
import { t } from "../i18n";
import { languageCode, languageName } from "../names";
import { useHeadingFocus } from "../settings/common";
import { usePreferences } from "../notices";
import { deviceId } from "../profile";
import type { EpisodeInfo } from "../shows/episodes";
import { announce, AskFirst, cx, Icon, Menu, Problem, Skeleton, useStepBack } from "../ui";
import { useAccess, useMainName } from "./access";
import { useAct, useEach } from "./acting";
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
  sizesForQuery,
  sizesFor,
  sizesIn,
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
  cancelComing,
  cancelOneComing,
  endDownload,
  usualOfSeveralQuery,
  usualSubtitles,
  type Seen,
} from "./data";
import { deviceName, apple, type CantKeep } from "./device";
import { orList } from "../format";
import type { Kept, Rung, Size } from "./kept";
import { allowPush, pushAnswer, pushPossible, refusePush } from "./push";
import { RemoveSeasonFrom, type OnOther } from "./RemoveSeasonFrom";
import { RenameDevice } from "./rename";
import { OpenAt } from "../address/Addresses";
import {
  clearedOf,
  controlWords,
  downloadable,
  downloadsOf,
  isLive,
  isTaken,
  isThere,
  seasonShares,
  seasonWords,
  type SeasonShare,
} from "./states";
import { alreadyThere, noneComing } from "./gone";
import { clearedWords, elsewhereWords, endedWords, endsAs, wordsOf, type Words } from "./words";
import "./downloads.css";

/** The server's downloads and devices, and this device's own. */
export function useDownloads(enabled: boolean) {
  const list = useQuery({ ...downloadsQuery, enabled, retry: false });
  const devices = useQuery({ ...devicesQuery, enabled, retry: false });
  const here = useHere();
  return {
    list: list.data?.downloads,
    /** Not known yet, or not which devices there are: asked for the first time. */
    loading: list.isLoading || devices.isLoading,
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
  /** The original's copy, once what's picked there needs it (`speak`): it makes every size. */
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
  // Counts what's done to the menu itself: opened, shut, turned to the chooser or back.
  const [turn, setTurn] = useState(0);
  const latest = useRef(turn);
  useEffect(() => {
    latest.current = turn;
  }, [turn]);
  const turned = () => setTurn((now) => now + 1);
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
  const stay = useCallback(() => setChoosing(true), []);
  const [picks, setPicks] = useState(nothingPicked);
  const pick = (some: Partial<Picks>) => setPicks((now) => ({ ...now, ...some }));
  // The list is shown again from the chooser: focus goes to what opened it.
  const [returned, setReturned] = useState(false);
  const shut = () => {
    turned();
    setOpen(false);
    setChoosing(false);
    setReturned(false);
    setPicks(nothingPicked);
  };
  /**
   * Closed from inside it, focus going back to its button. What was asked there may be answered late: where the
   * menu was shut meanwhile, or turned to something else, it's left as it is.
   */
  const close = () => {
    if (latest.current !== turn) return;
    trigger.current?.focus();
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
    toggle: () => {
      if (open) return shut();
      turned();
      setOpen(true);
    },
    /** The chooser shown: it stays, whatever comes into the list. */
    stay,
    /** Download to another device: the chooser in place of the list. */
    toAnother: () => {
      turned();
      setChoosing(true);
    },
    picks,
    pick,
    returned,
    /** Back in the chooser: to the list, or closed where all it had has gone since. */
    back: (listed: boolean) => {
      if (!listed) return close();
      turned();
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
  /** An episode's "S5 E1" and "Bad Dates", as its title has them. */
  episode?: { code: string; name: string };
  season?: number;
  works: string[];
  durationMs: number;
  /** The work whose copies offer the sizes and tracks. */
  detail: string;
}

/** What its own name is, said alone: "Tenet", "Bad Dates", "Season 5". */
const nameOf = (subject: Subject) => subject.episode?.name ?? subject.title;

/** An episode's length, in ms; 0 where it isn't known. */
const msOf = (e: EpisodeInfo | undefined) => e?.duration_ms ?? e?.runtime_ms ?? 0;

/** Download, on a film's page: a quiet action between My List and Rate. */
export function FilmDownload({ work }: { work: WorkDetail }) {
  const access = useAccess();
  const { list, loading, devices, here } = useDownloads(access.shows);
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
      <ControlMenu
        subject={subject}
        of={of}
        loading={loading}
        devices={devices}
        here={here}
        className="sheet-secondary dl-control"
      />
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
  const { list, loading, devices, here } = useDownloads(access.shows);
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
        loading={loading}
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
  const { list, loading, devices, here } = useDownloads(access.shows);
  const { episode } = props;
  if (!access.shows || !episode.available || episode.state === "missing" || episode.state === "to_air") return null;
  const of = downloadsOf(episode.id, list, here, access.here);
  const subject: Subject = {
    kind: "episode",
    title: `${props.code} · ${episode.title}`,
    show: props.show,
    episode: { code: props.code, name: episode.title },
    works: [episode.id],
    durationMs: episode.duration_ms ?? episode.runtime_ms ?? 0,
    detail: episode.id,
  };
  return (
    <div className="ep-dl-group">
      <ControlMenu subject={subject} of={of} loading={loading} devices={devices} here={here} className="ep-dl" round />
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

/** What of a season a row's trash can asks about: what's kept on this device, or what's on another. */
type SeasonGone = { kept: Kept[] } | OnOther;

/** A season's: beside Mark as watched, saying how much of it is here. */
export function SeasonDownload(props: { show: string; showId: string; season: number; episodes: EpisodeInfo[] }) {
  const { t } = useTranslation("downloads");
  const access = useAccess();
  const { list, loading, devices, here } = useDownloads(access.shows);
  const menu = useControlMenu<SeasonGone>();
  const eps = downloadable(props.episodes);
  if (!access.shows || props.season === 0 || !eps.length) return null;
  const shares = seasonShares(eps, list, here, access.here);
  const taken = shares.filter(isTaken).map((x) => x.device);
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
        className={cx("sheet-secondary dl-control dl-season", said.all && "is-on_device", said.failed && "is-failed")}
        aria-haspopup="dialog"
        aria-expanded={menu.open}
        aria-label={label}
        onClick={menu.toggle}
      >
        <DownloadIcon words={said.icon} />
        <Label text={said.text} short={said.short} />
      </button>
      <Menu label={label} open={menu.open} onClose={menu.shut} trigger={menu.trigger} className="more-menu dl-menu">
        {menu.open &&
          (shares.length && !menu.choosing ? (
            <SeasonStatus
              subject={subject}
              eps={eps}
              shares={shares}
              taken={taken}
              devices={devices}
              here={here}
              onClose={menu.close}
              returned={menu.returned}
              onAnother={menu.toAnother}
              onRename={menu.rename}
              onRemove={menu.remove}
            />
          ) : loading && !menu.choosing ? (
            <Waiting subject={subject} onClose={menu.close} />
          ) : (
            <Chooser
              subject={subject}
              devices={devices}
              here={here}
              picks={menu.picks}
              onPick={menu.pick}
              listed={shares.length > 0}
              onBack={() => menu.back(shares.length > 0)}
              skip={taken}
              cleared={clearedOf(list, subject.works, here)}
              onShown={menu.stay}
              onClose={menu.close}
            />
          ))}
      </Menu>
      {menu.renaming && <RenameDevice device={menu.renaming} devices={devices} onDone={menu.dialogDone} />}
      {menu.removing && "from" in menu.removing && (
        <RemoveSeasonFrom
          season={props.season}
          work={subject.works[0]!}
          gone={menu.removing}
          devices={devices}
          onDone={menu.dialogDone}
        />
      )}
      {menu.removing && "kept" in menu.removing && (
        <RemoveAsk
          kept={menu.removing.kept}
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

/** The control's words, or on a phone (`short`), or only the narrowest (`narrow`), fewer where there are any: its name has them in full. */
function Label(props: { text: string; short?: string; narrow?: string; children?: ReactNode }) {
  const { text, short, narrow, children } = props;
  return (
    <span>
      {short ? (
        <>
          <span className="dl-full">{text}</span>
          <span className="dl-short">{short}</span>
        </>
      ) : narrow ? (
        <>
          <span className="dl-wide">{text}</span>
          <span className="dl-narrow">{narrow}</span>
        </>
      ) : (
        text
      )}
      {children}
    </span>
  );
}

/** A control and its menu. */
function ControlMenu(props: {
  subject: Subject;
  /** The work's downloads, this device's first. */
  of: Seen[];
  /** They aren't known yet. */
  loading: boolean;
  devices: AccountDevice[] | undefined;
  here: Here;
  className: string;
  round?: boolean;
}) {
  const { t } = useTranslation("downloads");
  const { subject, of } = props;
  const menu = useControlMenu<Seen>();
  const taken = of.filter((s) => s.shown !== "removing").map((s) => s.download.device);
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
        onClick={menu.toggle}
      >
        <DownloadIcon words={w ?? { icon: "download", ring: null }} />
        {!props.round && (
          <Label text={w?.label ?? t("download")} short={w?.short} narrow={w?.narrow}>
            {w?.pct != null && <span className="dl-pct"> {w.pct}%</span>}
          </Label>
        )}
      </button>
      <Menu label={label} open={menu.open} onClose={menu.shut} trigger={menu.trigger} className="more-menu dl-menu">
        {menu.open &&
          (of.length && !menu.choosing ? (
            <Status
              subject={subject}
              of={of}
              taken={taken}
              devices={props.devices}
              here={props.here}
              onClose={menu.close}
              returned={menu.returned}
              onAnother={menu.toAnother}
              onRename={menu.rename}
              onRemove={menu.remove}
            />
          ) : props.loading && !menu.choosing ? (
            <Waiting subject={subject} onClose={menu.close} />
          ) : (
            <Chooser
              subject={subject}
              devices={props.devices}
              here={props.here}
              picks={menu.picks}
              onPick={menu.pick}
              listed={of.length > 0}
              onBack={() => menu.back(of.length > 0)}
              skip={taken}
              onShown={menu.stay}
              onClose={menu.close}
            />
          ))}
      </Menu>
      {menu.renaming && <RenameDevice device={menu.renaming} devices={props.devices} onDone={menu.dialogDone} />}
      {menu.removing && (
        <RemoveFromAsk subject={subject} seen={menu.removing} devices={props.devices} onDone={menu.dialogDone} />
      )}
    </>
  );
}

/** What the chooser is headed: "Download Tenet", "Download season 5", "Download episode". */
const chooserTitle = (subject: Subject) =>
  subject.kind === "film"
    ? t("downloads:menu.film", { title: subject.title })
    : subject.kind === "season"
      ? t("downloads:menu.season", { number: subject.season })
      : t("downloads:menu.episode");

/** The menu until it's known which devices it's on: then their list, or the chooser. */
function Waiting({ subject, onClose }: { subject: Subject; onClose: () => void }) {
  const heading = useId();
  return (
    <div role="group" aria-labelledby={heading} aria-busy="true">
      <MenuTop id={heading} onClose={onClose} first>
        {chooserTitle(subject)}
      </MenuTop>
      <div className="dl-waiting">
        {[0, 1, 2].map((n) => (
          <Skeleton key={n} className="h-9" />
        ))}
      </div>
    </div>
  );
}

/**
 * Download to another device, or Download where it's on none: a secondary
 * button under a rule, apart from the devices' rows, opening the chooser.
 */
function Another(props: { onClick: () => void; button: RefObject<HTMLButtonElement | null>; none: boolean }) {
  const { t } = useTranslation("downloads");
  return (
    <div className="dl-another">
      <button ref={props.button} type="button" className="dl-later" onClick={props.onClick}>
        <Icon name="download" />
        {props.none ? t("download") : t("another")}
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
  back?: { go: () => void; disabled: boolean } | null;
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
      <h2 id={id} ref={heading} tabIndex={-1} {...(first && { "data-autofocus": true })}>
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

/** The usual subtitles, in the menu, where they have no language of the copy's to be picked by. */
const USUAL = "usual";

/** What Escape does while a choice is being sent. */
const wait = () => {};

/** Choosing a download: the size, who it's for, audio and subtitles, then Download. */
function Chooser(props: {
  subject: Subject;
  devices: AccountDevice[] | undefined;
  here: Here;
  /** The devices it's on or coming to already, left out of For. */
  skip: string[];
  /** The menu has a list of devices, which it was opened from. */
  listed: boolean;
  /** The profile's downloads of these the browser cleared here: they go once they're asked for again on this device. */
  cleared?: Download[];
  /** What's picked, kept by the menu while its list is shown. */
  picks: Picks;
  onPick: (some: Partial<Picks>) => void;
  /** Back to the menu's list, where it was opened from it. */
  onBack: () => void;
  /** Shown: the menu keeps it, as what it sends comes into the list (for the ask that may follow). */
  onShown: () => void;
  onClose: () => void;
}) {
  const { t } = useTranslation(["downloads", "common"]);
  const { subject } = props;
  const access = useAccess();
  const shown = props.onShown;
  useEffect(() => shown(), [shown]);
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
  const skip = props.skip.filter((x) => x !== sentTo);
  const targets = useTargets(props.devices, skip);
  // Shown in place of the menu's list, or once it's known there's none: focus goes to the size chosen, as when a
  // menu opens.
  const form = useRef<HTMLFormElement>(null);
  const [fromList] = useState(props.listed);
  const { device: pickedDevice, size: pickedSize, audio: pickedAudio, subtitles: pickedSubs, stay } = props.picks;
  const pick = props.onPick;
  const device = targets.find((d) => d.id === pickedDevice)?.id ?? targets[0]?.id ?? me;
  // Not every device plays HEVC, which is copied in SDR alone: with a copy in it, the sizes are this device's own, the work's (any device's)
  // where they can't be had.
  const copies = detail.data?.copies ?? [];
  const perDevice = copies.some((c) => c.available && c.video_codec === "hevc" && c.dynamic_range === "sdr");
  const its = useQuery({ ...sizesForQuery(subject.detail, device), enabled: perDevice && targets.length > 0 });
  const offers = (perDevice && its.data) || detail.data;
  // Once the copy's sizes are known, so the size focused isn't one that then goes.
  // The title has it until then, as the list's does, not Back, which a second press would act on.
  const loaded = !detail.isPending && !its.isFetching;
  const top = useRef<HTMLHeadingElement>(null);
  const some = targets.length > 0;
  useEffect(() => {
    const now = document.activeElement;
    if (now !== document.body && now !== top.current) return;
    ((loaded && form.current?.querySelector<HTMLElement>("input:checked")) || top.current)?.focus();
  }, [loaded, some]);
  const keeps = access.here;
  const mainName = useMainName();
  const anyDevice = useQuery({ ...devicesQuery, enabled: false }).data?.any_device;
  // Each size the server makes it at, with the copy it takes for it: which can differ from one size to another.
  // None of them can be downloaded: the sizes of the first there, and the server says why once it's asked.
  const first = copies.find((c) => c.available) ?? null;
  type Sized = { size: Size; copy?: string; kbps: number }[];
  // The original's copy, once what's picked there needs it, is named in the ask. Kept to from then on, so the
  // languages listed stay whichever is picked next.
  const stayed = copies.find((c) => c.id === stay) ?? null;
  /** The sizes with these languages picked, as the server says: which copy it takes is its own to decide. */
  const sizesWith = (audio: string | null, subtitles: string | null): Sized => {
    if (!offers?.downloads.length)
      return sizesFor(first?.width, first?.height).map((size) => ({ size, copy: first?.id, kbps: rungKbps(size) }));
    if (stayed) {
      // As it is, then the sizes within its picture.
      const every = [offers, ...offers.downloads_for].flatMap((x) => x.downloads);
      const original = every.find((x) => x.size === "original" && x.copy === stayed.id);
      const rungs = sizesFor(stayed.width, stayed.height).map((size) => ({
        size,
        copy: stayed.id,
        kbps: rungKbps(size),
      }));
      return original ? [original, ...rungs] : rungs;
    }
    return sizesIn(offers, audio, subtitles);
  };
  const sizes = sizesWith(pickedAudio, pickedSubs);
  const copyFor = (size: Size, from = sizes) =>
    copies.find((c) => c.id === from.find((x) => x.size === size)?.copy) ?? null;
  const rungsOf = (from: Sized) => from.flatMap(({ size }) => (size === "original" ? [] : [size]));
  const [smooth, setSmooth] = useState<Set<Rung> | null>(null);
  useEffect(() => {
    if (keeps && typeof navigator.mediaCapabilities?.decodingInfo === "function") void smoothHere().then(setSmooth);
  }, [keeps]);
  const otherName = props.devices?.find((d) => d.id === device)?.name;
  /** A language as `copy` names it: null where it hasn't it, and for none. */
  const audioIn = (language: string | null, copy: CopyInfo | null) =>
    language && spokenAs(language, copy?.audio_tracks ?? []);
  const subsIn = (language: string | null, copy: CopyInfo | null) =>
    language && spokenAs(language, copy?.download_subtitles ?? []);
  /** The ladder's size suggested, of these. */
  const rungFor = (from: Sized) =>
    suggest({
      offered: rungsOf(from),
      screen: device === me ? screenHere() : null,
      smooth: device === me ? smooth : null,
      free: device === me ? props.here.free : null,
      durationMs: subject.durationMs,
      name: otherName,
    });
  const rung = rungFor(sizes);
  const originalCopy = copyFor("original");
  const kbpsOf = (size: Size) => sizes.find((x) => x.size === size)?.kbps ?? Infinity;
  // The usual audio: the copy's default audio's language. Where the file names none, it's a choice of its own (""),
  // not to be taken for another copy's.
  const usualOf = (copy: CopyInfo | null) => {
    const tracks = copy?.audio_tracks ?? [];
    return (tracks.find((a) => a.id === copy?.audio) ?? tracks.find((a) => a.language))?.language ?? "";
  };
  /** Whether the ladder's copy has what's picked, or the profile's usual, and the original's hasn't: that comes first. */
  const loses = () => {
    const laddered = copyFor(rung);
    if (!laddered || !originalCopy || laddered === originalCopy) return false;
    const [spoken, spokenThere] = [usualOf(laddered), usualOf(originalCopy)];
    const subsOf = (copy: CopyInfo) =>
      pickedSubs === null ? usualSubtitles(copy, audioIn(pickedAudio, copy)) : subsIn(pickedSubs, copy);
    return (
      (pickedAudio === null
        ? spoken !== "" && spokenThere !== "" && languageCode(spoken) !== languageCode(spokenThere)
        : audioIn(pickedAudio, laddered) !== null && audioIn(pickedAudio, originalCopy) === null) ||
      (subsOf(laddered) !== null && subsOf(originalCopy) === null)
    );
  };
  // The original instead, where it can be had with what's picked, is no larger and plays smoothly here.
  const likely =
    originalCopy !== null &&
    !(device === me && smooth && !smooth.has(sizesFor(originalCopy.width, originalCopy.height)[0]!)) &&
    !loses() &&
    !burnsIn(originalCopy, subsIn(pickedSubs, originalCopy), audioIn(pickedAudio, originalCopy)) &&
    kbpsOf("original") <= kbpsOf(rung)
      ? "original"
      : rung;
  // The copy's own video first, where it can be copied as it is. Not while the subtitles it would
  // have are pictures in it. A pick the size shown doesn't have counts for nothing.
  const shownCopy = copyFor(sizes.some(({ size }) => size === pickedSize) ? pickedSize! : likely);
  const onOriginal = (pick: string | null, lookup: typeof subsIn) =>
    lookup(pick, shownCopy) === null ? null : lookup(pick, originalCopy);
  const original =
    originalCopy !== null && !burnsIn(originalCopy, onOriginal(pickedSubs, subsIn), onOriginal(pickedAudio, audioIn));
  const offered = original ? sizes : sizes.filter(({ size }) => size !== "original");
  const suggested = original ? likely : rung;
  const chosen = pickedSize && offered.some(({ size }) => size === pickedSize) ? pickedSize : suggested;
  // The tracks are those of the copy the size chosen is made of.
  const best = copyFor(chosen);
  const audio = audioIn(pickedAudio, best);
  const subs = subsIn(pickedSubs, best);
  // A pick it hasn't is gone, as shown, rather than back with what's picked next.
  const kept = { audio: audio === null ? null : pickedAudio, subtitles: subs === null ? null : pickedSubs };
  /** The copy these languages take at the size chosen, or at the largest where they don't come at it. */
  const takenWith = (audio: string | null, subtitles: string | null) => {
    const from = sizesWith(audio, subtitles);
    const id = (from.find(({ size }) => size === chosen) ?? from[0])?.copy;
    return copies.find((c) => c.id === id) ?? null;
  };
  // The languages listed: those of the copy taken with none picked, then the other copies', where asking for one
  // takes a copy that has it. Each once, as `same` tells them.
  const languagesOf = (
    of: CopyInfo | null,
    tracksOf: (copy: CopyInfo) => { language?: string | null }[],
    same: (language: string) => string,
    take: (language: string) => CopyInfo | null,
  ) => {
    const has = (language: string) => {
      const copy = take(language);
      return copy !== null && tracksOf(copy).some((track) => track.language && same(track.language) === same(language));
    };
    const its = (copy: CopyInfo) => tracksOf(copy).flatMap((track) => track.language || []);
    const list = of ? [...new Set(its(of))].filter(has) : [];
    const listed = new Set(list.map(same));
    for (const language of stayed ? [] : new Set(copies.flatMap(its))) {
      const named = same(language);
      if (listed.has(named) || !has(language)) continue;
      listed.add(named);
      list.push(language);
    }
    return list.map((language) => ({ language }));
  };
  const usualCopy = takenWith(null, null);
  const audios = languagesOf(
    usualCopy,
    (copy) => copy.audio_tracks,
    languageCode,
    (language) => takenWith(language, null),
  );
  const shownAudio = spokenAs(audio || usualOf(best), audios) ?? "";
  // The usual subtitles over the audio chosen, as the server says, of the copy taken with none picked; for a season
  // whose first episode has none, another episode's, so the menu says Off only where none of them comes with any.
  const plain = takenWith(kept.audio, null);
  const firstSubs = plain && usualSubtitles(plain, audioIn(kept.audio, plain));
  const others = useQuery({
    ...usualOfSeveralQuery(subject.works, chosen, audio, chosen === "original" ? device : null),
    enabled: subject.works.length > 1 && plain !== null && !firstSubs,
  });
  const usualSubs = firstSubs ?? others.data?.subtitles ?? null;
  const subtitled = languagesOf(
    plain,
    (copy) => copy.download_subtitles,
    languageName,
    (language) => takenWith(kept.audio, language),
  );
  // Shown as the copy's own of that name, where it has them; forced ones aren't all of a language's.
  const usualName =
    usualSubs &&
    [
      usualSubs.language ? languageName(usualSubs.language) : t("unknown"),
      ...(usualSubs.forced ? [t("common:subtitles.forced")] : []),
    ].join(" · ");
  const usualNamed = subtitled.find(({ language }) => languageName(language) === usualName)?.language;
  const shownSubs = subs && (spokenAs(subs, subtitled) ?? subs);
  /**
   * Another audio or other subtitles picked (`usual`: the usual ones, by name): the sizes are then those of the
   * copies they take. Where pictures come with them, it's no longer the original: a size chosen after it, not it
   * again. The subtitles stay, though a size can come of a copy without them, one that sounds otherwise: all are
   * then made of the original's copy, or, for several works, whose copies the server chooses, it's a size whose
   * copy has them, whatever's suggested next.
   */
  const speak = (audio: string | null, subtitles: string | null, usual = false) => {
    const from = sizesWith(audio, subtitles);
    const picked = { audio, subtitles };
    const there = copyFor("original", from);
    if (chosen !== "original" || !there || !burnsIn(there, subsIn(subtitles, there), audioIn(audio, there)))
      return pick({ ...picked, size: from.some(({ size }) => size === pickedSize) ? pickedSize : null });
    const comesWith = (copy: CopyInfo | null) => {
      const its = copy && usualSubtitles(copy, audioIn(audio, copy));
      return its && `${languageCode(its.language ?? "")} ${its.forced}`;
    };
    const shows = (size: Size) => {
      const copy = copyFor(size, from);
      return usual ? comesWith(copy) === comesWith(there) : !subtitles || subsIn(subtitles, copy) !== null;
    };
    const rungs = rungsOf(from);
    if (rungs.every(shows)) pick({ ...picked, size: null });
    else if (subject.works.length > 1) pick({ ...picked, size: [rungFor(from), ...rungs].find(shows) ?? null });
    else pick({ ...picked, stay: there.id, size: null });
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
      const send = async () => {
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
      };
      await inTurn([send, ...(device === me ? clearReplaced(props.cleared ?? []) : [])]);
      await client.invalidateQueries({ queryKey: ["downloads"] });
      if (device === me) void checkIn();
      const whom = inSentence(device, props.devices);
      const done =
        subject.kind === "season"
          ? t("queued.episodes", { count, device: whom })
          : t("queued.one", {
              title: nameOf(subject),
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

  // While it's sent, Escape waits as Back does: what comes of it is said here.
  useStepBack(busy ? wait : fromList && asking === null ? props.onBack : null);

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
  const head = (
    <>
      <MenuTop
        id={heading}
        heading={top}
        back={fromList ? { go: props.onBack, disabled: busy } : null}
        onClose={props.onClose}
        done={!targets.length}
      >
        {chooserTitle(subject)}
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
          {offered.map(({ size, kbps }) => (
            <label key={size} className="dl-opt">
              <input
                type="radio"
                name="dl-size"
                value={size}
                checked={chosen === size}
                onChange={() => pick({ ...kept, size })}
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
            shownAudio,
            [
              ...(usualOf(usualCopy) ? [] : [{ value: "", label: t("usualAudio") }]),
              ...audios.map(({ language }) => ({ value: language, label: languageName(language) })),
            ],
            (language) => speak(language || null, kept.subtitles),
          )}
          {select(
            `${heading}-subtitles`,
            t("subtitles"),
            shownSubs ?? usualNamed ?? (usualSubs ? USUAL : ""),
            [
              { value: "", label: t("off") },
              ...subtitled.map(({ language }) => ({ value: language, label: languageName(language) })),
              ...(usualSubs && !usualNamed ? [{ value: USUAL, label: usualName! }] : []),
            ],
            (value) => speak(kept.audio, value === USUAL ? null : value, value === USUAL),
          )}
        </div>
        {free && <p className="dl-free">{free}</p>}
        {problem && <Problem error={problem} />}
        <button type="submit" className="dl-go" disabled={busy || !loaded || (subs === null && others.isFetching)}>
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
  /** The devices it's on or coming to, failed ones' too; not those it's only to be removed from. */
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
  const { returned } = props;
  useEffect(() => {
    if (returned) (another.current ?? top.current)?.focus();
    // Shown once it was known, in place of what had focus.
    else if (document.activeElement === document.body) top.current?.focus({ preventScroll: true });
  }, [returned, top]);
  return (
    <div role="group" aria-labelledby={heading} {...focus}>
      <MenuTop id={heading} heading={top} onClose={props.onClose} done first>
        {menuTitle(props.title, props.live, props.devices)}
      </MenuTop>
      {props.children({ askable: (device) => targets.some((x) => x.id === device), onRename })}
      {targets.some((x) => !props.taken.includes(x.id)) && (
        <Another button={another} none={!props.taken.length} onClick={props.onAnother} />
      )}
      <SeeAll onClose={props.onClose} />
    </div>
  );
}

/** A work with downloads: a row for each device it's on or coming to, with its state and what can be done. */
function Status(props: {
  subject: Subject;
  of: Seen[];
  /** As `StatusFrame`'s. */
  taken: string[];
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
        .filter(isThere)
        .map((s) => ({ device: s.download.device, mine: s.mine, done: s.shown === "on_device" }))}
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
  /** The state, for its look: a failed one's line in `danger`, behind the alert icon. */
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
          <p className="dl-where-line">{props.state === "failed" ? <Went>{props.line}</Went> : props.line}</p>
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
  /** Pressed, till its row goes, or a switch of profile is answered: it does nothing, and keeps focus. */
  ending?: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      className="dl-x"
      aria-label={props.label}
      title={props.title}
      disabled={props.busy}
      aria-disabled={props.ending || undefined}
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

/** A download's device, in what's said once it's acted on: "this device", "iPad". */
const inSentence = (device: string, devices: AccountDevice[] | undefined) =>
  device === deviceId() ? t("downloads:forThis") : shortName(device, devices);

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
  const cancel = () => endDownload(d);
  const title = nameOf(props.subject);
  const device = s.mine ? t("menu.thisDevice") : longName(d.device, props.devices);
  // One that reaches its device meanwhile stays, as a season's does.
  const cancelOnWay = () =>
    act(
      () => cancelOneComing(d),
      (canceled) => {
        const to = inSentence(d.device, props.devices);
        if (canceled === "arrived") return alreadyThere({ title, device: to });
        return canceled ? ended : noneComing(to);
      },
    );
  const ended = endedWords(
    s.shown === "on_device" && s.kept ? "removed" : endsAs(s),
    title,
    shortName(d.device, props.devices),
  );
  const bytes = d.bytes ?? s.kept?.bytes ?? null;
  // This device's state in full; another's as Other devices says it, with its quality while it's on its way.
  let line = w.line;
  if (s.shown === "on_device") line = t("there.here", { quality: sizeWords(d.size), size: bytesWords(bytes ?? 0) });
  else if (!s.mine) line = isThere(s) ? `${elsewhereWords(s)} · ${sizeWords(d.size)}` : elsewhereWords(s);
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
          s.mine ? void act(s.kept ? () => removeHere(s.kept!, true) : cancel, ended) : props.onRemove(s)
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
        onClear={() => void act(cancel, ended)}
      />,
    );
  // One to be removed has nothing more to be done with it.
  else if (s.shown !== "removing")
    end.push(
      <EndButton
        key="cancel"
        icon="close"
        title={t("row.cancel")}
        label={t("end.cancelFor", { title, device })}
        busy={busy}
        onClick={() => void cancelOnWay()}
      />,
    );
  return (
    <Row
      device={d.device}
      mine={s.mine}
      devices={props.devices}
      state={s.shown}
      line={line}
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
  /** As `StatusFrame`'s. */
  taken: string[];
  devices: AccountDevice[] | undefined;
  here: Here;
  onClose: () => void;
  returned: boolean;
  onAnother: () => void;
  onRename: (device: AccountDevice) => void;
  /** Asks before a device's go, the menu closing for it. */
  onRemove: (gone: SeasonGone) => void;
}) {
  const total = props.eps.length;
  return (
    <StatusFrame
      {...props}
      title={props.subject.title}
      live={props.shares.filter(isLive).map((x) => ({ device: x.device, mine: x.mine, done: x.done === total }))}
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

/**
 * Clears on the server the profile's downloads the browser cleared here, now
 * that new ones are asked for in their place: what's left to do (`inTurn`),
 * nothing where there are none, so nothing is said to be unsaved then.
 */
const clearReplaced = (cleared: Download[]) =>
  cleared.length ? [() => Promise.all(cleared.map((d) => cancelDownload(d).catch(() => undefined)))] : [];

/**
 * One device's share of a season: how much is there, the rest offered
 * under it, what's still on its way canceled and what's there removed; or,
 * where every one failed, how many, with Try again and × as a title's
 * failed one has.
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
  onRemove: (gone: SeasonGone) => void;
}) {
  const { t } = useTranslation("downloads");
  const { subject, share } = props;
  const { problem, busy: acting, act } = useAct(props.onClose);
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
  // What's there on another device, and what's on its way to any, as each of a title's rows ends one of them.
  const there = share.mine ? [] : share.downloads.filter((d) => d.state === "on_device");
  const onWay = share.downloads.filter((d) => seen(d, props.here).shown !== "on_device");
  // While a switch of profile made here is asked for, nothing of the season is ended: whose it'd be isn't known.
  const switching = useSyncExternalStore(onSwitching, isSwitching);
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
    await inTurn([
      () =>
        call(
          api.POST("/api/v1/conversions", {
            // Their audio and subtitles as the profile has them, episode by episode.
            body: { works: rest.map((e) => e.id), size, device: share.device, from: deviceId() },
          }),
        ),
      ...clearReplaced(share.cleared),
    ]);
    if (share.device === deviceId()) void checkIn();
  };
  // They go on with the menu shut: opened again, its buttons wait for them.
  const { each, underWay } = useEach(share.device, subject.works[0]!);
  const busy = acting || underWay;
  // One that reaches its device meanwhile stays: removing it is another button's, which asks first.
  const canceled = useRef(0);
  const cancelOnWay = () => {
    canceled.current = 0;
    return each(onWay, async (d) => {
      if (await cancelComing(d)) canceled.current += 1;
    });
  };
  const named = {
    title: subject.title,
    device: share.mine ? t("menu.thisDevice") : longName(share.device, props.devices),
  };
  // Only to be removed: said, with nothing more to be done with it.
  if (!isTaken(share))
    return (
      <Row
        device={share.device}
        mine={share.mine}
        devices={props.devices}
        line={t("other.removedThere")}
        problem={null}
        onRename={props.onRename}
      />
    );
  return (
    <>
      <Row
        device={share.device}
        mine={share.mine}
        devices={props.devices}
        state={failed.length ? "failed" : undefined}
        line={
          failed.length ? (
            t("season.failed", { count: failed.length })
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
              onAgain={() => void act(() => each(failed, askAgain), t("said.again", { title: subject.title }))}
              onClear={() =>
                void act(() => each(failed, endDownload), clearedWords(subject.title, failed, props.devices))
              }
            />
          ) : (
            <>
              {onWay.length > 0 && (
                <EndButton
                  icon="close"
                  title={t("row.cancel")}
                  label={t("season.cancelFor", { count: onWay.length, device: named.device })}
                  busy={busy}
                  ending={switching}
                  onClick={() =>
                    !switching &&
                    void act(cancelOnWay, () =>
                      canceled.current
                        ? t("said.canceledCount", {
                            count: canceled.current,
                            device: inSentence(share.device, props.devices),
                          })
                        : noneComing(inSentence(share.device, props.devices)),
                    )
                  }
                />
              )}
              {there.length > 0 && (
                <EndButton
                  icon="trash"
                  title={t("row.remove")}
                  label={t("season.removeFrom", { number: subject.season, device: named.device })}
                  busy={busy}
                  ending={switching}
                  onClick={() => !switching && props.onRemove({ from: share.device, there, coming: onWay.length })}
                />
              )}
              {canRemove && (
                <EndButton
                  icon="trash"
                  title={t("row.remove")}
                  label={t("season.remove", { number: subject.season })}
                  busy={busy}
                  ending={switching}
                  onClick={() => !switching && props.onRemove({ kept: here })}
                />
              )}
            </>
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
  onDone: () => void;
}) {
  const { t } = useTranslation("downloads");
  const { subject, devices } = props;
  const d = props.seen.download;
  const { problem, busy, act } = useAct(props.onDone);
  return (
    <AskFirst
      title={t("remove.titleFrom", {
        what: subject.episode ? `${subject.show} ${subject.episode.code}` : subject.title,
        device: longName(d.device, devices),
      })}
      confirm={t("remove.it")}
      busy={busy ? t("remove.removing") : false}
      error={problem}
      onCancel={props.onDone}
      onConfirm={() =>
        void act(
          () => endDownload(d),
          t("said.removedFrom", { title: nameOf(subject), device: shortName(d.device, devices) }),
        )
      }
    >
      <p>
        {t("remove.goesFrom", { count: 1, device: plainName(d.device, devices) })} {t("remove.again", { count: 1 })}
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
