import type { components } from "../web/src/schema";
import { hasLabel } from "../web/src/limits/labelNames";
import films from "./media.json";
import artwork from "./artwork.json";
import { biographies, foldName, ratedFor, relatedMovies, showMetadata, titleMetadata } from "./metadata";
import { isHere, orderedLibraries, requestableMovie, type LibraryState, type Limits } from "./library";
import { addSampleTracks, sampleChoicesOf } from "./playback";
import { artworkFile, sampleEpisode, stillFile } from "./media-format";
import type { State, WatchState } from "./state";

type Schema = components["schemas"];
type Asset = {
  duration: number;
  width: number;
  height: number;
  segments?: number[];
  /** Seek previews: `count` thumbnails on `sheets` sheets, numbered from 0 in their `previewSet` folder. */
  previews?: { interval: number; width: number; height: number; count: number; sheets: number };
};
export type Assets = Record<string, Asset>;

export const allMovieIds = films.filter((film) => film.episode === null).map((film) => film.id);
export const episodeIds = films
  .flatMap(({ id, episode }) => (episode === null ? [] : [{ id, episode }]))
  .sort((first, second) => first.episode - second.episode)
  .map(({ id }) => id);
export const episodeCount = episodeIds.length;
export const movies = { id: "movies", name: "Movies", kind: "movies", language: "en", works: allMovieIds.length };
export const shows = { id: "shows", name: "TV Shows", kind: "shows", language: "en", works: 1 };
export const showId = "caminandes";
export const showTitle = "Caminandes";
const showYear = 2013;
const seasonId = "caminandes-season-1";
// The order these titles arrived on the sample server, independent of their release dates.
const arrivalOrder = [
  ...new Set(["wing-it", "singularity", "charge", "spring", "big-buck-bunny", "sprite-fright", ...allMovieIds, showId]),
];
const featuredLimit = 6;
/** An address under the demo's base. */
export const demoUrl = (path: string) => `${import.meta.env.BASE_URL ?? "/demo/"}${path}`;
export const mediaUrl = (file: string) => demoUrl(`media/${file}`);

/** A title as the server sorts it: folded, without its leading article. */
const sortTitle = (title: string) => foldName(title.trim()).replace(/^(the|a|an) +/, "");

const artworkPicture = (picture: (typeof artwork)[number], width = 0, height = 0): Schema["PictureInfo"] => {
  const file = artworkFile(picture);
  return { address: mediaUrl(file), hash: file, width: picture.width ?? width, height: picture.height ?? height };
};
// Original project logos, with tone measured as in specs/catalog.md.
const logos = new Map(
  artwork
    .filter(({ kind }) => kind === "logo")
    .map((picture) => [
      picture.id,
      {
        logo: artworkPicture(picture),
        logo_tone: picture.tone as Schema["LogoTone"],
      },
    ]),
);
const posters = new Map(
  artwork
    .filter(({ kind }) => !kind || kind === "poster")
    .map((picture) => [picture.id, artworkPicture(picture, 600, 900)]),
);
const backdrops = new Map(
  artwork.filter(({ kind }) => kind === "backdrop").map((picture) => [picture.id, artworkPicture(picture, 1280, 720)]),
);
const portraits = new Map(
  artwork
    .filter(({ kind }) => kind === "portrait")
    .map((picture) => [
      picture.id,
      {
        address: mediaUrl(artworkFile(picture)),
        hash: `${picture.id}-portrait`,
      } satisfies Schema["PhotoInfo"],
    ]),
);
const withPortraits = (credits: Schema["CreditInfo"][]) =>
  credits.map((credit) => ({
    ...credit,
    photo: portraits.get(credit.person),
  }));
const seriesCredits = withPortraits(showMetadata.credits);

/** Each item once, the first kept. */
function once<T>(items: T[]): T[] {
  return [...new Map(items.map((item) => [JSON.stringify(item), item])).values()];
}

/** The day a time falls on, where the demo runs: `YYYY-MM-DD`. */
function localDate(at: number): string {
  const date = new Date(at);
  const two = (n: number) => String(n).padStart(2, "0");
  return `${date.getFullYear()}-${two(date.getMonth() + 1)}-${two(date.getDate())}`;
}

/** How many days after the demo starts its show's next episode airs, for Home's Coming soon. */
const COMING_IN_DAYS = 5;

