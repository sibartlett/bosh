// The Downloads page (DESIGN.md#downloads): the storage Bosh uses here,
// what's on this device (films, then each show's seasons), what's coming
// to it, what was asked for other devices, and what expired or failed.
// Opened offline it's the whole app: what's here, what was coming (still),
// and a quiet line that the server can't be reached.
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { api, call, workQuery } from "../api";
import { size as bytesWords } from "../format";
import { announce, EmptyState, Icon, Switch } from "../ui";
import { useAccess } from "./access";
import { DownloadIcon, RemoveAsk, useDownloads } from "./Control";
import { checkIn, readHere, removeHere, useHere, type Here } from "./collector";
import { forHere, nameOf, seen, whyFailed, type Download, type DownloadDevice, type Seen } from "./data";
import { lastHere, shortName } from "./device";
import { ART, expired, playable, readFile, SHOW_ART, type Kept } from "./kept";
import { pushBlocked, pushPossible, refusePush, allowPush, usePushAnswer } from "./push";
import { episodeCode } from "../shows/episodes";
import { wordsOf } from "./words";
import "./downloads.css";

/** The page in the shell, online. */
export function DownloadsPage() {
  const { t } = useTranslation("downloads");
  const access = useAccess();
  useEffect(() => {
    document.title = t("title");
  }, [t]);
  if (access.keeps === null && access.shows) return null;
  if (!access.page) {
    const why = !globalThis.isSecureContext
      ? t("none.insecure")
      : access.me?.profile.downloads !== true
        ? t("none.off", { name: access.me?.profile.name ?? "" })
        : access.why === "tv"
          ? t("none.tv")
          : access.why === "homeScreen"
            ? t("none.homeScreen")
            : t("none.browser");
    return (
      <div className="dl-page">
        <EmptyState icon="device" title={t("title")} level={1} action={<Link to="/">{t("goHome")}</Link>}>
          <p>{why}</p>
        </EmptyState>
      </div>
    );
  }
  return <Downloads online />;
}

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

/** An episode's code ("S5 E1"), from its season and number. */
const codeOf = (show: { season?: number | null; number?: number | null } | null) =>
  show && show.season != null && show.number != null ? episodeCode(show.season, show.number) : null;

/** A row's details from what's kept here, with its picture. */
const keptInfo = (k: Kept, picture: string | null): RowInfo => ({
  title: k.title,
  code: codeOf(k.show),
  show: k.show?.title ?? null,
  poster: !k.show,
  picture,
});

/** A row's details from what's kept here, offline as online. */
function useKeptInfo(k: Kept): RowInfo {
  return keptInfo(k, useKeptPicture(k.id, ART, k.art));
}

/** A row's details from the server, for a download not kept here. */
function useServerInfo(d: Download): RowInfo {
  const work = useQuery({ ...workQuery(d.work), retry: false });
  const show = work.data?.show ?? null;
  const code = codeOf(show);
  const picture = (show ? work.data?.backdrop?.address : work.data?.poster?.address) ?? null;
  return { title: work.data?.title ?? d.title, code, show: show?.title ?? null, poster: !show, picture };
}

const named = (info: RowInfo) => (info.code ? `${info.show} ${info.code}, ${info.title}` : info.title);

function Art({ info, plays }: { info: RowInfo; plays: boolean }) {
  return (
    <span className={`dl-art${info.poster ? "is-poster" : ""}`}>
      {info.picture && <img src={info.picture} alt="" loading="lazy" />}
      {plays && <i className="play-mark" aria-hidden="true" />}
    </span>
  );
}

function Title({ info }: { info: RowInfo }) {
  return <strong>{info.code ? `${info.code} · ${info.title}` : info.title}</strong>;
}

function RemoveButton({ label, info, onClick }: { label: string; info: RowInfo; onClick: () => void }) {
  return (
    <button type="button" className="dl-x" aria-label={`${label}: ${named(info)}`} title={label} onClick={onClick}>
      <Icon name="close" />
    </button>
  );
}

/** Days until `at`, counted up: 1 for anything under a day. */
const daysTo = (at: number) => Math.max(1, Math.ceil((at - Date.now()) / 86_400_000));

