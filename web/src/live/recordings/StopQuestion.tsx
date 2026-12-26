// "Stop recording Silo?", before what it recorded is deleted
// (DESIGN.md#live-tv, "The live player"), in the player, a program's detail
// and Recordings. It's about the recording, not the
// program on now: it stays until it's answered, whatever is on, and says so
// if the recording ends meanwhile.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { inTurn } from "../../askedAs";
import { AskFirst } from "../../ui";
import { useOutlives } from "../../ui/backOut";
import { hasEnded, recordingsKey, rulesQuery, scheduleQuery, unrecord, type Recording, type Unrecorded } from "./data";

export function StopQuestion(props: {
  recording: Recording;
  /** Stopped, or left to record. */
  onClose: () => void;
  /** Stopped: what to say, and how Undo brings it back (`unrecord`). */
  onStopped: (words: string, back: Unrecorded) => void;
}) {
  const { t } = useTranslation("live");
  const client = useQueryClient();
  const { recording } = props;
  const schedule = useQuery(scheduleQuery);
  const rules = useQuery(rulesQuery);
  const recordingNow = (r: Recording) => r.id === recording.id && r.state === "recording";
  const stop = useMutation({
    // How it's brought back, or null for one that has ended. The schedule is read again first, so one that ended
    // unheard isn't asked about. The server refuses to stop one that ends after that, or that ended where it can't be read.
    mutationFn: () =>
      inTurn([
        () => client.fetchQuery({ ...scheduleQuery, staleTime: 0 }).catch(() => null),
        async (read) => {
          if (read && !read.items.some(recordingNow)) return null;
          const known = rules.data?.items.find((r) => r.id === recording.rule);
          try {
            return { back: await unrecord(recording, known) };
          } catch (error) {
            if (hasEnded(error)) return null;
            throw error;
          }
        },
      ]),
    onSuccess: () => client.invalidateQueries({ queryKey: recordingsKey }),
  });
  // Over a player, it stays as another channel, or another device's film, takes that one's place.
  useOutlives(true);
  const gone = !!schedule.data && !schedule.data.items.some(recordingNow);
  const ended = !stop.isPending && !stop.data && (stop.data === null || gone);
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
            props.onStopped(t("rec.stopped", { title: recording.title }), stopped.back);
          },
        })
      }
      onCancel={props.onClose}
    >
      <p role="status">{ended ? t("rec.stopEnded") : t("rec.stopLine")}</p>
    </AskFirst>
  );
}
