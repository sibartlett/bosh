// The cast menu's Now playing, for a channel (DESIGN.md#live-tv, "Casting's
// Now playing"): its logo, the device, "● Live · 7.1 Seven" (a channel has
// no pause), the program with its time left and a thin bar; then Remote,
// where a film's queue line goes, with channel up, channel down and Stop.
// A channel that can't start leaves the device on the one it plays, said
// in a note with the way to who holds the connections; the next press goes on
// past it. A cast that
// stopped keeps a row, saying why, until it's dismissed or plays again.
import { useQuery } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { sendCommand, type Target } from "../remote/socket";
import { Icon, NamesLine } from "../ui";
import { dismissCastStop, DROPPED_WITHIN_MS, stepChannel, type CastChannel, type CastStopped } from "./cast";
import { ChannelLogo } from "./logo";
import { channelQuery, minutesLeft, neighborsQuery, nowAndNext, progressAt } from "./player/data";
import { channelLabel } from "./watch";
import { timeOfDay } from "../format";
import "./castMenu.css";

const round = "tap-room grid size-9 shrink-0 cursor-pointer place-items-center rounded-full bg-well hover:bg-tint";

/** Why a cast stopped, in a few words for the menu's row. */
export function stoppedWhy(
  stopped: CastStopped,
  t: (key: string, options?: Record<string, unknown>) => string,
): string {
  switch (stopped.reason) {
    case "taken_over":
      if (stopped.by_you && stopped.taken_on)
        return t("devices.channel.why.taken_over_you_on", { on: stopped.taken_on });
      return stopped.by_you
        ? t("devices.channel.why.taken_over_you")
        : stopped.by
          ? t("devices.channel.why.taken_over_by", { by: stopped.by })
          : t("devices.channel.why.taken_over");
    case "taken_back":
    case "lost":
    case "recording":
      return t(`devices.channel.why.${stopped.reason}`);
    case "off_air":
    case "not_allowed":
      return t(`devices.channel.why.${stopped.reason}`, { name: stopped.channel.name });
    case "change_failed":
      return stopped.changed_to
        ? t("devices.channel.why.change_failed", { to: stopped.changed_to })
        : t("devices.channel.why.change_failed_unnamed");
    case "stopped":
      return stopped.stopped_by
        ? t("devices.channel.why.stopped", { by: stopped.stopped_by })
        : t("devices.channel.why.other");
    default:
      return t("devices.channel.why.other");
  }
}

