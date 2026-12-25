import type { components } from "../web/src/schema";
import { newUuid } from "../web/src/profile";
import type { catalog } from "./catalog";
import { day } from "./clock";
import films from "./media.json";
import { moveAfter } from "./queue";
import { badRequest as bad, json, noContent as empty, notFound } from "./respond";
import type { State } from "./state";

type Schema = components["schemas"];
type Entry = { id: string; work: string };

export interface DemoPlaylist {
  id: string;
  title: string;
  created: number;
  updated: number;
  entries: Entry[];
}

export function playlistsOf(state: State, startedAt: number): DemoPlaylist[] {
  return (state.playlists ??= [
    {
      id: "demo-animation",
      title: "Animation Night",
      created: startedAt - 5 * day,
      updated: startedAt - day,
      entries: films.map(({ id }) => ({ id: `demo-entry-${id}`, work: id })),
    },
  ]);
}

/** Entries that remain visible under the current profile's limits. */
export const visibleEntries = (list: DemoPlaylist, data: ReturnType<typeof catalog>) =>
  list.entries.filter(({ work }) => data.detail(work));

function playlistView(list: DemoPlaylist, data: ReturnType<typeof catalog>): Schema["PlaylistInfo"] {
  const { entries: _, ...info } = list;
  const entries = visibleEntries(list, data);
  return {
    ...info,
    count: entries.length,
    smart: false,
    rule_unreadable: false,
    covers: entries.slice(0, 4).flatMap(({ work }) => data.detail(work)?.poster ?? []),
  };
}

/** One answered by itself says how long it runs. */
const whole = (list: DemoPlaylist, data: ReturnType<typeof catalog>) => ({
  ...playlistView(list, data),
  runtime_minutes: data.runTime(visibleEntries(list, data).map(({ work }) => work)),
});

export const playlistPath = /^\/api\/v1\/playlists(?:\/([^/]+)(\/entries(?:\/([^/]+)(\/position)?)?)?)?$/;
const missing = () => notFound("There’s no such playlist or entry.");
const nameRefused = "Choose a unique playlist name of up to 200 characters.";

const nameTaken = (lists: DemoPlaylist[], title: string, except?: DemoPlaylist) =>
  lists.some((item) => item !== except && item.title.toLowerCase() === title.toLowerCase());

function entriesOf(works: unknown, data: ReturnType<typeof catalog>): Entry[] | null {
  if (!Array.isArray(works) || works.length > 1000 || !works.every((w) => typeof w === "string" && data.detail(w)))
    return null;
  return works.map((work) => ({ id: newUuid(), work }));
}

export function playlistRequest(
  match: RegExpExecArray,
  method: string,
  query: URLSearchParams,
  body: Record<string, unknown>,
  lists: DemoPlaylist[],
  data: ReturnType<typeof catalog>,
  save: () => void,
): Response | undefined {
  const [, id, entries, entry, position] = match;
  const card = ({ id, work }: Entry) => ({ id, work: data.card(work) });
  const list = lists.find((item) => item.id === id);
  if (id && !list) return missing();

  if (method === "GET") {
    if (!list) {
      const items = [...lists].sort((a, b) => a.title.localeCompare(b.title)).map((item) => playlistView(item, data));
      return json({ items });
    }
    if (!entries) return json(whole(list, data));
    if (entry) return missing();
    const all = visibleEntries(list, data);
    const after = query.get("after");
    const at = after === null ? 0 : all.findIndex((item) => item.id === after) + 1;
    const limit = Number(query.get("limit") ?? 100);
    if ((after !== null && at === 0) || !Number.isSafeInteger(limit) || limit < 1 || limit > 1000)
      return bad("Choose a valid page.");
    const items = all.slice(at, at + limit).map(card);
    return json({
      items,
      total: all.length,
      next: at + items.length < all.length ? items.at(-1)?.id : null,
    } satisfies Schema["EntryPage"]);
  }

  if (body.rule != null)
    return json({ code: "forbidden", message: "The demo supports playlists with titles you choose." }, { status: 403 });

  if ((!list && method === "POST") || (list && !entries && method === "PATCH")) {
    const title = typeof body.title === "string" ? body.title.trim() : (list?.title ?? "");
    if (!title || title.length > 200 || nameTaken(lists, title, list)) return bad(nameRefused);
    if (list) {
      list.title = title;
      list.updated = Date.now();
      save();
      return json(whole(list, data));
    }
    return createPlaylist(lists, title, body.works ?? [], data, save);
  }

  if (!list) return;
  if (!entries && method === "DELETE") {
    lists.splice(lists.indexOf(list), 1);
    save();
    return empty();
  }
  if (entries && !entry && method === "POST") {
    const added = entriesOf(body.works, data);
    const at = body.at ?? list.entries.length;
    if (
      !added ||
      typeof at !== "number" ||
      !Number.isSafeInteger(at) ||
      at < 0 ||
      list.entries.length + added.length > 1000
    )
      return bad("Choose titles and a position in this playlist.");
    list.entries.splice(at, 0, ...added);
    list.updated = Date.now();
    save();
    return json({ items: added.map(card) });
  }
  if (!entry) return;
  const at = list.entries.findIndex((item) => item.id === entry && data.detail(item.work));
  if (at < 0) return missing();
  if (method === "DELETE" && !position) {
    list.entries.splice(at, 1);
  } else if (method === "PUT" && position) {
    if (body.after === entry) return empty();
    const after = list.entries.findIndex((item) => item.id === body.after);
    if (after < 0 && body.index !== 0) return bad("Choose a position in this playlist.");
    moveAfter(list.entries, at, after);
  } else return;
  list.updated = Date.now();
  save();
  return empty();
}

/**
 * Adds a playlist of `works`, named `title`, or "Up next, Friday" (today; then "Up next, Friday 2", …) when no title
 * is given, as when a queue is saved.
 */
export function createPlaylist(
  lists: DemoPlaylist[],
  title: unknown,
  works: unknown,
  data: ReturnType<typeof catalog>,
  save: () => void,
): Response {
  const today = `Up next, ${new Date().toLocaleDateString("en-US", { weekday: "long" })}`;
  let name = title == null ? today : typeof title === "string" ? title.trim() : "";
  // As the server: 50 numbered names are tried before the name is refused.
  if (title == null) for (let n = 2; n <= 50 && nameTaken(lists, name); n++) name = `${today} ${n}`;
  if (!name || name.length > 200 || nameTaken(lists, name)) return bad(nameRefused);
  const added = entriesOf(works, data);
  if (!added) return bad("Choose titles you can see.");
  const now = Date.now();
  const made = { id: newUuid(), title: name, entries: added, created: now, updated: now };
  lists.push(made);
  save();
  return json(whole(made, data), { status: 201 });
}
