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
  notifyManager,
  QueryCache,
  QueryClient,
  type InvalidateOptions,
  type InvalidateQueryFilters,
  type Mutation,
  type MutationOptions,
  type MutationState,
  type Query,
  type QueryClientConfig,
  type QueryFilters,
  type QueryKey,
  type RefetchOptions,
  type RefetchQueryFilters,
  type ResetOptions,
} from "@tanstack/react-query";
import { Failure, noAnswer, retry } from "./api";
import { begunFor, forNow, movedOnFrom, profileNow, savedBeforeSwitching } from "./askedAs";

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
 * gives the change its new options, which are held to the same. A switch of
 * profile made here waits for those sent in turn (a `scope`), one still
 * waiting its turn too.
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
    if (options.scope) {
      const execute = change.execute.bind(change);
      change.execute = (variables) => savedBeforeSwitching(execute(variables), () => change.state.isPaused, profile);
    }
    return change;
  }
}

/** What was put right in a query while a read of it was on its way, in order, for its answer too ({@link putRight}). */
const meanwhile = new WeakMap<object, Change[]>();
type Change = (data: unknown) => unknown;
/** The same, for each press reading it beside the page ({@link readPressed}). */
const pressed = new WeakMap<object, Set<Change[]>>();
/** How often a query was said to have changed. */
const told = new WeakMap<object, number>();

/** What a query is owed, by count: each change of it, and each read of all of it begun, calls for its answer. */
interface Owed {
  called: number;
  /** The calls the read on its way, or the last, is to answer. */
  reading: number;
  /** The calls what's shown has answered. */
  answered: number;
  /** Out of date as it's next shown, not before (`refetchType: "none"`). */
  marked: boolean;
  /** The read asked for as an answer came with a call left. */
  again?: Promise<void>;
}

/**
 * Asks again for what changed while its read was on its way. The answer may
 * be from before the change, and the library takes it as current: told of a
 * change, it starts a read afresh only where a page shows an earlier answer.
 * Any other read (a page's first, or one of a page left meanwhile) goes on
 * here too, so that a busy server's events can't keep a page from ever
 * showing. Once answered it's out of date: asked for once more, however much
 * changed meanwhile, or as it's next shown.
 */
class Reads extends QueryClient {
  readonly #owed = new WeakMap<object, Owed>();

  constructor(config: Omit<QueryClientConfig, "queryCache">) {
    super({
      ...config,
      queryCache: new QueryCache({ onSettled: (_data, error, query) => this.#answered(query, error) }),
    });
    this.getQueryCache().subscribe((event) => {
      if (event.type !== "updated") return;
      const { action, query } = event;
      if (action.type === "fetch") meanwhile.delete(query);
      // Begun, or let go on once there's a network, when it's sent. Tried again, a list keeps the pages it has read.
      const sent = action.type === "continue" && query.state.fetchFailureCount === 0;
      if (action.type !== "fetch" && !sent) return;
      const owed = this.#of(query);
      if (query.state.fetchMeta?.fetchMore) {
        // A list's next page takes the place of a read of all of it, which is owed still.
        owed.reading = owed.answered;
      } else {
        owed.called += 1;
        owed.reading = owed.called;
        owed.marked = false;
      }
    });
  }

  #of(query: object): Owed {
    const owed = this.#owed.get(query) ?? { called: 0, reading: 0, answered: 0, marked: false };
    this.#owed.set(query, owed);
    return owed;
  }

  /** Counts a change of what `filters` match. */
  #changed(filters?: InvalidateQueryFilters): Owed[] {
    return this.getQueryCache()
      .findAll(filters)
      .map((query) => {
        told.set(query, (told.get(query) ?? 0) + 1);
        const owed = this.#of(query);
        // What's shown stays till it's next shown; a first answer still to come has nothing shown to keep.
        if (filters?.refetchType === "none" && query.state.data !== undefined) owed.marked = true;
        else owed.called += 1;
        return owed;
      });
  }

