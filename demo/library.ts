import type { components } from "../web/src/schema";
import { hasLabel } from "../web/src/limits/labelNames";
import { demoStorageKey } from "./clock";
import { withinAge } from "./metadata";

type Schema = components["schemas"];
export type Selection = Pick<Schema["Limits"], "libraries" | "hidden" | "shown" | "show" | "unrated">;
export type Collection = Pick<Schema["CollectionInfo"], "id" | "title" | "library" | "summary" | "sort"> & {
  works: string[];
};
export type Edit = {
  match?: string;
  fields?: Partial<Pick<Schema["WorkDetail"], "title" | "date" | "content_rating" | "genres" | "summary">>;
  artwork?: Record<string, string>;
};
export interface LibraryState {
  labels: Record<string, string[]>;
  edits: Record<string, Edit>;
  order: string[];
  collections: Collection[];
  rows: Record<string, string[]>;
  child: Selection;
}

const key = demoStorageKey + ":library";
export function loadLibrary(movies: string[], labels: LibraryState["labels"]) {
  const initial = (): LibraryState => ({
    labels: { ...labels },
    edits: {},
    order: ["movies", "shows"],
    collections: [
      { id: "demo-open-movies", library: "movies", title: "Open Movies", works: [...movies], sort: "custom" },
    ],
    rows: { home: [], movies: [], shows: [] },
    child: { libraries: null, hidden: [], shown: [], show: "as_well", unrated: false },
  });
  const lib = initial();
  let last: string | null = null;
  // Another tab can change access while Maya is watching.
  function reloadLibrary() {
    try {
      const saved = localStorage.getItem(key);
      if (saved === last) return false;
      Object.assign(lib, saved ? JSON.parse(saved) : initial());
      last = saved;
      return true;
    } catch {
      return false;
    }
  }
  function saveLibrary() {
    try {
      const saved = JSON.stringify(lib);
      localStorage.setItem(key, saved);
      last = saved;
    } catch {
      /* Changes still apply to this visit. */
    }
  }
  reloadLibrary();
  return { lib, reloadLibrary, saveLibrary };
}

export function hiddenLabel(lib: LibraryState, id: string) {
  return lib.child.hidden?.some((label) => hasLabel(lib.labels[id] ?? [], label));
}

/** The same explanation for the limits preview and the catalog Maya can play. */
export function hiddenBy(
  library: LibraryState,
  id: string,
  source: string,
  rating: string | null | undefined,
  age: number | null,
) {
  const { libraries, shown, show, unrated } = library.child;
  if (libraries && !libraries.includes(source)) return "This library is not shared.";
  const labels = library.labels[id] ?? [];
  if (hiddenLabel(library, id)) return "A hidden label applies.";
  if (shown?.some((label) => hasLabel(labels, label))) return;
  if (show === "instead" && shown?.length) return "None of the required labels apply.";
  if (!rating && !unrated && age !== null) return "Unrated works are hidden.";
  if (rating && !withinAge(rating, age)) return "Rated " + rating + ", above the age limit of " + age + ".";
}

export function orderedLibraries<T extends { id: string }>(lib: LibraryState, child: boolean, items: T[]) {
  return items
    .filter((l) => !child || !lib.child.libraries || lib.child.libraries.includes(l.id))
    .sort((a, b) => lib.order.indexOf(a.id) - lib.order.indexOf(b.id));
}
