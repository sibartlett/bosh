// Where a library opens (DESIGN.md, a library's sections): a movie or show
// library on Recommended, its home; any other on its works.

/** The address a library opens at. */
export function libraryHome(library: { id: string; kind?: string }): string {
  return library.kind === "movies" || library.kind === "shows"
    ? `/libraries/${library.id}/recommended`
    : `/libraries/${library.id}`;
}