/** A download on this device: it plays; × removes it. */
function HereRow(props: { kept: Kept; online: boolean; withShow?: boolean; onRemove: (k: Kept) => void }) {
  const { t } = useTranslation("downloads");
  const k = props.kept;
  const info = useKeptInfo(k);
  const near = k.keepUntil - Date.now() <= 3 * 86_400_000;
  const days = daysTo(k.keepUntil);
  const facts = [props.withShow && info.show ? info.show : null, `${k.size} · ${bytesWords(k.bytes)}`].filter(Boolean);
  return (
    <li className="dl-row is-on_device">
      <Link className="dl-main" to={`/play/${k.work}`} aria-label={t("row.play", { title: named(info) })}>
        <Art info={info} plays />
        <span className="dl-text">
          <Title info={info} />
          <small>
            {facts.join(" · ")}
            {near && (
              <>
                {" · "}
                <span className="dl-expiry">
                  {props.online ? t("row.expires", { count: days }) : t("row.expiresOffline", { count: days })}
                </span>
              </>
            )}
          </small>
        </span>
      </Link>
      <RemoveButton label={t("row.remove")} info={info} onClick={() => props.onRemove(k)} />
    </li>
  );
}

/** Coming here, kept in part (offline: where it stopped). */
function KeptComingRow({ kept }: { kept: Kept }) {
  const { t } = useTranslation("downloads");
  const info = useKeptInfo(kept);
  const pct = Math.floor((kept.have / Math.max(1, kept.chunks.length)) * 100);
  return (
    <li className="dl-row is-collecting">
      <div className="dl-main">
        <Art info={info} plays={false} />
        <span className="dl-text">
          <Title info={info} />
          <small>
            <span className="dl-row-state">{t("row.stoppedAt", { pct })}</span>
          </small>
        </span>
      </div>
    </li>
  );
}

/** A download the server lists: coming here, for another device, or ended. */
function ServerRow(props: {
  seen: Seen;
  devices: DownloadDevice[] | undefined;
  here: Here;
  kind: "coming" | "other" | "ended";
  end: (info: RowInfo) => ReactNode;
}) {
  const { t } = useTranslation("downloads");
  const s = props.seen;
  const d = s.download;
  const kept = s.kept;
  const fromServer = useServerInfo(d);
  const fromKept = useKeptPicture(d.id, ART, !!kept?.art);
  const info = kept ? keptInfo(kept, fromKept) : fromServer;
  const w = wordsOf(s, props.devices, props.here.free);
  let state: string;
  if (props.kind === "ended") state = s.shown === "expired" ? t("row.expired") : whyFailed(d.error);
  else if (props.kind === "coming") state = w.line;
  else {
    // A state that names its device says it alone ("On iPad"); the rest lead with whose it is.
    const device = shortName(nameOf(d.device ?? d.collector ?? null, props.devices));
    if (d.device === null && !d.collector)
      state = s.shown === "waiting" ? t("row.anyWaiting") : t("row.anyState", { state: w.label });
    else if (s.shown === "on_device" || s.shown === "waiting") state = w.label;
    else
      state = t("row.otherState", {
        device,
        state: `${w.label.replace(` ${t("row.forWord")} ${device}`, "")}${w.pct !== null ? ` ${w.pct}%` : ""}`,
      });
  }
  return (
    <li className={`dl-row is-${s.shown}`}>
      <div className="dl-main">
        <Art info={info} plays={false} />
        <span className="dl-text">
          <Title info={info} />
          <small>
            {info.show && props.kind !== "coming" ? `${info.show} · ` : ""}
            <span className={`dl-row-state is-${s.shown}`}>{state}</span>
          </small>
          {props.kind === "coming" && w.pct !== null && (
            <progress className="dl-bar" max={100} value={w.pct} aria-label={w.label} />
          )}
        </span>
      </div>
      {props.end(info)}
    </li>
  );
}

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

