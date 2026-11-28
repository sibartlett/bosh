// A library's folders (its locations), as administrators are given them,
// and which of them a file is in: a copy's files name their location's
// root and their path there (specs/api.md), so a work's page and Play can
// say which folder can't be reached, and since when.
import { useQueries, useQuery } from "@tanstack/react-query";
import { api, call } from "./api";
import type { components } from "./schema";
import { librariesQuery } from "./shell";

export type Folder = components["schemas"]["LocationInfo"];

/** A library with its settings and, for administrators, its folders. */
export function libraryQuery(id: string) {
  return {
    queryKey: ["settings", "library", id],
    queryFn: () => call(api.GET("/api/v1/libraries/{id}", { params: { path: { id } } })),
  };
}

/** The folder `path` is in: the one whose root it starts with, the deepest where folders nest. */
export function folderOf(path: string, folders: readonly Folder[]): Folder | undefined {
  let best: Folder | undefined;
  for (const folder of folders) {
    const root = folder.root.replace(/[\\/]+$/, "");
    const inside = path === root || (path.startsWith(root) && /[\\/]/.test(path.charAt(root.length)));
    if (inside && (!best || root.length > best.root.replace(/[\\/]+$/, "").length)) best = folder;
  }
  return best;
}

/**
 * Every library's folders, for an administrator (`enabled`): a work's
 * copies may be in any library it's in. None until they're known, or for
 * anyone else. `fresh` asks again on mount, for what says a folder is
 * offline now; else what was asked within a minute will do.
 */
export function useFolders(enabled: boolean, fresh = false): readonly Folder[] {
  const libraries = useQuery({ ...librariesQuery, enabled });
  const details = useQueries({
    // Folders change seldom, and Try again and Settings ask again: each
    // page that looks a copy's folder up doesn't ask for every library.
    queries: (enabled ? (libraries.data?.items ?? []) : []).map((library) => ({ ...libraryQuery(library.id), staleTime: fresh ? 0 : 60_000 })),
  });
  return details.flatMap((detail) => detail.data?.locations ?? []);
}

/** A season's folder, as the scanner knows one: `Season 01`, `Series 2`, `S03`, `Staffel 1`, `Specials`. */
const SEASON_FOLDER = /^(?:(?:season|series|staffel|saison|temporada|stagione)[ ._-]*\d{1,4}|s\d{1,4}|specials)$/i;

/**
 * A show's folder, from one of its files' whole paths: the first folder
 * in the file's location, unless that's a season's (the location is the
 * show), as the scanner names it. Without the locations, the file's
 * folder, out of a season's; none for a bare file name.
 */
export function showFolder(path: string, folders: readonly Folder[]): string | null {
  const sep = path.includes("/") ? "/" : "\\";
  const folder = folderOf(path, folders);
  if (folder) {
    const root = folder.root.replace(/[\\/]+$/, "");
    const [first, ...rest] = path.slice(root.length).split(/[\\/]/).filter(Boolean);
    // A file straight in the location, or in a season's folder there: the location is the show.
    return first && rest.length > 0 && !SEASON_FOLDER.test(first.trim()) ? `${root}${sep}${first}` : root || sep;
  }
  // Without the locations: the file's folder, cut at the deepest season's
  // folder in it (`Season 1/Extras/` too).
  const dirs = path.split(/[\\/]/).slice(0, -1);
  let season = -1;
  dirs.forEach((dir, i) => {
    if (i > 0 && SEASON_FOLDER.test(dir.trim())) season = i;
  });
  const kept = season > 0 ? dirs.slice(0, season) : dirs;
  return kept.length > 0 ? kept.join(sep) || sep : null;
}
