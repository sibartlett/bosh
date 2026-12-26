// The session card (DESIGN.md#the-session-card): the title's picture on
// night with where it is, then who and on what, how it plays, and the
// copy, and what's next in its queue; at its foot How it plays, which
// opens the player's details for this session, Clear the queue, and Stop….
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { clock, timeOfDay } from "../format";
import { PlaceLine, placeName } from "../places";
import { Face } from "../signin/Face";
import { Icon, type IconName, NamesLine } from "../ui";
import { qualityName } from "../quality";
import { change, entryName, entryNames, episodeCode, queueQuery, upcoming, type Queue } from "../queue/data";
import { QIcon } from "../queue/icons";
import { useSay } from "../settings/common";
import {
  appName,
  copyWords,
  deviceName,
  ioRows,
  qualityWords,
  reasonWords,
  type Session,
  SESSIONS_AGAIN_MS,
} from "./data";
import { mbps, modeWords, playingWords, playsAs } from "../player/playbackWords";

const deviceIcons: Record<Session["device"]["kind"], IconName> = {
  browser: "computer",
  jellyfin: "tv",
  cast: "cast",
  airplay: "cast",
};

/** The title's line under it: the episode, or the year and library. */
function workLine(session: Session): string {
  const { work } = session;
  if (work.show) {
    return [episodeCode(work), work.title !== work.show ? work.title : null].filter(Boolean).join(" · ");
  }
  return [work.year ? String(work.year) : null, work.library].filter(Boolean).join(" · ");
}

export function SessionCard({
  session,
  onStop,
  admin = false,
}: {
  session: Session;
  onStop: () => void;
  admin?: boolean;
}) {
  const { t } = useTranslation(["activity", "player", "common", "queue"]);
  const say = useSay();
  const client = useQueryClient();
  // Its queue (specs/web.md#activity): what's next, and for administrators Clear the queue, which
  // empties what was added by hand. They don't add to or reorder someone's queue.
  const queue = useQuery({ ...queueQuery(session.id), retry: false, refetchInterval: SESSIONS_AGAIN_MS });
  const [clearing, setClearing] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const held: Queue | undefined = queue.data;
  const coming = upcoming(held);
  const added = held?.next.length ?? 0;
  const more = Math.max(0, added - (coming && !coming.fromSource ? 1 : 0));
  const clear = () => {
    setClearing(true);
    setProblem(null);
    change
      .clear(session.id)
      .then(
        (answer) => {
          client.setQueryData(queueQuery(session.id).queryKey, answer);
          say(t("queue:activity.cleared", { name: session.profile.name }));
        },
        (failed: Error) => setProblem(failed.message),
      )
      .finally(() => setClearing(false));
  };
  const [open, setOpen] = useState(false);
  const id = useId();
  const who = session.profile.name;
  const device = deviceName(session);
  const title = session.work.show ?? session.work.title;
  const length = session.duration_ms ?? 0;
  const at = session.position_ms;
  const percent = length > 0 ? Math.min(100, (at / length) * 100) : 0;
  const copy = copyWords(session);
  const rate = session.state === "paused" || session.kbps == null ? null : mbps(session.kbps);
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
          <strong dir="auto">{title}</strong>
          <small>
            <NamesLine text={workLine(session)} names={[session.work.title, session.work.library]} />
          </small>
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
          {atHome(session) != null && <Where session={session} />}
        </div>
        <div className="sess-how">
          <span className="mode-pill">{modeWords(session)}</span>
          <span className="sess-quality">
            {qualityWords(session)}
            {rate && ` · ${t("card.now", { rate })}`}
          </span>
        </div>
        {copy && <p className="sess-copy">{t("card.from", { copy })}</p>}
        {coming && (
          <p className="sess-next">
            <QIcon name="queue" className="q-menu-icon" />
            <span>
              <NamesLine
                text={
                  more > 0
                    ? t("queue:nextMore", { title: entryName(coming.entry, held?.now?.show), count: more })
                    : t("queue:next", { title: entryName(coming.entry, held?.now?.show) })
                }
                names={entryNames(coming.entry)}
              />
            </span>
          </p>
        )}
        {problem && (
          <p className="sess-copy" role="alert">
            {problem}
          </p>
        )}
      </div>
      <div className="sess-foot">
        <button
          type="button"
          className="sess-button"
          aria-expanded={open}
          aria-controls={`${id}-details`}
          onClick={() => setOpen(!open)}
        >
          {t("card.howItPlays")}
          <Icon name="down" className="chev" />
        </button>
        <span className="sess-foot-end">
          {admin && added > 0 && held?.held_by === "server" && (
            <button
              type="button"
              className="sess-button"
              aria-label={t("queue:activity.clearFor", { name: who })}
              aria-disabled={clearing || undefined}
              onClick={() => !clearing && clear()}
            >
              <QIcon name="queue" className="icon q-menu-icon" />
              {t("queue:activity.clear")}
            </button>
          )}
          <button type="button" className="sess-button" onClick={onStop}>
            <Icon name="stop" />
            {t("card.stop")}
          </button>
        </span>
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
        {reasonWords(session.reasons).map((said) => (
          <li key={said}>{said}</li>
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
        <dd>{playingWords(session.quality.playing, qualityName(session.quality.playing), session)}</dd>
        <dt>{t("details.network")}</dt>
        <dd>
          {atHome(session) == null
            ? t("details.unknownNetwork")
            : atHome(session)
              ? t("details.homeNetwork")
              : t("details.awayNetwork")}
          {session.address && (
            <>
              {", "}
              {session.place?.kind === "country" ? (
                <PlaceLine place={session.place} address={session.address} />
              ) : (
                <span className="mono">{session.address}</span>
              )}
            </>
          )}
        </dd>
        <dt>{t("details.device")}</dt>
        <dd>
          <bdi>{device}</bdi>
          {castBy && (
            <>
              {" · "}
              <NamesLine text={t("card.castBy", { name: castBy.name })} names={[castBy.name]} wraps />
            </>
          )}
        </dd>
        <dt>{t("details.started")}</dt>
        <dd>{timeOfDay(new Date(session.started))}</dd>
      </dl>
    </>
  );
}

/**
 * Whether a session is at home: the home's own networks, or a country, as
 * its place says; a private network or no place, as playback counted it.
 */
function atHome(session: Session): boolean | null | undefined {
  if (session.place?.kind === "home") return true;
  if (session.place?.kind === "country") return false;
  return session.home;
}

/**
 * Home, or away: the country's name in its place when the list places the
 * address, cut if it's long, whole in its title and the details' Network
 * row; screen readers hear "Away, United Kingdom".
 */
function Where({ session }: { session: Session }) {
  const { t } = useTranslation("activity");
  if (atHome(session)) {
    return (
      <span className="where is-home">
        <Icon name="home" />
        {t("card.home")}
      </span>
    );
  }
  if (session.place?.kind === "country") {
    const name = placeName(session.place);
    return (
      <span className="where" title={name}>
        <Icon name="pin" />
        <span className="sr-only">{t("card.awayIn")}</span>
        <span className="where-name">{name}</span>
      </span>
    );
  }
  return (
    <span className="where">
      <Icon name="pin" />
      {t("card.away")}
    </span>
  );
}
