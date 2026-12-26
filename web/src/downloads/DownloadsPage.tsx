import { usePreferences } from "../notices";
// The Downloads page (DESIGN.md#downloads). Where this device keeps the
// profile's downloads, two tabs: This device (its storage, what's on it,
// films then each show's seasons, what's coming to it, what failed) and
// Other devices (each device's downloads as of its last check-in). Where
// it can't, why and what to do about it, then the other devices'. One who
// manages the account's downloads chooses Mine or Everyone. Opened offline
// it's the whole app: what's here, what was coming (still), and a quiet
// line that the server can't be reached.
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode, type Ref, type RefObject } from "react";
import { useOpened } from "../ui/useOpened";
import { useTranslation } from "react-i18next";
import { Link, Navigate, NavLink, useLocation } from "react-router";
import { api, call, Failure, usesServerTransport, workQuery } from "../api";
import { movedOnFrom, profileNow } from "../askedAs";
import { PlayMark } from "../browse";
import { ago, andList as andWords, orList, size as bytesWords, timeOfDay } from "../format";
import { lost, useFocusNearby } from "../focusNearby";
import { t as i18nOf } from "../i18n";
import { deviceId } from "../profile";
import { episodeCode } from "../shows/episodes";
import { Face } from "../signin/Face";
import {
  announce,
  AskFirst,
  Button,
  cx,
  EmptyState,
  Icon,
  MenuButton,
  Switch,
  type IconName,
  Segmented,
  usePageTitle,
} from "../ui";
import { alreadyThere, canceledWords, carryOut, useGone, type Coming, type Gone } from "./gone";
import { useAccess, useMainName, type Access } from "./access";
import { EndButton, RemoveAsk, useDownloads, Went, whyIcon } from "./Control";
import { RenameDevice } from "./rename";
import { OpenAt } from "../address/Addresses";
import { askAgain, readHere, removeHere, useHere, type Here } from "./collector";
import {
  cancelDownload,
  cancelOneComing,
  endDownload,
  downloadsQuery,
  forHere,
  hasTwin,
  keepers,
  longName,
  replacedBy,
  seen,
  shortName,
  shortOf,
  sizeWords,
  toThisDevice,
  whose,
  whereElse,
  type Download,
  type AccountDevice,
  type OtherDownload,
  type Owner,
  type Seen,
} from "./data";
import { apple, deviceName, lastHere } from "./device";
import { install, putTipAway, useInstallHow } from "./install";
import { alsoKept, ART, limitOf, locked, readFile, SHOW_ART, type Kept } from "./kept";
import { allowPush, pushBlocked, pushPossible, pushRefusal, usePushAnswer, usePushRefusal } from "./push";
import { downloadedPath, playsFrom, useAway, useReachable } from "./playHere";
import { elsewhereWords, endedWords, endsAs, wordsOf } from "./words";
import "./downloads.css";

type Server = ReturnType<typeof useDownloads>;
type Whose = "mine" | "everyone";

/** Mine or Everyone, kept for the visit: the same on both tabs. */
let whoseNow: Whose = "mine";

/** The page in the shell, online. */
export function DownloadsPage() {
  const { t } = useTranslation("downloads");
  const access = useAccess();
  const { pathname, state } = useLocation();
  const other = pathname.startsWith("/downloads/other");
  const client = useQueryClient();
  usePageTitle(t("title"));
  // Leaving Downloads carries out what was removed on Other devices, Undo no longer offered.
  useEffect(() => {
    const leave = () => void carryOut(true);
    window.addEventListener("pagehide", leave);
    return () => {
      window.removeEventListener("pagehide", leave);
      if (carryOut(false)) void client.invalidateQueries({ queryKey: ["downloads"] });
    };
  }, [client]);
  if (!access.shows) {
    const why = t("none.off", { name: access.me?.profile.name ?? "" });
    return (
      <div className="dl-page">
        <EmptyState icon="download" title={t("title")} level={1} action={<Link to="/">{t("goHome")}</Link>}>
          <p>{why}</p>
        </EmptyState>
      </div>
    );
  }
  // The demo has sample devices to show and keeps nothing here itself: it opens on Other devices, whatever link led to it.
  if (!usesServerTransport() && !other && !(state as Partial<typeof toThisDevice> | null)?.thisDevice)
    return <Navigate to="/downloads/other" replace />;
  if (access.keeps === null) return null;
  if (access.here) return other ? <OtherPage access={access} tabs /> : <Downloads online />;
  // Safari outside the Home Screen app, where the profile may download here: both tabs, This
  // device saying how to install. Elsewhere (a TV's browser, no storage, not allowed): one list.
  if (access.why === "homeScreen" && access.mayHere)
    return other ? <OtherPage access={access} tabs /> : <InstallPage access={access} />;
  return <OtherPage access={access} tabs={false} />;
}

/** This device, where Bosh would keep downloads once it's on the Home Screen: how to put it there. */
function InstallPage({ access }: { access: Access }) {
  const server = useDownloads(true);
  const [whose, setWhose] = useWhose();
  return (
    <div className="dl-page">
      <PageHead manages={server.mayManage} whose={whose} onWhose={setWhose} />
      <Tabs />
      <HerePanel access={access} server={server} />
    </div>
  );
}

/** Mine or Everyone, for one who manages; said as it changes. */
function useWhose(): [Whose, (whose: Whose) => void] {
  const { t } = useTranslation("downloads");
  const [value, setValue] = useState(whoseNow);
  return [
    value,
    (next) => {
      whoseNow = next;
      setValue(next);
      announce(next === "everyone" ? t("mineEveryone.saidEveryone") : t("mineEveryone.saidMine"));
    },
  ];
}

/** The page's heading, with Mine or Everyone at its end for one who manages. */
function PageHead(props: { manages: boolean; whose: Whose; onWhose: (whose: Whose) => void }) {
  const { t } = useTranslation("downloads");
  return (
    <div className="dl-head">
      <h1 tabIndex={-1}>{t("title")}</h1>
      {props.manages && (
        <div className="dl-whose">
          <Segmented
            legend={t("mineEveryone.legend")}
            exitToSidebar
            quietLegend
            value={props.whose}
            choices={[
              { value: "mine", label: t("mineEveryone.mine") },
              { value: "everyone", label: t("mineEveryone.everyone") },
            ]}
            onChange={props.onWhose}
          />
        </div>
      )}
    </div>
  );
}

function Tabs() {
  const { t } = useTranslation("downloads");
  return (
    <nav className="section-links dl-tabs" aria-label={t("title")}>
      <NavLink to="/downloads" state={toThisDevice} end>
        {t("tabs.here")}
      </NavLink>
      <NavLink to="/downloads/other">{t("tabs.other")}</NavLink>
    </nav>
  );
}

/**
 * Other devices: as a tab where this device keeps downloads, or would once
 * installed; else under why it can't, and what can be done.
 */
function OtherPage({ access, tabs }: { access: Access; tabs: boolean }) {
  const server = useDownloads(true);
  const [whose, setWhose] = useWhose();
  const everyone = server.mayManage && whose === "everyone";
  // The demo runs without the client's offline worker, even in a current browser.
  const showHere = !tabs && (access.why !== "browser" || usesServerTransport());
  return (
    <div className="dl-page is-elsewhere">
      <PageHead manages={server.mayManage} whose={whose} onWhose={setWhose} />
      {tabs && <Tabs />}
      {showHere && <HerePanel access={access} server={server} />}
      <OtherDevices server={server} everyone={everyone} access={access} />
    </div>
  );
}

// ---- What a row shows ----

