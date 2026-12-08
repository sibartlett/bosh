import type { components } from "../web/src/schema";
import type { catalog } from "./catalog";
import { day } from "./clock";

type Schema = components["schemas"];

export function mediaViews(data: ReturnType<typeof catalog>, startedAt: number) {
  const collection: Schema["CollectionInfo"] = {
    id: "demo-open-movies",
    library: "movies",
    title: "Open Movies",
    count: data.movieIds.length,
    for_whoever_is_looking: false,
    sort: "custom",
    poster: data.detail("coffee-run")?.poster,
  };
  const ids = [...data.movieIds, ...data.episodes.map((film) => film.id)];
  const playlist: Schema["PlaylistInfo"] = {
    id: "demo-animation",
    title: "Animation Night",
    count: ids.length,
    smart: false,
    covers: ids.flatMap((id) => data.detail(id)?.poster ?? []),
    created: startedAt - 5 * day,
    updated: startedAt - day,
  };
  const entries = () => ids.map((id) => ({ id: `demo-entry-${id}`, work: data.card(id) }));
  return { collection, playlist, entries };
}
