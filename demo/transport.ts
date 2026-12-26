import type { components } from "../web/src/schema";
import { foundBy } from "../web/src/caseless";
import { newUuid } from "../web/src/profile";
import { episodesOf, mediaOf } from "./series";
import { boxSet, coverFile, setId } from "./box-set";
import { catalog, allMovieIds, mediaUrl, movies, timesWatched, type Assets } from "./catalog";
import type { LiveCasting } from "./cast-controls";
import { activity } from "./activity";
import { serverRead } from "./admin";
import { casting, devices } from "./devices";
import { ageAllowsLive, childId, createHousehold, ownerId, serverName } from "./household";
import { loadDemoClock, type DemoClock } from "./clock";
import { collections, collectionPath } from "./collections";
import { loadLibrary, onItsWay } from "./library";
import { candidates, manage } from "./manage";
import { previewColumns, previewRows, previewSet, sampleEpisode } from "./media-format";
import { chosenBy, descriptions, playback, sampleChoicesOf, subtitlesPath } from "./playback";
import { demoLogs } from "./logs";
import { liveApi } from "./live";
import { demoRecordings } from "./recordings";
import { createPlaylist, playlistPath, playlistRequest, playlistsOf, visibleEntries } from "./playlists";
import { changeQueue, follow, queueInfo, queuePath, queueView, type DemoQueue } from "./queue";
import { history, noticesRequest } from "./notices";
import { requestArrivals, requests } from "./requests";
import { badRequest, invalid, isObject, json, noContent } from "./respond";
import {
  load,
  loadAgeLimit,
  moveAgeLimit,
  profileFields,
  save,
  saveAgeLimit,
  selectedProfile,
  selectProfile,
  startingLabels,
} from "./state";

type Schema = components["schemas"];
const unavailable = () =>
  json(
    {
      code: "forbidden",
      message: "This action is unavailable in the demo.",
    },
    { status: 403 },
  );
const themes: readonly string[] = ["bosh", "tide", "plum", "cocoa", "slate"] satisfies Schema["ThemeName"][];
const fontSets: readonly string[] = ["bosh", "plain", "clear", "marquee"] satisfies Schema["FontSetName"][];
const sizes: readonly string[] = ["standard", "larger"] satisfies Schema["TextSizeName"][];
const subtitleSettings: readonly string[] = ["off", "foreign", "always"] satisfies Schema["SubtitlesName"][];
const forbidden = (reason: string) =>
  json({ code: "forbidden", message: "Only the profile itself chooses this.", details: { reason } }, { status: 403 });
