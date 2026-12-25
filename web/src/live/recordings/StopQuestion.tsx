// "Stop recording Silo?", before what it recorded is deleted
// (DESIGN.md#live-tv, "The live player"). It's about the recording, not the
// program on now: it stays until it's answered, whatever is on, and says so
// if the recording ends meanwhile.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { inTurn } from "../../askedAs";
import { AskFirst } from "../../ui";
import { useOutlives } from "../../ui/backOut";
import { recordingsKey, rulesQuery, scheduleQuery, unrecord, type Recording } from "./data";

export function StopQuestion(props: {
  recording: Recording;
  /** Stopped, or left to record. */
  onClose: () => void;
  /** Stopped: what to say. */
  onStopped: (words: string) => void;
}) {
  const { t } = useTranslation("live");
  const client = useQueryClient();
  const { recording } = props;
  const schedule = useQuery(scheduleQuery);
  const rules = useQuery(rulesQuery);
  const recordingNow = (r: Recording) => r.id === recording.id && r.state === "recording";
  const stop = useMutation({
    // The schedule is read again first: a recording that's ended by now is in the library, and this would delete it there.
    mutationFn: () =>
      inTurn([
        () => client.fetchQuery({ ...scheduleQuery, staleTime: 0 }),
        async ({ items }) => {
          if (!items.some(recordingNow)) return false;
          await unrecord(
            recording,
            rules.data?.items.find((r) => r.id === recording.rule),
          );
          return true;
        },
      ]),
    onSuccess: () => client.invalidateQueries({ queryKey: recordingsKey }),
  });
  // Over a player, it stays as another channel, or another device's film, takes that one's place.
  useOutlives(true);
  const ended = !stop.isPending && !stop.data && !!schedule.data && !schedule.data.items.some(recordingNow);
  return (
    <AskFirst
      title={t("rec.stopTitle", { title: recording.title })}
      confirm={t("rec.stopYes")}
      busy={stop.isPending && t("rec.stopping")}
      error={ended ? null : stop.error}
      over={ended}
      onConfirm={() =>
        stop.mutate(undefined, {
          onSuccess: (stopped) => {
            if (!stopped) return;
            props.onClose();
            props.onStopped(t("rec.stopped", { title: recording.title }));
          },
        })
      }
      onCancel={props.onClose}
    >
      <p role="status">{ended ? t("rec.stopEnded") : t("rec.stopLine")}</p>
    </AskFirst>
  );
}
