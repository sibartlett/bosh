// Collections and playlists (specs/catalog.md#collections-and-playlists;
// DESIGN.md#collections-and-playlists): what the server keeps of them, how
// they're asked for and changed, and what shows them is brought up to
// date after each change.
import type { QueryClient } from "@tanstack/react-query";
import { api, call, type Me } from "../api";
import type { components } from "../schema";

export type Collection = components["schemas"]["CollectionInfo"];
export type CollectionList = components["schemas"]["CollectionList"];
export type Playlist = components["schemas"]["PlaylistInfo"];
export type PlaylistEntry = components["schemas"]["EntryInfo"];
export type CountAnswer = components["schemas"]["CountAnswer"];
export type NewCollection = components["schemas"]["NewCollectionRequest"];
export type CollectionChange = components["schemas"]["CollectionChangeRequest"];

/** How many of a collection's works a page asks for. */
export const WORKS_PAGE = 120;

/** The sorts a collection's page offers: its own order first. */
export const COLLECTION_SORTS = ["custom", "release", "title", "added"] as const;
export type CollectionSort = (typeof COLLECTION_SORTS)[number];

/** The orders a library's Collections tab offers: A to Z first. */
export const LIBRARY_SORTS = ["title", "added", "updated"] as const;
export type LibrarySort = (typeof LIBRARY_SORTS)[number];

/** A library's collections, in an order (A to Z unless asked), those whose name holds `find` alone if asked. */
export function libraryCollectionsQuery(library: string, sort: LibrarySort = "title", find = "") {
  const q = find.trim();
  return {
    queryKey: ["collections", "library", library, sort, q],
    queryFn: () =>
      call(
        api.GET("/api/v1/libraries/{id}/collections", {
          params: { path: { id: library }, query: { ...(sort !== "title" ? { sort } : {}), ...(q ? { q } : {}) } },
        }),
      ),
  };
}

export function collectionQuery(id: string) {
  return {
    queryKey: ["collections", "one", id],
    queryFn: () => call(api.GET("/api/v1/collections/{id}", { params: { path: { id } } })),
  };
}

export function collectionWorks(id: string, sort: CollectionSort | null, offset: number) {
  return call(
    api.GET("/api/v1/collections/{id}/works", {
      params: { path: { id }, query: { offset, limit: WORKS_PAGE, ...(sort && sort !== "custom" ? { sort } : {}) } },
    }),
  );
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

export function entriesQuery(id: string) {
  return {
    queryKey: ["playlists", "entries", id],
    queryFn: () => call(api.GET("/api/v1/playlists/{id}/entries", { params: { path: { id } } })),
  };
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
  moveWork: (id: string, work: string, index: number) =>
    call(
      api.PUT("/api/v1/collections/{id}/works/{work}/position", { params: { path: { id, work } }, body: { index } }),
    ),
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
  moveEntry: (id: string, entry: string, index: number) =>
    call(
      api.PUT("/api/v1/playlists/{id}/entries/{entry}/position", { params: { path: { id, entry } }, body: { index } }),
    ),
  saveQueue: (session: string, title?: string) =>
    call(
      api.POST("/api/v1/playback/{session}/queue/playlist", {
        params: { path: { session } },
        body: title ? { title } : {},
      }),
    ),
  count: (body: components["schemas"]["CountRequest"]) => call(api.POST("/api/v1/rules/count", { body })),
};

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
  return !!me && (me.profile.role !== "member" || me.profile.main);
}

/**
 * Whether a profile may be limited: a member that isn't its account's
 * main profile. The server doesn't say whether a profile has limits, so
 * cards leave Mark as watched to the work's page for these
 * (DESIGN.md#adding-to-a-playlist).
 */
export function mayBeLimited(me: Me | undefined): boolean {
  return !!me && me.profile.role === "member" && !me.profile.main;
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
