// Record in the live player (DESIGN.md#live-tv, "The live player"):
// Recording on a pill in its top while the program records, and Record
// (the mark) among its controls, with a panel of three rows: This program
// (from now, since what aired is in the buffer only), The series, and
// Options (the rule dialog). Once it records, the panel says when, with
// Recording options (or Change the rule) and Don't record.
import { useQuery } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { PIcon } from "../../player/icons";
import { movedOnFrom } from "../../askedAs";
import { meQuery } from "../../signin/session";
import { useOverPlayer } from "../../player/over";
import { announce, AskFirst, BareButton, Problem } from "../../ui";
import { lost } from "../../focusNearby";
import { asError } from "../../settings/common";
import type { ChannelView, ProgramView } from "../watch";
import { markWords, useRecords, type Recording } from "./data";
import { RecordMark } from "./Mark";
import { RuleDialog, type RuleOpening } from "./RuleDialog";
import { useRecording } from "./useRecording";
import { isAdmin } from "../../api";
import "../guide/guide.css";
import "./recordings.css";

/** Who's signed in, and whether they record: the player has no `me` of its own. */
export function useRecorder() {
  const me = useQuery(meQuery);
  const records = useRecords(!!me.data);
  return {
    profile: me.data?.profile.id ?? "",
    admin: isAdmin(me.data),
    records: records === true && !!me.data,
  };
}

/** "● Recording" on a pill beside the program's title, while it records. */
export function RecordingPill(props: { channel: ChannelView | undefined; program: ProgramView | null }) {
  const { records, profile } = useRecorder();
  if (!props.channel || !props.program || !records) return null;
  return <Pill channel={props.channel} program={props.program} profile={profile} />;
}

function Pill(props: { channel: ChannelView; program: ProgramView; profile: string }) {
  const { t } = useTranslation("live");
  const { mark } = useRecording(props.channel, props.program, true, props.profile);
  if (mark?.state !== "recording") return null;
  return (
    <span className="lv-prec">
      <RecordMark now>{t("rec.recordingNow")}</RecordMark>
    </span>
  );
}

/** Record among the player's controls, and its panel. */
export function PlayerRecord(props: {
  channel: ChannelView | undefined;
  program: ProgramView | null;
  open: boolean;
  onOpen: (open: boolean) => void;
  /** A rule dialog or a question is open over the player. */
  onAsking: (asking: boolean) => void;
}) {
  const who = useRecorder();
  // Here, not in Record: that goes between programs, with the player still there.
  const over = useOverPlayer();
  const [questioned, setQuestioned] = useState(false);
  const { onAsking } = props;
  const asking = over[0] !== null || questioned;
  useEffect(() => {
    onAsking(asking);
    return () => onAsking(false);
  }, [asking, onAsking]);
  if (!props.channel || !props.program || !who.records) return null;
  return (
    <Record {...props} onAsking={setQuestioned} channel={props.channel} program={props.program} who={who} over={over} />
  );
}

