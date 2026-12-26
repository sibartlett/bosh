// The playback queue (specs/playback.md#the-queue): one per playback
// session, held by the server, so the player, the cast menu, a title's
// More and Activity show and change the same one. What they ask the
// server, and the words for its entries. Small and free of the player's
// code, so the shell carries it.
import { api, call } from "../api";
import { duration } from "../format";
import { t } from "../i18n";
import { episodeCode as placeCode } from "../shows/episodes";
import type { components } from "../schema";

export type Queue = components["schemas"]["QueueAnswer"];
export type Entry = components["schemas"]["EntryAnswer"];
export type NextUp = components["schemas"]["NextAnswer"];
/** Play next (`next`) or Add to queue (`last`). */
export type At = Exclude<components["schemas"]["AtName"], "then">;

export function queueKey(session: string) {
  return ["queue", session] as const;
}

/** A session's queue: what plays now, Up next, and the source's next three. */
export function queueQuery(session: string) {
  return {
    queryKey: queueKey(session),
    queryFn: () => call(api.GET("/api/v1/playback/{session}/queue", { params: { path: { session } } })),
  };
}

const at = (session: string) => ({ params: { path: { session } } });
const of = (session: string, entry: string) => ({ params: { path: { session, entry } } });

/** The changes a queue takes; each answers the queue as it is now. */
export const change = {
  /** Play next (`next`) or Add to queue (`last`). */
  add: (session: string, works: string[], where: At) =>
    call(api.POST("/api/v1/playback/{session}/queue", { ...at(session), body: { works, at: where } })),
  /**
   * Puts `entries` taken out before, while the queue was at `version`, back
   * last, or where they were (`place`) while that can be told (Undo): a
   * list's as the list's again, unless another list has been played since,
   * which took its place.
   */
  putBack: (session: string, entries: Entry[], version: number, place?: components["schemas"]["PlaceBody"]) => {
    const lists = entries.flatMap((entry, index) => (entry.from_list ? [index] : []));
    const body = {
      works: entries.map((e) => e.work),
      at: "last" as const,
      ...(lists.length && { from_list: lists, version }),
      ...(place && { place }),
    };
    return call(api.POST("/api/v1/playback/{session}/queue", { ...at(session), body }));
  },
  /**
   * The rest of a list whose first title plays, shuffled or in another order
   * than its own: it takes the place of the list played from until now, and
   * of what one before it put in; what can't be queued is left out.
   */
  follow: (session: string, works: string[]) =>
    call(api.POST("/api/v1/playback/{session}/queue", { ...at(session), body: { works, at: "then" } })),
  remove: (session: string, entry: string) =>
    call(api.DELETE("/api/v1/playback/{session}/queue/{entry}", of(session, entry))),
  /** Puts `entry` after `after`, or first. */
  move: (session: string, entry: string, after: string | null) =>
    call(api.POST("/api/v1/playback/{session}/queue/{entry}/move", { ...of(session, entry), body: { after } })),
  shuffle: (session: string) => call(api.POST("/api/v1/playback/{session}/queue/shuffle", at(session))),
  /** Empties Up next; the source stays. */
  clear: (session: string) => call(api.DELETE("/api/v1/playback/{session}/queue", at(session))),
};

/** "S5 E4" ("S1 E1–2" for two in one file), where the entry has its numbers. */
export function episodeCode(entry: Pick<Entry, "season" | "episode" | "also_episodes">): string | null {
  return entry.season != null && entry.episode != null
    ? placeCode(entry.season, entry.episode, entry.also_episodes)
    : null;
}

/** An episode as "S5 E4 · Missiles", else its title. */
export function episodeLine(entry: Entry): string {
  const code = episodeCode(entry);
  return code ? t("queue:codeTitle", { code, title: entry.title }) : entry.title;
}

/** A row's title: a film's own, an episode's show. */
export function rowTitle(entry: Entry): string {
  return entry.kind === "episode" && entry.show ? entry.show : entry.title;
}

/** A row's line: an episode's "S4 E1 · Home", a film's length. */
export function rowLine(entry: Entry): string {
  if (entry.kind === "episode") return episodeLine(entry);
  return entry.duration_ms ? duration(entry.duration_ms) : "";
}

/**
 * The entry named in a sentence ("Next: …", Up next's card): a film by its
 * title; an episode by its code and title, with its show when that isn't
 * what plays now (`showing`).
 */
export function entryName(entry: Entry, showing?: string | null): string {
  if (entry.kind !== "episode") return entry.title;
  const line = episodeLine(entry);
  return entry.show && entry.show !== showing ? t("queue:showLine", { show: entry.show, line }) : line;
}

/** The names `entryName` can say, for `NamesLine`. */
export const entryNames = (entry: Entry) => [entry.show, entry.title];

/** A row's accessible name: the show and the episode, or the film. */
export function entryLabel(entry: Entry): string {
  return entry.kind === "episode" && entry.show
    ? t("queue:showLine", { show: entry.show, line: episodeLine(entry) })
    : entry.title;
}

/** Where an entry's still is: an episode's thumb, a film's backdrop; the other, failing that. */
export function entryPictures(entry: Entry): string[] {
  const kinds = entry.kind === "episode" ? ["thumb", "backdrop"] : ["backdrop", "thumb"];
  return kinds.map((kind) => `/api/v1/works/${encodeURIComponent(entry.work)}/artwork/${kind}`);
}

/** What plays after this: Up next's first, else the source's next. */
export function upcoming(queue: Queue | undefined | null): { entry: Entry; fromSource: boolean } | null {
  if (!queue) return null;
  const first = queue.next[0];
  if (first) return { entry: first, fromSource: false };
  const next = queue.source?.next[0];
  return next ? { entry: next, fromSource: true } : null;
}

/**
 * The entry a change added: Play next puts it first, Add to queue last,
 * so it's the first or last of Up next for that work.
 */
export function addedEntry(queue: Queue, work: string, where: At): Entry | undefined {
  const mine = queue.next.filter((entry) => entry.work === work);
  return where === "next" ? mine[0] : mine.at(-1);
}
