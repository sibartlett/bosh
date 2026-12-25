/** Sorts for a library and a smart rule, as the server has them. */
export const SORTS = [
  "title",
  "year",
  "released",
  "latest_episode",
  "added",
  "audience_rating",
  "critic_rating",
  "content_rating",
  "duration",
  "times_watched",
  "last_watched",
  "random",
] as const;

export type Sort = (typeof SORTS)[number];

/** The sorts only shows have: by their episodes. */
const SHOW_SORTS: readonly Sort[] = ["latest_episode"];

/** The sorts a list has: a show's own too, where it lists shows. */
export function sortsFor(shows: boolean): readonly Sort[] {
  return shows ? SORTS : SORTS.filter((sort) => !SHOW_SORTS.includes(sort));
}

/** Whether choosing a sort starts it from the highest or newest. */
export function startsDescending(sort: Sort) {
  return !["title", "content_rating", "random"].includes(sort);
}
