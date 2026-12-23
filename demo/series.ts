import films from "./media.json";

export const showId = "caminandes";
export const showTitle = "Caminandes";

/** The service worker reads this too, so a show's credits and rating stay in metadata.ts. */
export const series = [
  {
    id: showId,
    title: showTitle,
    year: 2013,
    summary: "Koro the llama explores Patagonia and meets a few obstacles along the way.",
    seasons: [
      films
        .filter((f) => f.episode !== null)
        .sort((a, b) => a.episode! - b.episode!)
        .map((f) => f.id),
    ],
  },
  {
    id: "short-takes",
    title: "Short Takes",
    year: 2020,
    summary:
      "An anthology of Blender shorts. Meet two art critics and a rabbit in season one, then take a ride through memories and into space.",
    /** An illustration of its own, titled in English, that ships with the demo. */
    poster: "short-takes.webp",
    seasons: [
      ["glass-half", "big-buck-bunny"],
      ["coffee-run", "wing-it"],
    ],
  },
];
export const showIds = series.map((show) => show.id);
export const seriesById = (id: string) => series.find((show) => show.id === id);
const isEpisodeFile = (media: string) => films.some((f) => f.id === media && f.episode !== null);
// An anthology's episode borrows a movie's file under an ID of its own, so watching it leaves the movie's place alone.
export const episodes = series.flatMap((show) =>
  show.seasons.flatMap((season, s) =>
    season.map((media, i) => ({
      id: isEpisodeFile(media) ? media : `${show.id}-${media}`,
      media,
      show: show.id,
      season: s + 1,
      number: i + 1,
    })),
  ),
);
export const episodeById = (id: string) => episodes.find((e) => e.id === id);
export const episodesOf = (id: string) => episodes.filter((e) => e.show === id);
export const mediaOf = (id: string) => episodeById(id)?.media ?? id;
export const artworkMedia = (id: string) => episodesOf(id)[0]?.media ?? mediaOf(id);
