/** The kinds of library the server can scan: movies and shows until it's said. */
export function scanKinds(list?: { scan_kinds: string[] }): string[] {
  return list?.scan_kinds ?? ["movies", "shows"];
}
