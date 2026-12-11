import type { components } from "../web/src/schema";
import { newUuid } from "../web/src/profile";
import type { catalog } from "./catalog";
import { day } from "./clock";
import films from "./media.json";
import { json } from "./respond";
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
    covers: entries.slice(0, 4).flatMap(({ work }) => data.detail(work)?.poster ?? []),
  };
}

export const playlistPath = /^\/api\/v1\/playlists(?:\/([^/]+)(\/entries(?:\/([^/]+)(\/position)?)?)?)?$/;
const bad = (message: string) => json({ code: "bad_request", message }, { status: 400 });
const missing = () => json({ code: "not_found", message: "There’s no such playlist or entry." }, { status: 404 });
const empty = () => new Response(null, { status: 204 });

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
  const view = (list: DemoPlaylist) => playlistView(list, data);
  const card = ({ id, work }: Entry) => ({ id, work: data.card(work) });
  const list = lists.find((item) => item.id === id);
  if (id && !list) return missing();

  if (method === "GET") {
    if (!list) return json({ items: [...lists].sort((a, b) => a.title.localeCompare(b.title)).map(view) });
    if (!entries) return json(view(list));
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
    if (
      !title ||
      title.length > 200 ||
      lists.some((item) => item !== list && item.title.toLowerCase() === title.toLowerCase())
    )
      return bad("Choose a unique playlist name of up to 200 characters.");
    if (list) {
      list.title = title;
      list.updated = Date.now();
      save();
      return json(view(list));
    }
    const added = entriesOf(body.works ?? [], data);
    if (!added) return bad("Choose titles you can see.");
    const now = Date.now();
    const made = { id: newUuid(), title, entries: added, created: now, updated: now };
    lists.push(made);
    save();
    return json(view(made), { status: 201 });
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
    const [moved] = list.entries.splice(at, 1);
    list.entries.splice(after + Number(after < at), 0, moved!);
  } else return;
  list.updated = Date.now();
  save();
  return empty();
}