function Record(props: {
  channel: ChannelView;
  program: ProgramView;
  open: boolean;
  onOpen: (open: boolean) => void;
  /** A question is open. */
  onAsking: (asking: boolean) => void;
  who: { profile: string; admin: boolean };
  over: ReturnType<typeof useOverPlayer>;
}) {
  const { t } = useTranslation(["live", "player"]);
  const { channel, program } = props;
  const recording = useRecording(channel, program, true, props.who.profile);
  // The rule dialog is drawn over the player, not in it: another device's Play may take the player away.
  const [ruling, setRuling] = props.over;
  const [said, setSaid] = useState("");
  // The recording a Stop question is about: the program on now moves on.
  const [stopping, setStopping] = useState<Recording | null>(null);
  const panel = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  const { onAsking } = props;
  const questioned = !!stopping;
  const asking = ruling !== null || questioned;
  useEffect(() => {
    onAsking(questioned);
    return () => onAsking(false);
  }, [questioned, onAsking]);
  const { mark } = recording;
  const busy = recording.record.isPending || recording.unrecord.isPending;
  const elapsed = Math.floor((Date.now() - program.start) / 60000);
  const label = mark ? markWords(mark) : t("program.record");
  useEffect(() => {
    if (props.open) panel.current?.querySelector<HTMLElement>("button")?.focus();
  }, [props.open, !!mark]);
  // The one in the place of Record or Don't record may be off until all's read again.
  useEffect(() => {
    if (props.open && !busy && lost()) panel.current?.querySelector<HTMLElement>("button")?.focus();
  }, [busy]);
  // Closed with Escape or R, focus goes back to Record, not the page.
  // So it does after a dialog or a question the panel opened.
  const wasShown = useRef(props.open);
  useEffect(() => {
    const shown = props.open || asking;
    if (wasShown.current && !shown && (document.activeElement === document.body || document.activeElement === null))
      button.current?.focus({ preventScroll: true });
    wasShown.current = shown;
  }, [props.open, asking]);
  // A question about a recording that's stopped recording (it ended, or was stopped elsewhere) goes.
  const stillRecording = !!stopping && recording.recordingNow(stopping.id);
  useEffect(() => {
    if (stopping && !stillRecording && !recording.unrecord.isPending) {
      recording.unrecord.reset();
      setStopping(null);
    }
  }, [stopping, stillRecording, recording.unrecord]);
  const close = () => props.onOpen(false);
  const openRule = (opening: RuleOpening) => {
    close();
    setRuling(
      <RuleDialog
        opening={opening}
        me={props.who}
        onClose={() => setRuling(null)}
        onDone={(words) => {
          // Saved as another tab switched profile: what's here is the next one's.
          if (movedOnFrom(props.who.profile)) return;
          setRuling(null);
          announce(words);
        }}
      />,
    );
  };
  return (
    <span className="lv-recwrap">
      <button
        ref={button}
        type="button"
        className={mark ? "p-button lv-recbtn is-on" : "p-button lv-recbtn"}
        aria-label={label}
        title={t("player:ui.withKey", { what: label, key: "R" })}
        aria-expanded={props.open}
        aria-controls="lv-recpanel"
        onClick={() => props.onOpen(!props.open)}
      >
        <PIcon name="record" />
      </button>
      {props.open && (
        <div ref={panel} id="lv-recpanel" className="lv-recpanel" role="group" aria-label={t("program.record")}>
          <h2>{program.title}</h2>
          {mark ? (
            <>
              <p>
                <RecordMark now={mark.state === "recording"}>{markWords(mark)}</RecordMark>
              </p>
              {recording.rule && (
                <button
                  type="button"
                  className="lv-recrow"
                  onClick={() => openRule({ kind: "edit", rule: recording.rule!, channel })}
                >
                  <PIcon name="guide" />
                  <span>{recording.series ? t("program.changeRule") : t("program.options")}</span>
                </button>
              )}
              <BareButton
                className="lv-recrow"
                disabled={busy}
                onClick={() => {
                  if (mark.state !== "recording")
                    recording.unrecord.mutate(undefined, {
                      onSuccess: () => setSaid(t("rec.unrecorded", { title: program.title })),
                    });
                  else {
                    close();
                    recording.unrecord.reset();
                    setStopping(mark);
                  }
                }}
              >
                <PIcon name="close" />
                <span>
                  {mark.state === "recording"
                    ? t("rec.stop")
                    : recording.series
                      ? t("program.skip")
                      : t("program.dontRecord")}
                </span>
              </BareButton>
            </>
          ) : recording.librariesKnown && !recording.library ? (
            <p>{recording.movie ? t("rule.noMovies") : t("rule.noShows")}</p>
          ) : (
            <>
              <BareButton
                className="lv-recrow"
                disabled={busy || !recording.library}
                onClick={() =>
                  recording.record.mutate("program", {
                    onSuccess: (made) => setSaid(t("rule.made", { title: made.title })),
                  })
                }
              >
                <PIcon name="record" />
                <span>
                  {recording.movie ? t("recPanel.thisMovie") : t("recPanel.thisProgram")}
                  <small>
                    {elapsed > 0
                      ? t("recPanel.missed", { count: elapsed })
                      : elapsed === 0
                        ? t("recPanel.fromNow")
                        : t("recPanel.whenOn")}
                  </small>
                </span>
              </BareButton>
              {!recording.movie && (
                <BareButton
                  className="lv-recrow"
                  disabled={busy || !recording.library}
                  onClick={() =>
                    recording.record.mutate("series", {
                      onSuccess: (made) => setSaid(t("rule.madeSeries", { title: made.title })),
                    })
                  }
                >
                  <PIcon name="series" />
                  <span>
                    {t("recPanel.theSeries")}
                    <small>{t("recPanel.theSeriesLine")}</small>
                  </span>
                </BareButton>
              )}
              <BareButton
                className="lv-recrow"
                disabled={busy || !recording.library}
                onClick={() => openRule({ kind: "new", channel, program, record: "program" })}
              >
                <PIcon name="guide" />
                <span>
                  {t("recPanel.options")}
                  <small>{t("recPanel.optionsLine")}</small>
                </span>
              </BareButton>
            </>
          )}
          {recording.record.error != null && <Problem error={asError(recording.record.error)} />}
          {recording.unrecord.error != null && <Problem error={asError(recording.unrecord.error)} />}
        </div>
      )}
      <span className="sr-only" role="status">
        {said}
      </span>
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
    </span>
  );
}
