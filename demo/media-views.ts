import type { components } from "../web/src/schema";
import type { catalog } from "./catalog";

type Schema = components["schemas"];

export function mediaViews(data: ReturnType<typeof catalog>) {
  const collection: Schema["CollectionInfo"] = {
    id: "demo-open-movies",
    library: "movies",
    title: "Open Movies",
    count: data.movieIds.length,
    for_whoever_is_looking: false,
    sort: "custom",
    poster: data.detail("coffee-run")?.poster,
  };
  return { collection };
}
