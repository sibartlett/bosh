// How long what the server said is taken as current (specs/web.md#caching).
// A page shown again within a minute shows what it had without asking; the
// event stream asks again for what changes meanwhile (shell/events.tsx),
// and a return to the window asks again for what's older than that. What
// must stay live (who's signed in, Activity, Live TV, a scan, the moves
// and tasks, settings and administration) is asked for on every visit, as
// before.
import {
  infiniteQueryOptions,
  MutationCache,
  QueryClient,
  type Mutation,
  type MutationOptions,
  type MutationState,
  type QueryKey,
} from "@tanstack/react-query";
import { retry } from "./api";
import { begunFor, movedOnFrom, profileNow } from "./askedAs";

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

/**
 * Changes, each its profile's as it was made (askedAs.ts), though it waits
 * its turn (a `scope`) or for the network, and the page has another profile
 * by then. Failed once the page has another, what it drew ahead isn't put
 * back: that was forgotten with the profile. A page drawn again meanwhile
 * gives the change its new options, which are held to the same.
 */
export class Changes extends MutationCache {
  override build<TData, TError, TVariables, TOnMutateResult>(
    client: QueryClient,
    options: MutationOptions<TData, TError, TVariables, TOnMutateResult>,
    state?: MutationState<TData, TError, TVariables, TOnMutateResult>,
  ): Mutation<TData, TError, TVariables, TOnMutateResult> {
    const profile = profileNow();
    const named = (given: typeof options): typeof options => {
      const { mutationFn, onError } = given;
      if (!profile) return given;
      return {
        ...given,
        ...(mutationFn && {
          mutationFn: (variables, context) => begunFor(profile, () => mutationFn(variables, context)),
        }),
        ...(onError && { onError: (...failed) => (movedOnFrom(profile) ? undefined : onError(...failed)) }),
      };
    };
    const change = super.build(client, named(options), state);
    const setOptions = change.setOptions.bind(change);
    change.setOptions = (given) => setOptions(named(given));
    return change;
  }
}

/** The client's one query client. */
export function newQueryClient(): QueryClient {
  const client = new QueryClient({
    mutationCache: new Changes(),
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
 * Reads `queryKey` again, as what it holds just changed. Its first answer
 * may still be on its way, and from before that: invalidating leaves such a
 * read alone, so it's dropped, for one asked now.
 */
export async function readAgain(client: QueryClient, queryKey: QueryKey) {
  await client.cancelQueries({ queryKey });
  await client.invalidateQueries({ queryKey });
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
