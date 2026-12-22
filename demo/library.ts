import type { components } from "../web/src/schema";
import { hasLabel, LABEL_AT_MOST, LABELS_AT_MOST } from "../web/src/limits/labelNames";
import { demoStorageKey } from "./clock";
import { badRequest, invalid } from "./respond";
import { keep } from "./storage";

type Schema = components["schemas"];
type Selection = Pick<Schema["Limits"], "libraries" | "hidden" | "shown" | "show" | "unrated">;
export type Collection = Pick<Schema["CollectionInfo"], "id" | "title" | "library" | "summary" | "sort"> & {
  works: string[];
  /** When it was made and last changed, for the Collections tab's sorts: 0 for the sample. */
  created: number;
  updated: number;
};
type Edit = {
  match?: string;
  fields?: Partial<Pick<Schema["WorkDetail"], "title" | "date" | "content_rating" | "genres" | "summary">>;
  artwork?: Record<string, string>;
};
/** What limits a profile's viewing, with its age today. */
export type Limits = Selection & { age: number | null };
export interface LibraryState {
  orderMovie?: { profile: string; made: number; removed?: boolean } | null;
  removedSample?: boolean;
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
      {
        id: "demo-open-movies",
        library: "movies",
        title: "Open Movies",
        works: [...movies],
        sort: "custom",
        created: 0,
        updated: 0,
      },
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
      Object.assign(lib, { orderMovie: null, removedSample: false }, saved ? JSON.parse(saved) : initial());
      last = saved;
      return true;
    } catch {
      return false;
    }
  }
  function saveLibrary() {
    const saved = JSON.stringify(lib);
    if (keep(key, saved)) last = saved;
  }
  reloadLibrary();
  return { lib, reloadLibrary, saveLibrary };
}

/** The labels in `value` as the server keeps them (trimmed, each once), or the answer refusing them for `field`. */
export function cleanLabels(value: unknown, field: string): string[] | Response {
  if (!Array.isArray(value) || !value.every((label) => typeof label === "string"))
    return badRequest("Send the labels.");
  const items: string[] = [];
  for (const label of value) {
    const name = label.trim();
    if (!name || [...name].length > LABEL_AT_MOST || /\p{Cc}/u.test(name))
      return invalid(field, "A label needs 1 to 255 characters, none of them unprintable.");
    if (!hasLabel(items, name)) items.push(name);
  }
  return items.length > LABELS_AT_MOST ? invalid(field, "A list can have at most 50 labels.") : items;
}

export function orderedLibraries<T extends { id: string }>(lib: LibraryState, limits: Limits | null, items: T[]) {
  return items
    .filter(({ id }) => limits?.libraries?.includes(id) ?? true)
    .sort((a, b) => lib.order.indexOf(a.id) - lib.order.indexOf(b.id));
}
