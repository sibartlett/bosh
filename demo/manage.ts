import type { components } from "../web/src/schema";
import type { catalog } from "./catalog";
import { cleanLabels, type LibraryState } from "./library";
import { SERVER_COUNTRY } from "./household";
import { badRequest, isObject, invalid, json, noContent, notFound } from "./respond";

type Schema = components["schemas"];
type Catalog = ReturnType<typeof catalog>;
const fields = ["title", "date", "content_rating", "genres", "summary"] as const;
/** The sample titles a search matches, as `original` names them; `data` has the names Alex gave them. */
export function candidates(original: Catalog, data: Catalog, query: URLSearchParams) {
  const title = query.get("title")?.trim().toLowerCase() ?? "";
  const kind = query.get("kind") ?? "movie";
  const items = original.top
    .map((id) => original.detail(id)!)
    .filter((w) => w.kind === kind)
    .map((w) => {
      const name = w.title.toLowerCase();
      const same = name === title;
      const partly = !same && name.includes(title);
      return {
        provider: "local",
        id: w.id,
        title: w.title,
        kind,
        year: w.year,
        poster: w.poster?.address,
        score: same ? 100 : partly ? 75 : 25,
        same_title: same,
        reasons: [{ kind: same ? "title_same" : partly ? "title_partly" : "title_different", good: same }],
      } satisfies Schema["CandidateInfo"];
    });
  // The dialog opens on the title's name. One Alex gave it can match none: then offer them all.
  const given = data.top.some((id) => data.detail(id)!.title.toLowerCase() === title);
  const close = items.filter(({ score }) => score > 25).sort((a, b) => b.score - a.score);
  return json({ items: close.length || !given ? close : items });
}

/** Alex's changes to a title: its labels, details, artwork and match. */
export function manage(
  data: Catalog,
  lib: LibraryState,
  id: string,
  part: string,
  method: string,
  body: Record<string, unknown>,
) {
  const work = data.original(id);
  if (!work) return notFound("Title not found.");
  if (part === "labels") {
    if (method !== "PUT") return;
    const items = cleanLabels(body.labels, "labels");
    if (items instanceof Response) return items;
    lib.labels[id] = items;
    return json({ items });
  }
  const edit = lib.edits[id] ?? {};
  if (part === "match" && method === "POST") {
    const candidate = typeof body.id === "string" ? data.original(body.id) : undefined;
    if (body.provider !== "local" || !candidate || candidate.kind !== work.kind || !data.top.includes(candidate.id))
      return invalid("id", "Choose a title in the sample library.");
    if ((edit.match ?? id) !== candidate.id) lib.edits[id] = { match: candidate.id, fields: edit.fields };
    return json({ work: id, merged: false, alike: 0 } satisfies Schema["MatchResult"]);
  }
  if (part === "artwork") {
    const choices = data.pictures(id, work);
    if (method === "GET") return json(choices);
    if (method !== "PATCH" || !isObject(body.choose)) return badRequest("Choose a picture.");
    const artwork = { ...edit.artwork };
    for (const [kind, value] of Object.entries(body.choose)) {
      const group = choices.kinds.find((g) => g.kind === kind);
      if (!group) return badRequest("Choose a picture kind.");
      if (value === null) delete artwork[kind];
      else if (
        typeof value === "string" &&
        ((kind === "logo" && value === "none") || group.options.some((o) => o.id === value))
      )
        artwork[kind] = value;
      else return invalid(kind, "Choose one of the sample pictures.");
    }
    lib.edits[id] = { ...edit, artwork };
    return noContent();
  }
  if (part !== "fields") return;
  const values = { ...edit.fields };
  if (method === "PATCH") {
    const { set = {}, revert = [] } = body;
    if (
      !isObject(set) ||
      !Array.isArray(revert) ||
      ![...Object.keys(set), ...revert].every((key) => fields.some((f) => f === key))
    )
      return badRequest("Choose fields to edit.");
    for (const field of fields) {
      if (revert.includes(field)) delete values[field];
      if (!(field in set)) continue;
      const value = set[field];
      if (field === "genres") {
        if (!Array.isArray(value) || !value.every((v) => typeof v === "string"))
          return invalid(field, "Choose genres.");
        values.genres = value;
      } else if (field === "title") {
        if (typeof value !== "string" || !value.trim()) return invalid(field, "Enter a title.");
        values.title = value.trim();
      } else {
        if (value !== null && typeof value !== "string") return invalid(field, "Enter text.");
        if (field === "date" && value && !/^\d{4}-\d{2}-\d{2}$/.test(value))
          return invalid(field, "Enter a release date.");
        values[field] = value;
      }
    }
    lib.edits[id] = { ...edit, fields: values };
  } else if (method !== "GET") return;
  return json({
    fields: fields.map((field) => {
      const original = { value: work[field] ?? null, source: field === "content_rating" ? "generated" : "local" };
      return field in values
        ? {
            field,
            source: "owner",
            value: values[field],
            // A rating Alex types is for the server's country.
            ...(field === "content_rating" && values[field] != null ? { country: SERVER_COUNTRY } : {}),
            replaced: original,
          }
        : { field, ...original };
    }),
  });
}