/**
 * Why a profile's `limits` hide a title from it, if they do: one answer for
 * the limits' preview and everything it can play.
 */
export function reasonHidden(lib: LibraryState, limits: Limits | null, id: string): string | undefined {
  if (!limits) return;
  const { age, name, libraries, shown, show, unrated } = limits;
  const labelsOf = (work: string) => lib.labels[work] ?? [];
  const hiding = (work: string) => limits.hidden?.filter((label) => hasLabel(labelsOf(work), label)) ?? [];
  const labelled = (names: string[]) =>
    names.length ? `It’s labeled ${names.join(", ")}, which ${name} never sees.` : undefined;
  if (id !== showId && !allMovieIds.includes(id)) return reasonHidden(lib, limits, showId) ?? labelled(hiding(id));
  const library = id === showId ? shows : movies;
  if (libraries && !libraries.includes(library.id)) return `It’s in ${library.name}, which ${name} doesn’t see.`;
  const label = labelled(hiding(id));
  if (label) return label;
  if (id === showId && episodeIds.every((episode) => hiding(episode).length))
    return `A label hides each of its episodes from ${name}.`;
  if (shown?.some((name) => hasLabel(labelsOf(id), name))) return;
  if (show === "instead" && shown?.length) return `${name} sees only works labeled ${shown.join(", ")}.`;
  if (age === null) return;
  const { match, fields } = lib.edits[id] ?? {};
  const own = id === showId ? showMetadata : titleMetadata[match ?? id];
  const rating = fields?.content_rating !== undefined ? fields.content_rating : own?.contentRating;
  const rated = ratedFor(rating, id === showId);
  if (rated === null) return unrated ? undefined : `It isn’t rated, and ${name} doesn’t see unrated works.`;
  if (rated > age) return `Rated ${rating}, above ${name}’s age limit of ${age}.`;
}

