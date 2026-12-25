// A program's detail (DESIGN.md#live-tv, "A program's detail"): the
// channel's plate, the title, the day, time and length (with how far it is
// while on), the guide's line and summary, and Watch while it's on. For a
// profile that records: Record ("Record this movie" for a film) and Record
// series, then the mark with when it records, Recording options (Change
// the rule, for a series) and Don't record; a link to the work when it's
// in the library, and a note on what the library has.
import { useEffect, useRef, useState } from "react";
import { Trans, useTranslation } from "react-i18next";
import { Link } from "react-router";
import { duration } from "../../format";
import { locale } from "../../i18n";
import { lost } from "../../focusNearby";
import { asError } from "../../settings/common";
import { useRemote } from "../../remote/socket";
import { playingLine } from "../../shell/DeviceMenu";
import { AskFirst, BareButton, Icon, Menu, Problem, Spinner, useModal } from "../../ui";
import { castOf, channelDevices, kindName, watchGoesTo } from "../cast";
import { ChannelLogo } from "../logo";
import { ProgramPicture } from "../picture";
import { minutesLeft, programLine, progressAt, timeSpan } from "../player/data";
import { markWords, type Recording, type Rule } from "../recordings/data";
import { RecordMark } from "../recordings/Mark";
import { useRecording } from "../recordings/useRecording";
import { channelLabel, type ChannelView, type ProgramView } from "../watch";