export function ChannelNowPlaying(props: { target: Target; onRemote: () => void; say: (text: string) => void }) {
  const { t } = useTranslation("shell");
  const { target } = props;
  const channel = target.state.channel!;
  const label = channelLabel(channel);
  const guide = useQuery({ ...channelQuery(channel.id), retry: false });
  const now = nowAndNext(guide.data?.programs ?? [], Date.now());
  const logo = guide.data?.channel.logo ?? false;
  /** The channel the last press came to, which the device didn't play: another press the same way goes on from it. */
  const [last, setLast] = useState<{ way: "next" | "previous"; to: CastChannel; on: string } | null>(null);
  // Where channel up and down go, said on their buttons.
  const beside = useQuery({
    ...neighborsQuery(channel.id, guide.data?.channel.number ?? channel.number ?? null),
    retry: false,
  }).data;
  const tried = last?.on === channel.id ? last : null;
  const past = useQuery({
    ...neighborsQuery(tried?.to.id ?? channel.id, tried?.to.number ?? null),
    retry: false,
  }).data;
  const up = tried?.way === "next" ? past?.up : beside?.up;
  const down = tried?.way === "previous" ? past?.down : beside?.down;
  const [note, setNote] = useState<{ text: string; who: string | null } | null>(null);
  const left = now.now ? minutesLeft(now.now, Date.now()) : 0;
  const share = now.now ? progressAt(now.now, Date.now()) : 0;
  /** The last press, counted: an answer to one before it is nobody's. */
  const pressed = useRef(0);
  /** A refusal still to be said, once the device is known to play its channel on. */
  const refusal = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(refusal.current), [channel.id]);
  const step = (direction: "next" | "previous") => {
    setNote(null);
    clearTimeout(refusal.current);
    const press = ++pressed.current;
    const from = tried?.way === direction ? tried.to.id : null;
    void stepChannel(target.id, direction, { from }).then((answer) => {
      if (press !== pressed.current) return;
      if (answer.kind === "playing") setLast(null);
      else if ("channel" in answer && answer.channel) setLast({ way: direction, to: answer.channel, on: channel.id });
      switch (answer.kind) {
        case "playing":
          props.say(t("devices.channel.said", { channel: channelLabel(answer.channel), name: target.name }));
          return;
        case "busy":
          setNote({
            text: answer.channel
              ? t("devices.channel.noConnection", {
                  channel: answer.channel.name,
                  name: target.name,
                  was: channel.name,
                })
              : t("devices.channel.noConnectionUnnamed", { name: target.name, was: channel.name }),
            who: answer.channel?.id ?? null,
          });
          return;
        case "offline":
          // Its own channel stopped for that one, whose row says why.
          if (answer.stopped) return;
          setNote({ text: t("devices.channel.offAir", { name: target.name, was: channel.name }), who: null });
          return;
        case "pairing":
        case "failed": {
          const text = t("devices.channel.failed", {
            name: target.name,
            was: channel.name,
            why: answer.kind === "failed" ? answer.message : "",
          });
          // Where the change reached the device, it may have just dropped its channel, whose stop is about to say so.
          if (answer.kind === "failed" && ![503, 410].includes(answer.status)) setNote({ text, who: null });
          else refusal.current = setTimeout(() => setNote({ text, who: null }), DROPPED_WITHIN_MS);
          return;
        }
        case "stopped":
          // Asked for, and Stop says so itself.
          return;
      }
    });
  };
  const stop = () => {
    clearTimeout(refusal.current);
    sendCommand(target.id, { type: "stop" }).then(
      () => props.say(t("devices.channel.saidStopped", { channel: channel.name, name: target.name })),
      (failed: Error) => setNote({ text: failed.message, who: null }),
    );
  };
  const remoteLabel = now.next
    ? t("devices.channel.remoteLabelNext", {
        name: target.name,
        channel: channel.name,
        title: now.next.title,
        time: timeOfDay(now.next.start),
      })
    : t("devices.channel.remoteLabel", { name: target.name });
  return (
    <div className="lv-cast-now mb-2 border-b border-line pb-2">
      <div className="flex items-center gap-2.5 py-1.5 pl-2.5">
        <ChannelLogo
          id={channel.id}
          name={channel.name}
          logo={logo}
          plate={guide.data?.channel.logo_plate}
          className="lv-cast-logo"
        />
        <p className="min-w-0 flex-1">
          <strong className="block truncate font-semibold">{target.name}</strong>
          <small className="block truncate text-xs text-muted">
            <NamesLine
              lead={
                <span className="lv-cast-live">
                  <i aria-hidden="true" />
                  {t("devices.channel.live")}
                </span>
              }
              text={` · ${label}`}
              names={[channel.name]}
            />
          </small>
          {now.now && (
            <small className="block truncate text-xs text-muted">
              <NamesLine
                text={t("devices.channel.left", { title: now.now.title, count: left })}
                names={[now.now.title]}
              />
            </small>
          )}
          {now.now && (
            <span className="lv-cast-prog" aria-hidden="true">
              <i style={{ width: `${share * 100}%` }} />
            </span>
          )}
        </p>
      </div>
      <div className="flex items-center gap-1.5 pl-1">
        <Link
          to={`/live/watch/${channel.id}?on=${target.id}`}
          state={{ name: channel.name, number: channel.number, started: true }}
          aria-label={remoteLabel}
          onClick={props.onRemote}
          className="flex min-h-9 min-w-0 flex-1 cursor-pointer items-center gap-2 rounded-sm px-1.5 py-2 text-sm text-ink-soft hover:bg-well"
        >
          <span className="min-w-0 flex-1 truncate">{t("devices.channel.remote")}</span>
          <Icon name="right" className="size-4 shrink-0 text-muted" />
        </Link>
        <button
          type="button"
          aria-label={
            up
              ? t("devices.channel.upTo", { name: target.name, channel: channelLabel(up) })
              : t("devices.channel.up", { name: target.name })
          }
          title={up ? t("devices.channel.upTitleTo", { channel: channelLabel(up) }) : t("devices.channel.upTitle")}
          onClick={() => step("next")}
          className={round}
        >
          <Icon name="up" className="size-4 stroke-[2.2]" />
        </button>
        <button
          type="button"
          aria-label={
            down
              ? t("devices.channel.downTo", { name: target.name, channel: channelLabel(down) })
              : t("devices.channel.down", { name: target.name })
          }
          title={
            down ? t("devices.channel.downTitleTo", { channel: channelLabel(down) }) : t("devices.channel.downTitle")
          }
          onClick={() => step("previous")}
          className={round}
        >
          <Icon name="down" className="size-4 stroke-[2.2]" />
        </button>
        <button
          type="button"
          aria-label={t("devices.channel.stop", { channel: channel.name, name: target.name })}
          title={t("devices.channel.stopTitle")}
          onClick={stop}
          className={round}
        >
          <Icon name="stop" className="size-4 stroke-[2.2]" />
        </button>
      </div>
      {note && (
        <p className="lv-cast-note" role="status">
          {note.text}{" "}
          {note.who && (
            <Link to={`/live/watch/${note.who}?on=${target.id}`} onClick={props.onRemote} className="lv-cast-why">
              {t("devices.channel.who")}
            </Link>
          )}
        </p>
      )}
    </div>
  );
}

/** A cast that stopped: the device, why, and Dismiss. */
export function StoppedRow(props: { stopped: CastStopped; onDismissed: () => void }) {
  const { t } = useTranslation("shell");
  const { stopped } = props;
  return (
    <div className="lv-cast-now is-stopped mb-2 flex items-center gap-2.5 border-b border-line py-1.5 pb-2 pl-2.5">
      <ChannelLogo id={stopped.channel.id} name={stopped.channel.name} logo={false} className="lv-cast-logo" />
      <p className="min-w-0 flex-1">
        <strong className="block truncate font-semibold">{stopped.device_name}</strong>
        <small className="block text-xs text-caution">
          {t("devices.channel.stopped", { why: stoppedWhy(stopped, t as never) })}
        </small>
      </p>
      <button
        type="button"
        aria-label={t("devices.channel.dismiss", { name: stopped.device_name })}
        title={t("devices.channel.dismissTitle")}
        onClick={() => {
          dismissCastStop(stopped.device);
          props.onDismissed();
        }}
        className={round}
      >
        <Icon name="close" className="size-4 stroke-[2.2]" />
      </button>
    </div>
  );
}
