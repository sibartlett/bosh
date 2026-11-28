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
import { meQuery } from "../../signin/session";
import { Problem } from "../../ui";
import { AskFirst, asError } from "../../settings/common";
import type { ChannelView, ProgramView } from "../watch";
import { markWords, useNames, useRecords } from "./data";
import { RecordMark } from "./Mark";
import { RuleDialog, type RuleOpening } from "./RuleDialog";
import { useRecording } from "./useRecording";
import "./recordings.css";

/** Who's signed in, and whether they record: the player has no `me` of its own. */
export function useRecorder() {
  const me = useQuery(meQuery);
  const records = useRecords(!!me.data);
  return { profile: me.data?.profile.id ?? "", admin: !!me.data && me.data.profile.role !== "member", records: records === true && !!me.data };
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
  if (!props.channel || !props.program || !who.records) return null;
  return <Record {...props} channel={props.channel} program={props.program} who={who} />;
}

function Record(props: {
  channel: ChannelView;
  program: ProgramView;
  open: boolean;
  onOpen: (open: boolean) => void;
  onAsking: (asking: boolean) => void;
  who: { profile: string; admin: boolean };
}) {
  const { t } = useTranslation(["live", "player"]);
  const { channel, program } = props;
  const recording = useRecording(channel, program, true, props.who.profile);
  const names = useNames(props.who.admin);
  const [rule, setRule] = useState<RuleOpening | null>(null);
  const [said, setSaid] = useState("");
  const [stopping, setStopping] = useState(false);
  const panel = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  const { onAsking } = props;
  const asking = !!rule || stopping;
  useEffect(() => {
    onAsking(asking);
  }, [asking, onAsking]);
  useEffect(() => () => onAsking(false), [onAsking]);
  const { mark } = recording;
  const busy = recording.record.isPending || recording.unrecord.isPending;
  const label = mark ? markWords(mark) : t("program.record");
  useEffect(() => {
    if (props.open) panel.current?.querySelector<HTMLElement>("button")?.focus();
  }, [props.open, !!mark]);
  // Closed with Escape or R, focus goes back to Record, not the page.
  const wasOpen = useRef(props.open);
  useEffect(() => {
    if (wasOpen.current && !props.open && !asking && panel.current === null && document.activeElement === document.body) button.current?.focus({ preventScroll: true });
    wasOpen.current = props.open;
  }, [props.open, asking]);
  const close = () => props.onOpen(false);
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
          <h3>{program.title}</h3>
          {mark ? (
            <>
              <p>
                <RecordMark now={mark.state === "recording"}>{markWords(mark)}</RecordMark>
              </p>
              {recording.rule && (
                <button
                  type="button"
                  className="lv-recrow"
                  onClick={() => {
                    close();
                    setRule({ kind: "edit", rule: recording.rule!, channel });
                  }}
                >
                  <PIcon name="guide" />
                  <span>{recording.series ? t("program.changeRule") : t("program.options")}</span>
                </button>
              )}
              <button
                type="button"
                className="lv-recrow"
                disabled={busy}
                onClick={() => {
                  if (mark.state !== "recording") recording.unrecord.mutate(undefined, { onSuccess: () => setSaid(t("rec.unrecorded", { title: program.title })) });
                  else {
                    close();
                    setStopping(true);
                  }
                }}
              >
                <PIcon name="close" />
                <span>{mark.state === "recording" ? t("rec.stop") : recording.series ? t("program.skip") : t("program.dontRecord")}</span>
              </button>
            </>
          ) : recording.librariesKnown && !recording.library ? (
            <p>{recording.movie ? t("rule.noMovies") : t("rule.noShows")}</p>
          ) : (
            <>
              <button
                type="button"
                className="lv-recrow"
                disabled={busy || !recording.library}
                onClick={() => recording.record.mutate("program", { onSuccess: (made) => setSaid(t("rule.made", { title: made.title })) })}
              >
                <PIcon name="record" />
                <span>
                  {recording.movie ? t("recPanel.thisMovie") : t("recPanel.thisProgram")}
                  <small>{program.start <= Date.now() ? t("recPanel.fromNow") : t("recPanel.whenOn")}</small>
                </span>
              </button>
              {!recording.movie && (
                <button
                  type="button"
                  className="lv-recrow"
                  disabled={busy || !recording.library}
                  onClick={() => recording.record.mutate("series", { onSuccess: (made) => setSaid(t("rule.madeSeries", { title: made.title })) })}
                >
                  <PIcon name="series" />
                  <span>
                    {t("recPanel.theSeries")}
                    <small>{t("recPanel.theSeriesLine")}</small>
                  </span>
                </button>
              )}
              <button
                type="button"
                className="lv-recrow"
                disabled={busy || !recording.library}
                onClick={() => {
                  close();
                  setRule({ kind: "new", channel, program, record: "program" });
                }}
              >
                <PIcon name="guide" />
                <span>
                  {t("recPanel.options")}
                  <small>{t("recPanel.optionsLine")}</small>
                </span>
              </button>
            </>
          )}
          {recording.record.error != null && <Problem error={asError(recording.record.error)} />}
          {recording.unrecord.error != null && <Problem error={asError(recording.unrecord.error)} />}
        </div>
      )}
      <span className="p-sr" role="status">
        {said}
      </span>
      {stopping && (
        <AskFirst
          title={t("rec.stopTitle", { title: program.title })}
          confirm={t("rec.stopYes")}
          busy={recording.unrecord.isPending && t("rec.stopping")}
          error={recording.unrecord.error}
          onConfirm={() =>
            recording.unrecord.mutate(undefined, {
              onSuccess: () => {
                setStopping(false);
                setSaid(t("rec.stopped", { title: program.title }));
              },
            })
          }
          onCancel={() => setStopping(false)}
        >
          <p>{t("rec.stopLine")}</p>
        </AskFirst>
      )}
      {rule && (
        <RuleDialog
          opening={rule}
          me={props.who}
          names={names}
          onClose={() => setRule(null)}
          onDone={(words) => {
            setRule(null);
            setSaid(words);
          }}
        />
      )}
    </span>
  );
}
