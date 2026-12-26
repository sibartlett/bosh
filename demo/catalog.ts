import type { components } from "../web/src/schema";
import { hasLabel } from "../web/src/limits/labelNames";
import {
  artworkMedia,
  episodeById,
  episodes as allEpisodes,
  episodesOf,
  seriesById,
  series as allSeries,
  showIds,
  mediaOf,
} from "./series";
import { day } from "./clock";
import films from "./media.json";
import artwork from "./artwork.json";
import { biographies, foldName, ratedFor, relatedMovies, scores, showMetadata, titleMetadata } from "./metadata";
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
export const movies = { id: "movies", name: "Movies", kind: "movies", language: "en", works: allMovieIds.length };
export const shows = { id: "shows", name: "TV Shows", kind: "shows", language: "en", works: showIds.length };
// The order these titles arrived on the sample server, independent of their release dates.
const arrivalOrder = [
  ...new Set([
    "wing-it",
    "singularity",
    "charge",
    "spring",
    "big-buck-bunny",
    "sprite-fright",
    ...allMovieIds,
    ...showIds,
  ]),
];
const featuredLimit = 6;
/** How many times it's been watched. A visit saved before the demo counted has only whether it was. */
export const timesWatched = (watch?: WatchState) => watch?.times ?? Number(watch?.watched ?? false);

/** An address under the demo's base. */
export const demoUrl = (path: string) => `${import.meta.env.BASE_URL ?? "/demo/"}${path}`;
export const mediaUrl = (file: string) => demoUrl(`media/${file}`);

/** A title as the server sorts it: folded, without its leading article. */
const sortTitle = (title: string) => foldName(title.trim()).replace(/^(the|a|an) +/, "");

const artworkPicture = (picture: (typeof artwork)[number], width = 0, height = 0): Schema["PictureInfo"] => {
  const file = artworkFile(picture);
  return { address: mediaUrl(file), hash: file, width: picture.width ?? width, height: picture.height ?? height };
};
/** The demo’s own illustrations ship with the app, outside the media bucket. */
export const bundledPoster = (file: string) => ({ address: demoUrl(file), hash: file, width: 600, height: 900 });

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
const illustrated = new Set<string>();
for (const { id, poster } of allSeries) {
  if (!poster) continue;
  posters.set(id, bundledPoster(poster));
  illustrated.add(poster);
}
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
/** What the server's ladder makes at each height, picture and sound, in kbit/s. */
const ladder = [
  ["1080p", 1080, 8192],
  ["720p", 720, 4192],
  ["540p", 540, 2192],
  ["360p", 360, 892],
] as const;

/** The sizes a copy's download can be made at, none larger than its picture. */
const downloadSizes = (copy: Schema["CopyInfo"]): Schema["DownloadSizeInfo"][] => {
  const lines = Math.max(copy.height ?? 0, Math.round(((copy.width ?? 0) * 9) / 16));
  return ladder
    .filter(([size, height]) => height <= lines || size === "360p")
    .map(([size, , kbps]) => ({ size, copy: copy.id, kbps }));
};

const withPortraits = (credits: Schema["CreditInfo"][]) =>
  credits.map((credit) => ({
    ...credit,
    photo: portraits.get(credit.person),
  }));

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
  // A movie its labels or age rating hide must not reappear as an anthology episode.
  const hiding = (work: string) =>
    limits.hidden?.filter((label) => hasLabel(labelsOf(work), label) || hasLabel(labelsOf(mediaOf(work)), label)) ?? [];
  const labelled = (names: string[]) =>
    names.length ? `It’s labeled ${names.join(", ")}, which ${name} never sees.` : undefined;
  /** Why the age limit hides a title, or a movie an anthology plays. */
  const aged = (work: string, isShow = false) => {
    if (age === null) return;
    const { match, fields } = lib.edits[work] ?? {};
    const own = (showMetadata[match ?? work] ?? titleMetadata[match ?? work])?.contentRating;
    const rating = fields?.content_rating !== undefined ? fields.content_rating : own;
    const rated = ratedFor(rating, isShow);
    if (rated === null) return unrated ? undefined : `It isn’t rated, and ${name} doesn’t see unrated works.`;
    if (rated > age) return `Rated ${rating}, above ${name}’s age limit of ${age}.`;
  };
  const past = (work: string) => shown?.some((label) => hasLabel(labelsOf(work), label));
  const ownReason = ({ id, media, show }: { id: string; media: string; show: string }) =>
    labelled(hiding(id)) ?? (media !== id && !past(show) && !past(media) ? aged(media) : undefined);
  const episode = episodeById(id);
  if (episode) return reasonHidden(lib, limits, episode.show) ?? ownReason(episode);
  const series = seriesById(id);
  const library = series ? shows : movies;
  if (libraries && !libraries.includes(library.id)) return `It’s in ${library.name}, which ${name} doesn’t see.`;
  const label = labelled(hiding(id));
  if (label) return label;
  if (series && episodesOf(id).every((episode) => hiding(episode.id).length))
    return `A label hides each of its episodes from ${name}.`;
  if (series && episodesOf(id).every(ownReason)) return `Each of its episodes is hidden from ${name}.`;
  if (past(id)) return;
  if (show === "instead" && shown?.length) return `${name} sees only works labeled ${shown.join(", ")}.`;
  return aged(id, !!series);
}