/** The page itself: online in the shell, or as the whole app opened offline. */
export function Downloads(props: { online: boolean; back?: boolean; profile?: string }) {
  const { t } = useTranslation("downloads");
  const client = useQueryClient();
  const here = useHere();
  const server = useDownloads(props.online);
  useEffect(() => {
    if (!props.online) void readHere(props.profile);
  }, [props.online, props.profile]);
  const [asking, setAsking] = useState<{ kept: Kept[]; what: string } | null>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  const now = Date.now();
  const onDevice = here.kept.filter((k) => playable(k, now));
  const list = server.list ?? [];
  // Coming here: the server's online; what was coming, still, offline.
  const coming = props.online
    ? list
        .filter((d) => forHere(d))
        .map((d) => seen(d, here))
        .filter((s) => !["on_device", "expired", "failed"].includes(s.shown))
    : [];
  const keptComing = props.online ? [] : here.kept.filter((k) => k.state === "collecting");
  const others = props.online
    ? list
        .filter((d) => !forHere(d))
        .map((d) => seen(d, here))
        .filter((s) => s.shown !== "expired" && s.shown !== "failed")
    : [];
  const endedOnServer = props.online
    ? list
        .filter((d) => forHere(d))
        .map((d) => seen(d, here))
        .filter((s) => s.shown === "expired" || s.shown === "failed")
    : [];
  // Expired here, not yet told to the server (or offline): only removed.
  const keptEnded = here.kept.filter((k) => expired(k, now) && !endedOnServer.some((s) => s.download.id === k.id));
  const removing = (k: Kept) => {
    // One row's × doesn't ask while Bosh is reachable; offline it does.
    if (props.online) {
      void removeHere(k, true).then(() => {
        void client.invalidateQueries({ queryKey: ["downloads"] });
        announce(t("said.removed", { title: k.title }));
      });
    } else setAsking({ kept: [k], what: codeOf(k.show) ?? k.title });
  };
  const cancel = (d: Download, said: string) =>
    void call(api.DELETE("/api/v1/conversions/{id}", { params: { path: { id: d.id } } })).then(
      () => {
        void client.invalidateQueries({ queryKey: ["downloads"] });
        announce(said);
      },
      (error: Error) => announce(error.message),
    );
  const again = (d: Download) =>
    void call(
      api.POST("/api/v1/conversions", {
        body: { works: [d.work], size: d.size, device: d.device ?? "any", subtitles: [] },
      }),
    )
      .then(() => call(api.DELETE("/api/v1/conversions/{id}", { params: { path: { id: d.id } } })))
      .then(
        () => {
          void client.invalidateQueries({ queryKey: ["downloads"] });
          void checkIn();
          announce(t("said.again", { title: d.title }));
        },
        (error: Error) => announce(error.message),
      );
  const nothing =
    here.read &&
    !onDevice.length &&
    !coming.length &&
    !keptComing.length &&
    !others.length &&
    !endedOnServer.length &&
    !keptEnded.length;
  const groups = groupsOf(onDevice);
  const last = lastHere();
  const owner = last?.owner ?? null;
  return (
    <div className="dl-page">
      <div className="dl-head">
        <h1 ref={heading} tabIndex={-1}>
          {t("title")}
        </h1>
      </div>
      {!props.online && (
        <p className={`dl-offline-line${props.back ? "is-back" : ""}`} role="status">
          <Icon name={props.back ? "online" : "offline"} />
          {props.back ? (
            <>
              {owner ? t("offline.backOwner", { owner }) : t("offline.back")} <a href="/">{t("goHome")}</a>
            </>
          ) : owner ? (
            t("offline.unreachedOwner", { owner })
          ) : (
            t("offline.unreached")
          )}
        </p>
      )}
      <Storage here={here} online={props.online} />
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
          {groups.map((g) =>
            g.show ? (
              <div className="dl-show" key={g.key}>
                <ShowHead
                  group={g}
                  onRemove={() =>
                    setAsking({ kept: g.items, what: t("remove.season", { number: g.show?.season ?? 0 }) })
                  }
                />
                <ul className="dl-list">
                  {g.items.map((k) => (
                    <HereRow key={k.id} kept={k} online={props.online} onRemove={removing} />
                  ))}
                </ul>
              </div>
            ) : (
              <ul className="dl-list" key={g.key}>
                {g.items.map((k) => (
                  <HereRow key={k.id} kept={k} online={props.online} onRemove={removing} />
                ))}
              </ul>
            ),
          )}
        </Section>
      )}
      {(coming.length > 0 || keptComing.length > 0) && (
        <Section id="coming" title={t("section.coming")} count={coming.length + keptComing.length}>
          {!props.online && <p className="dl-section-line">{t("offline.goesOn")}</p>}
          <ul className="dl-list">
            {coming.map((s) => (
              <ServerRow
                key={s.download.id}
                seen={s}
                devices={server.devices}
                here={here}
                kind="coming"
                end={(info) => (
                  <RemoveButton
                    label={t("row.cancel")}
                    info={info}
                    onClick={() => cancel(s.download, t("said.canceled", { title: info.title }))}
                  />
                )}
              />
            ))}
            {keptComing.map((k) => (
              <KeptComingRow key={k.id} kept={k} />
            ))}
          </ul>
        </Section>
      )}
      {others.length > 0 && (
        <Section id="others" title={t("section.others")} count={others.length}>
          <ul className="dl-list">
            {others.map((s) => (
              <ServerRow
                key={s.download.id}
                seen={s}
                devices={server.devices}
                here={here}
                kind="other"
                end={(info) => (
                  <RemoveButton
                    label={s.shown === "on_device" ? t("row.remove") : t("row.cancel")}
                    info={info}
                    onClick={() =>
                      cancel(
                        s.download,
                        s.shown === "on_device"
                          ? t("said.removedFrom", {
                              title: info.title,
                              device: shortName(
                                nameOf(s.download.device ?? s.download.collector ?? null, server.devices),
                              ),
                            })
                          : t("said.canceled", { title: info.title }),
                      )
                    }
                  />
                )}
              />
            ))}
          </ul>
        </Section>
      )}
      {(endedOnServer.length > 0 || keptEnded.length > 0) && (
        <Section id="ended" title={t("section.ended")}>
          <ul className="dl-list">
            {endedOnServer.map((s) => (
              <ServerRow
                key={s.download.id}
                seen={s}
                devices={server.devices}
                here={here}
                kind="ended"
                end={(info) => (
                  <>
                    <button type="button" className="dl-small-button is-secondary" onClick={() => again(s.download)}>
                      {s.shown === "expired" ? t("downloadAgain") : t("tryAgain")}
                    </button>
                    <RemoveButton
                      label={t("row.remove")}
                      info={info}
                      onClick={() => cancel(s.download, t("said.removed", { title: info.title }))}
                    />
                  </>
                )}
              />
            ))}
            {keptEnded.map((k) => (
              <ExpiredRow key={k.id} kept={k} onRemove={() => removing(k)} />
            ))}
          </ul>
        </Section>
      )}
      {onDevice.length > 1 && (
        <p className="dl-foot">
          <button
            type="button"
            className="dl-remove-all"
            onClick={() => setAsking({ kept: onDevice, what: t("remove.all", { count: onDevice.length }) })}
          >
            {t("removeAll")}
          </button>
        </p>
      )}
      {asking && (
        <RemoveAsk
          kept={asking.kept}
          what={asking.what}
          reachable={props.online}
          onDone={(said) => {
            setAsking(null);
            if (said) announce(said);
            heading.current?.focus({ preventScroll: true });
          }}
        />
      )}
    </div>
  );
}