/** A kept picture, as an address the page can show, while it's shown. */
function useKeptPicture(id: string, name: string, has: boolean): string | null {
  const [url, setUrl] = useState<string | null>(null);
  useEffect(() => {
    if (!has) return;
    let made: string | null = null;
    let gone = false;
    void readFile(id, name).then((file) => {
      if (!file || gone) return;
      made = URL.createObjectURL(file);
      setUrl(made);
    });
    return () => {
      gone = true;
      if (made) URL.revokeObjectURL(made);
    };
  }, [id, name, has]);
  return url;
}

/** What a row shows of a download: its title, its show, its picture. */
interface RowInfo {
  title: string;
  code: string | null;
  show: string | null;
  poster: boolean;
  picture: string | null;
}

/** An episode's code ("S5 E1"), from its season and number, and those of the others in its row. */
const codeOf = (show: { season?: number | null; number?: number | null; also_numbers?: number[] } | null) =>
  show && show.season != null && show.number != null ? episodeCode(show.season, show.number, show.also_numbers) : null;

/** A row's details from what's kept here, with its picture. */
const keptInfo = (k: Kept, picture: string | null): RowInfo => ({
  title: k.title,
  code: k.show && codeOf({ ...k.show, also_numbers: alsoKept(k.show) }),
  show: k.show?.title ?? null,
  poster: !k.show,
  picture,
});

/** A row's details from the server: the work, as this profile sees it, else the download's title. */
function useServerInfo(d: Pick<Download, "work" | "title"> | null, enabled: boolean): RowInfo {
  const work = useQuery({ ...workQuery(d?.work ?? ""), enabled: enabled && !!d, retry: false, staleTime: 5 * 60_000 });
  const show = work.data?.show ?? null;
  const picture = (show ? work.data?.backdrop?.address : work.data?.poster?.address) ?? null;
  return {
    title: work.data?.title ?? d?.title ?? "",
    code: codeOf(show),
    show: show?.title ?? null,
    poster: !show,
    picture,
  };
}

/**
 * A row's details: what's kept here where it has them (another profile's
 * collected here has no title of its own until that profile checks in),
 * else the server's.
 */
function useInfo(kept: Kept | null, d: Pick<Download, "work" | "title"> | null): RowInfo {
  const picture = useKeptPicture(kept?.id ?? "", ART, !!kept?.art);
  const own = !!kept?.title;
  const server = useServerInfo(d ?? (kept ? { work: kept.work, title: "" } : null), !own);
  return own ? keptInfo(kept!, picture) : server;
}

/** A download by its whole name: "Tenet", "Slow Horses S5 E1"; another profile's says whose, "Alex’s Heat". */
function named(info: RowInfo, owner: Owner | null): string {
  const name = info.code ? `${info.show} ${info.code}` : info.title;
  return owner ? `${whose(owner.name)} ${name}` : name;
}

function Art({ info, plays }: { info: RowInfo; plays: boolean }) {
  return (
    <span className={cx("dl-art", info.poster && "is-poster")}>
      {info.picture && <img src={info.picture} alt="" loading="lazy" />}
      {plays && <PlayMark round />}
    </span>
  );
}

/** In its show's group an episode is its code and name; elsewhere it names its show first. */
function Title({ info, withShow }: { info: RowInfo; withShow?: boolean }) {
  if (!info.code) return <strong>{info.title}</strong>;
  return <strong>{withShow ? `${info.show} · ${info.code}` : `${info.code} · ${info.title}`}</strong>;
}

/** Whose a row is, in Everyone: their face and name, "You" for one's own. */
function Who({ owner, me }: { owner: Owner | null; me: { id: string; name: string } }) {
  const { t } = useTranslation("downloads");
  const id = owner?.profile ?? me.id;
  const name = owner?.name ?? me.name;
  return (
    <span className="dl-who">
      <Face id={id} name={name} className="size-5 text-xs" />
      {owner ? name : t("you")}
    </span>
  );
}

/** A row: its picture and title, what's said under it, and what ends it. */
function Row(props: {
  info: RowInfo;
  shown: string;
  /** What's said under the title. */
  line: ReactNode;
  /** Whose it is, in Everyone: said first. */
  me?: { id: string; name: string } | null;
  owner?: Owner | null;
  /** It plays: where to. */
  play?: string | null;
  pct?: number | null;
  pctLabel?: string;
  withShow?: boolean;
  /** Removed on Other devices, Undo offered. */
  gone?: boolean;
  locked?: boolean;
  end?: ReactNode;
  ref?: Ref<HTMLLIElement>;
}) {
  const { t } = useTranslation("downloads");
  const { info } = props;
  const text = (
    <span className="dl-text">
      <Title info={info} withShow={props.withShow} />
      <small>
        {props.me && (
          <>
            <Who owner={props.owner ?? null} me={props.me} />
            {" · "}
          </>
        )}
        {props.line}
      </small>
      {props.pct != null && !props.gone && (
        <progress className="dl-bar" max={100} value={props.pct} aria-label={props.pctLabel} />
      )}
    </span>
  );
  return (
    <li
      ref={props.ref}
      className={cx("dl-row", `is-${props.shown}`, props.gone && "is-gone", props.locked && "is-locked")}
    >
      {props.play ? (
        <Link
          className="dl-main"
          to={props.play}
          // Leaving the player comes back here.
          state={{ back: true }}
          aria-label={t("row.play", { title: info.code ? `${info.show} ${info.code}, ${info.title}` : info.title })}
        >
          <Art info={info} plays />
          {text}
        </Link>
      ) : (
        <div className="dl-main">
          <Art info={info} plays={false} />
          {text}
        </div>
      )}
      {props.end}
    </li>
  );
}

// ---- This device ----

/** By stage: the one coming in, those ready behind it, then the server's; each under way on its device, where × cancels it rather than removing it from there. */
const STAGE: Seen["shown"][] = ["collecting", "room", "ready", "converting", "queued", "waiting"];

/** Kept downloads by show and season, films first: each group's head and rows. */
function groupsOf(kept: Kept[]): { key: string; show: Kept["show"]; items: Kept[] }[] {
  const groups: { key: string; show: Kept["show"]; items: Kept[] }[] = [];
  for (const k of kept) {
    const key = k.show ? `${k.show.id}/${k.show.season ?? ""}` : "films";
    let group = groups.find((g) => g.key === key);
    if (!group) groups.push((group = { key, show: k.show, items: [] }));
    group.items.push(k);
  }
  for (const g of groups) if (g.show) g.items.sort((a, b) => (a.show?.number ?? 0) - (b.show?.number ?? 0));
  return groups.sort((a, b) => (a.key === "films" ? -1 : b.key === "films" ? 1 : 0));
}

function ShowHead(props: { group: { key: string; show: Kept["show"]; items: Kept[] }; onRemove: () => void }) {
  const { t } = useTranslation("downloads");
  const first = props.group.items[0]!;
  const poster = useKeptPicture(first.id, SHOW_ART, first.showArt);
  const bytes = props.group.items.reduce((sum, k) => sum + k.bytes, 0);
  const show = props.group.show!;
  return (
    <div className="dl-show-head">
      {poster ? <img className="dl-show-poster" src={poster} alt="" /> : <span className="dl-show-poster" />}
      <div>
        <h3>{show.title}</h3>
        <p>
          {t("group.line", {
            season: show.season ?? 0,
            count: props.group.items.length,
            size: bytesWords(bytes),
          })}
        </p>
      </div>
      <button type="button" className="dl-small-button" onClick={props.onRemove}>
        {t("group.remove")}
      </button>
    </div>
  );
}

/** What's asked before removing several from this device. */
interface Asking {
  kept: Kept[];
  what: string;
  /** Whose they are, where they're more than one profile's: "6 of yours and 2 of Alex’s". */
  split: string | null;
}

