// A Radarr or Sonarr that Test kept and nobody added
// (specs/web.md#two-tabs-one-session): its form takes it back as it's left.
// Where that can't be, as the session is on another profile by then, this
// browser remembers it, and it goes when the profile that tested it opens
// Settings → Automation here again: never as another's, and by then only
// as it was, so the server leaves one that anyone saved since, or that a
// library sends its requests to.
import { useQueryClient, type QueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import { api, BACKGROUND, call, Failure } from "../api";
import { begunFor, noteIfMovedOn, profileNow, SWITCHED } from "../askedAs";
import { connectionsQuery, type Connection } from "./tmdb";

/** A connection as Test left it: saved since, `updated` is another. */
export type Tested = Pick<Connection, "id" | "updated">;
type Left = Tested & { by: string };

const KEY = "bosh-tested";

/** Whole, as `remember` wrote it: any other isn't one to remove. */
function isLeft(kept: unknown): kept is Left {
  if (typeof kept !== "object" || kept === null) return false;
  const { by, id, updated } = kept as Partial<Record<keyof Left, unknown>>;
  return typeof by === "string" && typeof id === "string" && Number.isSafeInteger(updated);
}

function readLeft(): Left[] {
  try {
    const kept: unknown = JSON.parse(localStorage.getItem(KEY) ?? "[]");
    return Array.isArray(kept) ? kept.filter(isLeft) : [];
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

function remember(by: string | null, { id, updated }: Tested) {
  if (by) writeLeft([...readLeft().filter((l) => l.id !== id), { by, id, updated }]);
}

/** Gone already, or not to be removed: saved since, or used. */
const isSettled = (error: unknown) =>
  error instanceof Failure && (error.status === 404 || (error.status === 409 && error.code !== SWITCHED));

/** How it's removed: `asItWas`, only if nobody saved or used it since; `keepalive`, though the page is closing. */
type How = { asItWas?: boolean; keepalive?: boolean };

/** Removes one as `by`, or remembers it. Not a change of the person's, so not said if it's dropped. */
async function remove(by: string | null, made: Tested, { asItWas, keepalive }: How) {
  const { id, updated } = made;
  // The page may be gone before the answer.
  if (keepalive) remember(by, made);
  try {
    await begunFor(by, () =>
      call(
        api.DELETE("/api/v1/connections/{id}", {
          params: { path: { id }, query: asItWas ? { updated } : {} },
          headers: { [BACKGROUND]: "1" },
          keepalive,
        }),
      ),
    );
    forget(id);
  } catch (error) {
    if (isSettled(error)) forget(id);
    else remember(by, made);
  }
}

async function refresh(client: QueryClient) {
  const { queryKey } = connectionsQuery;
  // A first read on its way would be waited for, and may still have it.
  await client.cancelQueries({ queryKey });
  await client.invalidateQueries({ queryKey });
}

/**
 * Takes back what `by`'s Test kept, its form left without adding it; later,
 * if it can't be now. Dropped by a switch in another tab, that's said.
 */
export async function takeBack(client: QueryClient, by: string | null, made: Tested, keepalive = false) {
  noteIfMovedOn(by);
  await remove(by, made, { keepalive });
  void refresh(client);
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
    const by = profileNow();
    const left = readLeft().filter((l) => l.by === by);
    // Those it can't are tried again at the next visit.
    if (left.length) void Promise.all(left.map((l) => remove(by, l, { asItWas: true }))).then(() => refresh(client));
  }, [client]);
}