  #answered(query: Query<unknown, unknown>, error: unknown) {
    const owed = this.#of(query);
    const { fetchFailureCount, fetchMeta } = query.state;
    if (!error) {
      owed.answered = owed.reading;
      for (const change of meanwhile.get(query) ?? []) putIn(this, query, change);
      meanwhile.delete(query);
      showWaiting(this, query);
    }
    // A next page is the person's to ask for again; a last try is taken to be from after the change.
    else if (fetchMeta?.fetchMore || fetchFailureCount > 1) return;
    const one = { queryKey: query.queryKey, exact: true };
    if (owed.reading === owed.called) {
      if (owed.marked) void super.invalidateQueries({ ...one, refetchType: "none" });
      return;
    }
    owed.again = new Promise((done) => {
      // As the library's `invalidateQueries`, but not counted as a change.
      const ask = () =>
        notifyManager.batch(() => {
          void super.invalidateQueries({ ...one, refetchType: "none" });
          done(super.refetchQueries({ ...one, type: "active" }));
        });
      // The page hears of the answer first: the player, say, starts once no read is on its way. A failure isn't shown.
      if (error) ask();
      else notifyManager.schedule(ask);
    });
  }

  /** The library's; where it asks again, done once a read begun after the change is. */
  override invalidateQueries(filters?: InvalidateQueryFilters, options?: InvalidateOptions): Promise<void> {
    // Those asked for are waited for in `refetchQueries`, which this calls.
    if (options?.cancelRefetch !== false) this.#changed(filters);
    return super.invalidateQueries(filters, options);
  }

  /** The library's; what a press is reading of them isn't kept either. */
  override resetQueries(filters?: QueryFilters, options?: ResetOptions): Promise<void> {
    for (const query of this.getQueryCache().findAll(filters)) pressed.get(query)?.clear();
    return super.resetQueries(filters, options);
  }

  /** As {@link invalidateQueries}; with `cancelRefetch: false`, a read on its way will do. */
  override async refetchQueries(filters?: RefetchQueryFilters, options?: RefetchOptions): Promise<void> {
    const changed = options?.cancelRefetch === false ? [] : this.#changed(filters);
    const since = changed.map((owed) => ({ owed, call: owed.called }));
    await super.refetchQueries(filters, options);
    await Promise.all(
      since.map(async ({ owed, call }) => {
        let waited: Promise<void> | undefined;
        while (owed.answered < call && owed.again !== waited) await (waited = owed.again);
      }),
    );
  }
}