/** "6 of yours, 2 of Alex’s and 1 of Robin’s": whose a set of downloads is, this profile's first. */
function byWhom(kept: Kept[], me: string, names: Map<string, string>): string | null {
  const counts = new Map<string, number>();
  for (const k of kept) counts.set(k.profile, (counts.get(k.profile) ?? 0) + 1);
  if (counts.size < 2) return null;
  return whoseCounts(
    [...counts].map(([profile, count]) => ({ profile, count, name: names.get(profile) ?? "" })),
    me,
  );
}

/** Each profile's count, yours first: "4 of yours and 6 of Robin’s". */
function whoseCounts(rows: { profile: string; name: string; count: number }[], me: string): string {
  const mine = rows.filter((r) => r.profile === me);
  return andWords(
    [...mine, ...rows.filter((r) => r.profile !== me)].map((r) =>
      r.profile === me
        ? i18nOf("downloads:split.yours", { count: r.count })
        : i18nOf("downloads:split.theirs", { count: r.count, name: r.name }),
    ),
  );
}

/** The page itself: online in the shell, or as the whole app opened offline. */
export function Downloads(props: { online: boolean; profile?: string }) {
  const inReach = useReachable();
  const away = useAway();
  const { t } = useTranslation("downloads");
  const client = useQueryClient();
  const access = useAccess();
  const here = useHere();
  const server = useDownloads(props.online);
  const [whose, setWhose] = useWhose();
  useEffect(() => {
    if (!props.online) void readHere(props.profile, lastHere()?.account);
  }, [props.online, props.profile]);
  const [asking, setAsking] = useState<Asking | null>(null);
  const toHeading = useToHeading(asking !== null);
  const now = Date.now();
  const myProfile = access.me?.profile.id ?? here.profile ?? props.profile ?? "";
  const me = { id: myProfile, name: access.me?.profile.name ?? "" };
  const manages = props.online && server.mayManage;
  const everyone = manages && whose === "everyone";
  // Others' downloads for this device, by id, for their names and titles.
  const othersHere = new Map(
    (server.others ?? []).filter((o) => forHere(o.download)).map((o) => [o.download.id, o] as const),
  );
  const names = profileNames(server, myProfile);
  const ownerOf = (profile: string): Owner | null =>
    profile === myProfile ? null : { profile, name: names.get(profile) ?? "" };

  // What the server lists for this device, the profile's own and, in Everyone, every profile's.
  const listed: Seen[] = props.online
    ? [
        ...(server.list ?? []).filter((d) => forHere(d)).map((d) => seen(d, here)),
        ...(everyone
          ? [...othersHere.values()].map((o) => seen(o.download, here, { profile: o.profile, name: o.profile_name }))
          : []),
        // Removed here, the server still to hear of it.
      ].filter((s) => s.kept?.state !== "removed")
    : [];
  // On this device: what's kept here, the profile's own, or everyone's.
  const onDevice = (everyone ? here.all : here.kept).filter((k) => k.state === "on_device");
  const coming = props.online
    ? listed
        .filter((s) => STAGE.includes(s.shown) && s.kept?.state !== "on_device")
        .sort((a, b) => STAGE.indexOf(a.shown) - STAGE.indexOf(b.shown))
    : [];
  // Offline, what was coming, still: where it stopped.
  const keptComing = props.online ? [] : here.kept.filter((k) => k.state === "collecting");
  const failed = listed.filter((s) => s.shown === "failed");
  // Waiting behind another profile's download, which this one may not see.
  const behindId =
    props.online && here.collecting && !coming.some((s) => s.shown === "collecting") ? here.collecting : null;
  const behindName = behindId ? (othersHere.get(behindId)?.profile_name ?? null) : null;
  const firstReady = behindId ? coming.find((s) => s.shown === "ready") : undefined;

  const removing = (k: Kept, info: RowInfo) => {
    // One row's trash doesn't ask while Bosh is reachable; offline it does.
    if (props.online) {
      const by = profileNow();
      return removeHere(k, true).then(() => {
        // The next profile's page, by now: what this one removed isn't said to it.
        if (movedOnFrom(by)) return;
        void client.invalidateQueries({ queryKey: ["downloads"] });
        announce(t("said.removed", { title: named(info, ownerOf(k.profile)) }));
      });
    } else setAsking({ kept: [k], what: named(info, null), split: null });
  };
  // Another profile's gone may only be this one's to manage no more: not said to be ended.
  const clear = (s: Seen, said: string): Ended =>
    (s.owner ? cancelDownload : endDownload)(s.download)
      .then(
        () => announce(said),
        (error: Error) => announce(error.message),
      )
      .then(() => ({ listed: client.invalidateQueries({ queryKey: ["downloads"] }) }));
  // The one whose × was pressed with focus on it: found to be here, its row's trash can takes that.
  const canceling = useRef<Canceling | null>(null);
  // One that arrives meanwhile stays, as from its title's menu.
  const cancel = async (s: Seen, title: string): Ended => {
    const { id } = s.download;
    const by = profileNow();
    if (document.activeElement?.closest(".dl-row")) canceling.current = { id, scrollY: window.scrollY };
    const canceled = await cancelOneComing(s.download, !!s.owner).catch((error: Error) => error);
    const arrived = canceled === "arrived";
    const settled = () => {
      if (canceling.current?.id === id) canceling.current = null;
    };
    if (!arrived) settled();
    // The next profile's page, by now: neither said nor shown to it.
    if (movedOnFrom(by)) return settled();
    announce(canceled instanceof Error ? canceled.message : canceledWords(canceled, { title, device: t("forThis") }));
    // Read again, as the page may not have heard that it's here.
    const read = arrived ? readHere(myProfile, access.me?.account.id) : undefined;
    return { listed: Promise.all([read, client.invalidateQueries({ queryKey: ["downloads"] })]).finally(settled) };
  };
  const nothing = here.read && !onDevice.length && !coming.length && !keptComing.length && !failed.length;
  const groups = groupsOf(onDevice);
  const owner = lastHere()?.owner ?? null;
  // Where an offline limit holds the profile's: until when they play, or that they wait for Bosh.
  const limit = limitOf(here.kept);
  const anyLocked = here.kept.some((k) => locked(k, now));
  // Remove all: what's shown; "of yours" where others' are here too and not shown (offline, nothing says they are).
  const othersOnDevice = props.online && here.all.some((k) => k.profile !== myProfile && k.state === "on_device");
  return (
    <div className="dl-page">
      <PageHead manages={manages} whose={whose} onWhose={setWhose} />
      {props.online && <Tabs />}
      {!props.online && (
        <p className="dl-offline-line" role="status">
          <Icon name="offline" />
          {owner ? t("offline.unreachedOwner", { owner }) : t("offline.unreached")}
        </p>
      )}
      <Storage here={here} online={props.online} server={server} me={me} names={names} />
      {props.online && <InstallTip />}
      {nothing && (
        <div className="dl-empty">
          <span className="dl-empty-icon">
            <Icon name="download" />
          </span>
          <p>
            <strong>{t("empty.title")}</strong> {t("empty.line")}
          </p>
        </div>
      )}
      {onDevice.length > 0 && (
        <Section id="here" title={t("section.here")} count={onDevice.length}>
          {!props.online && limit && !anyLocked && (
            <p className="dl-section-line">{t("limit.until", { when: whenWords(limit.until) })}</p>
          )}
          {anyLocked && (
            <p className="dl-section-line is-locked">
              {limit?.days ? t("limit.locked", { count: limit.days }) : t("limit.lockedPlain")}
            </p>
          )}
          {groups.map((g) => {
            const rows = (
              <ul className="dl-list">
                {g.items.map((k) => (
                  <HereRow
                    key={k.id}
                    kept={k}
                    other={othersHere.get(k.id) ?? null}
                    owner={everyone ? ownerOf(k.profile) : null}
                    me={everyone ? me : null}
                    online={props.online}
                    inReach={inReach}
                    away={away}
                    onRemove={removing}
                    canceling={canceling}
                  />
                ))}
              </ul>
            );
            return g.show ? (
              <div className="dl-show" key={g.key}>
                <ShowHead
                  group={g}
                  onRemove={() =>
                    setAsking({
                      kept: g.items,
                      what: t("remove.season", { number: g.show?.season ?? 0 }),
                      split: byWhom(g.items, myProfile, names),
                    })
                  }
                />
                {rows}
              </div>
            ) : (
              <div key={g.key}>{rows}</div>
            );
          })}
        </Section>
      )}
      {(coming.length > 0 || keptComing.length > 0) && (
        <Section id="coming" title={t("section.coming")} count={coming.length + keptComing.length}>
          {!props.online && <p className="dl-section-line">{t("offline.goesOn")}</p>}
          <ul className="dl-list">
            {coming.map((s) => (
              <ComingRow
                key={s.download.id}
                seen={s}
                devices={server.devices}
                here={here}
                me={everyone ? me : null}
                behind={s === firstReady ? (manages && behindName ? behindName : "") : null}
                onCancel={(title) => cancel(s, title)}
              />
            ))}
            {keptComing.map((k) => (
              <KeptComingRow key={k.id} kept={k} />
            ))}
          </ul>
        </Section>
      )}
      {failed.length > 0 && (
        <Section id="ended" title={t("section.failed")}>
          <ul className="dl-list">
            {failed.map((s) => (
              <FailedRow
                key={s.download.id}
                seen={s}
                me={everyone ? me : null}
                askable={!s.owner}
                onClear={(title) =>
                  clear(s, endedWords(endsAs(s), title, shortName(s.download.device, server.devices)))
                }
              />
            ))}
          </ul>
        </Section>
      )}
      {onDevice.length > 1 && (
        <p className="dl-foot">
          <button
            type="button"
            className="dl-remove-all"
            onClick={() =>
              setAsking({
                kept: onDevice,
                what: t("remove.all", { count: onDevice.length }),
                split: byWhom(onDevice, myProfile, names),
              })
            }
          >
            {!everyone && othersOnDevice ? t("removeAllYours") : t("removeAll")}
          </button>
        </p>
      )}
      {asking && (
        <RemoveAsk
          kept={asking.kept}
          what={asking.what}
          split={asking.split}
          reachable={props.online}
          onDone={(said) => {
            setAsking(null);
            if (!said) return;
            announce(said);
            toHeading();
          }}
        />
      )}
    </div>
  );
}

