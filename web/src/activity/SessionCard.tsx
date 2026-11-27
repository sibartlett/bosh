// The session card (DESIGN.md#the-session-card): the title's picture on
// night with where it is, then who and on what, how it plays, and the
// copy; at its foot How it plays, which opens the player's details for
// this session, and Stop….
import { useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { clock } from "../format";
import { Face } from "../signin/Face";
import { Icon, type IconName } from "../ui";
import { qualityName } from "../quality";
import {
  appName,
  copyWords,
  deviceName,
  ioRows,
  mbpsOf,
  modeWords,
  playsAs,
  qualityWords,
  reasonWords,
  timeOf,
  type Session,
} from "./data";

const deviceIcons: Record<Session["device"]["kind"], IconName> = {
  browser: "computer",
  jellyfin: "tv",
  cast: "cast",
  airplay: "cast",
};

/** The title's line under it: the episode, or the year and library. */
function workLine(session: Session, t: (key: "card.episode", values: Record<string, unknown>) => string): string {
  const { work } = session;
  if (work.show) {
    const episode = work.season != null && work.episode != null ? t("card.episode", { season: work.season, episode: work.episode }) : null;
    return [episode, work.title !== work.show ? work.title : null].filter(Boolean).join(" · ");
  }
  return [work.year ? String(work.year) : null, work.library].filter(Boolean).join(" · ");
}

export function SessionCard({ session, onStop }: { session: Session; onStop: () => void }) {
  const { t } = useTranslation(["activity", "player", "common"]);
  const [open, setOpen] = useState(false);
  const id = useId();
  const who = session.profile.name;
  const device = deviceName(session);
  const title = session.work.show ?? session.work.title;
  const length = session.duration_ms ?? 0;
  const at = session.position_ms;
  const percent = length > 0 ? Math.min(100, (at / length) * 100) : 0;
  const copy = copyWords(session);
  const rate = session.state === "paused" || session.kbps == null ? null : t("common:quality.mbps", { mbps: mbpsOf(session.kbps) });
  return (
    <li id={`sess-${session.id}`} className="sess" aria-label={t("card.label", { title, name: who, device })}>
      <div className="sess-art">
        {session.work.picture && <img src={session.work.picture} alt="" loading="lazy" />}
        {session.state !== "playing" && (
          <span className="sess-state">
            <Icon name={session.state === "paused" ? "pause" : "clock"} />
            {session.state === "paused" ? t("card.paused") : t("card.buffering")}
          </span>
        )}
        <div className="sess-title">
          <strong>
            <bdi>{title}</bdi>
          </strong>
          <small>{workLine(session, t)}</small>
        </div>
        {length > 0 && (
          <>
            <span className="sess-time" aria-hidden="true">
              {clock(at)} / {clock(length)}
            </span>
            <div
              className="sess-progress"
              role="progressbar"
              aria-label={t("card.where", { title, name: who })}
              aria-valuemin={0}
              aria-valuemax={Math.round(length / 1000)}
              aria-valuenow={Math.round(at / 1000)}
              aria-valuetext={t("card.of", { at: clock(at), length: clock(length) })}
            >
              <span style={{ width: `${percent}%` }} />
            </div>
          </>
        )}
      </div>
      <div className="sess-body">
        <div className="sess-who">
          <Face id={session.profile.id} name={who} picture={session.profile.picture} className="size-7 text-sm" />
          <span className="sess-who-text">
            <strong>
              <bdi>{who}</bdi>
            </strong>
            <small>
              <Icon name={deviceIcons[session.device.kind]} />
              <bdi>{device}</bdi> · <bdi>{appName(session)}</bdi>
            </small>
          </span>
          {session.home != null && (
            <span className={session.home ? "where is-home" : "where"}>
              <Icon name={session.home ? "home" : "pin"} />
              {session.home ? t("card.home") : t("card.away")}
            </span>
          )}
        </div>
        <div className="sess-how">
          <span className="mode-pill">{modeWords(session)}</span>
          <span className="sess-quality">
            {qualityWords(session)}
            {rate && ` · ${t("card.now", { rate })}`}
          </span>
        </div>
        {copy && <p className="sess-copy">{t("card.from", { copy })}</p>}
      </div>
      <div className="sess-foot">
        <button type="button" className="sess-button" aria-expanded={open} aria-controls={`${id}-details`} onClick={() => setOpen(!open)}>
          {t("card.howItPlays")}
          <Icon name="down" className="chev" />
        </button>
        <button type="button" className="sess-button" onClick={onStop}>
          <Icon name="stop" />
          {t("card.stop")}
        </button>
      </div>
      <div className="sess-details" id={`${id}-details`} hidden={!open}>
        {open && <HowItPlays session={session} device={device} />}
      </div>
    </li>
  );
}

/** The player's How it plays, for a session on another device: why, In and Out, then the quality and the way here. */
function HowItPlays({ session, device }: { session: Session; device: string }) {
  const { t } = useTranslation(["activity", "player"]);
  const as = playsAs(session);
  const methodKey = as === "transcode" && session.output?.audio && !session.output.audio.copied ? "transcodeAudio" : as;
  const castBy = session.device.cast_by;
  return (
    <>
      <h3>{t("details.why")}</h3>
      <ul>
        <li>{t(`player:details.methods.${methodKey}`)}</li>
        {session.reasons.map((reason) => (
          <li key={reason}>{reasonWords(reason)}</li>
        ))}
      </ul>
      <h3>{t("player:details.inAndOut")}</h3>
      <table className="io">
        <thead>
          <tr>
            <th scope="col">
              <span className="sr-only">{t("player:details.stream")}</span>
            </th>
            <th scope="col">{t("player:details.in")}</th>
            <th scope="col">{t("player:details.out")}</th>
          </tr>
        </thead>
        <tbody>
          {ioRows(session).map(([name, into, out]) => (
            <tr key={name}>
              <th scope="row">{name}</th>
              <td>{into}</td>
              <td>{out}</td>
            </tr>
          ))}
        </tbody>
      </table>
      <h3>{t("details.qualityAndWay")}</h3>
      <dl className="sess-facts">
        <dt>{t("player:details.chosen")}</dt>
        <dd>{qualityName(session.quality.chosen)}</dd>
        <dt>{t("player:details.playing")}</dt>
        <dd>{qualityName(session.quality.playing)}</dd>
        <dt>{t("details.network")}</dt>
        <dd>
          {session.home == null ? t("details.unknownNetwork") : session.home ? t("details.homeNetwork") : t("details.awayNetwork")}
          {session.address && (
            <>
              , <span className="mono">{session.address}</span>
            </>
          )}
        </dd>
        <dt>{t("details.device")}</dt>
        <dd>
          <bdi>{device}</bdi>
          {castBy && (
            <>
              {" · "}
              {t("card.castBy", { name: castBy.name })}
            </>
          )}
        </dd>
        <dt>{t("details.started")}</dt>
        <dd>{timeOf(new Date(session.started))}</dd>
      </dl>
    </>
  );
}
