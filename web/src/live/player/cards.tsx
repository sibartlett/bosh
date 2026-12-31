// Cards over the live player's picture (DESIGN.md#live-tv, "Cards over the
// picture"): no connection free, the channel off the air, the session
// ended by someone else, a channel that can't play. A card's first focus
// is its way on (Choose another channel, Next channel), never Take over:
// one press of a remote's OK mustn't stop someone else's picture.
import { useEffect, useRef, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { andList } from "../../format";
import { t } from "../../i18n";
import { PIcon, type PlayerIconName } from "../../player/icons";
import { NamesLine } from "../../ui";
import { ChannelLogo } from "../logo";
import { channelLabel, type Busy, type Ended } from "../watch";

/** A card about a cast names its device first: "For Kitchen TV", "Was on Kitchen TV". */
export function Card(props: {
  icon: PlayerIconName;
  title: string;
  className?: string;
  pill?: string | null;
  children: ReactNode;
}) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    ref.current?.querySelector<HTMLElement>(".p-card-actions .p-first")?.focus({ preventScroll: true });
  }, []);
  return (
    <div className="p-overlay" role="group" aria-labelledby="lv-card-title">
      <div ref={ref} className={props.className ? `p-card ${props.className}` : "p-card"} role="alert">
        {props.pill && (
          <p className="lv-card-for">
            <PIcon name="cast" />
            {props.pill}
          </p>
        )}
        <PIcon name={props.icon} className="lv-card-icon" />
        <h2 id="lv-card-title">{props.title}</h2>
        {props.children}
      </div>
    </div>
  );
}

/** Who holds a connection, as far as the person may see. */
export function busyWho(busy: Busy): string {
  if (busy.recording) return t("live:busy.recording");
  const named = busy.viewers.filter((v) => v.name);
  const said = (who: string, small: boolean, starting: boolean) => {
    const shown = small ? t("live:busy.small", { who }) : who;
    return starting ? t("live:busy.starting", { who: shown }) : shown;
  };
  if (named.length === 0) {
    const who = busy.people > 1 ? t("live:busy.people", { count: busy.people }) : t("live:busy.someone");
    const starting = busy.viewers.length > 0 && busy.viewers.every((v) => v.starting);
    return said(
      who,
      busy.viewers.some((v) => v.small),
      starting,
    );
  }
  return andList(
    named.map((v) => {
      const where = v.device ? t("live:busy.on", { name: v.name ?? "", device: v.device }) : (v.name ?? "");
      return said(where, v.small, v.starting);
    }),
  );
}

/**
 * No connection free for the channel: each connection in use (the
 * channel it plays, unless it's one the person can't see, and who, as far
 * as they may see), Take over
 * where the rules allow, and what taking over does.
 */
export function BusyCard(props: {
  name: string;
  connections: Busy[];
  onTakeOver: (connection: string) => void;
  onChoose: () => void;
  onRetry: () => void;
  /** For a cast: the device's name, which taking over plays the channel on. */
  device?: string | null;
  pill?: string | null;
}) {
  const { t } = useTranslation("live");
  const providers = [...new Set(props.connections.map((c) => c.provider))];
  const takeable = props.connections.find((c) => c.can_take_over && !c.yours);
  const names = takeable ? takeable.viewers.map((v) => v.name).filter((n): n is string => !!n) : [];
  const target = takeable ?? props.connections.find((c) => c.can_take_over);
  const whose = !takeable ? "Yours" : names.length > 0 ? "Named" : "Someone";
  // A channel still starting has no picture to stop.
  const still = target?.viewers.some((v) => v.starting) ? "Starting" : "";
  return (
    <Card
      icon="alert"
      title={t(props.name ? "busy.title" : "busy.titleUnnamed", { name: props.name })}
      className="lv-noconn"
      pill={props.pill}
    >
      <p>
        {providers.length > 0
          ? props.connections.length === 2
            ? t(props.name ? "busy.lineBoth" : "busy.lineBothUnnamed", {
                name: props.name,
                providers: andList(providers),
              })
            : t(props.name ? "busy.line" : "busy.lineUnnamed", {
                name: props.name,
                providers: andList(providers),
                count: props.connections.length,
              })
          : t(props.name ? "busy.lineNone" : "busy.lineNoneUnnamed", { name: props.name })}
      </p>
      {props.connections.length > 0 && (
        <ul className="lv-conns">
          {props.connections.map((busy) => (
            <li key={busy.connection} className="lv-conn">
              {busy.channel ? (
                <ChannelLogo id={busy.channel.id} name={busy.channel.name} logo className="lv-conn-logo" />
              ) : (
                <span className="live-logo lv-conn-unseen">
                  <PIcon name="tv" />
                </span>
              )}
              <span className="lv-conn-text">
                <strong>{busy.channel ? channelLabel(busy.channel) : t("busy.unseen")}</strong>
                <small>
                  <NamesLine text={busyWho(busy)} names={busy.viewers.flatMap((v) => [v.name, v.device])} wraps />
                  {busy.yours && !busy.recording ? ` · ${t("busy.yours")}` : ""}
                </small>
                {!busy.can_take_over && (
                  <small className="lv-conn-why">
                    {busy.recording ? t("busy.neverRecording") : t("busy.onlyThey")}
                  </small>
                )}
              </span>
              {busy.can_take_over && (
                <button
                  type="button"
                  className="p-quiet lv-take"
                  aria-label={
                    busy.channel
                      ? t("busy.takeOverFrom", { channel: channelLabel(busy.channel) })
                      : t("busy.takeOverUnseen")
                  }
                  onClick={() => props.onTakeOver(busy.connection)}
                >
                  {t("busy.takeOver")}
                </button>
              )}
            </li>
          ))}
        </ul>
      )}
      {props.device ? (
        <p className="lv-noconn-note">
          {target
            ? t(`cast.busyNote${whose}${still}`, { name: props.name, device: props.device, names: andList(names) })
            : t("cast.busyKeeps", { device: props.device })}
        </p>
      ) : (
        target && <p className="lv-noconn-note">{t(`busy.takeNote${whose}${still}`, { names: andList(names) })}</p>
      )}
      <div className="p-card-actions">
        <button type="button" className="p-action p-first" onClick={props.onChoose}>
          <PIcon name="guide" />
          {t("busy.choose")}
        </button>
        <button type="button" className="p-quiet" onClick={props.onRetry}>
          {t("busy.tryAgain")}
        </button>
      </div>
    </Card>
  );
}