/**
 * Sends focus to the page's heading once a dialog has closed and what
 * opened it is gone: while the dialog's open, all else is inert.
 */
function useToHeading(open: boolean): () => void {
  const wanted = useRef(false);
  useEffect(() => {
    if (open || !wanted.current) return;
    wanted.current = false;
    document.querySelector<HTMLElement>(".dl-page h1")?.focus({ preventScroll: true });
  }, [open]);
  return () => void (wanted.current = true);
}

/** "Friday, 6:40 PM": when an offline limit ends. */
function whenWords(at: number): string {
  const day = new Date(at).toLocaleDateString(undefined, { weekday: "long" });
  return `${day}, ${timeOfDay(at)}`;
}

/** Each profile's name, by id: from the devices' counts and the others' downloads. */
function profileNames(server: Server, me: string): Map<string, string> {
  const names = new Map<string, string>();
  for (const d of server.devices ?? []) for (const n of d.downloads) names.set(n.profile, n.name);
  for (const o of server.others ?? []) names.set(o.profile, o.profile_name);
  names.delete(me);
  return names;
}

/** Answered, what ended goes from the page now, or once the list is read again. */
type Ended = Promise<{ listed: Promise<unknown> } | void>;

/** Ends what a row shows, which goes with the button that did: focus goes to the control nearest it. And whether it's ending, till the row goes. */
function useEnd(end: () => Ended | undefined): [() => void, boolean] {
  const [ending, setEnding] = useState<"asked" | "answered" | null>(null);
  useFocusNearby(ending === "asked");
  const start = () => {
    if (ending) return;
    const done = end();
    // Asked first, the dialog sees to focus.
    if (!done) return;
    setEnding("asked");
    void done
      .then((answer) => {
        setEnding("answered");
        return answer?.listed;
      })
      .finally(() => setEnding(null));
  };
  return [start, ending !== null];
}

/** The one whose × was pressed as it came, and where the page was scrolled to then. */
type Canceling = { id: string; scrollY: number };

/** How long after the trash can takes focus from × a press is still the second of two on ×. */
const PRESSED_TWICE_MS = 500;

/** A download on this device: it plays (unless past its offline limit); the trash can removes it. */
function HereRow(props: {
  kept: Kept;
  other: OtherDownload | null;
  owner: Owner | null;
  me: { id: string; name: string } | null;
  online: boolean;
  /** Whether Bosh answers now: online, its play streams while it does, at home. */
  inReach: boolean;
  /** Whether the server says this device is away from home: its play plays the download then. */
  away: boolean;
  onRemove: (k: Kept, info: RowInfo) => Ended | undefined;
  /** Its trash can takes focus from the × pressed as it came. */
  canceling: RefObject<Canceling | null>;
}) {
  const { t } = useTranslation("downloads");
  const k = props.kept;
  const info = useInfo(k, props.other?.download ?? null);
  const held = locked(k);
  // Only the profile's own play: another's may be a title it doesn't see.
  const plays = !held && !props.owner;
  // Online, as Play does (playHere.ts): the stream while Bosh answers at home, else the download.
  const from = playsFrom({ kept: true, casting: false, reachable: props.inReach, away: props.away });
  const path = props.online && from === "downloaded" ? downloadedPath(k.work) : `/play/${k.work}`;
  const name = named(info, props.owner);
  const [remove, removing] = useEnd(() => props.onRemove(k, info));
  const row = useRef<HTMLLIElement>(null);
  const { canceling } = props;
  const tookFocus = useRef(-PRESSED_TWICE_MS);
  const [took, setTook] = useState(false);
  useLayoutEffect(() => {
    const pressed = canceling.current;
    if (pressed?.id !== k.id) return;
    canceling.current = null;
    if (!lost()) return;
    // Someone who has scrolled since isn't brought back.
    const preventScroll = window.scrollY !== pressed.scrollY;
    row.current?.querySelector<HTMLElement>(":scope > button")?.focus({ preventScroll });
    tookFocus.current = performance.now();
    setTook(true);
  }, [canceling, k.id]);
  // Canceled after all, this row goes too, and hands focus on.
  useFocusNearby(took);
  useEffect(() => {
    if (took) setTook(false);
  }, [took]);
  // The trash can doesn't ask: a second press of × mustn't remove what the first left.
  const press = () => performance.now() - tookFocus.current >= PRESSED_TWICE_MS && remove();
  return (
    <Row
      ref={row}
      info={info}
      shown="on_device"
      locked={held}
      play={plays ? path : null}
      me={props.me}
      owner={props.owner}
      line={`${sizeWords(k.size)} · ${bytesWords(k.bytes)}`}
      end={
        <EndButton
          icon="trash"
          ending={removing}
          label={t("end.removeHere", { title: name })}
          title={t("row.remove")}
          onClick={press}
        />
      }
    />
  );
}