export function ProgramDialog(props: {
  channel: ChannelView;
  program: ProgramView;
  /** The profile signed in, and whether it records. */
  profile: string;
  records: boolean;
  /**
   * Watches the channel: where Watch goes (a device Play goes to, or the
   * device playing it already), or just this time here or on a device.
   */
  onWatch: (where?: { here: true } | { on: string }) => void;
  /** Change, in Watch's ▾: the dialog closes and the cast menu opens. */
  onChangeWhere?: () => void;
  /** Recording options, or a new rule for the series: the rule dialog. */
  onRule: (rule: Rule | null, kind: "program" | "series" | "movie") => void;
  onClose: () => void;
}) {
  const { t } = useTranslation("live");
  const heading = useRef<HTMLHeadingElement>(null);
  const modal = useModal({ onClose: props.onClose, opened: () => heading.current?.focus({ preventScroll: true }) });
  const { channel, program: p } = props;
  const now = Date.now();
  const on = p.start <= now && now < p.stop;
  const past = p.stop <= now;
  const start = new Date(p.start);
  const today = new Date(now);
  const sameDay = start.toDateString() === today.toDateString();
  const dayWords = on
    ? t("program.onNow")
    : sameDay
      ? past
        ? t("program.earlierToday")
        : t("program.today")
      : start.toLocaleDateString(locale(), { weekday: "long", month: "long", day: "numeric" });
  const line = programLine(p);
  const left = minutesLeft(p, now);
  const share = on ? progressAt(p, now) : 0;
  const recording = useRecording(props.channel, p, props.records && !past, props.profile);
  const [said, setSaid] = useState("");
  // The recording a Stop question is about; it goes when that stops recording.
  const [stopping, setStopping] = useState<Recording | null>(null);
  const stillRecording = !!stopping && recording.recordingNow(stopping.id);
  useEffect(() => {
    if (stopping && !stillRecording && !recording.unrecord.isPending) {
      recording.unrecord.reset();
      setStopping(null);
    }
  }, [stopping, stillRecording, recording.unrecord]);
  const { mark, rule } = recording;
  const busy = recording.record.isPending || recording.unrecord.isPending;
  // Record and Don't record go once they're done: what takes their place has
  // the focus they had, when it can be pressed.
  const first = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (!busy && lost()) first.current?.focus({ preventScroll: true });
  }, [!!mark, !!stopping, busy]);
  const canRecord = props.records && !past && recording.librariesKnown && !!recording.library;
  const record = (kind: "program" | "series") => {
    if (kind === "series") {
      props.onRule(null, "series");
      return;
    }
    recording.record.mutate("program", { onSuccess: (made) => setSaid(t("rule.made", { title: made.title })) });
  };
  const noteWords = (() => {
    switch (recording.note) {
      case "has":
        return t("program.noteHas");
      case "hasEpisode":
        return t("program.noteHasEpisode");
      case "missingEpisode":
        return t("program.noteMissingEpisode");
      case "missingMovie":
        return t("program.noteMissingMovie");
      case "unmatched":
        return t("program.noteUnmatched");
      default:
        return null;
    }
  })();
  const work = recording.work;
  const facts = [
    line,
    `${dayWords}, ${timeSpan(p.start, p.stop)}`,
    duration(p.stop - p.start),
    p.year ? String(p.year) : null,
    p.rating,
  ].filter(Boolean);
  return (
    <dialog {...modal} data-tv="panel" className="lv-dialog" aria-labelledby="lv-dlg-title">
      <div className="lv-dlg-hero">
        <ProgramPicture
          work={p.work}
          movie={p.movie}
          width={640}
          className="lv-dlg-art"
          fallback={
            <span className="lv-dlg-plate">
              <ChannelLogo
                id={channel.id}
                name={channel.name}
                logo={channel.logo}
                plate={channel.logo_plate}
                offline={channel.offline}
                className="lv-dlg-logo"
              />
            </span>
          }
        />
        <button type="button" className="lv-dlg-x" aria-label={t("program.close")} onClick={props.onClose}>
          <Icon name="close" className="lv-icon" />
        </button>
        <div className="lv-dlg-over">
          <p className="lv-dlg-ch">
            <span>{channelLabel(channel)}</span>
          </p>
        </div>
      </div>
      <div className="lv-dlg-body">
        <h2 id="lv-dlg-title" ref={heading} tabIndex={-1}>
          {p.title}
        </h2>
        <p className="lv-dlg-line">
          {facts.join(" · ")}
          {p.new && <span className="lv-tag">{t("guide.newTag")}</span>}
          {p.live && <span className="lv-tag">{t("guide.liveTag")}</span>}
        </p>
        {on && (
          <div className="lv-dlg-progress">
            <progress max={1} value={share} aria-label={t("program.howFar")} />
            <span>{t("guide.left", { count: left })}</span>
          </div>
        )}
        {mark && !past && (
          <p className="lv-dlg-rec">
            <RecordMark now={mark.state === "recording"}>{markWords(mark)}</RecordMark>
            {rule && (rule.kind === "series" || rule.kind === "new") && (
              <span className="lv-dlg-rule">{t("program.byRule", { title: rule.title })}</span>
            )}
          </p>
        )}
        {p.description ? (
          <p className="lv-dlg-summary">{p.description}</p>
        ) : (
          <p className="lv-dlg-summary muted">{past ? t("program.aired") : t("program.noSummary")}</p>
        )}
        {p.categories.length > 0 && <p className="lv-dlg-cats">{p.categories.join(" · ")}</p>}
        {channel.offline && (
          <div className="lv-notice trouble">
            <Icon name="offline" className="lv-icon" />
            <p>
              <strong>{t("program.offline", { name: channel.name })}</strong> {t("program.offlineLine")}
            </p>
          </div>
        )}
        <div className="lv-dlg-actions">
          {on && <WatchButton channel={channel} onWatch={props.onWatch} onChangeWhere={props.onChangeWhere} />}
          {!on && !past && (
            <button type="button" className="lv-btn secondary" onClick={() => props.onWatch()}>
              <Icon name="play" className="lv-icon" />
              {t("program.watchChannel", { name: channel.name })}
            </button>
          )}
          {canRecord && !mark && (
            <>
              <BareButton
                ref={first}
                className={on ? "lv-btn secondary" : "lv-btn primary"}
                disabled={busy}
                onClick={() => record("program")}
              >
                {recording.record.isPending ? <Spinner /> : <Icon name="record" className="lv-icon" />}
                {recording.movie ? t("program.recordMovie") : t("program.record")}
              </BareButton>
              {!recording.movie && (
                <BareButton className="lv-btn secondary" disabled={busy} onClick={() => record("series")}>
                  <Icon name="series" className="lv-icon" />
                  {t("program.recordSeries")}
                </BareButton>
              )}
            </>
          )}
          {props.records && !past && mark && (
            <>
              {rule && (
                <BareButton
                  ref={first}
                  className="lv-btn secondary"
                  disabled={busy}
                  onClick={() => props.onRule(rule, rule.kind === "movie" ? "movie" : "program")}
                >
                  <Icon name="pencil" className="lv-icon" />
                  {recording.series ? t("program.changeRule") : t("program.options")}
                </BareButton>
              )}
              {mark.state === "recording" ? (
                <BareButton
                  ref={rule ? undefined : first}
                  className="lv-btn quiet"
                  disabled={busy}
                  onClick={() => {
                    recording.unrecord.reset();
                    setStopping(mark);
                  }}
                >
                  {t("rec.stop")}
                </BareButton>
              ) : (
                <BareButton
                  ref={rule ? undefined : first}
                  className="lv-btn quiet"
                  disabled={busy}
                  onClick={() =>
                    recording.unrecord.mutate(undefined, {
                      onSuccess: () => setSaid(t("rec.unrecorded", { title: p.title })),
                    })
                  }
                >
                  {recording.unrecord.isPending && <Spinner />}
                  {recording.series ? t("program.skip") : t("program.dontRecord")}
                </BareButton>
              )}
            </>
          )}
          {work?.available && (
            <Link className="lv-btn quiet lv-dlg-work" to={`/works/${work.show?.id ?? work.id}`}>
              <Icon name={work.kind === "movie" ? "movie" : "tv"} className="lv-icon" />
              {t("program.inLibrary", { title: work.show?.title ?? work.title })}
              <Icon name="right" className="lv-icon" />
            </Link>
          )}
        </div>
        {recording.record.error != null && <Problem error={asError(recording.record.error)} />}
        {recording.unrecord.error != null && !stopping && <Problem error={asError(recording.unrecord.error)} />}
        {stopping && (
          <AskFirst
            title={t("rec.stopTitle", { title: stopping.title })}
            confirm={t("rec.stopYes")}
            busy={recording.unrecord.isPending && t("rec.stopping")}
            error={recording.unrecord.error}
            onConfirm={() =>
              recording.unrecord.mutate(stopping, {
                onSuccess: () => {
                  setStopping(null);
                  setSaid(t("rec.stopped", { title: stopping.title }));
                },
              })
            }
            onCancel={() => {
              recording.unrecord.reset();
              setStopping(null);
            }}
          >
            <p>{t("rec.stopLine")}</p>
          </AskFirst>
        )}
        {props.records && !past && recording.librariesKnown && !recording.library && (
          <p className="lv-dlg-note">
            <Icon name="info" className="lv-icon" />
            {recording.movie ? t("rule.noMovies") : t("rule.noShows")}
          </p>
        )}
        {props.records && !past && noteWords && (
          <p className="lv-dlg-note">
            <Icon
              name={recording.note === "has" || recording.note === "hasEpisode" ? "check" : "info"}
              className="lv-icon"
            />
            {noteWords}
          </p>
        )}
        <p className="sr-only" role="status">
          {said}
        </p>
      </div>
    </dialog>
  );
}

