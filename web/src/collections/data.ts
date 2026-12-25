// Collections and playlists (specs/catalog.md#collections-and-playlists;
// DESIGN.md#collections-and-playlists): what the server keeps of them, how
// they're asked for and changed, and what shows them is brought up to
// date after each change.
import type { QueryClient } from "@tanstack/react-query";
import { api, call, isAdmin, type Me } from "../api";
import type { components } from "../schema";
import { allPages } from "../ui";
import { pagedQuery } from "../queries";

export type Collection = components["schemas"]["CollectionInfo"];
export type Playlist = components["schemas"]["PlaylistInfo"];
export type NewCollection = components["schemas"]["NewCollectionRequest"];
export type CollectionChange = components["schemas"]["CollectionChangeRequest"];

/** How many of a collection's works a page asks for. */
export const WORKS_PAGE = 120;

/** The most a page holds (specs/api.md#listings): what reading a whole list asks for each time. */
export const WHOLE_PAGE = 200;

/** Every item of a list read a page at a time, each page asked for after the one before. */
function whole<T>(page: (after: string) => Promise<{ items: T[]; next?: string | null }>): Promise<T[]> {
  return allPages(async (after) => {
    const read = await page(after);
    return { items: read.items, next: read.next ?? undefined };
  });
}

/**
 * Where a moved entry or work goes (specs/api.md#listings): right after
 * another, so what isn't loaded stays where it is, or first.
 */
export type Position = { index: 0 } | { after: string };

/**
 * Where `key` goes when a list shown as `keys` (a prefix of the whole one)
 * has it moved to `to`, its place in the new order: right after the one now
 * before it, or first at the top.
 */
export function movedTo(keys: readonly string[], key: string, to: number): Position {
  const before = keys.filter((k) => k !== key)[to - 1];
  return to <= 0 || before === undefined ? { index: 0 } : { after: before };
}

/** The sorts a collection's page offers: its own order first. */
export const COLLECTION_SORTS = ["custom", "release", "title", "added"] as const;
export type CollectionSort = (typeof COLLECTION_SORTS)[number];

/** The orders a library's Collections tab offers: A to Z first. */
export const LIBRARY_SORTS = ["title", "added", "updated"] as const;
export type LibrarySort = (typeof LIBRARY_SORTS)[number];

/** A page of a library's collections, in an order (A to Z unless asked), those whose name holds `find` alone if asked. */
export function libraryCollectionsPage(
  library: string,
  sort: LibrarySort,
  find: string,
  after: string,
  limit?: number,
) {
  return call(
    api.GET("/api/v1/libraries/{id}/collections", {
      params: {
        path: { id: library },
        query: {
          ...(sort !== "title" ? { sort } : {}),
          ...(find ? { q: find } : {}),
          ...(limit ? { limit } : {}),
          ...(after ? { after } : {}),
        },
      },
    }),
  );
}

/** The Collections tab's grid, a page at a time: a new order or search starts from the first. */
export function libraryCollectionsPages(library: string, sort: LibrarySort = "title", find = "") {
  const q = find.trim();
  return pagedQuery(["collections", "library", library, "pages", sort, q], (after) =>
    libraryCollectionsPage(library, sort, q, after),
  );
}

/** Every one of a library's collections, A to Z: for what offers them all (a work's More, the rows, the editor). */
export function libraryCollectionsQuery(library: string) {
  return {
    queryKey: ["collections", "library", library, "all"],
    queryFn: async () => ({
      items: await whole((after) => libraryCollectionsPage(library, "title", "", after, WHOLE_PAGE)),
    }),
  };
}

export function collectionQuery(id: string) {
  return {
    queryKey: ["collections", "one", id],
    queryFn: () => call(api.GET("/api/v1/collections/{id}", { params: { path: { id } } })),
  };
}

/** What uses a collection in its rule, for administrators: asked again each time it matters. */
export function collectionUsesQuery(id: string) {
  return {
    queryKey: ["collection-uses", id],
    queryFn: () => call(api.GET("/api/v1/collections/{id}/uses", { params: { path: { id } } })),
    staleTime: 0,
    // Not while the question is read.
    refetchOnWindowFocus: false,
  };
}

