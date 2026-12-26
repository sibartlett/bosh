// Requests through Radarr and Sonarr (specs/automation.md#phase-7-requests-through-radarr-and-sonarr,
// DESIGN.md#requests): what the profile may request and where
// it goes, its requests and how each is going, a work's wants, and titles
// that aren't here. Kept current by the event stream's `want_changed`
// (shell/events.tsx), which asks again for them (but Search everywhere's
// and Requests' rows, which keep a card requested from them in place).
import { queryOptions, useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { useOutletContext } from "react-router";
import { api, call, isAdmin, type Me } from "../api";
import { andList, ago, longDate, percent } from "../format";
import { t } from "../i18n";
import type { components } from "../schema";
import { SPECIALS } from "../shows/episodes";
import { allPages } from "../ui";

export type RequestView = components["schemas"]["RequestView"];
export type RequestOptions = components["schemas"]["RequestOptions"];
export type RequestPlace = components["schemas"]["RequestPlace"];
export type WantView = components["schemas"]["WantView"];
export type NotHereCard = components["schemas"]["NotHereCard"];
export type NotHerePage = components["schemas"]["NotHerePage"];
export type RequestsRow = components["schemas"]["RequestsRowView"];
export type RequestsRowTitle = components["schemas"]["RequestsRowTitle"];

/** What every query of requests starts its key with. */
export const REQUESTS = "requests";

/**
 * The queries of titles that aren't here that keep a card requested from
 * them in place, in its own state, until they're shown again: Search
 * everywhere's, and Requests' rows and each one's See all.
 */
const KEPT = new Set<unknown>(["everywhere", "rows"]);

/** A query of requests that a request or want changing asks again: all but those {@link KEPT}. */
function isRequestsQuery(key: readonly unknown[]): boolean {
  return key[0] === REQUESTS && !KEPT.has(key[1]);
}

/**
 * A request made or a want changed: the requests asked for again, but what's
 * {@link KEPT}, which stays on screen, its card's state its own, and is
 * asked again when next shown (a title requested has a work now).
 */
export function refreshRequests(client: QueryClient) {
  void client.invalidateQueries({ predicate: (query) => isRequestsQuery(query.queryKey) });
  for (const kept of KEPT) void client.invalidateQueries({ queryKey: [REQUESTS, kept], refetchType: "none" });
}

export const optionsQuery = {
  queryKey: [REQUESTS, "options"],
  queryFn: () => call(api.GET("/api/v1/requests/options")),
};

/** How often a list with something on its way asks again: its progress isn't an event. */
const MOVING_EVERY_MS = 15_000;

/** How many requests each page asks for: the most the server gives. */
const REQUESTS_PAGE = 200;

/**
 * The profile's requests, or (`all`) everyone's, for administrators: every
 * page of them, as cards anywhere show a request's state by them.
 */
export async function allRequests(all: boolean): Promise<{ requests: RequestView[] }> {
  const requests = await allPages(async (after) => {
    const query = { limit: REQUESTS_PAGE, ...(all ? { all: true } : {}), ...(after ? { after } : {}) };
    const page = await call(api.GET("/api/v1/requests", { params: { query } }));
    return { items: page.requests, next: page.next ?? undefined };
  });
  return { requests };
}

/** The profile's requests, or (`all`) everyone's, for administrators. */
export function requestsQuery(all: boolean) {
  return queryOptions({
    queryKey: [REQUESTS, "list", all],
    queryFn: () => allRequests(all),
    refetchInterval: (query) =>
      query.state.data?.requests.some((r) => r.state === "downloading" || r.state === "importing")
        ? MOVING_EVERY_MS
        : false,
  });
}

/** Every want of a work the profile sees, whoever asked. */
export function wantedQuery(work: string) {
  return {
    queryKey: [REQUESTS, "wanted", work],
    queryFn: () => call(api.GET("/api/v1/wanted", { params: { query: { work } } })),
  };
}

/** A title that isn't here, for its page. */
export function notHereQuery(kind: string, tmdb: string) {
  return {
    queryKey: [REQUESTS, "not-here", kind, tmdb],
    queryFn: () => call(api.GET("/api/v1/not-here/{kind}/{tmdb}", { params: { path: { kind, tmdb } } })),
  };
}

/**
 * Requests' rows of titles that aren't here (catalog.md#requests-rows):
 * asked for when the page is shown, not as requests change, so a title
 * requested from them keeps its card until the page is opened again.
 */
export const rowsQuery = {
  queryKey: [REQUESTS, "rows"],
  queryFn: () => call(api.GET("/api/v1/requests/rows")),
  refetchOnWindowFocus: false,
};

/**
 * A row's whole list, for its See all: as {@link rowsQuery}, asked for
 * when the page is shown, so a title requested from it keeps its card.
 */
export function listQuery(kind: string) {
  return {
    queryKey: [REQUESTS, "rows", kind],
    queryFn: () => call(api.GET("/api/v1/requests/rows/{kind}", { params: { path: { kind } } })),
    // Kept once left, as the rows are, so Back draws it again at once and
    // finds its place; a card asked for meanwhile shows its state.
    refetchOnWindowFocus: false,
  };
}

/**
 * Other people's requests that couldn't be got, for Needs attention in the
 * bell: those the administrator didn't ask for too.
 */
export function failedQuery(me: Me) {
  return queryOptions({
    queryKey: [REQUESTS, "failed"],
    queryFn: () =>
      allPages(async (after) => {
        const query = { all: true, state: "failed" as const, limit: REQUESTS_PAGE, ...(after ? { after } : {}) };
        const page = await call(api.GET("/api/v1/requests", { params: { query } }));
        return { items: page.requests, next: page.next ?? undefined };
      }),
    select: (requests: RequestView[]) => requests.filter((r) => !askedBy(r, me.profile.id)),
  });
}

/** Search everywhere: what TMDB finds for `q` that isn't here. */
export function everywhereQuery(q: string) {
  return {
    queryKey: [REQUESTS, "everywhere", q],
    queryFn: () => call(api.GET("/api/v1/search/everywhere", { params: { query: { q } } })),
    // Asked again when shown again, not on coming back to the tab: a card
    // requested from it stays in place (afterRequest).
    refetchOnWindowFocus: false,
  };
}

/** The profile signed in, as the shell has it. */
export function useMe(): Me | undefined {
  return useOutletContext<Me | undefined>();
}

/** What the profile may request: none until the server says. */
export function useRequestOptions(): RequestOptions | undefined {
  return useQuery(optionsQuery).data;
}

/**
 * Whether the profile has a Requests page: while it may request, or has
 * requests it made while it could.
 */
export function requestsListed(options: RequestOptions | undefined): boolean {
  return !!options?.may || !!options?.requests;
}

/**
 * Whether an administrator is offered the profile's Requests switch: once a
 * library takes requests, or while it's on.
 */
export function requestsOffered(options: RequestOptions | undefined, wanting: boolean): boolean {
  return !!options?.libraries.length || wanting;
}

/** The libraries a title of `kind` (`movie`, `show`) can go to. */
export function placesFor(options: RequestOptions | undefined, kind: string): RequestPlace[] {
  const library = kind === "show" ? "shows" : "movies";
  return options?.libraries.filter((p) => p.kind === library) ?? [];
}

/**
 * The requests the pages show states by: the profile's own, and for an
 * administrator everyone's, as they may remove any. Asked for only once the
 * profile may request, or has requests.
 */
function shownRequestsQuery(me: Me | undefined, options: RequestOptions | undefined) {
  return { ...requestsQuery(isAdmin(me)), enabled: !!me && requestsListed(options) };
}

export function useShownRequests(me: Me | undefined): RequestView[] {
  return useQuery(shownRequestsQuery(me, useRequestOptions())).data?.requests ?? [];
}

/** Those of {@link useShownRequests} for one work. */
export function useRequestsOf(work: string, me: Me | undefined): RequestView[] {
  return useShownRequests(me).filter((r) => r.work === work);
}

/** Whether all `r` asked for has come, here still or gone since. */
export function hasCome(r: Pick<RequestView, "state">): boolean {
  return r.state === "available" || r.state === "gone";
}

/** Whether some of `r` can be played now: it's all come, and its files can be reached. */
export function playsNow(r: Pick<RequestView, "state" | "plays">): boolean {
  return r.state === "available" && r.plays !== false;
}

/** The request whose state is shown, of `requests` not yet ready: the profile's own before anyone's. */
function openOf(requests: RequestView[], me: Me | undefined): RequestView | undefined {
  const open = requests.filter((r) => !hasCome(r));
  return open.find((r) => r.profile === me?.profile.id) ?? open[0];
}

/** What can be asked for of a film (`season` null) or a season, by who asked for it before. */
export interface AskedFor {
  /** The request whose state it shows: open, with some of it still to come. */
  asked: RequestView | undefined;
  /** Whether Request is offered for what of it isn't here, beside `asked` where there's one. */
  offered: boolean;
  /** The library the profile's request for what has gone (any of a show's, `season` null) went to. */
  wentTo?: string;
}

/**
 * What `requests` for a work, the profile's own or (for an administrator)
 * anyone's, come to for its film or `season`. One the profile asked for is
 * offered again once it has gone (the request's `gone`), and not while its
 * file is only missing for now.
 */
export function askedFor(requests: RequestView[], season: number | null, me: Me | undefined): AskedFor {
  const covering = requests.filter(
    (r) => season === null || (r.episodes === "all" && season !== SPECIALS) || r.seasons.includes(season),
  );
  const isOwn = (r: RequestView) => r.profile === me?.profile.id;
  const goneOf = (r: RequestView) => r.gone.find((g) => g.season === season);
  const asked = openOf(
    covering.filter((r) => goneOf(r)?.waiting !== false),
    me,
  );
  const own = covering.filter(isOwn);
  const beside = (r: RequestView) => r.episodes !== "seasons" && season !== null && r.seasons.includes(season);
  const wentTo = own.find((r) => (season === null ? r.gone.length > 0 : goneOf(r)))?.library;
  // Request again brings back what has gone too, but of the seasons asked for beside the show or its coming episodes.
  if (asked)
    return {
      asked,
      offered: isOwn(asked) && !!goneOf(asked) && (asked.state !== "failed" || beside(asked)),
      wentTo,
    };
  return { asked, offered: own.length === 0 || own.some(goneOf), wentTo };
}

/**
 * What of `r` has gone and the profile can ask for, of its film (`seasons`
 * empty) or show, by all the `requests` of it; null for nothing. For an
 * administrator looking at someone else's, it's asked for as their own.
 */
export function goneToAsk(r: RequestView, requests: RequestView[], me: Me | undefined): { seasons: number[] } | null {
  if (r.gone.length === 0) return null;
  const others = requests.filter((other) => other.work === r.work);
  const offered = r.gone.filter((g) => askedFor(others, g.season ?? null, me).offered);
  return offered.length > 0 ? { seasons: offered.flatMap((g) => g.season ?? []) } : null;
}

/** The open request a work's card shows, if any: a card draws again only when its own changes. */
export function useOpenRequest(work: string, me: Me | undefined): RequestView | undefined {
  return useQuery({
    ...shownRequestsQuery(me, useRequestOptions()),
    select: (data) =>
      openOf(
        data.requests.filter((r) => r.work === work),
        me,
      ),
  }).data;
}

/**
 * `made`, as the list now has it (on its way, ready or not): a card made
 * it, so it follows it. Until the list has it, as made; once it had it and
 * hasn't any more (removed elsewhere), none, so the card offers Request
 * again.
 */
export function useRequestNow(made: RequestView | null, me: Me | undefined): RequestView | null {
  const options = useRequestOptions();
  const id = made?.id;
  const now = useQuery({
    ...shownRequestsQuery(me, options),
    enabled: !!id && !!me && requestsListed(options),
    select: (data) => data.requests.find((r) => r.id === id),
  }).data;
  // The request the list was last seen to hold.
  const [listed, setListed] = useState<string | undefined>(undefined);
  if (now && listed !== now.id) setListed(now.id);
  if (!made) return null;
  if (now) return now;
  return listed === made.id ? null : made;
}

/** Whether `profile` asked for `r`: made it, or shares what it wants. */
export function askedBy(r: Pick<RequestView, "profile" | "by">, profile: string): boolean {
  return r.profile === profile || r.by.includes(profile);
}

/**
 * Whether `profile` has watched all `r` asked for: its own request's
 * `watched`, or, on everyone's, whether it's among `watched_by`.
 */
export function watchedBy(r: Pick<RequestView, "profile" | "watched" | "watched_by">, profile: string): boolean {
  return r.watched_by ? r.watched_by.includes(profile) : r.profile === profile && r.watched;
}

/** Whether `r` is on Yours for `profile`: it asked, and hasn't watched it all (web.md#requests-and-the-calendar). */
export function onYours(r: RequestView, profile: string): boolean {
  return askedBy(r, profile) && !watchedBy(r, profile);
}

/** A request for a whole show or its coming episodes: followed until the show has ended and all of it came. */
export function follows(r: Pick<RequestView, "episodes"> & Partial<Pick<RequestView, "kind">>): boolean {
  return r.kind === "show" && (r.episodes === "all" || r.episodes === "coming");
}

/**
 * Your requests, the row on Requests: what couldn't be got, then what's on
 * its way, then what's ready and not yet watched, then what has gone, each
 * newest first.
 * Following stays off it, unless it couldn't be got.
 */
export function yourRow(requests: RequestView[], profile: string): RequestView[] {
  const own = requests.filter((r) => onYours(r, profile) && (r.state === "failed" || !follows(r)));
  const byMade = (a: RequestView, b: RequestView) => b.made - a.made;
  return [
    ...own.filter((r) => r.state === "failed").sort(byMade),
    ...own.filter((r) => r.state !== "failed" && !hasCome(r)).sort(byMade),
    ...own.filter((r) => r.state === "available").sort(byReady),
    ...own.filter((r) => r.state === "gone").sort(byMade),
  ];
}

/** Ready to watch's order: by when each arrived, the newest first. */
export function byReady(a: RequestView, b: RequestView): number {
  return (b.ready_at ?? b.made) - (a.ready_at ?? a.made);
}

/** What's asked: a request to make, of a work here or of a title that isn't. */
export type Asking =
  | { work: string; seasons?: number[]; episodes?: "all" | "coming"; library?: string }
  | { tmdb: string; kind: string; seasons?: number[]; episodes?: "all" | "coming"; library?: string };

export function sendRequest(asking: Asking): Promise<RequestView> {
  return call(api.POST("/api/v1/requests", { body: asking }));
}

export function removeRequest(id: string): Promise<void> {
  return call(api.DELETE("/api/v1/requests/{id}", { params: { path: { id } } }));
}

/**
 * After a request was made or removed: every request query asks again, and
 * what shows the work (its page, My List, Home) with it. Search everywhere
 * keeps the card in place, its state now where Request was; a person's
 * page, More like this and a box set's list ask again as the library
 * changes, the title then among those here.
 */
export function afterRequest(client: QueryClient) {
  refreshRequests(client);
  void client.invalidateQueries({ queryKey: ["work"] });
  void client.invalidateQueries({ queryKey: ["show"] });
  void client.invalidateQueries({ queryKey: ["season"] });
  void client.invalidateQueries({ queryKey: ["my-list"] });
  void client.invalidateQueries({ queryKey: ["home"] });
}

export function useAfterRequest() {
  const client = useQueryClient();
  return () => afterRequest(client);
}

/** How a state reads: its tone (the color it's toned in) and its icon. */
export type Tone = "wait" | "go" | "done" | "bad";

export interface StateWords {
  /** "On its way · 42%". */
  head: string;
  /** "Adding to Movies" reads "Almost ready" where there's little room. */
  short: string;
  /** The quiet line under it: "About 25 min left", "Waiting for a copy". */
  sub: string;
  tone: Tone;
  icon: "clock" | "search" | "arrive" | "check" | "alert" | "request";
}

/** What a request's state says, in the words DESIGN.md gives it. */
export function stateWords(
  r: Pick<RequestView, "state" | "progress" | "done_at" | "failure" | "note" | "episodes" | "library"> &
    Partial<Pick<RequestView, "kind" | "seasons_waiting" | "wanted" | "gone" | "plays">>,
  opts: { admin: boolean; library?: string; date?: string | null; now?: number },
): StateWords {
  const now = opts.now ?? Date.now();
  switch (r.state) {
    case "searching":
      return {
        head: t("requests:state.searching"),
        short: t("requests:state.searching"),
        sub: "",
        tone: "wait",
        icon: "search",
      };
    case "downloading": {
      const head = t("requests:state.downloading", { percent: percent(Math.round((r.progress ?? 0) * 100)) });
      const left = r.done_at && r.done_at > now ? minutesLeft(r.done_at - now) : "";
      return { head, short: head, sub: left, tone: "go", icon: "arrive" };
    }
    case "importing": {
      const head = opts.library ? t("requests:state.importing", { library: opts.library }) : t("requests:state.almost");
      const stuck = r.note === "not_found";
      const sub = stuck
        ? opts.admin
          ? t("requests:state.notFoundAdmin")
          : t("requests:state.notFound")
        : opts.library
          ? t("requests:state.almost")
          : "";
      return { head, short: t("requests:state.almost"), sub, tone: "go", icon: "arrive" };
    }
    case "available":
      // Its files can't be reached for now, as its page says.
      if (r.plays === false) return plainly(t("requests:state.cantPlay"), "wait", "alert");
      if (r.gone?.length) return plainly(t("requests:partlyHere"), "wait", "request");
      return plainly(t("requests:state.ready"), "done", "check");
    case "gone":
      return plainly(t("requests:notHere"), "wait", "request");
    case "failed": {
      const why = r.failure ?? "";
      const known = ["download_failed", "import_blocked", "ignored", "removed", "not_searched"];
      const key = known.includes(why) ? why : "other";
      const sub = opts.admin
        ? t(`requests:failure.admin.${key as "other"}`)
        : t(`requests:failure.plain.${key as "other"}`);
      return { head: t("requests:state.failed"), short: t("requests:state.failed"), sub, tone: "bad", icon: "alert" };
    }
    default: {
      // Requested: not out yet, as each one airs (once what's out of the
      // show or the seasons asked for is here), or waiting for a copy.
      const out =
        opts.date && Date.parse(opts.date) > now ? t("requests:state.out", { date: longDate(opts.date) }) : null;
      // Seasons with no episodes listed have none still to air either.
      const airing = follows(r) || (r.episodes === "seasons" && r.wanted !== 0);
      const sub = out ?? (airing && !r.seasons_waiting ? t("requests:state.asEach") : t("requests:state.waiting"));
      return {
        head: t("requests:state.requested"),
        short: t("requests:state.requested"),
        sub,
        tone: "wait",
        icon: "clock",
      };
    }
  }
}

/** A state whose words are the same however much room there is, with no line under them. */
function plainly(words: string, tone: Tone, icon: StateWords["icon"]): StateWords {
  return { head: words, short: words, sub: "", tone, icon };
}

/** "About 25 min left". */
function minutesLeft(ms: number): string {
  const minutes = Math.max(1, Math.round(ms / 60_000));
  if (minutes < 60) return t("requests:state.minutesLeft", { count: minutes });
  return t("requests:state.hoursLeft", { count: Math.round(minutes / 60) });
}

/**
 * What was asked: "Season 3", "Seasons 2 and 3", "Specials", "Every season,
 * with specials", "Coming episodes and season 2", or nothing for a film.
 */
export function whatAsked(r: Pick<RequestView, "kind" | "episodes" | "seasons">): string | null {
  if (r.kind !== "show") return null;
  const own = r.seasons.filter((n) => n !== SPECIALS);
  const specials = own.length < r.seasons.length;
  if (specials && r.episodes === "seasons" && own.length === 0) return t("requests:asked.specials");
  const coming = r.episodes === "coming";
  let what;
  if (r.episodes === "all" || own.length === 0) what = coming ? t("requests:asked.coming") : t("requests:asked.all");
  else if (own.length === 1)
    what = t(coming ? "requests:asked.comingSeason" : "requests:asked.season", { number: own[0] });
  else
    what = t(coming ? "requests:asked.comingSeasons" : "requests:asked.seasons", { numbers: andList(own.map(String)) });
  return specials ? t("requests:asked.withSpecials", { what }) : what;
}

/** "Simon and you": `ids`, of `r`'s askers, by name, the profile's own last as "you". */
export function namesOf(r: Pick<RequestView, "by" | "names">, ids: string[], me: Me | undefined): string {
  const own = me?.profile.id;
  const names = ids
    .map((id) => (id === own ? null : r.names[r.by.indexOf(id)] || null))
    .filter((n): n is string => !!n);
  return andList(own !== undefined && ids.includes(own) ? [...names, t("requests:you")] : names);
}

/** "Requested by Simon and you", "Requested by you": everyone who asked, or `ids` of them. */
export function whoAsked(r: Pick<RequestView, "by" | "names">, me: Me | undefined, ids = r.by): string {
  const names = namesOf(r, ids, me);
  return names ? t("requests:requestedBy", { names }) : t("requests:requested");
}

/** "Requested by Simon, 2 hours ago". */
export function whoAndWhen(r: Pick<RequestView, "by" | "names" | "made">, me: Me | undefined): string {
  return t("requests:whoWhen", { who: whoAsked(r, me), when: ago(r.made) });
}

/**
 * How a work's wants are going, when the profile has no request of its own
 * for it: as the server tells a request's (requests.rs `going`).
 */
export function goingOfWants(
  wants: WantView[],
): Pick<RequestView, "state" | "progress" | "done_at" | "failure" | "note"> | null {
  // Asked for by someone: not what a recording or Radarr's and Sonarr's own monitoring wants.
  const open = wants.filter((w) => w.reason === "request" && !["met", "missed"].includes(w.state));
  if (open.length === 0) return null;
  const failed = open.find((w) => w.state === "failed");
  if (failed) return { state: "failed", failure: failed.failure ?? null, progress: null, done_at: null, note: null };
  const importing = open.filter((w) => w.state === "importing");
  if (importing.length > 0)
    return { state: "importing", note: importing.find((w) => w.note)?.note ?? null, progress: null, done_at: null };
  const downloading = open.filter((w) => w.state === "downloading");
  if (downloading.length > 0) {
    const progress = downloading.reduce((n, w) => n + (w.progress ?? 0), 0) / downloading.length;
    const done = downloading.map((w) => w.done_at ?? 0).filter(Boolean);
    return {
      state: "downloading",
      progress,
      done_at: done.length ? Math.max(...done) : null,
      failure: null,
      note: null,
    };
  }
  if (open.some((w) => w.state === "searching"))
    return { state: "searching", progress: null, done_at: null, failure: null, note: null };
  return { state: "requested", progress: null, done_at: null, failure: null, note: null };
}

/** A title that isn't here's page: `/not-here/movie/329865`. */
export function notHerePath(card: Pick<NotHereCard, "kind" | "tmdb">): string {
  return `/not-here/${card.kind}/${card.tmdb}`;
}