/** Coming to this device: where it is, with × to cancel it. */
function ComingRow(props: {
  seen: Seen;
  devices: AccountDevice[] | undefined;
  here: Here;
  me: { id: string; name: string } | null;
  /** Waiting behind another profile's: its name where it's said, "" where not; null where it isn't. */
  behind: string | null;
  onCancel: (title: string) => Ended;
}) {
  const { t } = useTranslation("downloads");
  const s = props.seen;
  const info = useInfo(s.kept, s.download);
  const w = wordsOf(s, props.devices, props.here.free);
  const line =
    props.behind === null
      ? w.line
      : props.behind
        ? t("line.behindNamed", { name: props.behind })
        : t("line.behindOther");
  const name = named(info, s.owner);
  const [cancel, canceling] = useEnd(() => props.onCancel(name));
  return (
    <Row
      info={info}
      shown={s.shown}
      withShow
      pct={w.pct}
      pctLabel={w.label}
      me={props.me}
      owner={s.owner}
      line={<StateLine shown={s.shown}>{line}</StateLine>}
      end={
        <EndButton
          icon="close"
          ending={canceling}
          label={t("end.cancelHere", { title: name })}
          title={t("row.cancel")}
          onClick={cancel}
        />
      }
    />
  );
}

/** A row's state in its line: a failed one's in `danger`, behind the alert icon. */
function StateLine({ shown, children }: { shown: Seen["shown"]; children: ReactNode }) {
  return <span className={`dl-row-state is-${shown}`}>{shown === "failed" ? <Went>{children}</Went> : children}</span>;
}

/** Coming here, kept in part (offline: where it stopped). */
function KeptComingRow({ kept }: { kept: Kept }) {
  const { t } = useTranslation("downloads");
  const info = useInfo(kept, null);
  const pct = Math.floor((kept.have / Math.max(1, kept.chunks.length)) * 100);
  return (
    <Row
      info={info}
      shown="collecting"
      withShow
      line={<span className="dl-row-state">{t("row.stoppedAt", { pct })}</span>}
    />
  );
}

/**
 * Try again, for a failed row: under way meanwhile, so a second press
 * doesn't ask for one that's gone. Refused, why shows in its line until
 * it's pressed again, or the row changes or is cleared.
 */
function useRetry(download: Download, title: string) {
  const { t } = useTranslation("downloads");
  const client = useQueryClient();
  const [retrying, setRetrying] = useState(false);
  const [refused, setRefused] = useState<{ why: string; of: string } | null>(null);
  // What the row says it is: a refusal of it as it was isn't one of it now.
  const now = `${download.state} ${download.error ?? ""}`;
  const retry = async () => {
    if (retrying) return;
    setRetrying(true);
    setRefused(null);
    // Refused, too: it may be gone, asked for again or cleared elsewhere.
    const listed = () => client.invalidateQueries({ queryKey: ["downloads"] });
    try {
      await askAgain(download);
      await listed();
      announce(t("said.again", { title }));
    } catch (error) {
      const why = (error as Error).message;
      announce(why);
      const refresh = listed();
      if (error instanceof Failure && error.status === 404) {
        // Gone, its row goes with the list, and it's only said; still listed, its title or its device is what's gone.
        await refresh;
        const list = client.getQueryData<{ downloads: Download[] }>(downloadsQuery.queryKey);
        if (!list?.downloads.some((d) => d.id === download.id)) return;
      }
      setRefused({ why, of: now });
    } finally {
      setRetrying(false);
    }
  };
  return { retrying, retry, refused: refused?.of === now ? refused.why : null, forget: () => setRefused(null) };
}

/** Failed for this device: why; Try again (the profile's own), and × to clear it. */
function FailedRow(props: {
  seen: Seen;
  me: { id: string; name: string } | null;
  askable: boolean;
  onClear: (title: string) => Ended;
}) {
  const { t } = useTranslation("downloads");
  const s = props.seen;
  const info = useInfo(s.kept, s.download);
  const w = wordsOf(s, undefined, null);
  const name = named(info, s.owner);
  const { retrying, retry, refused } = useRetry(s.download, name);
  const [clear, clearing] = useEnd(() => props.onClear(name));
  return (
    <Row
      info={info}
      shown="failed"
      withShow
      me={props.me}
      owner={s.owner}
      line={<StateLine shown="failed">{refused ?? w.line}</StateLine>}
      end={
        <>
          {props.askable && (
            <button
              type="button"
              className="dl-small-button is-secondary"
              aria-disabled={retrying || clearing}
              onClick={() => !clearing && void retry()}
            >
              {t("tryAgain")}
            </button>
          )}
          <EndButton
            icon="close"
            busy={retrying}
            ending={clearing}
            label={t("end.clear", { title: name })}
            title={t("row.clear")}
            onClick={clear}
          />
        </>
      }
    />
  );
}

function Section(props: { id: string; title: string; count?: number; className?: string; children: ReactNode }) {
  return (
    <section className={`dl-section ${props.className ?? ""}`} aria-labelledby={`dl-${props.id}-h`}>
      <h2 id={`dl-${props.id}-h`}>
        {props.title}
        {props.count !== undefined && <span className="dl-count">{props.count}</span>}
      </h2>
      {props.children}
    </section>
  );
}

// ---- Storage ----

/**
 * Storage on this device: its name (renamed by one who manages), what
 * Bosh's downloads take against what the browser says is free, split by
 * whose they are (each profile's for one who manages; their own and the
 * rest's for anyone else), removing once watched, and the nudges' switch.
 * Offline the page is one profile's, so it says only what theirs take.
 */
