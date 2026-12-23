// How long what the server said is taken as current (specs/web.md#caching).
// A page shown again within a minute shows what it had without asking; the
// event stream asks again for what changes meanwhile (shell/events.tsx),
// and a return to the window asks again for what's older than that. What
// must stay live (who's signed in, Activity, Live TV, a scan, the moves
// and tasks, settings and administration) is asked for on every visit, as
// before.
import { infiniteQueryOptions, QueryClient, type QueryKey } from "@tanstack/react-query";
import { retry } from "./api";

/** How long an answer is current. */
export const FRESH_FOR = 60_000;

/** The queries, by their key's first part, asked for again on every visit. */
const LIVE = [
  "me",
  "notifications",
  "notice-settings",
  "destinations",
  "notification-services",
  "setup",
  "server",
  "activity",
  "live",
  "scan",
  "queue",
  "moving-in",
  "settings",
  "accounts",
  "account",
  "profile",
  "limits",
  "invitations",
  "sso",
  "labels",
  "logs",
  "backup-check",
] as const;

/** The client's one query client. */
export function newQueryClient(): QueryClient {
  const client = new QueryClient({
    defaultOptions: {
      // A return to the window asks again only for what's older than a
      // minute: a TV or a tab left a while catches up; one glanced away
      // from asks for nothing.
      queries: { retry, staleTime: FRESH_FOR, refetchOnWindowFocus: true },
    },
  });
  for (const first of LIVE) client.setQueryDefaults([first], { staleTime: 0 });
  return client;
}

/**
 * The key of a change whose answer this page waits for before showing what
 * became of it: `library` taken away, or a folder or files of it; without
 * one, files of any library, or a match, which may merge into any.
 */
export function awaitedKey(library?: string): readonly string[] {
  return library === undefined ? ["awaited"] : ["awaited", library];
}

/**
 * Does `then`, which reads again what `libraries` (any, without them) hold,
 * now or, while this page waits for the answer to a change of theirs
 * ({@link awaitedKey}), once it has it: the event stream says so first, and
 * what the page asked about, read again, would go from under the question
 * before its answer (a title merged into another is gone).
 */
export function onceAnswered(client: QueryClient, libraries: readonly string[] | undefined, then: () => void) {
  const waiting = () =>
    client.isMutating({
      mutationKey: awaitedKey(),
      predicate: ({ options }) => {
        const library = options.mutationKey?.[1];
        return typeof library !== "string" || !libraries || libraries.includes(library);
      },
    }) > 0;
  if (!waiting()) return then();
  const stop = client.getMutationCache().subscribe(() => {
    if (waiting()) return;
    stop();
    then();
  });
}

/**
 * A listing read a page at a time (specs/api.md#listings): the first page
 * asks with no `after` (`""`), each one after from where the last said the
 * next starts, and a page without `next` is the last.
 */
export function pagedQuery<T extends { next?: string | null }, K extends QueryKey>(
  queryKey: K,
  page: (after: string) => Promise<T>,
) {
  return infiniteQueryOptions({
    queryKey,
    queryFn: ({ pageParam }) => page(pageParam),
    initialPageParam: "",
    getNextPageParam: (last: T) => last.next ?? undefined,
  });
}