/** Expired here: it can't play, and goes once Bosh is reached, or now if removed. */
function ExpiredRow({ kept, onRemove }: { kept: Kept; onRemove: () => void }) {
  const { t } = useTranslation("downloads");
  const info = useKeptInfo(kept);
  return (
    <li className="dl-row is-expired">
      <div className="dl-main">
        <Art info={info} plays={false} />
        <span className="dl-text">
          <Title info={info} />
          <small>
            {info.show ? `${info.show} · ` : ""}
            <span className="dl-row-state is-expired">{t("row.expired")}</span>
          </small>
        </span>
      </div>
      <RemoveButton label={t("row.remove")} info={info} onClick={onRemove} />
    </li>
  );
}

function Section(props: { id: string; title: string; count?: number; children: ReactNode }) {
  return (
    <section className="dl-section" aria-labelledby={`dl-${props.id}-h`}>
      <h2 id={`dl-${props.id}-h`}>
        {props.title}
        {props.count !== undefined && <span className="dl-count">{props.count}</span>}
      </h2>
      {props.children}
    </section>
  );
}

/** Storage: Bosh's part against what the browser says is free, and the nudges' switch. */
function Storage({ here, online }: { here: Here; online: boolean }) {
  const { t } = useTranslation("downloads");
  const answer = usePushAnswer();
  const blocked = pushBlocked();
  const used = here.used;
  const free = here.free;
  const low = free !== null && (free < 2e9 || here.room.size > 0);
  const share = free !== null && used + free > 0 ? Math.max(2, (used / (used + free)) * 100) : 2;
  const words =
    free !== null
      ? t("storage.label", { used: bytesWords(used), free: bytesWords(free) })
      : t("storage.used", { used: bytesWords(used) });
  return (
    <section className="dl-storage" aria-labelledby="dl-storage-h">
      <h2 id="dl-storage-h" className="sr-only">
        {t("storage.title")}
      </h2>
      <p className="dl-storage-line">
        <strong>{bytesWords(used)}</strong> {t("storage.usedBy")}
        {free !== null && (
          <>
            <span aria-hidden="true"> · </span>
            <span className={`dl-free-here${low ? "is-low" : ""}`}>
              {t("storage.free", { free: bytesWords(free) })}
            </span>
          </>
        )}
      </p>
      <div className="dl-meter" role="img" aria-label={words}>
        <span style={{ width: `${share}%` }} />
      </div>
      {here.persisted === false && <p className="dl-unkept">{t("storage.unkept")}</p>}
      {online && pushPossible() && (
        <div className="dl-push">
          <Switch
            label={t("storage.notify")}
            checked={answer === "on" && !blocked}
            disabled={blocked}
            hint={blocked ? t("storage.blocked") : undefined}
            labelClass="text-base"
            onChange={(on) => {
              void (on ? allowPush() : refusePush()).then(() => announce(on ? t("ask.on") : t("storage.notifyOff")));
            }}
          />
        </div>
      )}
    </section>
  );
}

/** The navigation's entry, and the phones' bar's: only where the page is. */
export function useDownloadsEntry(): boolean {
  return useAccess().page;
}

export { DownloadIcon };
