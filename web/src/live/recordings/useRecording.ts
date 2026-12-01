// Recording one program, from its detail or the player: whether it's on
// the schedule (and by which rule), Record and Record series with the
// rule's defaults, and Don't record. A one-off's rule goes with it; a
// series' recording is skipped, so its rule doesn't record that airing.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, Failure, workQuery } from "../../api";
import { librariesQuery } from "../../shell";
import type { ChannelView, ProgramView } from "../watch";
import {
  airingKey,
  isMovie,
  marksOf,
  recordingsKey,
  rulesQuery,
  scheduleQuery,
  unrecord as unrecordOne,
  type Recording,
  type Rule,
  type RuleKind,
} from "./data";

/** What the library has of a program, for the note under its actions. */
export type LibraryNote = "has" | "hasEpisode" | "missingEpisode" | "missingMovie" | "unmatched" | null;

export function useRecording(channel: ChannelView, program: ProgramView, records: boolean, profile: string) {
  const client = useQueryClient();
  const schedule = useQuery({ ...scheduleQuery, enabled: records });
  const rules = useQuery({ ...rulesQuery, enabled: records });
  const libraries = useQuery({ ...librariesQuery, enabled: records });
  const work = useQuery({ ...workQuery(program.work ?? ""), enabled: records && !!program.work, retry: false });
  const movie = isMovie(program);
  const mark: Recording | undefined = marksOf(schedule.data?.items, profile).get(airingKey(channel.id, program.start));
  const rule: Rule | undefined = mark?.rule ? rules.data?.items.find((r) => r.id === mark.rule) : undefined;
  const library = (libraries.data?.items ?? []).find((l) => l.kind === (movie ? "movies" : "shows"));

  const record = useMutation({
    mutationFn: (kind: RuleKind) =>
      call(
        api.POST("/api/v1/live/rules", {
          body: {
            kind,
            channel: channel.id,
            start: program.start,
            library: library?.id ?? "",
            only_this_channel: kind === "program",
          },
        }),
      ),
    onSuccess: () => client.invalidateQueries({ queryKey: recordingsKey }),
  });
  const unrecord = useMutation({
    // This airing, or the one a question was asked about (the program on
    // now may have moved on while it was open).
    mutationFn: async (which?: Recording) => {
      const target = which ?? mark;
      if (target)
        await unrecordOne(target, target.rule ? rules.data?.items.find((r) => r.id === target.rule) : undefined);
    },
    onSuccess: () => client.invalidateQueries({ queryKey: recordingsKey }),
  });

  let note: LibraryNote = null;
  if (!program.work) note = "unmatched";
  else if (work.data?.available) note = work.data.kind === "movie" ? "has" : "hasEpisode";
  else if (work.data || (work.error instanceof Failure && work.error.status === 404))
    note = movie ? "missingMovie" : "missingEpisode";

  return {
    movie,
    mark,
    rule,
    series: !!rule && (rule.kind === "series" || rule.kind === "new"),
    library,
    librariesKnown: libraries.isSuccess,
    work: work.data,
    /** Whether a recording on the schedule, by id, is recording now: whatever program's on. */
    recordingNow: (id: string) => schedule.data?.items.some((r) => r.id === id && r.state === "recording") ?? false,
    note,
    record,
    unrecord,
  };
}
