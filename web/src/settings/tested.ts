// A Radarr or Sonarr that Test kept and nobody added
// (specs/web.md#two-tabs-one-session): its form takes it back as it's left.
// Where that can't be, as the session is on another profile by then, this
// browser remembers it, and it goes when the profile that tested it opens
// Settings → Automation here again: never as another's, nor once anyone
// saved it or sends a library's requests to it.
import { useQueryClient, type QueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import { api, BACKGROUND, call } from "../api";
import { begunFor, movedOnFrom, noteIfMovedOn, profileNow } from "../askedAs";
import { librariesQuery } from "../shell";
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

/** A library's import target, as the server has it. */
type Target = { connection: string; root_folder?: string | null } | null;

export function targetQuery(library: string) {
  return {
    queryKey: ["settings", "import-target", library],
    queryFn: async (): Promise<Target> =>
      (await call(api.GET("/api/v1/libraries/{id}/import-target", { params: { path: { id: library } } })))
        .import_target ?? null,
  };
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
  // Asked afresh, as somebody may have just saved it, and all as the one who left it.
  const ask = <T>(send: () => Promise<T>) => begunFor(by, send);
  const { items } = await ask(connectionsQuery.queryFn);
  const untouched = left.filter(({ id, updated }) => items.some((c) => c.id === id && c.updated === updated));
  left.filter((l) => !untouched.includes(l)).forEach(({ id }) => forget(id));
  if (!untouched.length) return;
  const libraries = await ask(librariesQuery.queryFn);
  const targets = await Promise.all(
    libraries.items
      .filter((l) => l.kind === "movies" || l.kind === "shows")
      .map(({ id }) => ask(targetQuery(id).queryFn)),
  );
  for (const { id } of untouched) {
    if (!targets.some((target) => target?.connection === id)) await ask(() => remove(id));
    forget(id);
  }
  void client.invalidateQueries({ queryKey: connectionsQuery.queryKey });
}