/** Every feed of the channel is off the air. */
export function OfflineCard(props: {
  name: string;
  onNext: (() => void) | null;
  onGuide: () => void;
  nextLabel?: string;
  pill?: string | null;
  /** For a cast: what the device does meanwhile. */
  note?: string | null;
}) {
  const { t } = useTranslation("live");
  return (
    <Card
      icon="offline"
      title={t(props.name ? "offline.title" : "offline.titleUnnamed", { name: props.name })}
      pill={props.pill}
    >
      <p>{t("offline.line")}</p>
      {props.note && <p className="lv-noconn-note">{props.note}</p>}
      <div className="p-card-actions">
        {props.onNext && (
          <button type="button" className="p-action p-first" onClick={props.onNext}>
            <PIcon name="chUp" />
            {props.nextLabel ?? t("offline.next")}
          </button>
        )}
        <button type="button" className={props.onNext ? "p-quiet" : "p-action p-first"} onClick={props.onGuide}>
          {t("offline.guide")}
        </button>
      </div>
    </Card>
  );
}

/** The session ended other than by this player: taken over, a recording, stopped, the channel gone. */
export function EndedCard(props: {
  name: string;
  ended: Ended;
  onChoose?: () => void;
  onGuide: () => void;
  pill?: string | null;
}) {
  const { t } = useTranslation("live");
  const { ended } = props;
  let title: string;
  let line: string;
  let icon: PlayerIconName = "swap";
  switch (ended.reason) {
    case "taken_over":
      title = ended.by ? t("ended.takenOver", { by: ended.by }) : t("ended.takenOverSomeone");
      // Which provider ran out, and how many it plays at once, where the server says.
      if (ended.provider && ended.provider_limit)
        line = ended.channel
          ? t("ended.takenOverLimit", { channel: ended.channel, provider: ended.provider, count: ended.provider_limit })
          : t("ended.takenOverLimitNone", { provider: ended.provider, count: ended.provider_limit });
      else line = ended.channel ? t("ended.takenOverLine", { channel: ended.channel }) : t("ended.takenOverLineNone");
      break;
    case "recording":
      title = t("ended.recording");
      line = ended.channel ? t("ended.recordingLine", { channel: ended.channel }) : t("ended.recordingLineNone");
      break;
    case "offline":
      icon = "offline";
      title = t(props.name ? "offline.title" : "offline.titleUnnamed", { name: props.name });
      line = t("offline.line");
      break;
    case "not_allowed":
      icon = "alert";
      title = t(props.name ? "ended.notAllowed" : "ended.notAllowedUnnamed", { name: props.name });
      line = t("ended.notAllowedLine");
      break;
    case "stopped":
      icon = "info";
      title = ended.stopped_by ? t("ended.stopped", { by: ended.stopped_by }) : t("ended.stoppedSomeone");
      line = ended.message ? t("ended.stoppedMessage", { message: ended.message }) : t("ended.stoppedLine");
      break;
    case "replaced":
      icon = "info";
      title = t("ended.replaced");
      line = t("ended.replacedLine");
      break;
    default:
      icon = "info";
      title = t(props.name ? "ended.gone" : "ended.goneUnnamed", { name: props.name });
      line = t("ended.goneLine");
  }
  return (
    <Card icon={icon} title={title} pill={props.pill}>
      <p>{line}</p>
      <div className="p-card-actions">
        {props.onChoose && (
          <button type="button" className="p-action p-first" onClick={props.onChoose}>
            <PIcon name="guide" />
            {t("ended.another")}
          </button>
        )}
        <button type="button" className={props.onChoose ? "p-quiet" : "p-action p-first"} onClick={props.onGuide}>
          {t("offline.guide")}
        </button>
      </div>
    </Card>
  );
}

/** The channel couldn't be played here, in the server's words. */
export function FailedCard(props: {
  name: string;
  message: string;
  onRetry: () => void;
  onGuide: () => void;
  title?: string;
  pill?: string | null;
}) {
  const { t } = useTranslation("live");
  return (
    <Card
      icon="alert"
      title={props.title ?? t(props.name ? "failed.title" : "failed.titleUnnamed", { name: props.name })}
      pill={props.pill}
    >
      <p className="p-card-message">{props.message || t("failed.line")}</p>
      <div className="p-card-actions">
        <button type="button" className="p-action p-first" onClick={props.onRetry}>
          <PIcon name="retry" />
          {t("busy.tryAgain")}
        </button>
        <button type="button" className="p-quiet" onClick={props.onGuide}>
          {t("offline.guide")}
        </button>
      </div>
    </Card>
  );
}