function Storage(props: {
  here: Here;
  online: boolean;
  server: Server;
  me: { id: string; name: string };
  names: Map<string, string>;
}) {
  const { t } = useTranslation("downloads");
  const { here, online, server } = props;
  const client = useQueryClient();
  const answer = usePushAnswer();
  const { prefs, error, change } = usePreferences(online && pushPossible());
  const downloads = prefs.data?.kinds.download_ready;
  const refused = usePushRefusal();
  const blocked = pushBlocked();
  const [renaming, setRenaming] = useState(false);
  const self = server.devices?.find((d) => d.id === deviceId());
  const free = here.free;
  const low = (free !== null && free < 2e9) || here.room.size > 0;
  const storage = useOpened(low);
  const device = self ? longName(self.id, server.devices) : deviceName();
  // Each part's tone: this profile's 0, the others' the steps after it; the others together, the lightest.
  const mine = here.byProfile.get(props.me.id) ?? 0;
  const rest = online ? [...here.byProfile].filter(([id, n]) => id !== props.me.id && n > 0) : [];
  const used = online ? here.used : mine;
  const parts = [{ who: t("split.you"), label: t("split.yoursLabel"), n: mine, tone: 0 }];
  if (server.mayManage)
    rest.forEach(([id, n], i) => {
      const name = props.names.get(id) ?? "";
      parts.push({ who: name, label: name, n, tone: Math.min(2, i + 1) });
    });
  else if (rest.length)
    parts.push({
      who: t("split.others"),
      label: t("split.othersLabel"),
      n: rest.reduce((sum, [, n]) => sum + n, 0),
      tone: 2,
    });
  const split = parts.length > 1;
  const whole = used + (free ?? 0);
  const words = [
    t(online ? "storage.used" : "storage.usedYours", { used: bytesWords(used) }),
    split ? ` (${parts.map((x) => `${x.label} ${bytesWords(x.n)}`).join(", ")})` : "",
    free !== null ? `, ${t("storage.free", { free: bytesWords(free) })}` : "",
  ].join("");
  const watched = async (on: boolean) => {
    if (!self) return;
    try {
      await call(
        api.PATCH("/api/v1/devices/{id}", { params: { path: { id: self.id } }, body: { remove_watched: on } }),
      );
      await client.invalidateQueries({ queryKey: ["downloads", "devices"] });
      announce(on ? t("storage.watchedOn") : t("storage.watchedOff"));
    } catch (error) {
      announce((error as Error).message);
    }
  };
  const refusedWords =
    refused === "full" ? t("storage.refusedFull") : refused === "unknown" ? t("storage.refusedUnknown") : null;
  return (
    <details className="dl-storage" {...storage}>
      <summary>
        <span className="sr-only">{t("storage.title")}</span>
        <strong>
          <bdi>{device}</bdi>
        </strong>
        {free !== null && (
          <span className={cx("dl-free-here", low && "is-low")}>{t("storage.free", { free: bytesWords(free) })}</span>
        )}
      </summary>
      <div className="dl-device">
        {/* Any profile names the browser it's using. */}
        {online && self && (
          <button type="button" className="dl-small-button" onClick={() => setRenaming(true)}>
            {t("device.rename")}
          </button>
        )}
      </div>
      <p className="dl-storage-line">
        <strong>{bytesWords(used)}</strong> {t(online ? "storage.usedBy" : "storage.usedByYours")}
      </p>
      <div className={cx("dl-meter", split && "is-split")} role="img" aria-label={words}>
        {parts
          .filter((x) => x.n > 0 || !split)
          .map((x) => (
            <span
              key={x.label}
              className={`dl-part is-${x.tone}`}
              style={{ width: `${whole > 0 ? Math.max(split ? 1 : 2, (x.n / whole) * 100) : 2}%` }}
            />
          ))}
      </div>
      {split && (
        <ul className="dl-split" aria-hidden="true">
          {parts.map((x) => (
            <li key={x.label}>
              <i className={`dl-key is-${x.tone}`} />
              {x.who} <strong>{bytesWords(x.n)}</strong>
            </li>
          ))}
        </ul>
      )}
      {here.persisted === false && <p className="dl-unkept">{t("storage.unkept")}</p>}
      {online && pushPossible() && (
        <div className="dl-push">
          <Switch
            label={t("storage.notify")}
            checked={answer === "on" && !blocked && !!downloads?.push}
            disabled={blocked || !downloads}
            hint={
              blocked ? t("storage.blocked") : (error?.message ?? prefs.error?.message ?? refusedWords ?? undefined)
            }
            labelClass="text-base"
            onChange={(on) => {
              const apply = () =>
                change("download_ready", "push", on, () => announce(t(on ? "ask.on" : "storage.notifyOff")));
              if (!on || answer === "on") {
                apply();
                return;
              }
              void allowPush().then((now) => {
                if (now === "on") apply();
                else if (now === "refused")
                  announce(t(pushRefusal() === "full" ? "storage.refusedFull" : "storage.refusedUnknown"));
                else if (now === "off") announce(t("storage.notifyOff"));
              });
            }}
          />
        </div>
      )}
      {online && self && server.mayManage && (
        <div className="dl-push">
          <Switch
            label={t("storage.watched")}
            checked={self.remove_watched}
            labelClass="text-base"
            onChange={(on) => void watched(on)}
          />
        </div>
      )}
      {online && self && !server.mayManage && self.remove_watched && (
        <p className="dl-unkept">{t("storage.watchedOn")}</p>
      )}
      {renaming && self && (
        <RenameDevice device={self} devices={server.devices} self onDone={() => setRenaming(false)} />
      )}
    </details>
  );
}

/** Where keeping downloads works in the tab: installed, the browser is less likely to clear them. */
function InstallTip() {
  const { t } = useTranslation("downloads");
  const how = useInstallHow();
  if (!how) return null;
  const title = how === "prompt" ? t("tip.prompt") : how === "android" ? t("tip.android") : t("tip.macSafari");
  return (
    <aside className="dl-tip" aria-labelledby="dl-tip-h">
      <img className="dl-app-icon" src="/brand/app-icon-any-192.png" alt="" width={48} height={48} />
      <div className="dl-tip-body">
        <h2 id="dl-tip-h">{title}</h2>
        <p>{how === "macSafari" ? t("tip.macSafariLine") : t("tip.line")}</p>
        {how === "macSafari" ? (
          <p className="dl-tip-how">
            {t("tip.macSafariHow1")} <b>{t("tip.file")}</b> › <b>{t("tip.addToDock")}</b>.
          </p>
        ) : (
          <Button
            kind="secondary"
            className="self-start"
            onClick={() => void install().then((done) => done && announce(t("tip.installed")))}
          >
            {t("tip.install")}
          </Button>
        )}
      </div>
      <button
        type="button"
        className="dl-x"
        aria-label={t("tip.notNowFor", { title })}
        title={t("tip.notNow")}
        onClick={() => {
          putTipAway();
          announce(t("tip.putAway"));
        }}
      >
        <Icon name="close" />
      </button>
    </aside>
  );
}

// ---- Where this device can't keep downloads ----

function HerePanel({ access, server }: { access: Access; server: Server }) {
  const { t } = useTranslation("downloads");
  const { anyDevice, names } = whereElse(server.devices, server.anyDevice);
  const listed = names.length ? orList(names) : null;
  const where = anyDevice ? t("why.anyDevice") : listed;
  const main = useMainName();
  const send = server.maySend;
  const icon = (name: IconName) => (
    <span className="dl-empty-icon">
      <Icon name={name} />
    </span>
  );
  // It could keep them, but this profile may not download here.
  if (access.keeps === true || (access.why === "homeScreen" && !access.mayHere)) {
    const line = !listed
      ? main
        ? t("here.chooses", { main })
        : t("here.sendAnother")
      : send
        ? t("here.sendTo", { where: listed })
        : t("here.downloadOn", { where: listed });
    return (
      <section className="dl-here is-cant" aria-labelledby="dl-here-h">
        {icon("device")}
        <div className="dl-here-body">
          <h2 id="dl-here-h">{t("here.notOn")}</h2>
          <p>{line}</p>
        </div>
      </section>
    );
  }
  if (access.why === "homeScreen") {
    const device = apple() ?? "iPhone";
    return (
      <section className="dl-here" aria-labelledby="dl-here-h">
        <img className="dl-app-icon" src="/brand/app-icon-any-192.png" alt="" width={48} height={48} />
        <div className="dl-here-body">
          <h2 id="dl-here-h">{t("here.keepOn", { device })}</h2>
          <p>{t("here.safari")}</p>
          <ol className="dl-steps">
            <li>
              <span className="dl-step-n" aria-hidden="true">
                1
              </span>
              <span>
                {t("here.step1a")} <b>{t("here.share")}</b> <Icon name="share" className="dl-glyph" />{" "}
                {t("here.step1b")}
              </span>
            </li>
            <li>
              <span className="dl-step-n" aria-hidden="true">
                2
              </span>
              <span>
                {t("here.step2a")} <b>{t("here.addToHome")}</b> <Icon name="addSquare" className="dl-glyph" />.
              </span>
            </li>
            <li>
              <span className="dl-step-n" aria-hidden="true">
                3
              </span>
              <span>{t("here.step3")}</span>
            </li>
          </ol>
        </div>
      </section>
    );
  }
  if (access.why === "insecure")
    return (
      <section className="dl-here is-cant" aria-labelledby="dl-here-h">
        {icon("browser")}
        <div className="dl-here-body">
          <h2 id="dl-here-h">{t("here.insecure")}</h2>
          <p>
            {t("here.insecureMore")} <OpenAt />
          </p>
        </div>
      </section>
    );
  const tv = access.why === "tv";
  const there = where ?? t("why.anyDevice");
  return (
    <section className="dl-here is-cant" aria-labelledby="dl-here-h">
      {icon(whyIcon(access.why))}
      <div className="dl-here-body">
        <h2 id="dl-here-h">{tv ? t("here.tv") : t("here.browser")}</h2>
        <p>
          {tv
            ? send
              ? t("here.sendTo", { where: there })
              : t("here.instead", { where: there })
            : send
              ? `${t("here.browserLine")} ${t("here.stillSends")}`
              : t("here.browserLine")}
        </p>
      </div>
    </section>
  );
}

