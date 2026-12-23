import type { components } from "../web/src/schema";
import { hasLabel, LABEL_AT_MOST, LABELS_AT_MOST } from "../web/src/limits/labelNames";
import { demoStorageKey } from "./clock";
import { badRequest, invalid } from "./respond";
import { keep } from "./storage";

type Schema = components["schemas"];
type Selection = Pick<Schema["Limits"], "libraries" | "hidden" | "shown" | "show" | "unrated" | "wanting">;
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
/** What limits a profile's viewing, with its age today and its name, for saying why a title is hidden. */
export type Limits = Selection & { age: number | null; name: string };
export interface LibraryState {
  /** The request for the one title that isn't here. Dismissed, it's off Requests with the title kept. */
  request: { profile: string; made: number; dismissed?: boolean } | null;
  /** Whether the sample request for Spring was taken off Requests. */
  sampleDismissed: boolean;
  labels: Record<string, string[]>;
  edits: Record<string, Edit>;
  order: string[];
  collections: Collection[];
  /** An omitted poster uses the illustration, null uses Automatic and a film ID uses its poster. */
  box: { hidden: boolean; poster?: string | null; backdrop: boolean };
  rows: Record<string, string[]>;
  child: Selection;
}

/** The one title that isn't here to begin with, for a visitor to request. */
export const requestableMovie = "the-daily-dweebs";
/** When a request made at `made` has its title here. */
export const arrivesAt = (made: number) => made + 20_000;
/** Whether a title is in the library: the requestable one only once its request has come in. */
export const isHere = ({ request }: LibraryState, id: string) =>
  id !== requestableMovie || (!!request && Date.now() >= arrivesAt(request.made));
export const onItsWay = (lib: LibraryState) => !!lib.request && !isHere(lib, requestableMovie);

const key = demoStorageKey + ":library";
export function loadLibrary(movies: string[], labels: LibraryState["labels"]) {
  const initial = (): LibraryState => ({
    request: null,
    sampleDismissed: false,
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
    box: { hidden: false, backdrop: true },
    rows: { home: [], movies: [], shows: [] },
    child: { libraries: null, hidden: [], shown: [], show: "as_well", unrated: false, wanting: false },
  });
  const lib = initial();
  let last: string | null = null;
  // Another tab can change access while Maya is watching.
  function reloadLibrary() {
    try {
      const saved = localStorage.getItem(key);
      if (saved === last) return false;
      const fresh = initial();
      const kept: Partial<LibraryState> = saved ? JSON.parse(saved) : {};
      // A limit added since it was saved starts as it does for a new visitor.
      Object.assign(lib, fresh, kept, { child: { ...fresh.child, ...kept.child } });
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