export function catalog(
  assets: Assets,
  state: State,
  startedAt: number,
  lib: LibraryState,
  { owner, limits }: { owner: boolean; limits: Limits | null },
) {
  const sees = (id: string) => !reasonHidden(lib, limits, id);
  const movieIds = allMovieIds.filter(sees);
  const showVisible = sees(showId);
  const seriesTitle = lib.edits[showId]?.fields?.title ?? showTitle;
  const movieLibrary = { ...movies, works: movieIds.length };
  const showLibrary = { ...shows, works: Number(showVisible) };
  const libraries = orderedLibraries(lib, limits, [movieLibrary, showLibrary]);
  // A frame of the video itself, whatever its title is matched to.
  const frameOf = (id: string): Schema["PictureInfo"] => {
    const asset = assets[id];
    if (!asset) throw new Error(`Missing media for ${id}`);
    return { address: mediaUrl(stillFile(id)), hash: id, width: asset.width, height: asset.height };
  };
  const playable = films
    .filter((film) => sees(film.id))
    .map((film) => {
      const asset = assets[film.id];
      if (!asset) throw new Error(`Missing media for ${film.id}`);
      const source = films.find((item) => item.id === lib.edits[film.id]?.match) ?? film;
      const metadata = titleMetadata[source.id];
      if (!metadata) throw new Error(`Missing metadata for ${film.id}`);
      const { width, height, duration } = asset;
      const frame = frameOf(film.id);
      const picture = backdrops.get(source.id) ?? frame;
      const episode =
        film.episode === null ? null : { id: showId, title: seriesTitle, season: 1, number: film.episode };
      const library = episode ? showLibrary : movieLibrary;
      const copy: Schema["CopyInfo"] = {
        id: `${film.id}-copy`,
        available: true,
        duration_ms: duration,
        width,
        height,
        video_codec: "h264",
        dynamic_range: "sdr",
        audio: 1,
        audio_tracks: [
          {
            id: 1,
            codec: "aac",
            channels: 2,
            default: true,
            audio_description: false,
            commentary: false,
            hearing_impaired: false,
            original: true,
            label_marks: ["original"],
            language: metadata.audioLanguage,
          },
        ],
        subtitle_tracks: [],
      };
      if (film.id === sampleEpisode) addSampleTracks(copy, sampleChoicesOf(state));
      // As the server sums the copy up.
      const formats: Schema["FormatsInfo"] = {
        pictures: [{ width, height, dynamic_range: "sdr" }],
        audio: copy.audio_tracks.map(({ language, channels }) => ({ language, channels })),
        audio_description: false,
      };
      const credits = withPortraits(metadata.credits);
      return {
        ...source,
        id: film.id,
        source: source.id,
        frame,
        metadata,
        credits,
        duration,
        picture,
        library,
        episode,
        copy,
        formats,
      };
    });

  const filmById = (id: string) => playable.find((film) => film.id === id);
  const episodes = playable
    .filter((film) => film.episode !== null)
    .sort((first, second) => first.episode!.number - second.episode!.number);
  // The same for every profile, whichever episodes it sees.
  const showFrame = frameOf(episodeIds[0]!);
  const seen = (id: string) => state.watch[id]?.watched ?? false;
  const resume = (id: string): Schema["ResumeInfo"] | null => {
    const watch: WatchState | undefined = state.watch[id];
    const film = filmById(id);
    return film && watch && !watch.watched && watch.position >= 1000
      ? { position_ms: watch.position, duration_ms: film.duration }
      : null;
  };
  const top = showVisible ? [...movieIds, showId] : movieIds;
  /** Titles as they were added, the latest first: a requested one leads once it's here. */
  const recent = () => {
    const arrived = lib.request && isHere(lib, requestableMovie) ? [requestableMovie] : [];
    return [...new Set([...arrived, ...arrivalOrder])].filter((id) => top.includes(id));
  };
  // Home's rows hold only what's here (specs/catalog.md).
  const recentHere = () => recent().filter((id) => isHere(lib, id));
  const watchedEpisodes = () => episodes.filter((film) => seen(film.id)).length;

  const following = () =>
    state.following ?? (state.list.includes(showId) || episodes.some((film) => seen(film.id) || !!resume(film.id)));

  function original(id: string): Schema["WorkDetail"] | undefined {
    const common = {
      id,
      ...logos.get(lib.edits[id]?.match ?? id),
      available: isHere(lib, id),
      origin: "owners_own",
      genres: ["Animation"],
      // The open films' studio, in Amsterdam.
      studios: ["Blender Studio"],
      countries: ["NL"],
      ids: [],
      listable: id === showId || movieIds.includes(id),
      in_my_list: state.list.includes(id),
      // Only the household's main profile sees them.
      labels: owner ? lib.labels[id] : undefined,
      watched: seen(id),
      resume: resume(id),
      rating: state.ratings?.[id] ?? null,
    };
    if (id === showId && showVisible)
      return {
        ...common,
        following: following(),
        credits: seriesCredits,
        kind: "show",
        title: showTitle,
        year: showYear,
        content_rating: showMetadata.contentRating,
        summary: "Koro the llama explores Patagonia and meets a few obstacles along the way.",
        library: showLibrary,
        poster: posters.get(showId),
        backdrop: backdrops.get(episodeIds[0]!) ?? showFrame,
        copies: [],
        formats: { pictures: [], audio: [], audio_description: false },
        watched: watchedEpisodes() === episodes.length,
      };
    const film = filmById(id);
    return (
      film && {
        ...common,
        kind: film.episode ? "episode" : "movie",
        title: film.title,
        year: film.year,
        date: film.metadata.date,
        credits: film.credits,
        content_rating: film.metadata.contentRating,
        summary: film.summary,
        genres: film.genres ?? common.genres,
        library: film.library,
        poster: posters.get(film.source) ?? film.picture,
        backdrop: film.picture,
        duration_ms: film.duration,
        copies: common.available ? [film.copy] : [],
        formats: film.formats,
        show: film.episode,
      }
    );
  }

  function pictures(id: string, work: Schema["WorkDetail"]) {
    const frame = filmById(id)?.frame ?? showFrame;
    const choices = lib.edits[id]?.artwork;
    const kinds = (["poster", "backdrop", "logo"] as const).map((kind) => {
      const options: Schema["ArtworkChoices"]["kinds"][number]["options"] = [];
      const candidates =
        kind === "logo" ? [work.logo] : [work[kind], frame, kind === "poster" ? work.backdrop : work.poster];
      for (const picture of candidates) {
        if (!picture || options.some((o) => o.id === picture.hash)) continue;
        options.push({
          ...picture,
          id: picture.hash,
          source: picture === frame ? "generated" : "local",
          chosen: choices?.[kind] ? choices[kind] === picture.hash : !options.length,
          tone: kind === "logo" ? work.logo_tone : undefined,
        });
      }
      return { kind, options, by_owner: !!choices?.[kind], none: choices?.[kind] === "none" };
    });
    return { kinds } satisfies Schema["ArtworkChoices"];
  }
  function detail(id: string): Schema["WorkDetail"] | undefined {
    const work = original(id);
    if (!work) return;
    const edit = lib.edits[id];
    if (!edit) return work;
    if (edit.artwork)
      for (const kind of pictures(id, work).kinds) {
        const chosen = kind.options.find((o) => o.chosen);
        if (kind.none) work[kind.kind] = null;
        else if (chosen) work[kind.kind] = { ...chosen, hash: chosen.id };
      }
    if (edit.match) work.ids = [{ provider: "local", value: edit.match }];
    Object.assign(work, edit.fields);
    if (edit.fields?.date) work.year = Number(edit.fields.date.slice(0, 4));
    return work;
  }

  /** More like this: the related titles' own files, whichever those are matched to now. */
  const related = (id: string) => {
    const matched = (file: string) => lib.edits[file]?.match ?? file;
    return (relatedMovies[matched(id)] ?? []).flatMap((title) =>
      movieIds.filter((file) => file !== id && matched(file) === title),
    );
  };

  function card(id: string): Schema["WorkInfo"] {
    const work = detail(id)!;
    const film = filmById(id);
    return {
      ...work,
      copies: id === showId ? episodes.length : work.copies.length,
      ...(id === showId
        ? { seasons: 1, watched_episodes: watchedEpisodes(), left: episodes.length - watchedEpisodes() }
        : {}),
      ...(film?.episode
        ? {
            episode: {
              show: showId,
              show_title: seriesTitle,
              season: 1,
              number: film.episode.number,
              next: !work.resume,
              duration_ms: film.duration,
              still: film.picture,
            },
          }
        : {}),
    };
  }

  // The show's Play button and its single Continue Watching card agree.
  const nextEpisode = () => episodes.find((film) => resume(film.id)) ?? episodes.find((film) => !seen(film.id));

  // The show's next episode, yet to air: listed in its season, and on Home's Coming soon.
  const coming = {
    id: `${showId}-episode-${episodeCount + 1}`,
    number: episodeCount + 1,
    title: `Episode ${episodeCount + 1}`,
    airs: localDate(startedAt + COMING_IN_DAYS * 86_400_000),
  };

  function show(): Schema["ShowDetail"] {
    const next = nextEpisode() ?? episodes[0]!;
    const watched = watchedEpisodes();
    return {
      ...detail(showId)!,
      episode_order: "aired",
      episode_orders: ["aired"],
      status: "continuing",
      episodes: episodes.length,
      watched_episodes: watched,
      // Its episodes' copies, each different picture and sound once, as the server sums them up.
      formats: {
        pictures: once(episodes.flatMap(({ formats }) => formats.pictures)),
        audio: once(episodes.flatMap(({ formats }) => formats.audio)),
        audio_description: episodes.some(({ formats }) => formats.audio_description),
      },
      seasons: [
        {
          id: seasonId,
          number: 1,
          title: "Season 1",
          // Its next, yet to air, too.
          episodes: episodes.length + 1,
          aired: episodes.length,
          copied: episodes.length,
          available: episodes.length,
          missing: 0,
          watched,
          left: episodes.length - watched,
          poster: posters.get(showId),
        },
      ],
      next: {
        id: next.id,
        season: 1,
        number: next.episode!.number,
        title: detail(next.id)!.title,
        duration_ms: next.duration,
        resume: resume(next.id),
        why: resume(next.id) ? "resume" : watched === 0 ? "start" : watched === episodes.length ? "caught_up" : "next",
      },
    };
  }

  function season(): Schema["SeasonDetail"] {
    return {
      id: seasonId,
      show: showId,
      title: "Season 1",
      number: 1,
      poster: posters.get(showId),
      episodes: [
        ...episodes.map((film) => {
          const { title, summary, date } = detail(film.id)!;
          return {
            id: film.id,
            number: film.episode!.number,
            title,
            summary,
            date,
            runtime_ms: film.duration,
            copies: 1,
            available: true,
            state: "here" as const,
            watched: seen(film.id),
            resume: resume(film.id),
            still: film.picture,
          };
        }),
        // Its next, yet to air.
        {
          id: coming.id,
          number: coming.number,
          title: coming.title,
          date: coming.airs,
          copies: 0,
          available: false,
          state: "to_air" as const,
          watched: false,
          resume: null,
        },
      ],
    };
  }

  function comingSoon(): Schema["HomeRow"][] {
    if (!showVisible || !following()) return [];
    const episode = { id: coming.id, show: card(showId), title: coming.title, season: 1, number: coming.number };
    return [{ kind: "coming_soon", title: "Coming soon", items: [], episodes: [{ ...episode, airs: coming.airs }] }];
  }

  /**
   * Because you watched: the film last watched to the end that has
   * recommendations, and those of them not watched, begun or featured.
   */
  function becauseYouWatched(continuing: string[]): Schema["HomeRow"][] {
    const when = (id: string) => state.watch[id]?.at ?? 0;
    const from = Object.keys(state.watch)
      .filter((id) => seen(id) && movieIds.includes(id) && related(id).length)
      .reduce<string | undefined>((last, id) => (last === undefined || when(id) >= when(last) ? id : last), undefined);
    if (!from) return [];
    const featured = recentHere().slice(0, featuredLimit);
    const items = related(from)
      .filter((id) => isHere(lib, id) && !seen(id) && !continuing.includes(id) && !featured.includes(id))
      .map(card);
    if (items.length === 0) return [];
    return [{ kind: "because_you_watched", title: `Because you watched ${detail(from)!.title}`, from, items }];
  }

  function home(library?: string, pinned: Schema["HomeRow"][] = []): Schema["Home"] {
    const inLibrary = (id: string) => !library || detail(id)?.library?.id === library;
    const next = nextEpisode();
    const continuing = playable.filter((film) => {
      if (!isHere(lib, film.id) || !inLibrary(film.id) || state.watch[film.id]?.hidden) return false;
      if (!film.episode) return !!resume(film.id);
      return film === next && !state.watch[showId]?.hidden && (!!resume(film.id) || watchedEpisodes() > 0);
    });
    return {
      featured: library
        ? []
        : recentHere()
            .slice(0, featuredLimit)
            .map((id) => ({
              work: card(id),
              ...(id === showId ? { library: shows.id, season: 1 } : { library: movies.id }),
            })),
      rows: [
        { kind: "continue_watching", title: "Continue Watching", items: continuing.map((film) => card(film.id)) },
        ...(!library ? becauseYouWatched(continuing.map((film) => film.id)) : []),
        ...(!library ? comingSoon() : []),
        ...(!library ? [{ kind: "my_list" as const, title: "My List", items: myList() }] : []),
        ...pinned,
        ...libraries
          .map(({ id }) => id)
          .filter((id) => !library || id === library)
          .map((id) => ({
            kind: "recently_added" as const,
            library: id,
            title: id === movies.id ? "Recently Added Movies" : "Recently Added TV Shows",
            items: recentHere()
              .filter((work) => detail(work)?.library?.id === id)
              .map(card),
          })),
      ],
    };
  }

  const people = new Map<string, { name: string; works: Map<string, Schema["RoleInfo"][]> }>();
  const creditedWorks = [...top, ...episodes.map((film) => film.id)]
    .map((id) => detail(id)!)
    .sort((first, second) => (second.date ?? String(second.year)).localeCompare(first.date ?? String(first.year)));
  for (const work of creditedWorks) {
    for (const { person, name, role, character } of work.credits) {
      const credits = people.get(person) ?? { name, works: new Map<string, Schema["RoleInfo"][]>() };
      const roles = credits.works.get(work.id) ?? [];
      roles.push({ role, character });
      credits.works.set(work.id, roles);
      people.set(person, credits);
    }
  }

  function person(id: string): Schema["PersonDetail"] | undefined {
    const credits = people.get(id);
    return (
      credits && {
        id,
        name: credits.name,
        photo: portraits.get(id),
        ...biographies[id],
        works: [...credits.works].map(([work, roles]) => ({ work: card(work), roles })),
      }
    );
  }

  function findPeople(query: string): Schema["PersonFound"][] {
    const terms = foldName(query)
      .split(/[^a-z0-9]+/)
      .filter(Boolean);
    if (terms.length === 0) return [];
    const found: Schema["PersonFound"][] = [];
    for (const [id, { name, works }] of people) {
      const words = foldName(name).split(/[^a-z0-9]+/);
      if (!terms.every((term) => words.some((word) => word.startsWith(term)))) continue;
      const counts = new Map<string, number>();
      for (const roles of works.values()) {
        for (const { role } of roles) counts.set(role, (counts.get(role) ?? 0) + 1);
      }
      const [role] = [...counts].sort(([, first], [, second]) => second - first)[0]!;
      found.push({ id, name, role, works: works.size, photo: portraits.get(id) });
    }
    return found.sort((first, second) => second.works - first.works || first.name.localeCompare(second.name));
  }

  function myList() {
    return state.list.filter((id) => top.includes(id)).map(card);
  }

  // The whole sample library fits on a page. A jump splits it into
  // that page and the titles a viewer can scroll back to.
  function libraryPage(items: Schema["WorkInfo"][], params: URLSearchParams, letters: boolean) {
    const sort = params.get("sort") ?? "title";
    if (letters && !["title", "year", "released", "added", "last_watched"].includes(sort)) return [];
    const direction = params.get("descending") === "true" ? -1 : 1;
    const rows = items.map((work, index) => {
      const title = sortTitle(work.title);
      const film = filmById(work.id);
      const at = state.watch[work.id]?.at;
      let date = String(work.year);
      if (sort === "added") date = localDate(startedAt - recent().indexOf(work.id) * 86400000);
      else if (sort === "last_watched") date = at ? localDate(at) : "";
      else if (sort === "released") date = detail(work.id)?.date ?? date;
      const stop = sort === "title" ? (title[0]?.toUpperCase().match(/^[A-Z]$/)?.[0] ?? "#") : date.slice(0, 4);
      function key() {
        switch (sort) {
          case "title":
            return stop + title;
          case "year":
          case "released":
          case "added":
            return date;
          case "last_watched":
            return at ?? 0;
          case "duration":
            return film?.duration ?? 0;
          case "times_watched":
            return Number(work.watched);
          case "content_rating":
            return ratedFor(detail(work.id)?.content_rating, work.id === showId) ?? 0;
          case "random":
            return (index * 17 + startedAt) % 31;
          default:
            return 0; // No outside ratings in the sample catalog.
        }
      }
      return { work, title, stop, key: key() };
    });
    if (letters) {
      const stops =
        sort === "title"
          ? [..."#ABCDEFGHIJKLMNOPQRSTUVWXYZ"]
          : [...new Set(rows.map((row) => row.stop).filter(Boolean))].sort();
      if (direction < 0) stops.reverse();
      return stops.map((value) => ({ value, count: rows.filter((row) => row.stop === value).length }));
    }
    rows.sort((a, b) => direction * (a.key < b.key ? -1 : a.key > b.key ? 1 : 0) || a.title.localeCompare(b.title));
    const from = params.get("from");
    const before = params.get("before");
    const after = params.get("after");
    const start = after
      ? rows.findIndex((row) => row.work.id === after) + 1
      : from
        ? Math.max(
            0,
            rows.findIndex((row) => row.stop === from),
          )
        : 0;
    const end = before ? rows.findIndex((row) => row.work.id === before) : rows.length;
    return {
      items: rows.slice(start, end).map((row) => row.work),
      start,
      total: rows.length,
      previous: start ? rows[start]?.work.id : undefined,
      next: before ? rows[end - 1]?.work.id : undefined,
    };
  }

  function inOrder(ids: string[], sort: string) {
    if (sort === "added") return recent().filter((id) => ids.includes(id));
    if (sort !== "title" && sort !== "release") return ids;
    const key = (id: string) => {
      const work = detail(id)!;
      return sort === "release" ? (work.date ?? String(work.year)) : sortTitle(work.title);
    };
    return [...ids].sort((a, b) => key(a).localeCompare(key(b)));
  }

  return {
    filmById: (id: string) => (isHere(lib, id) ? filmById(id) : undefined),
    episodes,
    movieIds,
    inOrder,
    original,
    related,
    pictures,
    libraryPage,
    libraries,
    detail,
    card,
    show,
    season,
    home,
    resume,
    top,
    myList,
    person,
    findPeople,
  };
}
