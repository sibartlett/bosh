import type { components } from "../web/src/schema";
import type { catalog } from "./catalog";
import { hour } from "./clock";
import { arrivesAt, isHere, onItsWay, requestableMovie, type LibraryState } from "./library";
import type { Arrival } from "./notices";
import { json, noContent } from "./respond";

type Schema = components["schemas"];
/** How long a request downloads before it's added to the library. */
const importingAfter = 17_000;
/** The title of the owner's request that came in before the visit. */
const sampleRequest = "spring";

/** The profile's request, once its title is here. */
export function requestArrivals(lib: LibraryState, profile: string): Arrival[] {
  const { request } = lib;
  if (request?.profile !== profile || request.dismissed || !isHere(lib, requestableMovie)) return [];
  return [{ kind: "requests", work: requestableMovie, time: arrivesAt(request.made) }];
}

/** Requests' answers for `viewer`: the request for the title that isn't here, and the owner's sample one. */
export function requests(
  lib: LibraryState,
  data: ReturnType<typeof catalog>,
  viewer: string,
  ownerId: string,
  start: number,
  may: boolean,
  person: (id: string) => { name: string; watched: (work: string) => boolean },
) {
  function view(work: string, profile: string, made: number): Schema["RequestView"] {
    const film = data.detail(work)!;
    const elapsed = Date.now() - made;
    const ready = Date.now() >= arrivesAt(made);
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
      names: [person(profile).name],
      episodes: "all",
      seasons: [],
      here: Number(ready),
      wanted: 1,
      seasons_waiting: false,
      gone: [],
      watched: person(profile).watched(work),
      state: ready ? "available" : elapsed >= importingAfter ? "importing" : "downloading",
      progress: Math.min(1, elapsed / importingAfter),
      plays: ready || undefined,
      ready_at: ready ? arrivesAt(made) : null,
      done_at: arrivesAt(made),
    };
  }
  const visible = !!data.detail(requestableMovie);
  const allowed = may && visible;
  const { request } = lib;
  const list: Schema["RequestView"][] = [];
  if (visible && request && !request.dismissed && (viewer === request.profile || viewer === ownerId))
    list.push(view(requestableMovie, request.profile, request.made));
  if (viewer === ownerId && data.detail(sampleRequest) && !lib.sampleDismissed)
    list.push(view(sampleRequest, ownerId, start - hour));
  return {
    get(path: string, query: URLSearchParams) {
      switch (path) {
        case "/api/v1/requests/options":
          return json({
            may: allowed,
            not_here: "off",
            libraries: allowed ? [{ kind: "movies", library: "movies", name: "Movies" }] : [],
            // Its Requests page stays for what it hasn't watched, and an administrator's for anyone's.
            requests: list.some((item) => viewer === ownerId || !item.watched),
          } satisfies Schema["RequestOptions"]);
        case "/api/v1/requests": {
          const all = query.get("all") === "true";
          const state = query.get("state");
          return json({
            requests: list
              .filter((item) => (all || item.profile === viewer) && (!state || item.state === state))
              .map((item) => (all ? { ...item, watched_by: item.watched ? [item.profile] : [] } : item)),
          } satisfies Schema["RequestList"]);
        }
        case "/api/v1/requests/rows":
          return json({ rows: [] });
        case "/api/v1/wanted": {
          if (!visible || !request || !onItsWay(lib) || query.get("work") !== requestableMovie)
            return json({ wants: [] });
          // Another profile can see progress without seeing who asked.
          const item = view(requestableMovie, request.profile, request.made);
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
      }
    },
    ask(work: unknown) {
      if (!may) return json({ code: "forbidden", message: "This profile can't request titles." }, { status: 403 });
      if (!visible || work !== requestableMovie || request) return;
      const made = Date.now();
      lib.request = { profile: viewer, made };
      return json(view(work, viewer, made), { status: 201 });
    },
    remove(id: string) {
      const found = list.find((item) => item.id === id);
      if (!found) return;
      if (found.work === sampleRequest) lib.sampleDismissed = true;
      else if (onItsWay(lib)) lib.request = null;
      else request!.dismissed = true;
      return noContent();
    },
  };
}