// A page's id, written any way the server reads one: hyphenated, plain, braced or as a URN.
const uuid = /^(?:urn:uuid:)?(?:[0-9a-f]{32}|\{?[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\}?)$/i;

/** How long after a profile starts to follow the show a new episode arrives. */
const episodeAfter = 12_000;
/** How long a session's queue waits for its device's next one, as the server's does. */
const queueKeptFor = 15 * 60_000;

type Change = {
  appearance?: {
    theme?: string | null;
    fonts?: string | null;
    size?: string | null;
    order?: { page: string; n: number } | null;
  } | null;
  playing?: { autoplay?: boolean | null } | null;
};

/** Whether a profile change has the shape the server parses: each part an object of its own fields, of their types. */
function changeShaped(body: unknown): body is Change & Record<string, unknown> {
  const only = (value: Record<string, unknown>, keys: string[]) =>
    Object.keys(value).every((key) => keys.includes(key));
  const text = (value: unknown) => value == null || typeof value === "string";
  if (!isObject(body)) return false;
  // The rest of a profile's details, each text or none; subtitles one of its settings.
  if (!only(body, ["appearance", "playing", ...profileFields])) return false;
  if (!profileFields.every((key) => text(body[key]))) return false;
  if (body.subtitles != null && !subtitleSettings.includes(body.subtitles as string)) return false;
  const { appearance, playing } = body;
  if (appearance != null) {
    if (!isObject(appearance) || !only(appearance, ["theme", "fonts", "size", "order"])) return false;
    if (![appearance.theme, appearance.fonts, appearance.size].every(text)) return false;
    const order = appearance.order;
    if (
      order != null &&
      !(
        isObject(order) &&
        only(order, ["page", "n"]) &&
        typeof order.page === "string" &&
        uuid.test(order.page) &&
        Number.isSafeInteger(order.n) &&
        (order.n as number) >= 0
      )
    )
      return false;
  }
  if (playing != null) {
    if (!isObject(playing) || !only(playing, ["autoplay"])) return false;
    if (playing.autoplay != null && typeof playing.autoplay !== "boolean") return false;
  }
  return true;
}
const missing = () => json({ code: "not_found", message: "This feature is unavailable in the demo." }, { status: 404 });

export function createTransport(
  assets: Assets,
  liveReady: Promise<boolean>,
  channelCasting?: LiveCasting,
  clock: DemoClock = loadDemoClock(),
) {
  moveAgeLimit(childId);
  const { lib, reloadLibrary, saveLibrary } = loadLibrary(allMovieIds, startingLabels());
  const {
    householdProfile,
    householdRead,
    signedIn,
    changeProfile,
    anyProfile,
    downloads,
    ageOfProfile,
    limitsOf,
    changeLimits,
  } = createHousehold(clock, lib, load, { load: loadAgeLimit, keep: saveAgeLimit }, (): Schema["WorkInfo"][] =>
    data.top.map(data.card),
  );
  const nameOf = (id: string) => householdProfile(id)?.name ?? "";
  let profile = householdProfile(selectedProfile())?.id ?? ownerId;
  // The number of each page's last choice that set the theme, the font set and the text size, by profile and page.
  const choiceOrders = new Map<string, { theme: number; fonts: number; size: number }>();
  // Whether the signed-in profile plays on to the next episode.
  const autoplaying = () => householdProfile(profile)?.playing.autoplay ?? true;
  // Titles autoplay started in a row, with nothing touched: after three the next waits for "Still watching?".
  const run = { work: "", count: 0 };
  const state = load(profile);
  let age = ageOfProfile(profile);
  const rebuild = () => {
    const owner = profile === ownerId;
    const data = catalog(assets, state, clock.startedAt, lib, { owner, limits: limitsOf(profile) });
    return { data, views: collections(lib, data, owner) };
  };
  let { data, views } = rebuild();
  const follows = () => new Set(data.visibleShows.filter(data.following));
  let followed = follows();
  const refresh = () => {
    age = ageOfProfile(profile);
    ({ data, views } = rebuild());
    followed = follows();
  };
  // Each new follow schedules its own episode alert, unless the viewer begins that episode first.
  const keepState = (playing?: string) => {
    const following = follows();
    const arrivals = (state.arrivals ??= {});
    for (const id of data.visibleShows) {
      const last = episodesOf(id).at(-1)!.id;
      const pending = (arrivals[id] ?? 0) > Date.now();
      if (!following.has(id)) {
        if (pending) delete arrivals[id];
      } else if (playing === last || state.watch[last]?.watched || data.resume(last)) {
        if (pending) arrivals[id] = 0;
      } else if (!followed.has(id) || arrivals[id] === 0) arrivals[id] ||= Date.now() + episodeAfter;
    }
    followed = following;
    save(state, profile);
  };
  /** Keeps a change to the shared library, and shows it. */
  const saved = () => {
    saveLibrary();
    refresh();
  };
  function libraryList() {
    const resume = (id?: string) =>
      data.home(id).rows.some((row) => row.kind === "continue_watching" && row.items.length > 0);
    return json({
      items: data.libraries.map((library) => ({ ...library, resume_layout: resume(library.id) })),
      scan_kinds: ["movies", "shows"],
      resume_layout: resume(),
    });
  }
  const live = liveApi(assets, liveReady, state, () => keepState());
  const recording = demoRecordings(clock.startedAt, live.programs, assets, () => nameOf(ownerId));
  const plays = activity();
  const logs = demoLogs(clock.startedAt);
  const sessions = new Map<string, DemoQueue>();
  // Each device's latest session: a Play on it keeps that queue's Up next, as the server does.
  const deviceSessions = new Map<string, string>();
  // The session that took each one's queue over: a change still on its way to the one before goes to it.
  const wentTo = new Map<string, string>();
  // When each title cast to a device stopped there.
  const castEnded = new Map<string, number>();
  const entry = (id: string, key = id): Schema["EntryAnswer"] => {
    const film = data.filmById(id)!;
    return {
      id: key,
      work: film.id,
      kind: film.episode ? "episode" : "film",
      title: data.detail(id)!.title,
      duration_ms: film.duration,
      show: film.episode?.title,
      season: film.episode?.season,
      episode: film.episode?.number,
    };
  };
  const queueEntry = (work: string, key = newUuid()) => {
    const id = data.visibleShows.includes(work) ? (data.show(work).next?.id ?? work) : work;
    return data.filmById(id) ? entry(id, key) : null;
  };
  const box = () => boxSet(data, lib, profile === ownerId, !!limitsOf(profile));
  const lists = () => playlistsOf(state, clock.startedAt);
  function sourceOf(from: Schema["PlayBody"]["from"], work: string): Schema["SourceAnswer"] | null {
    const set = from?.kind === "box_set" && from.id === setId ? box() : undefined;
    if (set?.shown) {
      const at = set.works.findIndex((item) => item.id === work);
      if (at >= 0)
        return {
          kind: "box_set",
          id: setId,
          title: set.card.name,
          next: set.works.slice(at + 1).map((item) => entry(item.id)),
        };
    }
    const list = from?.kind === "playlist" ? lists().find((list) => list.id === from.id) : undefined;
    const collection = from?.kind === "collection" ? views.find(from.id) : undefined;
    if (list || collection) {
      const items = list
        ? visibleEntries(list, data).flatMap(({ id, work }) => queueEntry(work, id) ?? [])
        : views.members(collection!).flatMap((id) => queueEntry(id) ?? []);
      const at = from?.at ?? -1;
      const start = items[at]?.work === work ? at : items.findIndex((item) => item.work === work);
      return {
        kind: list ? "playlist" : "collection",
        id: list?.id ?? collection!.id,
        title: list?.title ?? collection!.title,
        next: start < 0 ? [] : items.slice(start + 1),
      };
    }
    const film = data.filmById(work);
    if (!film?.episode) return null;
    const { id, title } = film.episode;
    const episodes = data.inShow(id);
    return { id, title, kind: "show", next: episodes.slice(episodes.indexOf(film) + 1).map((item) => entry(item.id)) };
  }

  /** A session's queue, trimmed to what the profile can see now: its limit can have changed since. */
  function sessionQueue(id: string | undefined): DemoQueue | undefined {
    const queue = sessions.get(id ?? "");
    if (!queue) return;
    const visible = ({ work }: { work: string }) => !!data.filmById(work);
    queue.next = queue.next.filter(visible);
    if (queue.source) queue.source = { ...queue.source, next: queue.source.next.filter(visible) };
    return queue;
  }

  /** A new session's queue, and how many it `kept` from a session its device left, for the player to say so once. */
  function playbackQueue(
    session: string,
    body: Pick<Schema["PlayBody"], "work" | "from" | "replaces" | "queue_from" | "entry"> & { device?: string },
  ): { queue: DemoQueue; kept?: number } {
    const previous = sessionQueue(body.replaces ?? body.queue_from ?? undefined);
    const last = deviceSessions.get(body.device ?? "") ?? "";
    // One still going hands its queue on, and that isn't said. One that ended keeps it only so long.
    const ended = plays.ended(last) ?? castEnded.get(last);
    const expired = ended !== undefined && Date.now() - ended >= queueKeptFor;
    const earlier = previous ?? (expired ? undefined : sessionQueue(last));
    const pickedUp = !previous && ended !== undefined && !body.entry;
    // The same title again keeps what it's played from, unless it's played from something now.
    const again = !body.from && earlier?.now?.work === body.work;
    let source = previous || again ? earlier!.source : sourceOf(body.from, body.work);
    let next = earlier?.next ?? [];
    // Another list played takes the place of what the one before put in.
    const list = !body.entry && !!body.from && body.from.kind !== "show";
    if (list) next = next.filter((entry) => !entry.from_list);
    const chosen = next.findIndex(({ id, work }) => id === body.entry && work === body.work);
    if (chosen >= 0) next = next.filter((_, index) => index !== chosen);
    else if (source && body.entry) {
      const from = source.next.findIndex(({ id, work }) => id === body.entry && work === body.work);
      if (from >= 0) source = { ...source, next: source.next.slice(from + 1) };
    }
    const queue: DemoQueue = {
      session,
      held_by: "server",
      kind: "video",
      autoplay: autoplaying(),
      now: entry(body.work),
      next: [...next],
      source,
      version: (earlier?.version ?? 0) + 1,
      listed: earlier?.listed,
    };
    if (list) queue.listed = queue.version;
    if (earlier) wentTo.set(earlier.session, session);
    return { queue, kept: (pickedUp && next.length) || undefined };
  }
  channelCasting?.connect({
    play(device, { work, from, then, queue_from }) {
      const session = newUuid();
      const { queue } = playbackQueue(session, { work, from, queue_from, device });
      // What moved here from this browser's player is no longer there.
      const moved = sessions.get(queue_from ?? "");
      if (moved) Object.assign(moved, { next: [], source: null });
      if (then) follow(queue, then, queueEntry);
      sessions.set(session, queue);
      deviceSessions.set(device, session);
      return queueInfo(queue);
    },
    follow(session, then) {
      const queue = sessionQueue(session)!;
      follow(queue, then, queueEntry);
      return queueInfo(queue);
    },
    ended: (session) => void castEnded.set(session, Date.now()),
  });
  const markOf = (id: string) => {
    const { watched = false, at } = state.watch[id] ?? {};
    return { watched, times: timesWatched(state.watch[id]), at };
  };
  type Mark = ReturnType<typeof markOf>;
  const undo = new Map<string, Map<string, { before: Mark; after: Mark }>>();
  /**
   * Marks `ids` watched or not, or puts an earlier mark back, as the server
   * does: only the mark changes, each work keeping its place and whether it's
   * hidden. An undo leaves the works it didn't cover, and those whose mark has
   * changed since (or, `together`, refuses them all). A message for a request
   * the server would refuse.
   */
  const mark = (
    ids: string[],
    change: { watched?: boolean | null; restore?: string | null },
    together: boolean,
  ): { undo: string } | { refused: string } => {
    const restoring = change.restore !== undefined && change.restore !== null;
    const restored = restoring ? undo.get(change.restore!) : undefined;
    if (restoring && !restored) return { refused: "This can no longer be undone." };
    if (!restoring && typeof change.watched !== "boolean") return { refused: "Say whether it's watched." };
    const marks = new Map<string, { before: Mark; after: Mark }>();
    for (const id of ids) {
      const was = restored?.get(id);
      const before = markOf(id);
      if (
        restored &&
        (!was || was.after.watched !== before.watched || was.after.times !== before.times || was.after.at !== before.at)
      ) {
        if (together) return { refused: "This changed since, so it can't be undone." };
        continue;
      }
      const after =
        was?.before ??
        (before.watched === change.watched
          ? // A rewatch part way through is held by the mark.
            before.watched && data.resume(id)
            ? { ...before, at: Date.now() }
            : before
          : { watched: change.watched!, times: change.watched ? 1 : 0, at: change.watched ? Date.now() : undefined });
      marks.set(id, { before, after });
    }
    if (restoring) undo.delete(change.restore!);
    const token = newUuid();
    undo.set(token, marks);
    for (const [id, { after }] of marks) state.watch[id] = { position: 0, ...state.watch[id], ...after };
    keepState();
    return { undo: token };
  };

  /** A request's JSON object body (none reads as `{}`), or the answer refusing it. */
  async function readObject(request: Request): Promise<Record<string, unknown> | Response> {
    const viewer = profile;
    // Read as text: Firefox has no `Request.body` to tell an empty body by.
    const text = await request.text().catch(() => undefined);
    let body: unknown;
    try {
      body = text ? JSON.parse(text) : text === "" ? {} : undefined;
    } catch {
      body = undefined;
    }
    // The profile was switched while the body was read: the request was meant for the one before.
    if (profile !== viewer) return unavailable();
    return isObject(body) ? body : badRequest("The body isn't a JSON object.");
  }

  const handle: typeof fetch = async (input, init) => {
    const request = input instanceof Request && !init ? input : new Request(input, init);
    const url = new URL(request.url);
    const { method } = request;
    const path = url.pathname;
    if (reloadLibrary() || age !== ageOfProfile(profile)) refresh();
    const owner = profile === ownerId;
    if (!owner && path.startsWith("/api/v1/activity/")) return unavailable();
    if (method === "PUT" && path === "/api/v1/libraries/order") {
      if (!owner) return unavailable();
      const body = await readObject(request);
      if (body instanceof Response) return body;
      const ids = body.libraries;
      if (!Array.isArray(ids) || ids.length !== lib.order.length || !lib.order.every((id) => ids.includes(id)))
        return invalid("libraries", "Choose every library once.");
      lib.order = ids;
      saved();
      return libraryList();
    }
    const boxPath = `/api/v1/box-sets/${setId}`;
    if (path === boxPath || path === boxPath + "/artwork") {
      const set = box();
      if (!set) return missing();
      if (path !== boxPath) return owner && method === "GET" ? json(set.artwork()) : unavailable();
      if (method === "GET") return json(set.page());
      if (!owner || method !== "PATCH") return unavailable();
      const body = await readObject(request);
      if (body instanceof Response) return body;
      const { poster, backdrop, hidden } = body as Schema["BoxSetChange"];
      if (
        poster &&
        poster.kind !== "automatic" &&
        !(poster.kind === "picture" && poster.picture === coverFile) &&
        !(poster.kind === "work" && set.works.some((w) => w.id === poster.work))
      )
        return invalid("poster", "Choose a poster from the set.");
      if (backdrop && backdrop.kind !== "automatic" && backdrop.kind !== "none")
        return invalid("backdrop", "Choose the automatic backdrop or none.");
      if (poster)
        lib.box.poster = poster.kind === "work" ? poster.work : poster.kind === "automatic" ? null : undefined;
      if (backdrop) lib.box.backdrop = backdrop.kind === "automatic";
      if (typeof hidden === "boolean") lib.box.hidden = hidden;
      saved();
      return json(box()!.page());
    }
    const collection = collectionPath.exec(path);
    const title = /^\/api\/v1\/works\/([^/]+)\/(labels|fields|artwork|match)$/.exec(path);
    if (collection || title) {
      const reading = method === "GET";
      if (!owner && (title || !reading)) return unavailable();
      const body = reading ? {} : await readObject(request);
      if (body instanceof Response) return body;
      const answer = title
        ? manage(data, lib, title[1]!, title[2]!, method, body)
        : views.request(collection!, method, url.searchParams, body);
      if (!reading && answer?.ok) saved();
      return answer ?? unavailable();
    }
    if (method === "GET" && path === "/api/v1/metadata/candidates") {
      if (!owner) return unavailable();
      const original = catalog(assets, state, clock.startedAt, { ...lib, edits: {} }, { owner, limits: null });
      return candidates(original, data, url.searchParams);
    }
    if (path.startsWith("/api/v1/requests") || path === "/api/v1/wanted") {
      const api = requests(lib, data, profile, ownerId, clock.startedAt, limitsOf(profile)?.wanting ?? true, (id) => ({
        name: nameOf(id),
        watched: (work) => !!(id === profile ? state : load(id)).watch[work]?.watched,
      }));
      if (method === "GET") return api.get(path, url.searchParams) ?? missing();
      const body = await readObject(request);
      if (body instanceof Response) return body;
      const answer =
        method === "POST" && path === "/api/v1/requests"
          ? api.ask(body.work)
          : method === "DELETE"
            ? api.remove(path.split("/").pop()!)
            : undefined;
      if (!answer) return missing();
      if (answer.ok) saved();
      return answer;
    }
    if (path.startsWith("/api/v1/notifications")) {
      const body = method === "POST" ? await readObject(request) : {};
      if (body instanceof Response) return body;
      const arrived = [...downloads.arrivals(profile), ...requestArrivals(lib, profile)];
      const notices = history(data, state, clock.startedAt, owner, arrived);
      const answer = noticesRequest(method, url, body, notices, state, () => keepState());
      if (answer) return answer;
    }
    const follow = /^\/api\/v1\/works\/([^/]+)\/follow$/.exec(path);
    if (method === "PUT" && follow) {
      const showId = follow[1]!;
      const body = await readObject(request);
      if (body instanceof Response) return body;
      if (!data.visibleShows.includes(showId)) return missing();
      const { following } = body;
      if (following !== null && typeof following !== "boolean") return badRequest("Choose whether to follow.");
      const choices = (state.follows ??= {});
      const was_following = choices[showId] ?? null;
      choices[showId] = following;
      keepState();
      return json({ following, was_following } satisfies Schema["FollowState"]);
    }
    if (!ageAllowsLive(age) && (path.startsWith("/api/v1/live/") || path.startsWith("/api/v1/cast/channel"))) {
      return json({ code: "forbidden", message: "Live TV is off for this profile." }, { status: 403 });
    }
    const download = await downloads.request(request, url, profile, data.detail);
    if (download) return download;
    const dvr = await recording(request, url, profile);
    if (dvr) return dvr;
    const list = playlistPath.exec(path);
    const queue = queuePath.exec(path);
    if (list || queue) {
      const body = await readObject(request);
      if (body instanceof Response) return body;
      if (list) {
        const answer = playlistRequest(list, method, url.searchParams, body, lists(), data, () => keepState());
        if (answer) return answer;
      }
      if (queue) {
        let session = queue[1]!;
        // What follows a list's first title goes only to the session it plays in.
        if (body.at === "then" && wentTo.has(session)) return missing();
        if (method !== "GET") while (wentTo.has(session)) session = wentTo.get(session)!;
        const found =
          sessionQueue(session) ??
          (session === "demo-activity-session" && data.filmById("llama-drama")
            ? playbackQueue(session, { work: "llama-drama" }).queue
            : undefined);
        if (!found) return missing();
        if (method === "GET" && !queue[2]) return json(queueView(found, autoplaying()));
        if (session === "demo-activity-session") return unavailable();
        if (method === "POST" && queue[2] === "playlist" && !queue[3]) {
          const works = found.next.map(({ work }) => work);
          if (!works.length)
            return json(
              { code: "invalid", message: "Up next is empty.", details: { fields: { works: "Up next is empty." } } },
              { status: 422 },
            );
          return createPlaylist(lists(), body.title, works, data, () => keepState());
        }
        const answer = changeQueue(found, queue, method, body, autoplaying(), queueEntry);
        if (answer?.ok) channelCasting?.queued(queueInfo(found));
        if (answer) return answer;
      }
    }
    if (method === "GET") {
      const log = logs(url);
      if (log) return log;
      const fixture =
        householdRead(path, profile, url.searchParams) ??
        serverRead(url, clock.startedAt, data.libraries, plays, nameOf);
      if (fixture !== undefined) return json(fixture);
    }
    if (path.startsWith("/api/v1/live/"))
      return (await live.request(request, url)) ?? (method === "GET" ? missing() : unavailable());
    if (method === "POST" && path === "/api/v1/cast") {
      const body = (await request.json()) as Schema["CastBody"];
      if (!data.filmById(body.work)) return missing();
      const started = await channelCasting?.cast(body);
      if (started) channelCasting?.name(body.id, started.session);
      return started ? json(started) : missing();
    }
    if (method === "POST" && path === "/api/v1/cast/channel") {
      const body = (await request.json()) as Schema["CastChannelBody"];
      const started = channelCasting?.start(body.device, body.channel, body.moves_from);
      if (!started) return missing();
      channelCasting?.name(body.id, started.session);
      if (body.replaces) live.release(body.replaces);
      live.watched(started.channel.id);
      return json(started);
    }
    if (method === "POST" && path === "/api/v1/cast/channel/step") {
      const body = (await request.json()) as Schema["ChannelStepBody"];
      if (body.direction !== "next" && body.direction !== "previous") return badRequest("Say next or previous.");
      const started = channelCasting?.step(body.device, body.direction, body.from);
      if (!started) return missing();
      channelCasting?.name(body.id, started.session);
      live.watched(started.channel.id);
      return json(started);
    }
    if (method === "DELETE" && path.startsWith("/api/v1/cast/")) {
      await channelCasting?.giveUp(path.slice("/api/v1/cast/".length));
      return noContent();
    }
    if (method === "PUT" && /^\/api\/v1\/profiles\/[^/]+\/limits$/.test(path)) {
      const body = await readObject(request);
      if (body instanceof Response) return body;
      const result = changeLimits(path, profile, body);
      if (result?.ok) saved();
      return result ?? unavailable();
    }
    const profilePath = /^\/api\/v1\/profiles\/([^/]+)$/.exec(path);
    if (method === "PATCH" && profilePath) {
      const id = profilePath[1]!;
      const body: unknown = await request.json().catch(() => undefined);
      if (body === undefined) return badRequest("The body isn't JSON.");
      // A body the request's shape doesn't take is refused first, as the server's parsing does, without naming a field.
      if (!changeShaped(body)) return json({ code: "invalid", message: "A field can't be used." }, { status: 422 });
      // Who reaches the profile: itself, the main profile for the rest of its account, an administrator for another
      // account's. Anyone else isn't let in, or doesn't find it.
      const target = anyProfile(id);
      const viewer = householdProfile(profile)!;
      if (!target || (!target.household && viewer.role !== "owner" && viewer.role !== "administrator"))
        return missing();
      if (id !== profile && target.household && !viewer.main) return forbidden("not_yours");
      const details = { ...state.details };
      for (const key of profileFields) {
        if (!(key in body)) continue;
        if (id !== profile) return unavailable();
        const value = body[key];
        if (key === "name" && (typeof value !== "string" || !value.trim() || value.length > 64))
          return invalid("name", "Choose a name.");
        if (key === "subtitles" && value == null) continue;
        Object.assign(details, { [key]: typeof value === "string" ? value.trim() : null });
      }
      const { theme, fonts, size, order } = body.appearance ?? {};
      const chosen = { theme, fonts, size };
      const autoplay = body.playing?.autoplay;
      // How Bosh looks, and how it plays, are the profile's own to choose.
      if (id !== profile) {
        if (Object.values(chosen).some((value) => value != null)) return forbidden("appearance_not_yours");
        if (autoplay != null) return forbidden("playing_not_yours");
        return json(target.view);
      }
      const fields: Record<string, string> = {};
      const lists = { theme: themes, fonts: fontSets, size: sizes };
      const said = { theme: "Not a theme.", fonts: "Not a font set.", size: "Not a text size." };
      for (const name of ["theme", "fonts", "size"] as const) {
        const value = chosen[name];
        if (value != null && !lists[name].includes(value)) fields[`appearance.${name}`] = said[name];
      }
      if (Object.keys(fields).length) {
        return json({ code: "invalid", message: "A field can't be used.", details: { fields } }, { status: 422 });
      }
      // A part a later choice from the same page already set stays, however the requests arrive.
      const appearance: Partial<Schema["AppearanceView"]> = { ...state.appearance };
      const page = order ? `${profile}:${order.page.replace(/[^0-9a-f]/gi, "").toLowerCase()}` : undefined;
      const standing = (page && choiceOrders.get(page)) || { theme: 0, fonts: 0, size: 0 };
      for (const name of ["theme", "fonts", "size"] as const) {
        const value = chosen[name];
        if (value == null || (order && standing[name] > order.n)) continue;
        Object.assign(appearance, { [name]: value });
        if (order) standing[name] = order.n;
      }
      if (page) choiceOrders.set(page, standing);
      state.details = details;
      state.appearance = appearance;
      if (autoplay != null) state.autoplay = autoplay;
      keepState();
      const changed = changeProfile(profile, { appearance, autoplay: state.autoplay, details });
      refresh();
      return json(changed);
    }
    if (method === "POST" && path === "/api/v1/auth/switch") {
      const body = (await request.json()) as Schema["SwitchRequest"];
      const next = householdProfile(body.profile);
      if (!next) return missing();
      // What the profile before removed on Downloads, its Undo still offered.
      body.removed?.forEach((id) => downloads.cancel(profile, id, false));
      body.canceled?.forEach((id) => downloads.cancel(profile, id, true));
      const played = body.playback && sessions.get(body.playback.id)?.now?.work;
      if (played && body.playback) {
        state.watch[played] = {
          watched: false,
          ...state.watch[played],
          position: body.playback.position_ms,
          played: Date.now(),
        };
        keepState();
      }
      channelCasting?.clear();
      plays.stopAll();
      sessions.clear();
      wentTo.clear();
      live.clear();
      undo.clear();
      // A new session: its autoplay run and its pages' choices start again.
      Object.assign(run, { work: "", count: 0 });
      choiceOrders.clear();
      profile = next.id;
      // The catalog and Live TV hold this object. Replace all its fields, including optional ones.
      for (const key of Object.keys(state)) Reflect.deleteProperty(state, key);
      Object.assign(state, load(profile));
      refresh();
      selectProfile(profile);
      return json(signedIn(profile));
    }
    if (method === "GET") {
      switch (path) {
        case "/api/v1/labels":
          return owner ? json({ items: [...new Set(Object.values(lib.labels).flat())].sort() }) : unavailable();
        case "/api/v1/auth/setup":
          return json({ needed: false, keys_needed: false, docker: false } satisfies Schema["SetupState"]);
        case "/api/v1/me":
          return json(signedIn(profile));
        case "/api/v1/server":
          return json({
            name: serverName,
            version: "demo",
            api_versions: ["v1"],
            language: "en",
          } satisfies Schema["ServerInfo"]);
        case "/api/v1/home":
          return json(data.home(undefined, views.shelves()));
        case "/api/v1/libraries":
        case "/api/v1/libraries/order": {
          return libraryList();
        }
        case "/api/v1/my-list": {
          const items = data.myList();
          return json({ items, total: items.length });
        }
        case "/api/v1/cast/devices":
          return json({ devices, status: casting } satisfies Schema["CastDevices"]);
        case "/api/v1/search": {
          const query = url.searchParams.get("q")?.trim() ?? "";
          const set = box();
          const titles = [...data.top, ...data.episodes.map((film) => film.id)].map((id) => data.detail(id)!);
          return json({
            titles: query ? titles.filter((work) => foundBy(work.title, query)) : [],
            people: data.findPeople(query),
            box_sets: query && set?.listed && set.shown && foundBy(set.card.name, query) ? [set.card] : [],
          } satisfies Schema["SearchResults"]);
        }
      }
      const series = /^\/api\/v1\/shows\/([^/]+)(?:\/seasons\/(\d+))?$/.exec(path);
      if (series) {
        const id = series[1]!;
        if (!data.visibleShows.includes(id)) return missing();
        if (!series[2]) return json(data.show(id));
        const number = Number(series[2]);
        return data.inShow(id, number).length ? json(data.season(id, number)) : missing();
      }
      const personPath = /^\/api\/v1\/people\/([^/]+)$/.exec(path);
      if (personPath) {
        const person = data.person(personPath[1]!);
        return person ? json(person) : missing();
      }
      const library = /^\/api\/v1\/libraries\/(movies|shows)\/(works|letters|genres|box-sets|home)$/.exec(path);
      if (library) {
        const id = library[1]!;
        if (!data.libraries.some((l) => l.id === id)) return missing();
        if (library[2] === "home") return json(data.home(id, views.shelves(id)));
        if (library[2] === "box-sets") {
          const set = id === movies.id ? box() : undefined;
          const items = set?.listed ? [set.card] : [];
          return json({ items, total: items.length });
        }
        const ids = id === movies.id ? data.movieIds : data.visibleShows;
        if (library[2] === "genres") {
          const counts = new Map<string, number>();
          for (const id of ids) {
            for (const genre of data.detail(id)!.genres) counts.set(genre, (counts.get(genre) ?? 0) + 1);
          }
          const items = [...counts]
            .sort(([first], [second]) => first.localeCompare(second))
            .map(([name, works]) => ({ name, works }) satisfies Schema["GenreInfo"]);
          return json({ items });
        }
        const genre = url.searchParams.get("genre");
        const works = ids.filter((id) => !genre || data.detail(id)!.genres.includes(genre)).map(data.card);
        const items = works.filter((work) => {
          const started = data.begun(work.id);
          switch (url.searchParams.get("watch")) {
            case "watched":
              return work.watched;
            case "started":
              return !work.watched && started;
            case "not_started":
              return !work.watched && !started;
            default:
              return true;
          }
        });
        return json(data.libraryPage(items, url.searchParams, library[2] === "letters"));
      }
      const work = /^\/api\/v1\/works\/([^/]+)(?:\/(collections|playlists|previews|box-set|related))?$/.exec(path);
      if (work) {
        const detail = data.detail(work[1]!);
        if (!detail) return missing();
        switch (work[2]) {
          case "collections":
            return json(views.forWork(detail.id));
          case "playlists":
            return json({
              playlists: lists()
                .filter((list) => list.entries.some(({ work }) => work === detail.id))
                .map(({ id }) => id),
            } satisfies Schema["WorkPlaylists"]);
          case "box-set": {
            const set = box();
            return set?.shown && set.works.some((w) => w.id === detail.id) ? json(set.page(detail.id)) : noContent();
          }
          case "related": {
            const limit = Number(url.searchParams.get("limit") ?? 20);
            if (!Number.isInteger(limit) || limit < 1 || limit > 60)
              return json({ code: "bad_request", message: "`limit` must be a number from 1 to 60." }, { status: 400 });
            return json({
              items: data.related(detail.id).slice(0, limit).map(data.card),
            } satisfies Schema["RelatedWorks"]);
          }
          case "previews": {
            const made = assets[mediaOf(detail.id)]?.previews;
            return json({
              items: made
                ? [{ copy: `${detail.id}-copy`, file: `${detail.id}-file`, state: "made", sheets: made.sheets }]
                : [],
            } satisfies { items: Schema["CopyPreviewsView"][] });
          }
          default:
            return json(detail);
        }
      }
    }
    if (method === "GET" && path === subtitlesPath) {
      if (!data.filmById(sampleEpisode)) return missing();
      return new Response(descriptions, { headers: { "Content-Type": "text/vtt; charset=utf-8" } });
    }
    if (method === "POST" && path === "/api/v1/play") {
      const body = (await request.json()) as Schema["PlayBody"];
      const film = data.filmById(body.work);
      if (!film) return missing();
      const session = newUuid();
      const { queue, kept } = playbackQueue(session, body);
      const last = deviceSessions.get(body.device);
      const place = body.entry && data.beginsInTurn(film.id) ? 0 : data.resume(film.id)?.position_ms;
      const start = Math.min(film.duration, Math.max(0, body.start_ms ?? place ?? 0));
      sessions.set(session, queue);
      deviceSessions.set(body.device, session);
      if (film.id === sampleEpisode) {
        state.sampleChoices = chosenBy(body, state.sampleChoices);
        keepState();
        refresh();
      }
      const { file, ...options } = playback({ ...body, work: film.media }, sampleChoicesOf(state));
      plays.start(session, householdProfile(profile)!, data.detail(body.work)!, start, options, {
        last,
        replaces: body.replaces,
        beside: body.keep_previous,
      });
      const shown = assets[film.media]?.previews;
      run.count = body.autoplayed ? run.count + 1 : film.id === run.work ? run.count : 0;
      run.work = film.id;
      return json({
        session,
        copy: film.copy.id,
        method: "direct",
        url: mediaUrl(file),
        ...options,
        seekable: true,
        start_ms: start,
        duration_ms: film.duration,
        adaptive: false,
        queue_kept: kept,
        subtitle_tracks: film.copy.subtitle_tracks,
        parts: [],
        previews: shown
          ? {
              interval_ms: shown.interval,
              width: shown.width,
              height: shown.height,
              columns: previewColumns,
              rows: previewRows,
              count: shown.count,
              sheets: Array.from({ length: shown.sheets }, (_, sheet) =>
                mediaUrl(`${previewSet(film.media, shown.interval, shown.width)}/${sheet}.jpg`),
              ),
            }
          : null,
      } satisfies Schema["Decision"]);
    }
    // Strict Mode may send a stop while probing the same mounted player.
    // Keep session IDs valid for further reports during this page visit.
    const report = /^\/api\/v1\/playback\/([^/]+)\/report$/.exec(path);
    if (method === "POST" && report) {
      const body = (await request.json()) as Schema["ReportBody"];
      const queue = sessionQueue(report[1]);
      const film = data.filmById(queue?.now?.work ?? "");
      if (!film) return missing();
      // Someone pressed something, or paused: autoplay's run starts again.
      if (body.touched || body.state === "paused") run.count = 0;
      const watched = body.position_ms >= film.duration - 1000;
      const completed = plays.report(report[1]!, body, watched);
      const previous = state.watch[film.id];
      const showWatch = film.episode && state.watch[film.episode.id];
      if (showWatch) showWatch.hidden = false;
      state.watch[film.id] = {
        ...previous,
        hidden: false,
        position: watched ? 0 : body.position_ms,
        played: Date.now(),
        watched: !!completed || !!previous?.watched,
        ...(completed ? { times: markOf(film.id).times + 1, at: Date.now() } : {}),
      };
      keepState(body.state === "stopped" ? undefined : film.id);
      const following = queue?.next[0] ?? queue?.source?.next[0];
      if (!following || body.position_ms < film.duration - 30_000) return json({} satisfies Schema["ReportAnswer"]);
      const still = autoplaying() && run.count >= 3;
      return json({
        next: {
          autoplay: autoplaying() && !still,
          count_s: 10,
          from_source: !queue?.next.length,
          still_watching: still,
          entry: following,
        },
      } satisfies Schema["ReportAnswer"]);
    }
    const episodesMark = /^\/api\/v1\/shows\/([^/]+)(?:\/seasons\/(\d+))?\/watched$/.exec(path);
    if (method === "PUT" && episodesMark) {
      const body = (await request.json()) as Schema["EpisodesChange"];
      const ids = data
        .inShow(episodesMark[1]!, episodesMark[2] ? Number(episodesMark[2]) : undefined)
        .map((film) => film.id);
      if (!ids.length) return missing();
      const marked = mark(ids, body, false);
      if ("refused" in marked) return badRequest(marked.refused);
      return json({
        episodes: ids.map((id) => ({ id, watched: state.watch[id]?.watched ?? false })),
        undo: marked.undo,
      } satisfies Schema["EpisodesMarked"]);
    }
    const change = /^\/api\/v1\/works\/([^/]+)\/(my-list|hidden|watched|rating)$/.exec(path);
    if (method === "PUT" && change && data.detail(change[1]!)) {
      const id = change[1]!;
      const previous = state.watch[id];
      const body = await request.json();
      if (change[2] === "my-list") {
        if (typeof body.listed !== "boolean") return badRequest("Say whether it's listed.");
        const was_listed = state.list.includes(id);
        state.list = body.listed
          ? [id, ...state.list.filter((work) => work !== id)]
          : state.list.filter((work) => work !== id);
        keepState();
        return json({ listed: body.listed, was_listed });
      }
      if (change[2] === "hidden") {
        if (typeof body.hidden !== "boolean") return badRequest("Say whether it's hidden.");
        // Removing an episode hides the show, including the next episode.
        const target = data.filmById(id)?.episode?.id ?? id;
        const was = state.watch[target];
        state.watch[target] = { position: 0, watched: false, ...was, hidden: body.hidden };
        keepState();
        return json({ hidden: body.hidden, was_hidden: was?.hidden ?? false });
      }
      if (change[2] === "rating") {
        const { rating } = body as Partial<Schema["RatingChange"]>;
        if (rating !== null && !(Number.isInteger(rating) && rating! >= 1 && rating! <= 10)) {
          return badRequest("A rating is 1 to 10, or null to clear it.");
        }
        const was_rating = state.ratings?.[id] ?? null;
        const { [id]: _, ...others } = state.ratings ?? {};
        state.ratings = rating ? { ...others, [id]: rating } : others;
        keepState();
        return json({ rating: rating ?? null, was_rating } satisfies Schema["RatingState"]);
      }
      const marked = mark([id], body, true);
      if ("refused" in marked) return badRequest(marked.refused);
      return json({
        watched: state.watch[id]!.watched,
        was_watched: previous?.watched ?? false,
        resume: data.resume(id),
        undo: marked.undo,
      });
    }
    return method === "GET" ? missing() : unavailable();
  };
  /**
   * Whether time alone will change what's shown, when what's here was requested (0 until it comes), and how many
   * recordings have ended.
   */
  function moving() {
    const coming = onItsWay(lib);
    return {
      any: coming || downloads.moving() || Object.values(state.arrivals ?? {}).some((time) => time > Date.now()),
      arrived: coming ? 0 : (lib.request?.made ?? 0),
      recorded: recording.ended(),
    };
  }
  return Object.assign(handle, { moving });
}
