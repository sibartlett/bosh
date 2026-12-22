import type { components } from "../web/src/schema";
import type { catalog } from "./catalog";
import { hour } from "./clock";
import { json, noContent } from "./respond";
import type { LibraryState } from "./library";

type Schema = components["schemas"];
export const missingMovie = "the-daily-dweebs";
const importingAfter = 17_000;
export const readyAt = (made: number) => made + 20_000;
export function pending(lib: LibraryState) {
  return !lib.orderMovie || Date.now() < readyAt(lib.orderMovie.made);
}

export function requests(
  lib: LibraryState,
  data: ReturnType<typeof catalog>,
  viewer: string,
  ownerId: string,
  start: number,
  name: (id: string) => string,
) {
  function view(work: string, profile: string, made: number): Schema["RequestView"] {
    const film = data.detail(work)!;
    const elapsed = Date.now() - made;
    const ready = Date.now() >= readyAt(made);
    return {
      id: "request-" + work,
      work,
      profile,
      library: "movies",
      kind: "movie",
      title: film.title,
      year: film.year,
      poster: film.poster,
      made,
      by: [profile],
      names: [name(profile)],
      episodes: "all",
      seasons: [],
      here: Number(ready),
      wanted: 1,
      watched: film.watched,
      state: ready ? "available" : elapsed >= importingAfter ? "importing" : "downloading",
      progress: Math.min(1, elapsed / importingAfter),
      ready_at: ready ? readyAt(made) : null,
      done_at: readyAt(made),
    };
  }
  const allowed = !!data.detail(missingMovie);
  const order = lib.orderMovie;
  const list: Schema["RequestView"][] = [];
  if (allowed && order && !order.removed && (viewer === order.profile || viewer === ownerId))
    list.push(view(missingMovie, order.profile, order.made));
  if (viewer === ownerId && data.detail("spring") && !lib.removedSample)
    list.push(view("spring", ownerId, start - hour));
  return {
    get(path: string, query: URLSearchParams) {
      switch (path) {
        case "/api/v1/requests/options":
          return json({
            may: allowed,
            not_here: "no_tmdb",
            libraries: allowed ? [{ kind: "movies", library: "movies", name: "Movies" }] : [],
            requests: list.length > 0,
          } satisfies Schema["RequestOptions"]);
        case "/api/v1/requests":
          return json({
            requests: query.get("all") === "true" ? list : list.filter((item) => item.profile === viewer),
          });
        case "/api/v1/requests/rows":
          return json({ rows: [] });
        case "/api/v1/wanted":
          if (!allowed || !order || !pending(lib) || query.get("work") !== missingMovie) return json({ wants: [] });
          // Another profile can see progress without seeing who asked.
          const item = view(missingMovie, order.profile, order.made);
          return json({
            wants: [
              {
                id: item.id,
                work: item.work,
                kind: item.kind,
                title: item.title,
                library: item.library,
                show: item.work,
                show_title: item.title,
                reason: "request",
                state: item.state,
                since: item.made,
                done_at: item.done_at,
                progress: item.progress,
                by: [],
              } satisfies Schema["WantView"],
            ],
          });
      }
    },
    ask(work: unknown) {
      if (!allowed || work !== missingMovie || order) return;
      lib.orderMovie = { profile: viewer, made: Date.now() };
      return json(view(work, viewer, lib.orderMovie.made), { status: 201 });
    },
    remove(id: string) {
      const found = list.find((item) => item.id === id);
      if (!found) return;
      if (found.work === "spring") lib.removedSample = true;
      else if (pending(lib)) lib.orderMovie = null;
      else lib.orderMovie!.removed = true;
      return noContent();
    },
  };
}
