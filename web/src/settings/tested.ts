// A Radarr or Sonarr that Test kept and nobody added
// (specs/web.md#two-tabs-one-session): its form takes it back as it's left.
// Where that can't be, as the session is on another profile by then, this
// browser remembers it, and it goes when the profile that tested it opens
// Settings → Automation here again: never as another's, nor once anyone
// saved it or sends a library's requests to it.
import { useQueryClient, type QueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import { api, BACKGROUND, call } from "../api";
import { begunFor, forNow, movedOnFrom, noteIfMovedOn, profileNow } from "../askedAs";
import { connectionsQuery, type Connection } from "./tmdb";

/** A connection as Test left it: saved since, `updated` is another. */
export type Tested = Pick<Connection, "id" | "updated">;
type Left = Tested & { by: string };

const KEY = "bosh-tested";

function readLeft(): Left[] {
  try {
    const kept: unknown = JSON.parse(localStorage.getItem(KEY) ?? "[]");
    return Array.isArray(kept) ? (kept as Left[]) : [];
  } catch {
    return [];
  }
}

function writeLeft(left: Left[]) {
  try {
    if (left.length) localStorage.setItem(KEY, JSON.stringify(left));
    else localStorage.removeItem(KEY);
  } catch {
    // Not kept: it stays, for an administrator to remove.
  }
}

const forget = (id: string) => writeLeft(readLeft().filter((l) => l.id !== id));

/** Removes one as the profile the page has as it's called; not a change of the person's, so not said if it's dropped. */
const remove = (id: string, keepalive = false) =>
  call(
    api.DELETE("/api/v1/connections/{id}", {
      params: { path: { id } },
      headers: { [BACKGROUND]: "1" },
      keepalive,
    }),
  );

/**
 * Takes back what `by`'s Test kept, its form left without adding it; later,
 * if it can't be now. Dropped by a switch in another tab, that's said.
 */
export async function takeBack(client: QueryClient, by: string | null, { id, updated }: Tested, keepalive = false) {
  const later = () => by && writeLeft([...readLeft().filter((l) => l.id !== id), { by, id, updated }]);
  if (movedOnFrom(by)) {
    later();
    return noteIfMovedOn(by);
  }
  await begunFor(by, () => remove(id, keepalive)).catch(later);
  void client.invalidateQueries({ queryKey: connectionsQuery.queryKey });
}

/** Takes back what this profile's Tests left here earlier, as `takeBack` couldn't. */
export function useTakeBackLeft() {
  const client = useQueryClient();
  useEffect(() => {
    // Tried again at the next visit.
    void takeBackLeft(client).catch(() => undefined);
  }, [client]);
}

async function takeBackLeft(client: QueryClient) {
  const by = profileNow();
  const left = readLeft().filter((l) => l.by === by);
  if (!left.length) return;
  const ask = forNow(<T>(send: () => Promise<T>) => send());
  const { items } = await ask(() => call(api.GET("/api/v1/connections")));
  const libraries = await ask(() => call(api.GET("/api/v1/libraries")));
  const targets = await Promise.all(
    libraries.items
      .filter((l) => l.kind === "movies" || l.kind === "shows")
      .map(({ id }) => ask(() => call(api.GET("/api/v1/libraries/{id}/import-target", { params: { path: { id } } })))),
  );
  for (const { id, updated } of left) {
    const untouched = items.some((c) => c.id === id && c.updated === updated);
    if (untouched && !targets.some((t) => t.import_target?.connection === id)) await ask(() => remove(id));
    forget(id);
  }
  void client.invalidateQueries({ queryKey: connectionsQuery.queryKey });
}
