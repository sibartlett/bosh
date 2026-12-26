import type { components } from "../web/src/schema";

type Schema = components["schemas"];
type Credit = Schema["CreditInfo"];
type CrewRole = "creator" | "director" | "writer" | "producer" | "composer";
type DemoRating = "All ages" | "7+" | "13+" | "16+";
type TitleMetadata = { date?: string; audioLanguage?: string; contentRating: DemoRating; credits: Credit[] };

// The server's rows for Canada, where the demo's is set (crates/catalog/src/ratings.rs), but for those named by an age.
const movieRatings: Record<string, number> = { G: 0, PG: 10, R: 18, A: 18 };
const showRatings: Record<string, number> = { G: 0, PG: 8, C: 0 };

/** The ratings a limit can be picked from. */
export const ratingSystems: Schema["RatingSystems"] = {
  items: [
    {
      country: "US",
      ratings: [
        { rating: "G", age: 0, meaning: "Suitable for all" },
        { rating: "PG", age: 10, meaning: "Suitable for 10 and over" },
        { rating: "PG-13", age: 13, meaning: "Suitable for 13 and over" },
        { rating: "R", age: 17, meaning: "Suitable for 17 and over" },
      ],
    },
  ],
};

/** The age a title's rating is for, as the server reads one: by name, else by the number in it. Null for unrated. */
export function ratedFor(rating: string | null | undefined, show = false): number | null {
  if (!rating) return null;
  if (rating === "All ages") return 0;
  const name = rating
    .trim()
    .replace(/^rated /i, "")
    .replace(/[ \-_/.]/g, "")
    .toUpperCase();
  const [first, other] = show ? [showRatings, movieRatings] : [movieRatings, showRatings];
  const age = first[name] ?? other[name] ?? Number.parseInt(/\d{1,3}/.exec(rating)?.[0] ?? "", 10);
  return age <= 21 ? age : null;
}

export function withinAge(rating: string | null | undefined, limit: number | null) {
  const age = ratedFor(rating);
  return limit === null || (age !== null && age <= limit);
}
type Biography = Pick<components["schemas"]["PersonDetail"], "biography" | "born" | "birthplace">;

export const biographies: Record<string, Biography> = {
  // https://www.encyclopedia.com/education/news-wires-white-papers-and-books/de-lint-derek-1950
  "derek-de-lint": {
    born: "1950-07-17",
    birthplace: "The Hague, Netherlands",
    biography:
      "Dutch film and television actor whose work includes Soldier of Orange, The Assault and Poltergeist: The Legacy.",
  },
  // https://en.wikipedia.org/wiki/Ton_Roosendaal
  "ton-roosendaal": {
    born: "1960-03-20",
    biography:
      "Dutch software developer and film producer who founded the Blender Foundation and helped launch Blender’s open movie projects.",
  },
};

export function foldName(value: string) {
  return value.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();
}

function personId(name: string) {
  return foldName(name)
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-|-$/g, "");
}

function cast(name: string, character: string): Credit {
  return { person: personId(name), name, role: "cast", character };
}

function crew(name: string, ...roles: CrewRole[]): Credit[] {
  return roles.map((role) => ({ person: personId(name), name, role }));
}

export const showMetadata: Record<string, TitleMetadata> = {
  caminandes: {
    // Llama Drama's, as its page on Wikimedia Commons (below) gives it.
    date: "2013-11-16",
    contentRating: "7+",
    credits: [
      ...crew("Pablo Vazquez", "creator"),
      ...crew("Francesco Siddi", "producer"),
      ...crew("Beorn Leonard", "writer"),
      ...crew("Jan Morgenstern", "composer"),
      ...crew("Torin Borrowdale", "composer"),
    ],
  },
  "short-takes": { date: "2008-05-30", contentRating: "7+", credits: [] },
};