/** A page of a collection's works in an order (its own unless asked): `after` is a page's `next` in that order. */
export function collectionWorks(id: string, sort: CollectionSort | null, after: string, limit = WORKS_PAGE) {
  return call(
    api.GET("/api/v1/collections/{id}/works", {
      params: {
        path: { id },
        query: { limit, ...(sort && sort !== "custom" ? { sort } : {}), ...(after ? { after } : {}) },
      },
    }),
  );
}

/** Every one of a collection's works, in its own order or the one named. */
export function allCollectionWorks(id: string, sort: CollectionSort | null = null) {
  return whole((after) => collectionWorks(id, sort, after, WHOLE_PAGE));
}

export function workCollectionsQuery(work: string) {
  return {
    queryKey: ["collections", "work", work],
    queryFn: () => call(api.GET("/api/v1/works/{id}/collections", { params: { path: { id: work } } })),
  };
}

export const playlistsQuery = {
  queryKey: ["playlists", "all"],
  queryFn: () => call(api.GET("/api/v1/playlists")),
};

export function playlistQuery(id: string) {
  return {
    queryKey: ["playlists", "one", id],
    queryFn: () => call(api.GET("/api/v1/playlists/{id}", { params: { path: { id } } })),
  };
}

/** A page of a playlist's entries, in order: `after` is a page's `next`. */
export function entriesPage(id: string, after: string, limit?: number) {
  return call(
    api.GET("/api/v1/playlists/{id}/entries", {
      params: { path: { id }, query: { ...(limit ? { limit } : {}), ...(after ? { after } : {}) } },
    }),
  );
}

/** A playlist's entries, a page at a time. */
export function entriesPages(id: string) {
  return pagedQuery(["playlists", "entries", id], (after) => entriesPage(id, after));
}

/** Every entry of a playlist, read anew from the server: for Shuffle, and finding a work's entry. */
export function allEntries(id: string) {
  return whole((after) => entriesPage(id, after, WHOLE_PAGE));
}

export function workPlaylistsQuery(work: string) {
  return {
    queryKey: ["playlists", "work", work],
    queryFn: () => call(api.GET("/api/v1/works/{id}/playlists", { params: { path: { id: work } } })),
  };
}

/** Where a collection can be a row: Home, or its library's home. */
export type Place = "home" | "library";

export function rowsQuery(place: Place, library?: string) {
  return {
    queryKey: ["rows", place, library ?? ""],
    queryFn: () =>
      place === "home"
        ? call(api.GET("/api/v1/rows/home"))
        : call(api.GET("/api/v1/libraries/{id}/rows", { params: { path: { id: library ?? "" } } })),
  };
}

export function putRows(place: Place, library: string | undefined, collections: string[]) {
  return place === "home"
    ? call(api.PUT("/api/v1/rows/home", { body: { collections } }))
    : call(api.PUT("/api/v1/libraries/{id}/rows", { params: { path: { id: library ?? "" } }, body: { collections } }));
}

export function libraryHomeQuery(library: string) {
  return {
    queryKey: ["library-home", library],
    queryFn: () => call(api.GET("/api/v1/libraries/{id}/home", { params: { path: { id: library } } })),
  };
}

