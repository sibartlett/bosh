// Box sets (specs/catalog.md#box-sets; DESIGN.md#box-sets): TMDB's film
// series, as the server gives them to the profile looking, its limits
// already applied: what's asked for, and how an administrator's change is
// sent and shown.
import { infiniteQueryOptions, type QueryClient } from "@tanstack/react-query";
import { api, call, type WorkInfo } from "../api";
import type { components } from "../schema";

export type BoxSetCard = components["schemas"]["BoxSetCard"];
export type BoxSetPage = components["schemas"]["BoxSetPage"];
export type BoxSetPart = components["schemas"]["BoxSetPartInfo"];
export type BoxSetArtwork = components["schemas"]["BoxSetArtwork"];
export type BoxSetChange = components["schemas"]["BoxSetChange"];

/** A library's box sets, by name, a page at a time. */
export function libraryBoxSetsQuery(library: string) {
  return infiniteQueryOptions({
    queryKey: ["box-sets", "library", library],
    queryFn: ({ pageParam }) =>
      call(
        api.GET("/api/v1/libraries/{id}/box-sets", {
          params: { path: { id: library }, query: pageParam ? { after: pageParam } : {} },
        }),
      ),
    initialPageParam: "",
    getNextPageParam: (page) => page.next ?? undefined,
  });
}

export function boxSetQuery(id: string) {
  return {
    queryKey: ["box-sets", "one", id],
    queryFn: () => call(api.GET("/api/v1/box-sets/{id}", { params: { path: { id } } })),
  };
}

/** The box set a film is in, for its page's strip: none when there's nothing to show. */
export function workBoxSetQuery(work: string) {
  return {
    queryKey: ["box-sets", "work", work],
    // No Content when it's in none, or in one with nothing else to show.
    queryFn: async (): Promise<BoxSetPage | null> =>
      (await call(
        api.GET("/api/v1/works/{id}/box-set", {
          params: { path: { id: work } },
        }),
      )) ?? null,
  };
}

/** Its poster's and backdrop's choices, for administrators. */
export function boxSetArtworkQuery(id: string) {
  return {
    queryKey: ["box-sets", "artwork", id],
    queryFn: () => call(api.GET("/api/v1/box-sets/{id}/artwork", { params: { path: { id } } })),
  };
}

export function changeBoxSet(id: string, body: BoxSetChange): Promise<BoxSetPage> {
  return call(api.PATCH("/api/v1/box-sets/{id}", { params: { path: { id } }, body }));
}

/** After a change, everything that shows box sets is read again. */
export function refreshBoxSets(client: QueryClient): Promise<void> {
  return client.invalidateQueries({ queryKey: ["box-sets"] });
}

/** The films here, in release order. */
export function filmsOf(parts: BoxSetPart[]): WorkInfo[] {
  return parts.flatMap((part) => (part.work ? [part.work] : []));
}

/** A film by its own title, without the series' name it begins with: "Catching Fire". */
export function ownTitle(setName: string, title: string): string {
  const series = setName.replace(/ Collection$/, "");
  const at = title.indexOf(": ");
  return title.startsWith(series) && at > 0 ? title.slice(at + 2) : title;
}

/**
 * What Play plays: the first film here not yet watched (else the first),
 * and whether a film before it has been watched, when Play names it.
 */
export function nextUp(films: WorkInfo[]): { at: number; started: boolean } | null {
  const playable = films.map((film, at) => ({ film, at })).filter(({ film }) => film.available);
  const next = playable.find(({ film }) => !film.watched) ?? playable[0];
  if (!next) return null;
  return {
    at: next.at,
    started: films.slice(0, next.at).some((film) => film.watched),
  };
}