export function catalog(
  assets: Assets,
  state: State,
  startedAt: number,
  lib: LibraryState,
  { owner, limits }: { owner: boolean; limits: Limits | null },
) {
  const matched = (file: string) => lib.edits[file]?.match ?? file;
  const sees = (id: string) => !reasonHidden(lib, limits, id);
  const movieIds = allMovieIds.filter(sees);
  const visibleShows = showIds.filter(sees);
  const showSource = (id: string) => seriesById(matched(id)) ?? seriesById(id)!;
  const seriesTitle = (id: string) => lib.edits[id]?.fields?.title ?? showSource(id).title;
  const movieLibrary = { ...movies, works: movieIds.length };
  const showLibrary = { ...shows, works: visibleShows.length };
  const libraries = orderedLibraries(lib, limits, [movieLibrary, showLibrary]);
  // A frame of the video itself, whatever its title is matched to.
  const frameOf = (id: string): Schema["PictureInfo"] => {
    const asset = assets[id];
    if (!asset) throw new Error(`Missing media for ${id}`);
    return { address: mediaUrl(stillFile(id)), hash: id, width: asset.width, height: asset.height };
  };
  const playable = [...movieIds, ...allEpisodes.map((e) => e.id).filter(sees)].map((id) => {
    const media = mediaOf(id);
    const asset = assets[media];
    if (!asset) throw new Error(`Missing media for ${id}`);
    const source = films.find((item) => item.id === lib.edits[id]?.match) ?? films.find((item) => item.id === media)!;
    const metadata = titleMetadata[source.id];
    if (!metadata) throw new Error(`Missing metadata for ${id}`);
    const { width, height, duration } = asset;
    const frame = frameOf(media);
    const picture = backdrops.get(source.id) ?? frame;
    const part = episodeById(id);
    const episode = part
      ? { id: part.show, title: seriesTitle(part.show), season: part.season, number: part.number }
      : null;
    const library = episode ? showLibrary : movieLibrary;
    const copy: Schema["CopyInfo"] = {
      id: `${id}-copy`,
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
      download_subtitles: [],
      download_usual: [],
    };
    if (id === sampleEpisode) addSampleTracks(copy, sampleChoicesOf(state));
    // As the server sums the copy up.
    const formats: Schema["FormatsInfo"] = {
      pictures: [{ width, height, dynamic_range: "sdr" }],
      audio: copy.audio_tracks.map(({ language, channels }) => ({ language, channels })),
      audio_description: false,
    };
    const credits = withPortraits(metadata.credits);
    return {
      ...source,
      id,
      media,
      source: source.id,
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
  /** How many whole minutes `ids` run in all; a show counts for none, as on the server. */
  const runTime = (ids: string[]) =>
    Math.floor(ids.reduce((total, id) => total + (filmById(id)?.duration ?? 0), 0) / 60_000) || undefined;
  const episodes = playable.filter((film) => film.episode);
  const inShow = (id: string, season?: number) =>
    episodes.filter((film) => film.episode?.id === id && (season === undefined || film.episode.season === season));
  /** The day a show's newest episode came out; "" with none dated. */
  const latestEpisode = (id: string) => {
    const today = localDate(startedAt);
    const dates = inShow(id).flatMap((film) => film.metadata.date ?? []);
    return (
      dates
        .filter((date) => date <= today)
        .sort()
        .at(-1) ?? ""
    );
  };
  const seasonNumbers = (id: string) => [...new Set(inShow(id).map((f) => f.episode!.season))];
  const seen = (id: string) => state.watch[id]?.watched ?? false;
  const resume = (id: string): Schema["ResumeInfo"] | null => {
    const watch: WatchState | undefined = state.watch[id];
    const film = filmById(id);
    // A place from before it was marked watched is held; one since is of a rewatch.
    const held = watch?.watched && (watch.played ?? 0) <= (watch.at ?? Infinity);
    return film && watch && !held && watch.position >= 1000
      ? { position_ms: watch.position, duration_ms: film.duration }
      : null;
  };
  /**
   * Whether a queue that comes to a title, as its show's Play, begins it though it has a place: seen
   * before, and another of its show's finished since (specs/catalog.md#next-up).
   */
  const beginsInTurn = (id: string) => {
    const show = filmById(id)?.episode?.id;
    if (!show || !seen(id) || !resume(id)) return false;
    return inShow(show).some(
      (film) => seen(film.id) && (state.watch[film.id]?.at ?? 0) > (state.watch[id]?.played ?? 0),
    );
  };
  const top = [...movieIds, ...visibleShows];
  /** Titles as they were added, the latest first: a requested one leads once it's here. */
  const recent = () => {
    const arrived = lib.request && isHere(lib, requestableMovie) ? [requestableMovie] : [];
    return [...new Set([...arrived, ...arrivalOrder])].filter((id) => top.includes(id));
  };
  // Home's rows hold only what's here (specs/catalog.md).
  const recentHere = () => recent().filter((id) => isHere(lib, id));
  const watchedEpisodes = (id: string, season?: number) => inShow(id, season).filter((film) => seen(film.id)).length;
  /** Whether any of a title has been watched: for a show, any of its episodes. */
  const begun = (id: string) =>
    seen(id) || !!resume(id) || inShow(id).some((film) => seen(film.id) || !!resume(film.id));
  const following = (id: string) => state.follows?.[id] ?? (state.list.includes(id) || begun(id));
  function original(id: string): Schema["WorkDetail"] | undefined {
    const common = {
      id,
      ...logos.get(matched(id)),
      available: isHere(lib, id),
      origin: "owners_own",
      audience_rating: scores[matched(id)]?.[0],
      genres: ["Animation"],
      // The open films' studio, in Amsterdam.
      studios: ["Blender Studio"],
      countries: ["NL"],
      ids: top.includes(id) ? [{ provider: "local", value: matched(id) }] : [],
      listable: top.includes(id),
      in_my_list: state.list.includes(id),
      // Only the household's main profile sees them.
      labels: owner ? lib.labels[id] : undefined,
      watched: seen(id),
      resume: resume(id),
      begins_in_turn: beginsInTurn(id),
      rating: state.ratings?.[id] ?? null,
    };
    if (visibleShows.includes(id)) {
      const source = showSource(id);
      const { date, credits, contentRating } = showMetadata[source.id]!;
      const first = artworkMedia(source.id);
      return {
        ...common,
        following: following(id),
        credits: withPortraits(credits),
        kind: "show",
        title: source.title,
        year: source.year,
        date,
        content_rating: contentRating,
        summary: source.summary,
        library: showLibrary,
        poster: posters.get(source.id) ?? frameOf(first),
        backdrop: backdrops.get(first) ?? frameOf(first),
        copies: [],
        downloads: [],
        downloads_for: [],
        formats: { pictures: [], audio: [], audio_description: false },
        watched: watchedEpisodes(id) === inShow(id).length,
      };
    }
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
        downloads: common.available ? downloadSizes(film.copy) : [],
        // Each has one copy, so any language takes it.
        downloads_for: [],
        formats: film.formats,
        show: film.episode,
      }
    );
  }

  function pictures(id: string, work: Schema["WorkDetail"]) {
    const frame = frameOf(artworkMedia(id));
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
          source: picture.hash === frame.hash ? "generated" : "local",
          language: illustrated.has(picture.hash) ? "en" : undefined,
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
    Object.assign(work, edit.fields);
    if (edit.fields?.date) work.year = Number(edit.fields.date.slice(0, 4));
    return work;
  }

  /** More like this: the related titles' own files, whichever those are matched to now. */
  const related = (id: string) => {
    return (relatedMovies[matched(id)] ?? []).flatMap((title) =>
      movieIds.filter((file) => file !== id && matched(file) === title),
    );
  };

  function card(id: string): Schema["WorkInfo"] {
    const work = detail(id)!;
    const film = filmById(id);
    return {
      ...work,
      copies: work.kind === "show" ? inShow(id).length : work.copies.length,
      ...(work.kind === "show"
        ? {
            seasons: seasonNumbers(id).length,
            watched_episodes: watchedEpisodes(id),
            left: inShow(id).length - watchedEpisodes(id),
          }
        : {}),
      ...(film?.episode
        ? {
            episode: {
              show: film.episode.id,
              show_title: film.episode.title,
              season: film.episode.season,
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
  // The newest place, seen before or not, unless an episode was finished since; else the first unseen.
  const nextEpisode = (list: typeof episodes) => {
    const played = (film: (typeof episodes)[number]) => state.watch[film.id]?.played ?? 0;
    const finished = Math.max(0, ...list.map((film) => state.watch[film.id]?.at ?? 0));
    const [place] = list.filter((film) => resume(film.id)).sort((a, b) => played(b) - played(a));
    if (place && played(place) >= finished) return place;
    // The one after the last finished, or the first unseen after the furthest seen.
    const last = finished ? list.map((film) => state.watch[film.id]?.at).lastIndexOf(finished) : -1;
    const next = list[last + 1];
    if (next && !seen(next.id)) return next;
    return list[list.map((film) => seen(film.id)).lastIndexOf(true) + 1];
  };
  function comingFor(id: string) {
    const parts = episodesOf(id);
    const last = parts.at(-1)!;
    return {
      id: `${id}-episode-${parts.length + 1}`,
      season: last.season,
      number: last.number + 1,
      title: `Episode ${last.number + 1}`,
      airs: localDate(startedAt + (COMING_IN_DAYS + showIds.indexOf(id)) * day),
    };
  }
  function show(id: string): Schema["ShowDetail"] {
    const episodes = inShow(id);
    const here = nextEpisode(episodes);
    const next = here ?? episodes[0]!;
    // It plays from the start, whatever place an old rewatch left.
    const place = beginsInTurn(next.id) ? null : resume(next.id);
    const watched = watchedEpisodes(id);
    const work = detail(id)!;
    return {
      ...work,
      first_aired: work.date,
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
      seasons: seasonNumbers(id).map((number) => {
        const count = inShow(id, number).length;
        const watched = watchedEpisodes(id, number);
        return {
          id: `${id}-season-${number}`,
          number,
          title: `Season ${number}`,
          episodes: count + Number(comingFor(id).season === number),
          aired: count,
          copied: count,
          available: count,
          missing: 0,
          watched,
          left: count - watched,
          poster: work.poster,
        };
      }),
      next: {
        id: next.id,
        season: next.episode!.season,
        number: next.episode!.number,
        title: detail(next.id)!.title,
        duration_ms: next.duration,
        resume: place,
        why: !here && watched ? "caught_up" : place ? "resume" : watched === 0 ? "start" : "next",
      },
    };
  }

  function season(id: string, number: number): Schema["SeasonDetail"] {
    const coming = comingFor(id);
    const episodes = inShow(id, number);
    return {
      id: `${id}-season-${number}`,
      show: id,
      title: `Season ${number}`,
      number,
      poster: detail(id)!.poster,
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
        ...(coming.season === number
          ? [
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
            ]
          : []),
      ],
    };
  }

  function comingSoon(): Schema["HomeRow"][] {
    const episodes = visibleShows.filter(following).flatMap((id) => {
      const coming = comingFor(id);
      return inShow(id, coming.season).length ? [{ ...coming, show: card(id) }] : [];
    });
    return episodes.length ? [{ kind: "coming_soon", title: "Coming soon", items: [], episodes }] : [];
  }

  /**
   * Because you watched: the film last watched to the end that has
   * recommendations, and those of them not watched, begun or featured.
   */
  function becauseYouWatched(continuing: string[], featured: string[]): Schema["HomeRow"][] {
    const when = (id: string) => state.watch[id]?.at ?? 0;
    const from = Object.keys(state.watch)
      .filter((id) => seen(id) && movieIds.includes(id) && related(id).length)
      .reduce<string | undefined>((last, id) => (last === undefined || when(id) >= when(last) ? id : last), undefined);
    if (!from) return [];
    const items = related(from)
      .filter((id) => isHere(lib, id) && !seen(id) && !continuing.includes(id) && !featured.includes(id))
      .map(card);
    if (items.length === 0) return [];
    return [{ kind: "because_you_watched", title: `Because you watched ${detail(from)!.title}`, from, items }];
  }

  /**
   * Home's carousel: the latest titles not watched, taken off Continue
   * Watching or on it (`continuing`), its libraries taking turns.
   */
  function featuredBeside(continuing: typeof playable): string[] {
    const onTheRow = new Set(continuing.map((film) => film.episode?.id ?? film.id));
    const fresh = recentHere().filter((id) => !onTheRow.has(id) && !detail(id)?.watched && !state.watch[id]?.hidden);
    const queues = libraries.map(({ id }) => fresh.filter((work) => detail(work)?.library?.id === id));
    return fresh.flatMap((_, turn) => queues.flatMap((queue) => queue.slice(turn, turn + 1))).slice(0, featuredLimit);
  }

  function home(library?: string, pinned: Schema["HomeRow"][] = []): Schema["Home"] {
    const inLibrary = (id: string) => !library || detail(id)?.library?.id === library;
    const next = new Set(visibleShows.map((id) => nextEpisode(inShow(id))));
    const continuing = playable.filter((film) => {
      if (!isHere(lib, film.id) || !inLibrary(film.id) || state.watch[film.id]?.hidden) return false;
      if (!film.episode) return !!resume(film.id);
      const show = film.episode.id;
      return next.has(film) && !state.watch[show]?.hidden && (!!resume(film.id) || watchedEpisodes(show) > 0);
    });
    const featured = library ? [] : featuredBeside(continuing);
    return {
      featured: featured.map((id) => ({
        work: card(id),
        ...(visibleShows.includes(id)
          ? { library: shows.id, season: seasonNumbers(id).at(-1) }
          : { library: movies.id }),
      })),
      rows: [
        { kind: "continue_watching", title: "Continue Watching", items: continuing.map((film) => card(film.id)) },
        ...(!library
          ? becauseYouWatched(
              continuing.map((film) => film.id),
              featured,
            )
          : []),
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
    const hasStops = ["title", "year", "released", "latest_episode", "added", "last_watched"].includes(sort);
    if (letters && !hasStops) return [];
    const direction = params.get("descending") === "true" ? -1 : 1;
    const rows = items.map((work, index) => {
      const title = sortTitle(work.title);
      const film = filmById(work.id);
      const ids = work.kind === "show" ? inShow(work.id).map((film) => film.id) : [work.id];
      const at = Math.max(...ids.map((id) => state.watch[id]?.at ?? 0));
      const ratings = scores[matched(work.id)];
      let date = String(work.year);
      if (sort === "added") date = localDate(startedAt - recent().indexOf(work.id) * day);
      else if (sort === "last_watched") date = at ? localDate(at) : "";
      else if (sort === "released") date = detail(work.id)?.date ?? date;
      else if (sort === "latest_episode") date = latestEpisode(work.id);
      const stop = sort === "title" ? (title[0]?.toUpperCase().match(/^[A-Z]$/)?.[0] ?? "#") : date.slice(0, 4);
      function key() {
        switch (sort) {
          case "title":
            return stop + title;
          case "year":
          case "released":
          case "latest_episode":
          case "added":
            return date;
          case "last_watched":
            return at;
          case "duration":
            return film?.duration ?? inShow(work.id).reduce((total, f) => total + f.duration, 0);
          case "times_watched":
            return ids.reduce((total, id) => total + timesWatched(state.watch[id]), 0);
          case "audience_rating":
            return ratings?.[0] ?? 0;
          case "critic_rating":
            return ratings?.[1] ?? 0;
          case "content_rating":
            return ratedFor(detail(work.id)?.content_rating, work.kind === "show") ?? 0;
          case "random":
            return (index * 17 + startedAt) % 31;
          default:
            return 0;
        }
      }
      return { work, title, stop, key: key() };
    });
    function counts() {
      if (!hasStops) return [];
      const stops =
        sort === "title"
          ? [..."#ABCDEFGHIJKLMNOPQRSTUVWXYZ"]
          : [...new Set(rows.map((row) => row.stop).filter(Boolean))].sort();
      if (direction < 0) stops.reverse();
      return stops.map((value) => ({ value, count: rows.filter((row) => row.stop === value).length }));
    }
    if (letters) return counts();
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
      stops: params.get("include_stops") === "true" ? counts() : undefined,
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
    inShow,
    begun,
    following,
    visibleShows,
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
    beginsInTurn,
    top,
    myList,
    person,
    findPeople,
    runTime,
  };
}
