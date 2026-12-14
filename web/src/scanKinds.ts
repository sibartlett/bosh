// Older servers omit scan_kinds. An explicit empty list still means none.
export function scanKinds(list?: { scan_kinds?: string[] }): string[] {
  return list?.scan_kinds ?? ["movies", "shows"];
}
