/** Sorts for a library and a smart rule, as the server has them. */
export const SORTS = [
  "title",
  "year",
  "released",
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

/** Whether choosing a sort starts it from the highest or newest. */
export function startsDescending(sort: Sort) {
  return !["title", "content_rating", "random"].includes(sort);
}