// ---- Other devices ----

/** Each device's downloads, the one coming in first. */
const ORDER: Seen["shown"][] = [...STAGE, "on_device", "removing", "failed"];

/**
 * Other devices: the account's, for one who manages; else those this
 * profile may download to, and any holding its downloads. Each one's
 * downloads in every state, as of its last check-in (when Bosh last
 * opened there), then the Jellyfin apps, for one who manages.
 */
function OtherDevices(props: { server: Server; everyone: boolean; access: Access }) {
  const { t } = useTranslation("downloads");
  const { server, everyone } = props;
  const here = useHere();
  const [gone, setGone, fixed] = useGone();
  const [renaming, setRenaming] = useState<AccountDevice | null>(null);
  const [removing, setRemoving] = useState<AccountDevice | null>(null);
  const toHeading = useToHeading(removing !== null);
  // Who chooses devices: the main profile, this one when it's the main profile itself. Removing
  // is online, once the profiles are read.
  const main = useMainName();
  const mainName = main ?? (props.access.me?.profile.main ? props.access.me.profile.name : "");
  const me = { id: props.access.me?.profile.id ?? "", name: props.access.me?.profile.name ?? "" };
  if (server.devices === undefined) return null;
  const mine = server.list ?? [];
  const all: Seen[] = [
    ...mine.map((d) => seen(d, here)),
    ...(everyone
      ? (server.others ?? []).map((o) => seen(o.download, here, { profile: o.profile, name: o.profile_name }))
      : []),
  ];
  const ids = keepers(server.devices).filter(
    (d) =>
      (!props.access.here || d.id !== deviceId()) &&
      (server.mayManage || d.may_download || mine.some((x) => x.device === d.id)),
  );
  const groups = twinsInOrder(ids).map((device) => ({
    device,
    // The one in use in its place, where it seems left behind: said to those who may remove it.
    newer: server.mayManage ? replacedBy(device, server.devices) : null,
    list: all
      .filter((s) => s.download.device === device.id)
      .sort((a, b) => ORDER.indexOf(a.shown) - ORDER.indexOf(b.shown)),
  }));
  const apps = server.mayManage ? server.devices.filter((d) => d.kind === "app") : [];
  const actions = (d: AccountDevice) =>
    server.mayManage && (
      <DeviceMenu
        name={longName(d.id, server.devices)}
        onRename={() => setRenaming(d)}
        onRemove={() => setRemoving(d)}
      />
    );
  return (
    <>
      {!groups.some((g) => g.list.length || g.newer) ? (
        <p className="dl-none">{everyone ? t("other.noneEveryone") : t("other.none")}</p>
      ) : (
        groups.map(({ device, list, newer }) => {
          const live = list.filter((s) => !gone.has(s.download.id)).length;
          return (
            <section key={device.id} className="dl-section dl-dev" aria-labelledby={`dl-dev-${device.id}-h`}>
              <div className="dl-dev-head">
                <h2 id={`dl-dev-${device.id}-h`}>
                  <WithCount text={longName(device.id, server.devices)} count={live > 0 ? live : null} />
                </h2>
                {actions(device)}
              </div>
              <p className="dl-section-line">
                {/* The heading says when already, beside another of its name: once. */}
                {hasTwin(device, server.devices ?? [])
                  ? t("other.asOfShown")
                  : t("other.asOf", { when: ago(device.seen) })}
              </p>
              {newer && (
                <p className="dl-older">
                  <span>{t("other.newer", { name: shortOf(newer), when: ago(newer.seen) })}</span>
                  <button
                    type="button"
                    className="dl-small-button"
                    aria-label={t("device.removeIt", { name: longName(device.id, server.devices) })}
                    onClick={() => setRemoving(device)}
                  >
                    {t("device.remove")}
                  </button>
                </p>
              )}
              {list.length ? (
                <ul className="dl-list">
                  {list.map((s) => (
                    <ElsewhereRow
                      key={s.download.id}
                      seen={s}
                      device={shortName(device.id, server.devices)}
                      canRetry={!s.owner && server.maySend && device.may_download && device.id !== deviceId()}
                      me={everyone ? me : null}
                      gone={gone.get(s.download.id)}
                      onGone={(on, comingTo) => setGone(s.download.id, on, comingTo)}
                      fixed={fixed}
                    />
                  ))}
                </ul>
              ) : (
                <p className="dl-none is-small">{t("other.noDownloads")}</p>
              )}
            </section>
          );
        })
      )}
      {apps.length > 0 && (
        <section className="dl-section dl-dev dl-apps" aria-labelledby="dl-apps-h">
          <div className="dl-dev-head">
            <h2 id="dl-apps-h">
              <WithCount text={t("apps.title")} count={apps.length} />
            </h2>
          </div>
          <p className="dl-section-line">{t("apps.line")}</p>
          <ul className="dl-app-list">
            {apps.map((d) => (
              <li key={d.id}>
                <Icon name={/TV/.test(d.own_name) ? "screen" : "device"} />
                <span className="dl-app-text">
                  <strong>{longName(d.id, server.devices)}</strong>
                  <small>{t("apps.used", { when: ago(d.seen) })}</small>
                </span>
                {actions(d)}
              </li>
            ))}
          </ul>
        </section>
      )}
      {renaming && <RenameDevice device={renaming} devices={server.devices} onDone={() => setRenaming(null)} />}
      {removing && (
        <RemoveDevice
          device={removing}
          server={server}
          me={me.id}
          main={mainName}
          onDone={(removed) => {
            setRemoving(null);
            // Its ⋯ went with it.
            if (removed) toHeading();
          }}
        />
      )}
    </>
  );
}

/**
 * Twins whose names and last openings match are numbered (data.ts's
 * twinNote): in that order, in the places they have among them, so none
 * comes before a device opened since.
 */
function twinsInOrder(devices: AccountDevice[]): AccountDevice[] {
  return devices.map((d) => {
    const same = devices.filter((o) => o.name === d.name && ago(o.seen) === ago(d.seen));
    return [...same].sort((a, b) => (a.id < b.id ? -1 : 1))[same.indexOf(d)]!;
  });
}

/** A heading's text with its count, the count kept on the line of the text's last word. */
function WithCount({ text, count }: { text: string; count: number | null }) {
  if (count === null) return text;
  const cut = text.lastIndexOf(" ") + 1;
  return (
    <>
      {text.slice(0, cut)}
      <span className="dl-nowrap">
        {text.slice(cut)} <span className="dl-count">{count}</span>
      </span>
    </>
  );
}