/** The client's one query client. */
export function newQueryClient(): QueryClient {
  const client = new Reads({
    mutationCache: new Changes(),
    defaultOptions: {
      // A return to the window asks again only for what's older than a
      // minute: a TV or a tab left a while catches up; one glanced away
      // from asks for nothing.
      queries: { retry, staleTime: FRESH_FOR, refetchOnWindowFocus: true },
      // Pressed with no connection, a change fails at once, where it can be
      // seen: held until there's one, it would be sent later by itself. One
      // meant to wait says so (`networkMode: "online"`), and why.
      mutations: { networkMode: "always" },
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

/** Puts `change` in what `query` shows, as old as it was, though a mark that it's out of date goes. */
function putIn(client: QueryClient, query: Query | Query<unknown, unknown>, change: (data: unknown) => unknown) {
  const { data, dataUpdatedAt } = query.state;
  const now = change(data);
  if (now !== data) client.setQueryData(query.queryKey, now, { updatedAt: dataUpdatedAt });
}

/**
 * Puts `change`, which answers what it's given where it has nothing to
 * change, in what's shown of each query of `queryKey`, rather than asking
 * for it again. A read of one on its way, all of it or a list's next page,
 * may answer from before the change: it's put in that answer too, as it
 * comes. The caller marks them to be asked for when next shown.
 */
export function putRight(client: QueryClient, queryKey: QueryKey, change: (data: unknown) => unknown) {
  for (const query of client.getQueryCache().findAll({ queryKey })) {
    putInAnswer(query, change);
    putIn(client, query, change);
  }
}

/** Puts `change` in the answers to reads of `query` on their way, which may be from before it. */
function putInAnswer(query: Query | Query<unknown, unknown>, change: Change) {
  pressed.get(query)?.forEach((changes) => changes.push(change));
  if (query.state.fetchStatus !== "idle") meanwhile.set(query, [...(meanwhile.get(query) ?? []), change]);
}

/** The part of what a query holds that a change makes: how it's read there, and put in it. */
export interface Part<D, V> {
  of: (data: D) => V;
  put: (data: D, value: V) => D;
}

/** A list's items, for {@link showAhead}. */
export function itemsOf<T>(): Part<{ items: T[] }, T[]> {
  return allItems as Part<{ items: T[] }, T[]>;
}
const allItems: Part<{ items: unknown[] }, unknown[]> = {
  of: ({ items }) => items,
  put: (data, items) => ({ ...data, items }),
};

/** `items` in the order of `ids`: any it leaves out stay after the rest. */
export function inOrder<T extends { id: string }>(items: T[], ids: string[]): T[] {
  const places = new Map(ids.map((id, n) => [id, n]));
  const place = ({ id }: T) => places.get(id) ?? ids.length;
  return [...items].sort((a, b) => place(a) - place(b));
}

/** A part shown ahead of the answers to the changes that make it. */
interface Ahead {
  whose: string | null;
  /** What the server last said it is: as read, with the changes it has made since. */
  said: unknown;
  /** The changes not answered yet, the first pressed first. */
  waiting: Change[];
}
const ahead = new WeakMap<object, Map<Part<unknown, unknown>, Ahead>>();

/** Shows the changes waiting, over what the server last said. */
function showOver(
  client: QueryClient,
  query: Query | Query<unknown, unknown>,
  part: Part<unknown, unknown>,
  held: Ahead,
) {
  putIn(client, query, (data) =>
    part.put(
      data,
      held.waiting.reduce((was, change) => change(was), held.said),
    ),
  );
}

/** The changes waiting show over what was just read, which is what the server says now. */
function showWaiting(client: QueryClient, query: Query | Query<unknown, unknown>) {
  for (const [part, held] of ahead.get(query) ?? []) {
    if (movedOnFrom(held.whose)) continue;
    held.said = part.of(query.state.data);
    showOver(client, query, part, held);
  }
}

/**
 * Shows `change` made to the `part` of what `queryKey` holds, ahead of its
 * answer. Gives what's called once it's answered, with whether it was made,
 * before the query is asked for again. Refused, what shows is what the
 * server last said, with the changes still waiting: never what an earlier
 * one that failed too had shown.
 */
export function showAhead<D, V>(client: QueryClient, queryKey: QueryKey, part: Part<D, V>, change: (was: V) => V) {
  const query = client.getQueryCache().find({ queryKey, exact: true });
  if (query?.state.data === undefined) return () => undefined;
  const mine = change as Change;
  const each = part as Part<unknown, unknown>;
  const parts = ahead.get(query) ?? new Map<Part<unknown, unknown>, Ahead>();
  ahead.set(query, parts);
  const whose = profileNow();
  const had = parts.get(each);
  // Another profile's was forgotten with it.
  const held = had?.whose === whose ? had : { whose, said: each.of(query.state.data), waiting: [] };
  parts.set(each, held);
  const make = (data: unknown) => each.put(data, mine(each.of(data)));
  held.waiting.push(mine);
  putIn(client, query, make);
  return (made: boolean) => {
    held.waiting.splice(held.waiting.indexOf(mine), 1);
    if (!held.waiting.length && parts.get(each) === held) parts.delete(each);
    // Forgotten with the profile, as its limits changed or as they signed out: there's nothing to put right.
    const gone = query.state.data === undefined || client.getQueryCache().get(query.queryHash) !== query;
    if (gone || movedOnFrom(whose)) return;
    if (made) {
      // Shown already.
      held.said = mine(held.said);
      putInAnswer(query, make);
    } else showOver(client, query, each, held);
  };
}

/**
 * What `query` reads, for a press that waits for it: as it's kept while
 * that's current, else asked for. A read a page makes by itself waits for a
 * connection; this one fails at once with no answer, as a change does, for
 * the press to say why. Pressed again, it's asked again.
 */
export async function readPressed<T, K extends QueryKey>(
  client: QueryClient,
  query: {
    queryKey: K;
    queryFn: (context: { client: QueryClient }) => Promise<T>;
    staleTime?: number;
    retry?: boolean;
  },
): Promise<T> {
  const options = client.defaultQueryOptions({ ...query, queryFn: undefined });
  const held: Query = client.getQueryCache().build(client, options as object as { queryKey: QueryKey });
  if (held.state.data !== undefined && !held.isStaleByTime(options.staleTime as number)) return held.state.data as T;
  const { dataUpdateCount } = held.state;
  const before = told.get(held);
  const changes: Change[] = [];
  const reading = pressed.get(held) ?? new Set();
  pressed.set(held, reading.add(changes));
  try {
    // Beside the page's own read of it, which may be waiting for a connection. A server on this computer answers with none.
    const read = await orAgain(
      forNow(() => query.queryFn({ client })),
      options.retry !== false,
    );
    const answer = changes.reduce<unknown>((data, change) => change(data), read);
    // Kept for the page, unless something newer is there, or it was forgotten: out of date where it was said to
    // have changed meanwhile.
    const there = client.getQueryCache().get(held.queryHash) === held && reading.has(changes);
    if (there && held.state.dataUpdateCount === dataUpdateCount) {
      client.setQueryData<unknown>(query.queryKey, answer, told.get(held) === before ? undefined : { updatedAt: 0 });
      showWaiting(client, held);
    }
    return answer as T;
  } catch (error) {
    // The server bar hears of what the pages' own reads find: whether it's out of reach.
    if (noAnswer(error)) void client.refetchQueries({ queryKey: ["server"], exact: true, type: "active" });
    throw error;
  } finally {
    reading.delete(changes);
  }
}

/** Asks `again`, as a page's read does, where the server failed or was busy: not where it gave no answer. */
async function orAgain<T>(ask: () => Promise<T>, again: boolean): Promise<T> {
  for (let failures = 0; ; failures++) {
    try {
      return await ask();
    } catch (error) {
      if (!(again && error instanceof Failure && error.status >= 500 && retry(failures, error))) throw error;
      await new Promise((done) => setTimeout(done, 1000 * 2 ** failures));
    }
  }
}

/**
 * Reads `queryKey` again, dropping any read on its way: where an answer from
 * before the change mustn't show, even until the next ({@link Reads}).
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