// Principal credits come from the films' credit rolls and the linked project credits.
// Age ratings are illustrative metadata for the demo.
export const titleMetadata: Record<string, TitleMetadata> = {
  // https://studio.blender.org/projects/coffee-run/pages/credits/
  "coffee-run": {
    date: "2020-05-29",
    contentRating: "7+",
    credits: [
      ...crew("Hjalti Hjálmarsson", "director"),
      ...crew("Francesco Siddi", "producer"),
      ...crew("Ton Roosendaal", "producer"),
      ...crew("Hrafn Thoroddsen", "composer"),
    ],
  },
  // https://studio.blender.org/projects/wing-it/pages/credits/
  "wing-it": {
    date: "2023-09-12",
    contentRating: "7+",
    credits: [
      ...crew("Rik Schutte", "director", "writer"),
      ...crew("Fiona Cohen", "producer"),
      ...crew("Francesco Siddi", "producer"),
      ...crew("Ton Roosendaal", "producer"),
      ...crew("Mariana Calegari", "composer"),
    ],
  },
  // https://studio.blender.org/projects/charge/pages/credits/
  charge: {
    date: "2022-12-15",
    contentRating: "13+",
    credits: [
      ...crew("Hjalti Hjálmarsson", "director", "writer"),
      ...crew("Francesco Siddi", "producer"),
      ...crew("Ton Roosendaal", "producer"),
      ...crew("Torin Borrowdale", "composer"),
    ],
  },
  // https://studio.blender.org/blog/spring-spring-premiere/
  spring: {
    date: "2019-04-04",
    contentRating: "7+",
    credits: [
      ...crew("Andy Goralczyk", "director", "writer"),
      ...crew("Francesco Siddi", "producer"),
      ...crew("Ton Roosendaal", "producer"),
      ...crew("Torin Borrowdale", "composer"),
    ],
  },
  // https://studio.blender.org/projects/big-buck-bunny/pages/credits/
  "big-buck-bunny": {
    date: "2008-05-30",
    contentRating: "7+",
    credits: [
      ...crew("Sacha Goedegebure", "director", "writer"),
      ...crew("Ton Roosendaal", "producer"),
      ...crew("Jan Morgenstern", "composer"),
    ],
  },
  // https://www.blender.org/press/sprite-fright-open-movie/
  "sprite-fright": {
    date: "2021-10-29",
    audioLanguage: "eng",
    contentRating: "16+",
    credits: [
      cast("Valerie LaPointe", "Ellie"),
      cast("Gabriel Bisset-Smith", "Rex"),
      cast("Nicole Davis", "Victoria"),
      cast("Homer Todiwala", "Jay"),
      cast("Ed Kear", "Phil"),
      cast("Eric Peterson", "Elder Sprite"),
      ...crew("Matthew Luhn", "director", "writer"),
      ...crew("Hjalti Hjálmarsson", "director"),
      ...crew("Francesco Siddi", "producer"),
      ...crew("Ton Roosendaal", "producer"),
      ...crew("Ben J. Lee", "composer"),
    ],
  },
  // https://studio.blender.org/projects/tears-of-steel/pages/credits/
  "tears-of-steel": {
    date: "2012-09-26",
    audioLanguage: "eng",
    contentRating: "16+",
    credits: [
      cast("Derek de Lint", "Old Thom"),
      cast("Sergio Hasselbaink", "Barley"),
      cast("Rogier Schippers", "Captain"),
      cast("Vanja Rukavina", "Thom"),
      cast("Denise Rebergen", "Celia"),
      cast("Jody Bhe", "Djenghis"),
      cast("Chris Haley", "Tech head"),
      ...crew("Ian Hubert", "director", "writer"),
      ...crew("Ton Roosendaal", "producer"),
      ...crew("Joram Letwory", "composer"),
    ],
  },
  // https://studio.blender.org/projects/glass-half/pages/credits/
  "glass-half": {
    date: "2015-10-30",
    contentRating: "All ages",
    credits: [
      cast("Ryan Millar", "Max"),
      cast("Trista Mrema", "Min"),
      cast("Hjalti Hjálmarsson", "Steve"),
      ...crew("Beorn Leonard", "director", "writer"),
      ...crew("Ton Roosendaal", "producer"),
      ...crew("Bjarni Biering Margeirsson", "composer"),
    ],
  },
  // https://studio.blender.org/projects/elephants-dream/pages/credits/
  "elephants-dream": {
    date: "2006-03-24",
    audioLanguage: "eng",
    contentRating: "13+",
    credits: [
      cast("Cas Jansen", "Emo"),
      cast("Tygo Gernandt", "Proog"),
      ...crew("Bassam Kurdali", "director"),
      ...crew("Ton Roosendaal", "producer"),
      ...crew("Jan Morgenstern", "composer"),
    ],
  },
  // https://durian.blender.org/about/
  sintel: {
    date: "2010-09-30",
    audioLanguage: "eng",
    contentRating: "13+",
    credits: [
      cast("Halina Reijn", "Sintel"),
      cast("Thom Hoffman", "Shaman"),
      ...crew("Colin Levy", "director"),
      ...crew("Esther Wouda", "writer"),
      ...crew("Ton Roosendaal", "producer"),
      ...crew("Jan Morgenstern", "composer"),
    ],
  },
  // https://www.filmfestival.nl/en/film/cosmos-laundromat
  "cosmos-laundromat": {
    date: "2015-08-10",
    audioLanguage: "eng",
    contentRating: "16+",
    credits: [
      cast("Pierre Bokma", "Franck"),
      cast("Reinout Scholten van Aschat", "Victor"),
      ...crew("Mathieu Auvray", "director"),
      ...crew("Esther Wouda", "writer"),
      ...crew("Ton Roosendaal", "producer"),
      ...crew("Sebastian Krause", "composer"),
    ],
  },
  // https://studio.blender.org/projects/dailydweebs/pages/credits/
  "the-daily-dweebs": {
    contentRating: "7+",
    credits: [
      ...crew("Hjalti Hjálmarsson", "director"),
      ...crew("Francesco Siddi", "producer"),
      ...crew("Ton Roosendaal", "producer"),
      ...crew("Bjarni Biering Margeirsson", "composer"),
    ],
  },
  // https://studio.blender.org/blog/hero-presenting-hero-blender-grease-pencil-showcase/
  hero: {
    date: "2018-04-16",
    contentRating: "13+",
    credits: [
      ...crew("Daniel Martínez Lara", "director"),
      ...crew("Francesco Siddi", "producer"),
      ...crew("Óscar Araujo", "composer"),
    ],
  },
  // https://studio.blender.org/projects/agent-327/pages/credits/
  "agent-327": {
    date: "2017-05-15",
    contentRating: "13+",
    credits: [
      ...crew("Colin Levy", "director"),
      ...crew("Hjalti Hjálmarsson", "director"),
      ...crew("Ton Roosendaal", "producer"),
      ...crew("Vidjay Beerepoot", "composer"),
    ],
  },
  // https://studio.blender.org/projects/singularity/pages/credits/
  singularity: {
    date: "2026-05-11",
    contentRating: "7+",
    credits: [
      ...crew("Andy Goralczyk", "director", "writer"),
      ...crew("Fiona Cohen", "producer"),
      ...crew("Francesco Siddi", "producer"),
      ...crew("Dario Vero", "composer"),
    ],
  },
  // https://commons.wikimedia.org/wiki/File:Caminandes-_Llama_Drama_-_Short_Movie.ogv
  "llama-drama": {
    contentRating: "All ages",
    credits: [
      ...crew("Pablo Vazquez", "director"),
      ...crew("Francesco Siddi", "producer"),
      ...crew("Jan Morgenstern", "composer"),
    ],
  },
  // https://studio.blender.org/projects/caminandes-2/pages/credits/
  "gran-dillama": {
    date: "2013-11-22",
    contentRating: "7+",
    credits: [
      ...crew("Pablo Vazquez", "director"),
      ...crew("Beorn Leonard", "writer"),
      ...crew("Francesco Siddi", "producer"),
      ...crew("Jan Morgenstern", "composer"),
    ],
  },
  // https://studio.blender.org/projects/caminandes-3/pages/credits/
  llamigos: {
    date: "2016-01-29",
    contentRating: "7+",
    credits: [
      ...crew("Pablo Vazquez", "director"),
      ...crew("Ton Roosendaal", "producer"),
      ...crew("Torin Borrowdale", "composer"),
    ],
  },
};

