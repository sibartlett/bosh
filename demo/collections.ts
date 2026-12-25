import type { components } from "../web/src/schema";
import { foundBy } from "../web/src/caseless";
import { newUuid } from "../web/src/profile";
import type { catalog } from "./catalog";
import type { Collection, LibraryState } from "./library";
import { badRequest, invalid, json, noContent, notFound } from "./respond";
import { moveAfter } from "./queue";

type Schema = components["schemas"];
export const collectionPath =
  /^\/api\/v1\/(?:libraries\/(movies|shows)\/(collections|rows)|rows\/(home)|collections\/([^/]+)(?:\/(artwork|uses|works)(?:\/([^/]+)(\/position)?)?)?)$/;
export function collections(lib: LibraryState, data: ReturnType<typeof catalog>, owner: boolean) {
  const members = (c: Collection, sort = c.sort) =>
    data.inOrder(
      c.works.filter((id) => data.top.includes(id)),
      sort,
    );
  const visible = (c: Collection) => owner || c.works.some((id) => data.top.includes(id));
  const find = (id: string) => lib.collections.find((c) => c.id === id && visible(c));
  const order = (place: string) => lib.rows[place] ?? [];
  function info(c: Collection): Schema["CollectionInfo"] {
    const ids = members(c);
    const first = ids[0];
    return {
      id: c.id,
      library: c.library,
      title: c.title,
      summary: c.summary,
      sort: c.sort,
      count: ids.length,
      for_whoever_is_looking: false,
      poster: first ? data.detail(first)?.poster : undefined,
      made: owner
        ? {
            kind: "manual",
            renamed: false,
            rule_unreadable: false,
            home_row: order("home").indexOf(c.id) + 1 || null,
            library_row: order(c.library).indexOf(c.id) + 1 || null,
          }
        : undefined,
    };
  }
  /** One answered by itself says how long it runs. */
  const whole = (c: Collection) => ({ ...info(c), runtime_minutes: data.runTime(members(c)) });
  // What counts as a change to it, for "last changed": saving it as it was doesn't.
  const said = ({ title, summary, sort, works }: Collection) => JSON.stringify([title, summary ?? "", sort, works]);
  const rows = (place: string) => order(place).flatMap((id) => find(id) ?? []);
  function shelves(place = "home"): Schema["HomeRow"][] {
    const shelves = new Map<string, Collection[]>();
    // Collections of one name are one row on Home; a library keeps a row for each.
    for (const c of rows(place)) {
      if (!members(c).length) continue;
      const name = place === "home" ? c.title : c.id;
      shelves.set(name, [...(shelves.get(name) ?? []), c]);
    }
    return [...shelves.values()].map((together) => {
      const { id, title } = together[0]!;
      // One after the other, each work once: collections made by hand share no order.
      const ids = [...new Set(together.flatMap((c) => members(c)))];
      return { kind: "collection", collection: id, title, items: ids.map(data.card) };
    });
  }
  function pin(place: string, id: string, on: unknown) {
    const ids = order(place);
    if (on === true && !ids.includes(id)) ids.push(id);
    if (on === false) lib.rows[place] = ids.filter((other) => other !== id);
  }
  function request(match: RegExpExecArray, method: string, query: URLSearchParams, body: Record<string, unknown>) {
    const [, library, list, home, id, part, work, position] = match;
    const missing = () => notFound("Collection not found.");
    if (home || list === "rows") {
      if (!owner) return;
      const place = home ?? library!;
      if (method === "PUT") {
        const ids = body.collections;
        if (
          !Array.isArray(ids) ||
          new Set(ids).size !== ids.length ||
          !ids.every((key) => (home ? find(key) : find(key)?.library === library))
        )
          return badRequest("Choose collections for these rows.");
        lib.rows[place] = ids;
      } else if (method !== "GET") return;
      return json({ items: rows(place).map(info) });
    }
    const c = id ? find(id) : undefined;
    if (id && !c) return missing();
    if (method === "GET") {
      if (!c) {
        const q = query.get("q")?.trim() ?? "";
        const sort = query.get("sort");
        const at = (c: Collection) => (sort === "added" ? c.created : sort === "updated" ? c.updated : 0);
        const items = lib.collections
          .filter(visible)
          .filter((item) => item.library === library && foundBy(item.title, q))
          .sort((a, b) => at(b) - at(a) || a.title.localeCompare(b.title))
          .map(info);
        return json({ items, total: items.length });
      }
      if (part === "artwork")
        return json({
          poster: { chosen: "automatic", works: [], automatic: info(c).poster ?? null },
          backdrop: { chosen: "automatic", works: [] },
        } satisfies Schema["CollectionArtwork"]);
      // No rule here names a collection.
      if (part === "uses")
        return owner
          ? json({ collections: [], playlists: [], others: 0 } satisfies Schema["CollectionUses"])
          : undefined;
      if (part === "works") {
        const items = members(c, query.get("sort") ?? c.sort).map(data.card);
        return json({ items, total: items.length });
      }
      return json(whole(c));
    }
    if (!owner) return;
    const works = body.works ?? [];
    if (
      !Array.isArray(works) ||
      !works.every((key) => data.top.includes(key) && data.detail(key)?.library?.id === (library ?? c?.library))
    )
      return badRequest("Choose titles in this library.");
    if ((library && method === "POST") || (c && !part && method === "PATCH")) {
      if (body.rule || body.builtin) return;
      const title = typeof body.title === "string" ? body.title.trim() : body.title === undefined ? c?.title : null;
      if (!title || [...title].length > 200) return invalid("title", "Choose a name up to 200 characters.");
      const target: Collection = c ?? {
        id: newUuid(),
        library: library!,
        title,
        sort: "custom",
        works: [...new Set(works)],
        created: Date.now(),
        updated: Date.now(),
      };
      const before = said(target);
      target.title = title;
      if (typeof body.summary === "string" || body.summary === null) target.summary = body.summary;
      if (typeof body.sort === "string" && ["title", "release", "custom", "added"].includes(body.sort))
        target.sort = body.sort;
      if (said(target) !== before) target.updated = Date.now();
      if (!c) lib.collections.push(target);
      pin("home", target.id, body.on_home);
      pin(target.library, target.id, body.on_library_home);
      return json(whole(target), { status: c ? 200 : 201 });
    }
    if (!c) return;
    if (!part && method === "DELETE") {
      lib.collections = lib.collections.filter((item) => item !== c);
      pin("home", c.id, false);
      pin(c.library, c.id, false);
      return noContent();
    }
    if (part !== "works") return;
    const before = said(c);
    const changed = (answer: Response) => {
      if (said(c) !== before) c.updated = Date.now();
      return answer;
    };
    if (method === "POST" && !work) {
      const before = c.works.length;
      c.works = [...new Set([...c.works, ...works])];
      return changed(json({ added: c.works.length - before }));
    }
    if (!work || !c.works.includes(work)) return missing();
    if (method === "DELETE" && !position) {
      c.works = c.works.filter((key) => key !== work);
      return changed(noContent());
    }
    if (method === "PUT" && position) {
      const items = members(c);
      const at = items.indexOf(work);
      if (typeof body.index === "number" && Number.isInteger(body.index) && body.index >= 0) {
        items.splice(at, 1);
        items.splice(body.index, 0, work);
      } else if (typeof body.after === "string" && items.includes(body.after)) {
        if (body.after !== work) moveAfter(items, at, items.indexOf(body.after));
      } else return badRequest("Choose a position.");
      c.works = items;
      c.sort = "custom";
      return changed(noContent());
    }
  }
  return {
    request,
    shelves,
    find,
    members,
    forWork: (id: string) =>
      lib.collections
        .filter(visible)
        .filter((c) => c.works.includes(id))
        .map(info),
  };
}