export const change = {
  newCollection: (library: string, body: NewCollection) =>
    call(api.POST("/api/v1/libraries/{id}/collections", { params: { path: { id: library } }, body })),
  collection: (id: string, body: CollectionChange) =>
    call(api.PATCH("/api/v1/collections/{id}", { params: { path: { id } }, body })),
  deleteCollection: (id: string) => call(api.DELETE("/api/v1/collections/{id}", { params: { path: { id } } })),
  addWorks: (id: string, works: string[]) =>
    call(api.POST("/api/v1/collections/{id}/works", { params: { path: { id } }, body: { works } })),
  removeWork: (id: string, work: string) =>
    call(api.DELETE("/api/v1/collections/{id}/works/{work}", { params: { path: { id, work } } })),
  moveWork: (id: string, work: string, to: Position) =>
    call(api.PUT("/api/v1/collections/{id}/works/{work}/position", { params: { path: { id, work } }, body: to })),
  newPlaylist: (body: components["schemas"]["NewPlaylistRequest"]) => call(api.POST("/api/v1/playlists", { body })),
  playlist: (id: string, body: components["schemas"]["PlaylistChangeRequest"]) =>
    call(api.PATCH("/api/v1/playlists/{id}", { params: { path: { id } }, body })),
  deletePlaylist: (id: string) => call(api.DELETE("/api/v1/playlists/{id}", { params: { path: { id } } })),
  addEntries: (id: string, works: string[], at?: number) =>
    call(
      api.POST("/api/v1/playlists/{id}/entries", {
        params: { path: { id } },
        body: { works, ...(at === undefined ? {} : { at }) },
      }),
    ),
  removeEntry: (id: string, entry: string) =>
    call(api.DELETE("/api/v1/playlists/{id}/entries/{entry}", { params: { path: { id, entry } } })),
  moveEntry: (id: string, entry: string, to: Position) =>
    call(api.PUT("/api/v1/playlists/{id}/entries/{entry}/position", { params: { path: { id, entry } }, body: to })),
  saveQueue: (session: string, title?: string) =>
    call(
      api.POST("/api/v1/playback/{session}/queue/playlist", {
        params: { path: { session } },
        body: title ? { title } : {},
      }),
    ),
  count: (body: components["schemas"]["CountRequest"]) => call(api.POST("/api/v1/rules/count", { body })),
};

/** How many arrangements of rows this page is saving now. */
let rowsBeingSaved = 0;

/**
 * Whether this page is saving an arrangement of rows: what it shows is
 * newer than the server's, and its last save's answer brings the rest.
 */
export function savingRows(): boolean {
  return rowsBeingSaved > 0;
}

/** Counts `saving` among the arrangements of rows being saved, until it's done. */
export function whileSavingRows<T>(saving: Promise<T>): Promise<T> {
  rowsBeingSaved += 1;
  return saving.finally(() => {
    rowsBeingSaved -= 1;
  });
}

/** What shows collections: the tab, their pages, a work's shelf, the rows, Home. */
export function refreshCollections(client: QueryClient): Promise<unknown> {
  return Promise.all([
    client.invalidateQueries({ queryKey: ["collections"] }),
    client.invalidateQueries({ queryKey: ["collection-works"] }),
    client.invalidateQueries({ queryKey: ["rows"] }),
    client.invalidateQueries({ queryKey: ["home"] }),
    client.invalidateQueries({ queryKey: ["library-home"] }),
  ]);
}

/** What shows playlists: the list, a playlist's page and entries, a work's ticks. */
export function refreshPlaylists(client: QueryClient): Promise<unknown> {
  return client.invalidateQueries({ queryKey: ["playlists"] });
}

/** Whether this profile sees labels: administrators and an account's main profile (DESIGN.md#what-a-limited-profile-sees). */
export function seesLabels(me: Me | undefined): boolean {
  return isAdmin(me) || !!me?.profile.main;
}

/**
 * Whether a profile may be limited: a member that isn't its account's
 * main profile. The server doesn't say whether a profile has limits, so
 * cards leave Mark as watched to the work's page for these
 * (DESIGN.md#adding-to-a-playlist).
 */
export function mayBeLimited(me: Me | undefined): boolean {
  return !!me && !isAdmin(me) && !me.profile.main;
}

/** The tool that keeps a collection, by its token's name, or "another tool". */
export function toolName(collection: Collection, t: (key: "source.anotherTool") => string): string | null {
  const tool = collection.made?.kept_by;
  if (tool === undefined || tool === null) return null;
  return tool || t("source.anotherTool");
}

/** How a collection is made, for administrators: `manual` or `smart`; none for others. */
export function madeKind(collection: Collection): "manual" | "smart" | null {
  const kind = collection.made?.kind;
  return kind === "manual" || kind === "smart" ? kind : null;
}

/** Whether a collection's own order can be changed by hand. */
export function orderable(collection: Collection): boolean {
  return madeKind(collection) === "manual";
}
