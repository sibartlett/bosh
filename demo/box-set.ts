import type { components } from "../web/src/schema";
import { bundledPoster, type catalog } from "./catalog";
import type { LibraryState } from "./library";

type Schema = components["schemas"];
export const setId = "open-worlds";
export const coverFile = `${setId}.webp`;
const cover = bundledPoster(coverFile);
// A local sample series, in release order. A part follows the match, its own file first where several match it.
const parts = ["big-buck-bunny", "sintel", "spring", "wing-it"];

export function boxSet(data: ReturnType<typeof catalog>, lib: LibraryState, owner: boolean, limited: boolean) {
  const { hidden, poster, backdrop } = lib.box;
  const works = parts.flatMap((part) => {
    const id = [part, ...data.movieIds].find((id) => data.filmById(id)?.source === part);
    return id ? [data.card(id)] : [];
  });
  const first = works[0];
  if (!first || (hidden && !owner)) return;
  const chosen = works.find((work) => work.id === poster);
  const card: Schema["BoxSetCard"] = {
    id: setId,
    name: "Open Worlds Collection",
    have: works.length,
    hidden: owner ? hidden : undefined,
    poster: chosen?.poster ?? (poster === null ? first.poster : cover),
  };
  const page = (current?: string): Schema["BoxSetPage"] => ({
    ...card,
    library: data.detail(first.id)!.library,
    summary: "Animated journeys through forests, mountains and outer space.",
    backdrop: backdrop ? first.backdrop : null,
    runtime_minutes: Math.round(
      works.reduce((total, work) => total + (data.filmById(work.id)?.duration ?? 0), 0) / 60000,
    ),
    parts: works.map((work) => ({ work, current: work.id === current })),
    of: limited ? undefined : works.length,
  });
  const artwork = (): Schema["BoxSetArtwork"] => ({
    poster: {
      chosen: chosen ? "work" : poster === null ? "automatic" : "own",
      work: chosen?.id,
      own: cover,
      automatic: first.poster,
      works: works.flatMap((work) => (work.poster ? [{ work: work.id, title: work.title, picture: work.poster }] : [])),
    },
    backdrop: { chosen: backdrop ? "automatic" : "none", automatic: first.backdrop, works: [] },
  });
  // A hidden one is out of reach but for Movies → Box sets, where its owner can show it again.
  return { card, page, artwork, works, shown: !hidden, listed: works.length >= 2 };
}
