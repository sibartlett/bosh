import type { components } from "../web/src/schema";
import { newUuid } from "../web/src/profile";
import { catalog, mediaUrl, movies, showId, showTitle, type Assets } from "./catalog";
import type { LiveCasting } from "./cast-controls";
import { serverRead } from "./admin";
import { casting, devices } from "./devices";
import { ageAllowsLive, childId, createHousehold, ownerId, serverName } from "./household";
import { loadDemoClock, type DemoClock } from "./clock";
import { mediaViews } from "./media-views";
import { previewColumns, previewRows, previewSet, videoFile } from "./media-format";
import { relatedMovies } from "./metadata";
import { demoLogs } from "./logs";
import { liveApi } from "./live";
import { demoRecordings } from "./recordings";
import { createPlaylist, playlistPath, playlistRequest, playlistsOf, visibleEntries } from "./playlists";
import { changeQueue, queuePath, queueView, type DemoQueue } from "./queue";
import { history } from "./notices";
import { hasLabel, LABEL_AT_MOST, LABELS_AT_MOST } from "../web/src/limits/labelNames";
import { badRequest, json, noContent } from "./respond";
import { load, loadAgeLimit, moveAgeLimit, save, saveAgeLimit, selectedProfile, selectProfile } from "./state";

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
const isObject = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value);
// A page's id, written any way the server reads one: hyphenated, plain, braced or as a URN.
const uuid = /^(?:urn:uuid:)?(?:[0-9a-f]{32}|\{?[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\}?)$/i;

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
  const details = ["name", "language", "audio_language", "subtitle_language", "subtitles"];
  if (!only(body, ["appearance", "playing", ...details])) return false;
  if (!details.every((key) => text(body[key]))) return false;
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
): typeof fetch {
  moveAgeLimit(childId);
  const { householdProfile, householdRead, signedIn, changeProfile, anyProfile, downloads, ageOfProfile, changeAge } =
    createHousehold(clock, load, { load: loadAgeLimit, keep: saveAgeLimit });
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
    const data = catalog(assets, state, age, clock.startedAt);
    return { data, views: mediaViews(data) };
  };
  let { data, views } = rebuild();
  const live = liveApi(assets, liveReady, state, () => save(state, profile));
  const recording = demoRecordings(clock.startedAt, live.programs, assets["llama-drama"]?.duration ?? 0);
  const logs = demoLogs(clock.startedAt);
  const sessions = new Map<string, DemoQueue>();
  // Each device's latest session: a Play on it keeps that queue's Up next, as the server does.
  const deviceSessions = new Map<string, string>();
  const entry = (id: string, key = id): Schema["EntryAnswer"] => {
    const film = data.filmById(id)!;
    return {
      id: key,
      work: film.id,
      kind: film.episode ? "episode" : "film",
      title: film.title,
      duration_ms: film.duration,
      show: film.episode?.title,
      season: film.episode?.season,
      episode: film.episode?.number,
    };
  };
  const queueEntry = (work: string, key = newUuid()) => {
    const id = work === showId && data.detail(showId) ? (data.show().next?.id ?? work) : work;
    return data.filmById(id) ? entry(id, key) : null;
  };
  const lists = () => playlistsOf(state, clock.startedAt);
  function sourceOf(from: Schema["PlayBody"]["from"], work: string): Schema["SourceAnswer"] | null {
    const list = from?.kind === "playlist" ? lists().find((list) => list.id === from.id) : undefined;
    const collection = from?.kind === "collection" && from.id === views.collection.id ? views.collection : undefined;
    if (list || collection) {
      const items = list
        ? visibleEntries(list, data).flatMap(({ id, work }) => queueEntry(work, id) ?? [])
        : data.movieIds.map((id) => entry(id, newUuid()));
      const at = from?.at ?? -1;
      const start = items[at]?.work === work ? at : items.findIndex((item) => item.work === work);
      return {
        kind: list ? "playlist" : "collection",
        id: list?.id ?? collection!.id,
        title: list?.title ?? collection!.title,
        next: start < 0 ? [] : items.slice(start + 1),
      };
    }
    const episode = data.filmById(work)?.episode;
    return episode
      ? {
          id: showId,
          kind: "show",
          title: showTitle,
          next: data.episodes.filter((film) => film.episode!.number > episode.number).map((film) => entry(film.id)),
        }
      : null;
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

  function playbackQueue(
    session: string,
    body: Pick<Schema["PlayBody"], "work" | "from" | "replaces" | "queue_from" | "entry"> & { device?: string },
  ): DemoQueue {
    const previous = sessionQueue(body.replaces ?? body.queue_from ?? undefined);
    const earlier = previous ?? sessionQueue(deviceSessions.get(body.device ?? ""));
    let source = previous ? previous.source : sourceOf(body.from, body.work);
    let next = earlier?.next ?? [];
    const chosen = next.findIndex(({ id, work }) => id === body.entry && work === body.work);
    if (chosen >= 0) next = next.filter((_, index) => index !== chosen);
    else if (source && body.entry) {
      const from = source.next.findIndex(({ id, work }) => id === body.entry && work === body.work);
      if (from >= 0) source = { ...source, next: source.next.slice(from + 1) };
    }
    return {
      session,
      held_by: "server",
      kind: "video",
      autoplay: autoplaying(),
      now: entry(body.work),
      next: [...next],
      source,
      version: earlier?.version ?? 0,
    };
  }
  const watchedNow = (id: string) => state.watch[id]?.watched ?? false;
  // Each mark's undo: each work's watched mark before it, and after.
  const undo = new Map<string, Map<string, { before: boolean; after: boolean }>>();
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
    const marks = new Map<string, boolean>();
    for (const id of ids) {
      const was = restored?.get(id);
      if (restored && (!was || was.after !== watchedNow(id))) {
        if (together) return { refused: "This changed since, so it can't be undone." };
        continue;
      }
      marks.set(id, was ? was.before : change.watched!);
    }
    if (restoring) undo.delete(change.restore!);
    const token = newUuid();
    undo.set(token, new Map([...marks].map(([id, after]) => [id, { before: watchedNow(id), after }])));
    for (const [id, watched] of marks)
      state.watch[id] = {
        position: 0,
        ...state.watch[id],
        watched,
        ...(watched && !restoring ? { at: Date.now() } : {}),
      };
    save(state, profile);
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

  return async (input, init) => {
    const request = input instanceof Request && !init ? input : new Request(input, init);
    const url = new URL(request.url);
    const { method } = request;
    const path = url.pathname;
    const ageNow = ageOfProfile(profile);
    if (age !== ageNow) {
      age = ageNow;
      ({ data, views } = rebuild());
    }
    const { collection } = views;
    if (method === "POST" && path === "/api/v1/notifications/read") {
      const body = await readObject(request);
      if (body instanceof Response) return body;
      const { ids, through, read } = body;
      const all = typeof through === "number" && read === true && ids == null;
      const selected = Array.isArray(ids) && ids.every(Number.isInteger) && through == null;
      if (typeof read !== "boolean" || (!all && !selected)) return badRequest("Choose notifications or mark all read.");
      const changes = (state.read ??= {});
      for (const { id } of history(data, state, clock.startedAt, profile === ownerId, false).items) {
        if (all ? id <= through : selected && ids.includes(id)) changes[id] = read;
      }
      save(state, profile);
      return noContent();
    }
    if (method === "PUT" && path === `/api/v1/works/${showId}/follow`) {
      const body = await readObject(request);
      if (body instanceof Response) return body;
      if (!data.detail(showId)) return missing();
      const { following } = body;
      if (following !== null && typeof following !== "boolean") return badRequest("Choose whether to follow.");
      const was_following = state.following ?? null;
      state.following = following;
      save(state, profile);
      return json({ following, was_following } satisfies Schema["FollowState"]);
    }
    const labelsPath = /^\/api\/v1\/works\/([^/]+)\/labels$/.exec(path);
    if (method === "PUT" && labelsPath) {
      const body = await readObject(request);
      if (body instanceof Response) return body;
      if (profile !== ownerId || !state.labels) return unavailable();
      const id = labelsPath[1]!;
      if (!data.detail(id)) return missing();
      if (!Array.isArray(body.labels) || body.labels.length > LABELS_AT_MOST) return badRequest("Check the labels.");
      const items: string[] = [];
      for (const label of body.labels) {
        const name = typeof label === "string" ? label.trim() : "";
        if (!name || [...name].length > LABEL_AT_MOST || /\p{Cc}/u.test(name)) return badRequest("Check the label.");
        if (!hasLabel(items, name)) items.push(name);
      }
      state.labels[id] = items;
      save(state, profile);
      return json({ items });
    }
    if (!ageAllowsLive(age) && (path.startsWith("/api/v1/live/") || path.startsWith("/api/v1/cast/channel"))) {
      return json({ code: "forbidden", message: "Live TV is off for this profile." }, { status: 403 });
    }
    // Activity's queue shows each work's picture as its page does.
    const pictureOf = (work: string) => {
      const detail = data.detail(work);
      return detail?.backdrop ?? detail?.poster ?? null;
    };
    const download = await downloads.request(request, url, profile, pictureOf);
    if (download) return download;
    const dvr = await recording(request, url, profile);
    if (dvr) return dvr;
    const list = playlistPath.exec(path);
    const queue = queuePath.exec(path);
    if (list || queue) {
      const body = await readObject(request);
      if (body instanceof Response) return body;
      if (list) {
        const answer = playlistRequest(list, method, url.searchParams, body, lists(), data, () => save(state, profile));
        if (answer) return answer;
      }
      if (queue) {
        const session = queue[1]!;
        const found =
          sessionQueue(session) ??
          (session === "demo-activity-session" && data.filmById("llama-drama")
            ? playbackQueue(session, { work: "llama-drama" })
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
          return createPlaylist(lists(), body.title, works, data, () => save(state, profile));
        }
        const answer = changeQueue(found, queue, method, body, autoplaying(), queueEntry);
        if (answer) return answer;
      }
    }
    if (method === "GET") {
      const log = logs(url);
      if (log) return log;
      const fixture =
        householdRead(path, profile, url.searchParams) ?? serverRead(url, clock.startedAt, data.libraries);
      if (fixture !== undefined) return json(fixture);
    }
    if (path.startsWith("/api/v1/live/"))
      return (await live.request(request, url)) ?? (method === "GET" ? missing() : unavailable());
    if (method === "POST" && path === "/api/v1/cast/channel") {
      const body = (await request.json()) as Schema["CastChannelBody"];
      const started = channelCasting?.start(body.device, body.channel);
      if (!started) return missing();
      if (body.replaces) live.release(body.replaces);
      live.watched(started.channel.id);
      return json(started);
    }
    if (method === "POST" && path === "/api/v1/cast/channel/step") {
      const body = (await request.json()) as Schema["ChannelStepBody"];
      if (body.direction !== "next" && body.direction !== "previous") return badRequest("Say next or previous.");
      const started = channelCasting?.step(body.device, body.direction);
      if (!started) return missing();
      live.watched(started.channel.id);
      return json(started);
    }
    if (method === "PUT" && /^\/api\/v1\/profiles\/[^/]+\/limits$/.test(path)) {
      const body = await readObject(request);
      if (body instanceof Response) return body;
      return changeAge(path, profile, body) ?? unavailable();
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
      // Its look and autoplay; the rest of a profile's details stay as the sample household has them.
      if (Object.keys(body).some((key) => body[key] != null && key !== "appearance" && key !== "playing")) {
        return unavailable();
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
      state.appearance = appearance;
      if (autoplay != null) state.autoplay = autoplay;
      save(state, profile);
      return json(changeProfile(profile, { appearance, autoplay: state.autoplay }));
    }
    if (method === "POST" && path === "/api/v1/auth/switch") {
      const body = (await request.json()) as { profile: string; playback?: { id: string; position_ms: number } | null };
      const next = householdProfile(body.profile);
      if (!next) return missing();
      const played = body.playback && sessions.get(body.playback.id)?.now?.work;
      if (played && body.playback) {
        state.watch[played] = { watched: false, ...state.watch[played], position: body.playback.position_ms };
        save(state, profile);
      }
      channelCasting?.clear();
      sessions.clear();
      live.clear();
      undo.clear();
      // A new session: its autoplay run and its pages' choices start again.
      Object.assign(run, { work: "", count: 0 });
      choiceOrders.clear();
      profile = next.id;
      // The catalog and Live TV hold this object. Replace all its fields, including optional ones.
      for (const key of Object.keys(state)) Reflect.deleteProperty(state, key);
      Object.assign(state, load(profile));
      selectProfile(profile);
      return json(signedIn(profile));
    }
    if (method === "GET") {
      switch (path) {
        case "/api/v1/notifications":
          return json(
            history(data, state, clock.startedAt, profile === ownerId, url.searchParams.get("unread") === "true"),
          );
        case "/api/v1/notifications/settings":
          return json({
            kinds: { new_episodes: { bosh: true, push: false } },
            summary_at: 540,
          } satisfies Schema["Preferences"]);
        case "/api/v1/notifications/destinations":
          return json([]);
        case "/api/v1/labels":
          return profile === ownerId
            ? json({ items: [...new Set(Object.values(state.labels ?? {}).flat())].sort() })
            : unavailable();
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
          return json(data.home());
        // No Radarr or Sonarr in the demo: nothing to request, and no requests.
        case "/api/v1/requests/options":
          return json({
            may: false,
            not_here: "off",
            libraries: [],
            requests: false,
          } satisfies Schema["RequestOptions"]);
        case "/api/v1/requests":
          return json({ requests: [] } satisfies Schema["RequestList"]);
        case "/api/v1/requests/rows":
          return json({ rows: [] } satisfies Schema["RequestsRows"]);
        case "/api/v1/libraries":
        case "/api/v1/libraries/order": {
          const resume = (id?: string) =>
            data.home(id).rows.some((row) => row.kind === "continue_watching" && row.items.length > 0);
          return json({
            items: data.libraries.map((library) => ({ ...library, resume_layout: resume(library.id) })),
            scan_kinds: ["movies", "shows"],
            resume_layout: resume(),
          });
        }
        case "/api/v1/my-list": {
          const items = data.myList();
          return json({ items, total: items.length });
        }
        case "/api/v1/cast/devices":
          return json({ devices, status: casting } satisfies Schema["CastDevices"]);
        case `/api/v1/collections/${collection.id}`:
          return json(collection);
        case `/api/v1/collections/${collection.id}/artwork`:
          return json({
            poster: { chosen: "automatic", works: [], automatic: collection.poster ?? null },
            backdrop: { chosen: "automatic", works: [] },
          } satisfies Schema["CollectionArtwork"]);
        case `/api/v1/collections/${collection.id}/works`:
          return json({
            items: data.collectionMovies(url.searchParams.get("sort")).map(data.card),
            total: collection.count,
          });
        case "/api/v1/search": {
          const query = url.searchParams.get("q")?.toLowerCase().trim() ?? "";
          const titles = [...data.top, ...data.episodes.map((film) => film.id)].map((id) => data.detail(id)!);
          return json({
            titles: query ? titles.filter((work) => work.title.toLowerCase().includes(query)) : [],
            people: data.findPeople(query),
            box_sets: [],
          } satisfies Schema["SearchResults"]);
        }
        case `/api/v1/shows/${showId}`:
          return data.detail(showId) ? json(data.show()) : missing();
        case `/api/v1/shows/${showId}/seasons/1`:
          return data.detail(showId) ? json(data.season()) : missing();
      }
      const personPath = /^\/api\/v1\/people\/([^/]+)$/.exec(path);
      if (personPath) {
        const person = data.person(personPath[1]!);
        return person ? json(person) : missing();
      }
      const library = /^\/api\/v1\/libraries\/(movies|shows)\/(works|letters|genres|collections|box-sets|home)$/.exec(
        path,
      );
      if (library) {
        const id = library[1]!;
        if (library[2] === "home") return json(data.home(id));
        if (library[2] === "collections") {
          const query = url.searchParams.get("q")?.trim().toLowerCase() ?? "";
          return json({
            items: id === movies.id && collection.title.toLowerCase().includes(query) ? [collection] : [],
          });
        }
        if (library[2] === "box-sets") return json({ items: [], total: 0 });
        const ids = id === movies.id ? data.movieIds : data.top.filter((work) => work === showId);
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
          const started = !!(work.resume || work.watched_episodes);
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
      const work =
        /^\/api\/v1\/works\/([^/]+)(?:\/(collections|playlists|fields|artwork|previews|box-set|related))?$/.exec(path);
      if (work) {
        const detail = data.detail(work[1]!);
        if (!detail) return missing();
        switch (work[2]) {
          case "collections":
            return json(data.movieIds.includes(detail.id) ? [collection] : []);
          case "playlists":
            return json({
              playlists: lists()
                .filter((list) => list.entries.some(({ work }) => work === detail.id))
                .map(({ id }) => id),
            } satisfies Schema["WorkPlaylists"]);
          case "box-set":
            return new Response(null, { status: 204 });
          case "related": {
            const limit = Number(url.searchParams.get("limit") ?? 20);
            if (!Number.isInteger(limit) || limit < 1 || limit > 60)
              return json({ code: "bad_request", message: "`limit` must be a number from 1 to 60." }, { status: 400 });
            return json({
              items: (relatedMovies[detail.id] ?? [])
                .filter((id) => data.movieIds.includes(id))
                .slice(0, limit)
                .map(data.card),
            } satisfies Schema["RelatedWorks"]);
          }
          case "previews": {
            const made = assets[detail.id]?.previews;
            return json({
              items: made
                ? [{ copy: `${detail.id}-copy`, file: `${detail.id}-file`, state: "made", sheets: made.sheets }]
                : [],
            } satisfies { items: Schema["CopyPreviewsView"][] });
          }
          case "artwork": {
            const kinds = (
              [
                ["poster", detail.poster],
                ["backdrop", detail.backdrop],
                ["logo", detail.logo],
              ] as const
            ).flatMap(([kind, picture]) =>
              picture
                ? [
                    {
                      kind,
                      by_owner: false,
                      options: [
                        {
                          ...picture,
                          id: picture.hash,
                          chosen: true,
                          source: kind === "backdrop" ? "generated" : "local",
                          tone: kind === "logo" ? detail.logo_tone : undefined,
                        },
                      ],
                    },
                  ]
                : kind === "logo"
                  ? [{ kind, by_owner: false, options: [] }]
                  : [],
            );
            return json({ kinds } satisfies Schema["ArtworkChoices"]);
          }
          case "fields":
            return json({
              fields: [
                { field: "title", value: detail.title, source: "local" },
                { field: "date", value: detail.date ?? null, source: "local" },
                { field: "content_rating", value: detail.content_rating, source: "generated" },
                { field: "genres", value: detail.genres, source: "local" },
                { field: "summary", value: detail.summary, source: "local" },
              ],
            });
          default:
            return json(detail);
        }
      }
    }
    if (method === "POST" && path === "/api/v1/play") {
      const body = (await request.json()) as Schema["PlayBody"];
      const film = data.filmById(body.work);
      if (!film) return missing();
      const session = newUuid();
      const queue = playbackQueue(session, body);
      // Up next picked up from the device's queue, for the player to say so once.
      const kept =
        !body.replaces && !body.queue_from && !body.entry && queue.next.length ? queue.next.length : undefined;
      sessions.set(session, queue);
      deviceSessions.set(body.device, session);
      const shown = assets[film.id]?.previews;
      run.count = body.autoplayed ? run.count + 1 : film.id === run.work ? run.count : 0;
      run.work = film.id;
      return json({
        session,
        copy: film.copy.id,
        method: "direct",
        url: mediaUrl(videoFile(film.id)),
        seekable: true,
        start_ms: Math.min(film.duration, Math.max(0, body.start_ms ?? data.resume(film.id)?.position_ms ?? 0)),
        duration_ms: film.duration,
        audio: 1,
        quality: { chosen: "original", playing: "original", offered: [], server_choice: "original" },
        adaptive: false,
        original_only: true,
        reasons: [],
        queue_kept: kept,
        subtitles: null,
        subtitle_tracks: [],
        parts: [],
        chapters: [],
        markers: [],
        previews: shown
          ? {
              interval_ms: shown.interval,
              width: shown.width,
              height: shown.height,
              columns: previewColumns,
              rows: previewRows,
              count: shown.count,
              sheets: Array.from({ length: shown.sheets }, (_, sheet) =>
                mediaUrl(`${previewSet(film.id, shown.interval, shown.width)}/${sheet}.jpg`),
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
      const previous = state.watch[film.id];
      if (film.episode && state.watch[showId]?.hidden) state.watch[showId].hidden = false;
      state.watch[film.id] = {
        ...previous,
        hidden: false,
        position: watched ? 0 : body.position_ms,
        watched: watched || !!previous?.watched,
        ...(watched ? { at: Date.now() } : {}),
      };
      save(state, profile);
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
    const episodesMark = new RegExp(`^/api/v1/shows/${showId}(?:/seasons/1)?/watched$`).test(path);
    if (method === "PUT" && episodesMark && data.detail(showId)) {
      const body = (await request.json()) as Schema["EpisodesChange"];
      const ids = data.episodes.map((film) => film.id);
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
        save(state, profile);
        return json({ listed: body.listed, was_listed });
      }
      if (change[2] === "hidden") {
        if (typeof body.hidden !== "boolean") return badRequest("Say whether it's hidden.");
        // Removing an episode hides the show, including the next episode.
        const target = data.filmById(id)?.episode ? showId : id;
        const was = state.watch[target];
        state.watch[target] = { position: 0, watched: false, ...was, hidden: body.hidden };
        save(state, profile);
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
        save(state, profile);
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
}