/** A device's Rename and Remove, behind ⋯ at the end of its heading. */
function DeviceMenu(props: { name: string; onRename: () => void; onRemove: () => void }) {
  const { t } = useTranslation("downloads");
  const [open, setOpen] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  // Focus to ⋯ first, so the dialog the item opens hands it back there as it closes.
  const pick = (then: () => void) => () => {
    setOpen(false);
    trigger.current?.focus();
    then();
  };
  return (
    <span className="dl-dev-acts">
      <MenuButton
        open={open}
        onOpenChange={setOpen}
        trigger={trigger}
        buttonClassName="dl-x dl-dev-more"
        button={<Icon name="more" />}
        buttonLabel={t("device.more", { name: props.name })}
        buttonTitle={t("device.moreShort")}
        label={t("device.more", { name: props.name })}
        title={props.name}
        menuClassName="more-menu dl-dev-menu"
      >
        <button type="button" aria-label={t("device.renameIt", { name: props.name })} onClick={pick(props.onRename)}>
          <Icon name="pencil" />
          <span>{t("device.rename")}</span>
        </button>
        <button
          type="button"
          className="is-danger"
          aria-label={t("device.removeIt", { name: props.name })}
          onClick={pick(props.onRemove)}
        >
          <Icon name="trash" />
          <span>{t("device.remove")}</span>
        </button>
      </MenuButton>
    </span>
  );
}

/** A download on another device: its state, and × or the trash can; removed, Undo. */
function ElsewhereRow(props: {
  canRetry: boolean;
  seen: Seen;
  device: string;
  me: { id: string; name: string } | null;
  gone: Gone | undefined;
  onGone: (on: boolean, comingTo?: Coming | null) => void;
  /** It can't be removed or put back now. */
  fixed: boolean;
}) {
  const { t } = useTranslation("downloads");
  const s = props.seen;
  const info = useInfo(null, s.download);
  const name = named(info, s.owner);
  const under = STAGE.includes(s.shown);
  const { retrying, retry, refused, forget } = useRetry(s.download, name);
  const ends = endsAs(s);
  // Undo takes the place of what was pressed, and that of Undo: focus stays there.
  const row = useRef<HTMLLIElement>(null);
  const pressed = useRef(false);
  useLayoutEffect(() => {
    if (!pressed.current) return;
    pressed.current = false;
    if (lost()) row.current?.querySelector<HTMLElement>(":scope > button:last-of-type")?.focus({ preventScroll: true });
  }, [props.gone]);
  const put = (gone: boolean) => {
    pressed.current = true;
    props.onGone(gone, under ? { title: name, device: props.device } : null);
  };
  // Canceled, but it got there first: it stays, put back before this is seen. Focus is the row's only where it was
  // on Undo. One that failed first is only cleared.
  const canceled = (props.gone?.comingTo ?? null) !== null;
  useLayoutEffect(() => {
    if (!canceled || props.fixed) return;
    if (s.shown === "failed") return props.onGone(true);
    if (s.shown !== "on_device") return;
    pressed.current = row.current?.contains(document.activeElement) ?? false;
    props.onGone(false);
    announce(alreadyThere({ title: name, device: props.device }));
  });
  // Removed elsewhere since, it's no longer this page's to undo. However it ended, it's drawn as one that's
  // going, as it's listed once the page is left: no failure any more.
  if (props.gone && s.shown !== "removing")
    return (
      <Row
        ref={row}
        info={info}
        shown="removing"
        withShow
        gone
        me={props.me}
        owner={s.owner}
        line={
          <StateLine shown="removing">
            {canceled ? t("other.canceled") : ends === "goes" ? t("other.removedThere") : t("other.removed")}
          </StateLine>
        }
        end={
          <button
            type="button"
            className="dl-small-button"
            aria-label={canceled ? t("end.undoCancel", { title: name }) : t("end.undoRemove", { title: name })}
            aria-disabled={props.fixed || undefined}
            onClick={() => {
              if (props.fixed) return;
              put(false);
              announce(t("said.undone", { title: name }));
            }}
          >
            {t("undo")}
          </button>
        }
      />
    );
  const said = () => {
    if (props.fixed) return;
    forget();
    put(true);
    announce(endedWords(ends, name, props.device));
  };
  return (
    <Row
      ref={row}
      info={info}
      shown={s.shown}
      withShow
      pct={s.shown === "converting" || s.shown === "collecting" ? s.pct : null}
      pctLabel={s.shown === "converting" ? t("convertedSoFar") : t("downloadedSoFar")}
      me={props.me}
      owner={s.owner}
      line={<StateLine shown={s.shown}>{refused ?? elsewhereWords(s)}</StateLine>}
      end={
        s.shown === "failed" ? (
          <>
            {props.canRetry && (
              <button
                type="button"
                className="dl-small-button is-secondary"
                aria-label={t("end.againFor", { title: name, device: props.device })}
                aria-disabled={retrying}
                onClick={() => void retry()}
              >
                {t("tryAgain")}
              </button>
            )}
            <EndButton
              icon="close"
              busy={retrying}
              ending={props.fixed}
              label={t("end.clear", { title: name })}
              title={t("row.clear")}
              onClick={said}
            />
          </>
        ) : under ? (
          <EndButton
            icon="close"
            ending={props.fixed}
            label={t("end.cancelFor", { title: name, device: props.device })}
            title={t("row.cancel")}
            onClick={said}
          />
        ) : // One its device is to remove has nothing more to be done with it.
        s.shown === "removing" ? null : (
          <EndButton
            icon="trash"
            ending={props.fixed}
            label={t("end.removeFrom", { title: name, device: props.device })}
            title={t("row.remove")}
            onClick={said}
          />
        )
      }
    />
  );
}

/**
 * Removing a device forgets it and ends its downloads, asked first: they
 * go from it the next time Bosh opens there, and it comes back as a new
 * device then. An app is signed out. Whose downloads end is said, and
 * which profiles download only on chosen devices lose it.
 */
function RemoveDevice(props: {
  device: AccountDevice;
  server: Server;
  me: string;
  /** The account's main profile's name, who chooses devices. */
  main: string;
  onDone: (removed?: boolean) => void;
}) {
  const { t } = useTranslation("downloads");
  const client = useQueryClient();
  const d = props.device;
  const devices = props.server.devices;
  const name = longName(d.id, devices);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<Error | null>(null);
  const count = d.downloads.reduce((sum, n) => sum + n.count, 0);
  const ends = !count
    ? ""
    : d.downloads.length > 1
      ? t("device.endsSplit", { count, whose: whoseCounts(d.downloads, props.me) })
      : d.downloads[0]?.profile === props.me
        ? t("device.ends", { count })
        : t("device.endsAll", { count, whose: whose(d.downloads[0]?.name ?? "") });
  const again = d.kind === "app" ? t("device.appAgain", { name: shortName(d.id, devices) }) : t("device.again");
  // Each profile that downloads only on chosen devices, this one among them, and where it's left.
  const narrowed = props.server.chosen
    .filter((c) => c.devices.includes(d.id))
    .map((c) => {
      const left = c.devices.filter((id) => id !== d.id && devices?.some((x) => x.id === id));
      return left.length
        ? t("device.leftOn", { name: c.name, where: andWords(left.map((id) => shortName(id, devices))) })
        : t("device.leftNowhere", { name: c.name, main: props.main });
    });
  const remove = async () => {
    setBusy(true);
    setProblem(null);
    try {
      await call(api.DELETE("/api/v1/devices/{id}", { params: { path: { id: d.id } } }));
      await client.invalidateQueries({ queryKey: ["downloads"] });
      props.onDone(true);
      announce(t("device.removed", { name }));
    } catch (error) {
      setProblem(error as Error);
      setBusy(false);
    }
  };
  return (
    <AskFirst
      title={t("device.removeTitle", { name })}
      confirm={t("device.removeConfirm")}
      busy={busy ? t("remove.removing") : false}
      error={problem}
      onCancel={() => props.onDone()}
      onConfirm={() => void remove()}
    >
      <p>{[ends, again, ...narrowed].filter(Boolean).join(" ")}</p>
    </AskFirst>
  );
}