/**
 * The dialog's Watch: where Play goes, split as a work's Play is, its ▾
 * holding Just this time (Watch here, Watch on each device) and where Play
 * goes, with Change. A channel already playing on a device for
 * this profile opens its remote instead.
 */
function WatchButton(props: {
  channel: ChannelView;
  onWatch: (where?: { here: true } | { on: string }) => void;
  onChangeWhere?: () => void;
}) {
  const { t } = useTranslation(["live", "shell"]);
  const remote = useRemote();
  const [open, setOpen] = useState(false);
  const more = useRef<HTMLButtonElement>(null);
  const anchor = useRef<HTMLDivElement>(null);
  const [at, setAt] = useState<{ top: number; left: number; up: boolean; room: number } | null>(null);
  const playing = castOf(remote, props.channel.id);
  const to = watchGoesTo(remote);
  if (playing)
    return (
      <button type="button" className="lv-btn primary" onClick={() => props.onWatch()}>
        <Icon name="cast" className="lv-icon" />
        {t("cast.openRemoteOf", { device: playing.name })}
      </button>
    );
  const main = (
    <button type="button" className="lv-btn primary" onClick={() => props.onWatch()}>
      <Icon name={to ? "cast" : "play"} className="lv-icon" />
      {to ? t("cast.watchOn", { device: to.name }) : t("program.watch")}
    </button>
  );
  const devices = channelDevices(remote);
  if (!devices.length && !open) return main;
  return (
    <span className="lv-split relative">
      {main}
      <button
        ref={more}
        type="button"
        className="lv-btn primary lv-split-more"
        aria-label={t("cast.where.more")}
        title={t("cast.where.more")}
        aria-expanded={open}
        onClick={() => {
          const box = more.current?.getBoundingClientRect();
          // Screen coordinates include TV zoom. Fixed offsets use layout pixels.
          const zoom = parseFloat(getComputedStyle(document.documentElement).zoom) || 1;
          // Where the anchor's top left would sit at 0,0: an animated dialog,
          // not the window, may be what a fixed box is placed in.
          const wrapper = anchor.current;
          let origin = { top: 0, left: 0 };
          if (wrapper) {
            const placed = wrapper.getBoundingClientRect();
            origin = {
              top: placed.top / zoom - (parseFloat(wrapper.style.top) || 0),
              left: placed.left / zoom - (parseFloat(wrapper.style.left) || 0),
            };
          }
          // Above the button when the window has no room for it below.
          if (box) {
            const above = box.top / zoom - 8;
            const below = (globalThis.innerHeight - box.bottom) / zoom - 8;
            const up = below < 380 && above > below;
            setAt({
              top: (up ? above : box.bottom / zoom + 8) - origin.top,
              left: box.right / zoom - origin.left,
              up,
              room: Math.max(0, (up ? above : below) - 12),
            });
          }
          setOpen(!open);
        }}
      >
        <Icon name="down" className="lv-icon" />
      </button>
      {/* Placed by the window, under its button: the dialog's scroll would cut it off. */}
      <div
        ref={anchor}
        className="lv-where-at"
        style={at ? ({ top: at.top, left: at.left, "--menu-room": at.room + "px" } as React.CSSProperties) : undefined}
      >
        <Menu
          label={t("cast.where.label")}
          title={t("cast.where.label")}
          open={open}
          onClose={() => setOpen(false)}
          trigger={more}
          className={at?.up ? "more-menu lv-where is-up" : "more-menu lv-where"}
        >
          <p className="menu-head">{t("cast.where.once")}</p>
          <button
            type="button"
            onClick={() => {
              setOpen(false);
              props.onWatch({ here: true });
            }}
          >
            <Icon name="computer" />
            <span>
              {t("cast.where.here")}
              <small>{t("cast.where.hereLine")}</small>
            </span>
          </button>
          {devices.map((device) => {
            const line = playingLine(device);
            return (
              <button
                key={device.id}
                type="button"
                onClick={() => {
                  setOpen(false);
                  props.onWatch({ on: device.id });
                }}
              >
                <Icon name="tv" />
                <span>
                  {t("cast.where.on", { device: device.name })}
                  <small>{line ? t("cast.kindAndLine", { kind: kindName(device), line }) : kindName(device)}</small>
                </span>
              </button>
            );
          })}
          <div className="where-default menu-aside">
            <p>
              <Trans
                t={t}
                i18nKey="cast.where.goesTo"
                values={{ name: to?.name ?? t("cast.thisBrowser") }}
                components={{ strong: <strong /> }}
              />
            </p>
            {props.onChangeWhere && (
              <button
                type="button"
                aria-label={t("cast.where.changeLabel")}
                onClick={() => {
                  setOpen(false);
                  props.onChangeWhere?.();
                }}
              >
                {t("cast.where.change")}
              </button>
            )}
          </div>
        </Menu>
      </div>
    </span>
  );
}