// More like this, in viewing order. The demo has only one series.
export const relatedMovies: Record<string, string[]> = {
  "coffee-run": ["cosmos-laundromat", "glass-half", "the-daily-dweebs", "hero", "wing-it"],
  "wing-it": ["the-daily-dweebs", "big-buck-bunny", "singularity", "agent-327", "glass-half"],
  charge: ["tears-of-steel", "elephants-dream", "agent-327", "hero", "singularity"],
  spring: ["sintel", "hero", "singularity", "cosmos-laundromat", "big-buck-bunny"],
  "big-buck-bunny": ["the-daily-dweebs", "wing-it", "sprite-fright", "glass-half", "spring"],
  "sprite-fright": ["big-buck-bunny", "cosmos-laundromat", "spring", "agent-327", "wing-it"],
  "tears-of-steel": ["charge", "elephants-dream", "agent-327", "singularity", "coffee-run"],
  "glass-half": ["coffee-run", "the-daily-dweebs", "wing-it", "agent-327", "big-buck-bunny"],
  "elephants-dream": ["tears-of-steel", "charge", "cosmos-laundromat", "singularity", "sintel"],
  sintel: ["spring", "hero", "singularity", "cosmos-laundromat", "elephants-dream"],
  "cosmos-laundromat": ["elephants-dream", "singularity", "coffee-run", "spring", "sintel"],
  "the-daily-dweebs": ["wing-it", "big-buck-bunny", "glass-half", "coffee-run", "singularity"],
  hero: ["sintel", "spring", "charge", "singularity", "agent-327"],
  "agent-327": ["charge", "tears-of-steel", "wing-it", "glass-half", "sprite-fright"],
  singularity: ["spring", "cosmos-laundromat", "wing-it", "sintel", "elephants-dream"],
};

// Illustrative audience and critic scores out of ten, not ratings from an outside service.
export const scores: Record<string, [number, number]> = {
  "big-buck-bunny": [9.2, 8.1],
  "wing-it": [8.6, 7.7],
  "glass-half": [7.1, 8.3],
  "coffee-run": [7.8, 7.4],
  spring: [9, 9.4],
  sintel: [8.9, 9.6],
  "agent-327": [8.3, 8],
  "sprite-fright": [8.5, 8.7],
  "cosmos-laundromat": [7.7, 9],
  "tears-of-steel": [7.2, 7.3],
  "elephants-dream": [6.9, 8.5],
  "the-daily-dweebs": [7.6, 7],
  hero: [7.5, 7.9],
  singularity: [8, 8.9],
  charge: [8.1, 8.2],
  caminandes: [9.1, 8.8],
  "short-takes": [8.2, 9.1],
};
