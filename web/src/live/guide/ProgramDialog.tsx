// A program's detail (DESIGN.md#live-tv, "A program's detail"): the
// channel's plate, the title, the day, time and length (with how far it is
// while on), the guide's line and summary, and Watch while it's on. For a
// profile that records: Record ("Record this movie" for a film) and Record
// series, then the mark with when it records, Recording options (Change
// the rule, for a series) and Don't record; a link to the work when it's
// in the library, and a note on what the library has.
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { duration } from "../../format";
import { locale } from "../../i18n";
import { AskFirst, asError } from "../../settings/common";
import { Icon, Problem, Spinner } from "../../ui";
import { ChannelLogo } from "../logo";
import { programLine, timeSpan } from "../player/data";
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
  onWatch: () => void;
  /** Recording options, or a new rule for the series: the rule dialog. */
  onRule: (rule: Rule | null, kind: "program" | "series" | "movie") => void;
  onClose: () => void;
}) {
  const { t } = useTranslation("live");
  const dialog = useRef<HTMLDialogElement>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    const element = dialog.current;
    if (!element) return;
    if (typeof element.showModal === "function") element.showModal();
    else element.setAttribute("open", "");
    heading.current?.focus({ preventScroll: true });
    return () => {
      if (typeof element.close === "function" && element.open) element.close();
    };
  }, []);
  const { channel, program: p } = props;
  const now = Date.now();
  const on = p.start <= now && now < p.stop;
  const past = p.stop <= now;
  const start = new Date(p.start);
  const today = new Date(now);
  const sameDay = start.toDateString() === today.toDateString();
  const dayWords = on ? t("program.onNow") : sameDay ? (past ? t("program.earlierToday") : t("program.today")) : start.toLocaleDateString(locale(), { weekday: "long", month: "long", day: "numeric" });
  const line = programLine(p);
  const left = Math.max(1, Math.round((p.stop - now) / 60_000));
  const share = on ? (now - p.start) / (p.stop - p.start) : 0;
  const recording = useRecording(props.channel, p, props.records && !past, props.profile);
  const [said, setSaid] = useState("");
  // The recording a Stop question is about; it goes when that stops recording.
  const [stopping, setStopping] = useState<Recording | null>(null);
  const stillRecording = !!stopping && recording.mark?.id === stopping.id && recording.mark.state === "recording";
  useEffect(() => {
    if (stopping && !stillRecording && !recording.unrecord.isPending) setStopping(null);
  }, [stopping, stillRecording, recording.unrecord.isPending]);
  const { mark, rule } = recording;
  const busy = recording.record.isPending || recording.unrecord.isPending;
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
  const facts = [line, `${dayWords}, ${timeSpan(p.start, p.stop)}`, duration(p.stop - p.start), p.year ? String(p.year) : null, p.rating].filter(Boolean);
  return (
    <dialog
      ref={dialog}
      className="lv-dialog"
      aria-labelledby="lv-dlg-title"
      onCancel={(event) => {
        event.preventDefault();
        props.onClose();
      }}
      onClick={(event) => {
        if (event.target === dialog.current) props.onClose();
      }}
    >
      <div className="lv-dlg-hero">
        <span className="lv-dlg-plate">
          <ChannelLogo id={channel.id} name={channel.name} logo={channel.logo} offline={channel.offline} className="lv-dlg-logo" />
        </span>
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
            {rule && (rule.kind === "series" || rule.kind === "new") && <span className="lv-dlg-rule">{t("program.byRule", { title: rule.title })}</span>}
          </p>
        )}
        {p.description ? <p className="lv-dlg-summary">{p.description}</p> : <p className="lv-dlg-summary muted">{past ? t("program.aired") : t("program.noSummary")}</p>}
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
          {on && (
            <button type="button" className="lv-btn primary" onClick={props.onWatch}>
              <Icon name="play" className="lv-icon" />
              {t("program.watch")}
            </button>
          )}
          {!on && !past && (
            <button type="button" className="lv-btn secondary" onClick={props.onWatch}>
              <Icon name="play" className="lv-icon" />
              {t("program.watchChannel", { name: channel.name })}
            </button>
          )}
          {canRecord && !mark && (
            <>
              <button type="button" className={on ? "lv-btn secondary" : "lv-btn primary"} disabled={busy} onClick={() => record("program")}>
                {recording.record.isPending ? <Spinner /> : <Icon name="record" className="lv-icon" />}
                {recording.movie ? t("program.recordMovie") : t("program.record")}
              </button>
              {!recording.movie && (
                <button type="button" className="lv-btn secondary" disabled={busy} onClick={() => record("series")}>
                  <Icon name="series" className="lv-icon" />
                  {t("program.recordSeries")}
                </button>
              )}
            </>
          )}
          {props.records && !past && mark && (
            <>
              {rule && (
                <button type="button" className="lv-btn secondary" disabled={busy} onClick={() => props.onRule(rule, rule.kind === "movie" ? "movie" : "program")}>
                  <Icon name="pencil" className="lv-icon" />
                  {recording.series ? t("program.changeRule") : t("program.options")}
                </button>
              )}
              {mark.state === "recording" ? (
                <button
                  type="button"
                  className="lv-btn quiet"
                  disabled={busy}
                  onClick={() => {
                    recording.unrecord.reset();
                    setStopping(mark);
                  }}
                >
                  {t("rec.stop")}
                </button>
              ) : (
                <button
                  type="button"
                  className="lv-btn quiet"
                  disabled={busy}
                  onClick={() => recording.unrecord.mutate(undefined, { onSuccess: () => setSaid(t("rec.unrecorded", { title: p.title })) })}
                >
                  {recording.unrecord.isPending && <Spinner />}
                  {recording.series ? t("program.skip") : t("program.dontRecord")}
                </button>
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
            <Icon name={recording.note === "has" || recording.note === "hasEpisode" ? "check" : "info"} className="lv-icon" />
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
