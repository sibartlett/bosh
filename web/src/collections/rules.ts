// Smart rules (specs/catalog.md#smart-rules): the rule as the editor holds
// it, read from and written to the server's JSON (version 1), each
// condition's fields and comparisons as the server checks them, and the
// rule in words (DESIGN.md#collections-and-playlists): a lead and one line
// for each condition at the top, so it never needs brackets.
import { count, date, orList } from "../format";
import { i18n, locale, t } from "../i18n";
import { starWords } from "../myList/myList";
import { languageName } from "../names";

/** A value as the server keeps it. */
export type Value = string | number | boolean;

export interface Condition {
  /** The editor's own name for it, for React and for a refusal's row. */
  key: string;
  field: string;
  op: string;
  values: Value[];
  unit?: string;
}

export interface Group {
  key: string;
  any: boolean;
  items: Clause[];
}

export type Clause = Condition | Group;

export interface Rule {
  kind: string;
  match: Group;
  sort: string;
  descending: boolean;
  /** Null: no limit. */
  limit: number | null;
}

export function isGroup(clause: Clause): clause is Group {
  return "items" in clause;
}

let made = 0;
/** A new name for a condition or group. */
export function newKey(): string {
  made += 1;
  return `c${made}`;
}

/** What a field's values are. */
export type Values =
  | "text"
  | "tag"
  | "person"
  | "collection"
  | "library"
  | "number"
  | "rating"
  | "stars"
  | "minutes"
  | "votes"
  | "year"
  | "decade"
  | "date"
  | "choice"
  | "flag"
  | "language";

export interface FieldSpec {
  name: string;
  ops: readonly string[];
  values: Values;
  /** About the person looking. */
  viewer?: boolean;
  /** For a choice: what it may be. */
  choices?: readonly string[];
  /** The kinds of rule it's for, when not every kind. */
  kinds?: readonly string[];
}

const TEXT_OPS = ["is", "is_not", "contains", "not_contains"] as const;
const SET_OPS = ["is", "is_not"] as const;
const RANGE_OPS = ["at_least", "at_most", "between"] as const;
const WHEN_OPS = ["before", "after", "between", "in_last", "not_in_last"] as const;

/** Every field a condition may name, as the server has them (catalog::rules). */
export const FIELDS: readonly FieldSpec[] = [
  { name: "title", ops: TEXT_OPS, values: "text" },
  { name: "genre", ops: SET_OPS, values: "tag" },
  { name: "label", ops: SET_OPS, values: "tag" },
  { name: "collection", ops: SET_OPS, values: "collection" },
  // A playlist's: a collection looks in its own library.
  { name: "library", ops: SET_OPS, values: "library" },
  { name: "studio", ops: SET_OPS, values: "tag" },
  { name: "network", ops: SET_OPS, values: "tag" },
  { name: "country", ops: SET_OPS, values: "tag" },
  { name: "content_rating", ops: SET_OPS, values: "text" },
  { name: "edition", ops: TEXT_OPS, values: "text" },
  { name: "actor", ops: SET_OPS, values: "person" },
  { name: "director", ops: SET_OPS, values: "person" },
  { name: "writer", ops: SET_OPS, values: "person" },
  { name: "producer", ops: SET_OPS, values: "person" },
  { name: "year", ops: ["is", "is_not", "before", "after", "between", "at_least", "at_most"], values: "year" },
  { name: "decade", ops: SET_OPS, values: "decade" },
  { name: "released", ops: WHEN_OPS, values: "date" },
  // A show's: one of its episodes was released then.
  { name: "episode_released", ops: ["before", "after", "between", "in_last"], values: "date", kinds: ["show"] },
  // Its newest episode out so far, so "isn't in the last…" finds shows gone quiet.
  { name: "latest_episode", ops: WHEN_OPS, values: "date", kinds: ["show"] },
  { name: "added", ops: WHEN_OPS, values: "date" },
  { name: "critic_rating", ops: RANGE_OPS, values: "rating" },
  { name: "audience_rating", ops: RANGE_OPS, values: "rating" },
  { name: "audience_votes", ops: RANGE_OPS, values: "votes" },
  { name: "duration", ops: RANGE_OPS, values: "minutes" },
  { name: "resolution", ops: SET_OPS, values: "choice", choices: ["4k", "1080p", "720p", "sd"] },
  { name: "hdr", ops: ["is"], values: "flag" },
  { name: "audio_language", ops: SET_OPS, values: "language" },
  { name: "subtitle_language", ops: SET_OPS, values: "language" },
  {
    name: "watch_state",
    ops: SET_OPS,
    values: "choice",
    choices: ["unwatched", "in_progress", "watched"],
    viewer: true,
  },
  { name: "times_watched", ops: ["is", "at_least", "at_most"], values: "number", viewer: true },
  { name: "last_watched", ops: WHEN_OPS, values: "date", viewer: true },
  { name: "my_rating", ops: ["is", "at_least", "at_most", "between", "set", "not_set"], values: "stars", viewer: true },
  { name: "in_my_list", ops: ["is"], values: "flag", viewer: true },
];

/** The field select's groups, in order (DESIGN.md: The title, People, Dates, Ratings, The copy, For whoever is looking). */
export const FIELD_GROUPS: readonly { name: string; fields: readonly string[] }[] = [
  {
    name: "title",
    fields: [
      "title",
      "genre",
      "label",
      "library",
      "collection",
      "studio",
      "network",
      "country",
      "content_rating",
      "edition",
    ],
  },
  { name: "people", fields: ["actor", "director", "writer", "producer"] },
  { name: "dates", fields: ["year", "decade", "released", "episode_released", "latest_episode", "added"] },
  { name: "ratings", fields: ["critic_rating", "audience_rating", "audience_votes"] },
  { name: "copy", fields: ["duration", "resolution", "hdr", "audio_language", "subtitle_language"] },
  { name: "viewer", fields: ["watch_state", "times_watched", "last_watched", "my_rating", "in_my_list"] },
];

/** The kinds a rule lists. */
export const KINDS = ["movie", "show", "episode"] as const;

/** Those a library of `libraryKind` holds. */
export function kindsIn(libraryKind: string): readonly string[] {
  return libraryKind === "shows" ? ["show", "episode"] : libraryKind === "movies" ? ["movie"] : [];
}

/** How far "in the last…" counts. */
export const UNITS = ["days", "weeks", "months", "years"] as const;

/** The languages offered for audio and subtitles, as probes write them. */
export const LANGUAGES = [
  "eng",
  "spa",
  "fra",
  "deu",
  "ita",
  "por",
  "jpn",
  "kor",
  "zho",
  "hin",
  "rus",
  "ara",
  "nld",
  "swe",
  "nor",
  "dan",
  "fin",
  "pol",
  "tur",
  "heb",
] as const;

export function fieldSpec(field: string): FieldSpec | undefined {
  return FIELDS.find((spec) => spec.name === field);
}

/** How many values a comparison takes: a number, or "many" (chips). */
export function valuesWanted(spec: FieldSpec, op: string): number | "many" {
  if (op === "set" || op === "not_set") return 0;
  if (op === "between") return 2;
  if (["before", "after", "at_least", "at_most", "in_last", "not_in_last"].includes(op)) return 1;
  if (spec.values === "flag") return 1;
  if (op === "contains" || op === "not_contains") return 1;
  if (spec.values === "year" || spec.values === "number" || spec.values === "stars") return 1;
  return "many";
}

/** A new condition: the field's first comparison, and nothing chosen yet (a flag is yes). */
export function newCondition(field = "genre"): Condition {
  const spec = fieldSpec(field) ?? FIELDS[1]!;
  const op = spec.ops[0] ?? "is";
  return {
    key: newKey(),
    field: spec.name,
    op,
    values: spec.values === "flag" ? [true] : spec.values === "choice" && spec.viewer ? [spec.choices?.[0] ?? ""] : [],
  };
}

/** A condition moved to another comparison: what still fits is kept. */
export function withOp(condition: Condition, op: string): Condition {
  const spec = fieldSpec(condition.field);
  if (!spec) return { ...condition, op };
  const was = valuesWanted(spec, condition.op);
  const wanted = valuesWanted(spec, op);
  const inLast = op === "in_last" || op === "not_in_last";
  const wasInLast = condition.op === "in_last" || condition.op === "not_in_last";
  // A count of days isn't a date, nor a date a count.
  let values = inLast !== wasInLast ? [] : condition.values;
  if (wanted !== "many") values = values.slice(0, wanted);
  if (was === "many" && wanted !== "many") values = values.slice(0, wanted);
  const next: Condition = { key: condition.key, field: condition.field, op, values };
  if (inLast) next.unit = condition.unit ?? "days";
  return next;
}

/** Whether a condition has what it needs to be counted. */
export function complete(condition: Condition): boolean {
  const spec = fieldSpec(condition.field);
  if (!spec || !spec.ops.includes(condition.op)) return false;
  const wanted = valuesWanted(spec, condition.op);
  const values = condition.values.filter((v) => v !== "" && !(typeof v === "number" && Number.isNaN(v)));
  if (wanted === "many") return values.length > 0;
  return values.length === wanted;
}

/** Each condition, with its place (its index in each group, from the outermost). */
export function conditions(group: Group, at: number[] = []): { at: number[]; condition: Condition }[] {
  return group.items.flatMap((clause, n) =>
    isGroup(clause) ? conditions(clause, [...at, n]) : [{ at: [...at, n], condition: clause }],
  );
}

/** Whether part of a rule is about the person looking. */
export function forTheViewer(group: Group): boolean {
  return conditions(group).some(({ condition }) => fieldSpec(condition.field)?.viewer);
}

/* ---- Reading and writing the server's JSON ---- */

type Json = Record<string, unknown>;

function readGroup(value: unknown): Group {
  const object = (value && typeof value === "object" ? value : {}) as Json;
  const any = Array.isArray(object.any);
  const list = (any ? object.any : object.all) as unknown[] | undefined;
  return {
    key: newKey(),
    any,
    items: (Array.isArray(list) ? list : []).map((item): Clause => {
      const clause = (item && typeof item === "object" ? item : {}) as Json;
      if ("all" in clause || "any" in clause) return readGroup(clause);
      const field = typeof clause.field === "string" ? clause.field : "";
      const values = Array.isArray(clause.values)
        ? (clause.values as unknown[]).filter((v): v is Value => ["string", "number", "boolean"].includes(typeof v))
        : [];
      const condition: Condition = {
        key: newKey(),
        field,
        op: typeof clause.op === "string" ? clause.op : "",
        values: ["collection", "library"].includes(fieldSpec(field)?.values ?? "") ? values.map(idOf) : values,
      };
      if (typeof clause.unit === "string") condition.unit = clause.unit;
      return condition;
    }),
  };
}

/** An id as the server names it elsewhere: a rule keeps it without its dashes. */
function idOf(value: Value): Value {
  return typeof value === "string"
    ? value.replace(/^([0-9a-f]{8})([0-9a-f]{4})([0-9a-f]{4})([0-9a-f]{4})([0-9a-f]{12})$/, "$1-$2-$3-$4-$5")
    : value;
}

/** A rule from the server's JSON (catalog.md#smart-rules). */
export function readRule(json: unknown): Rule {
  const object = (json && typeof json === "object" ? json : {}) as Json;
  const sort = (object.sort && typeof object.sort === "object" ? object.sort : {}) as Json;
  return {
    kind: typeof object.kind === "string" ? object.kind : "movie",
    match: readGroup(object.match),
    sort: typeof sort.by === "string" ? sort.by : "title",
    descending: sort.descending === true,
    limit: typeof object.limit === "number" ? object.limit : null,
  };
}

/** A new rule of `kind`: newest added first, no conditions yet. */
export function newRule(kind: string): Rule {
  return { kind, match: { key: newKey(), any: false, items: [] }, sort: "added", descending: true, limit: null };
}

/**
 * The rule as the server takes it. `counting` leaves out conditions with
 * nothing chosen yet (and groups left empty), as the preview counts; each
 * condition sent is mapped from its place there to its key, so a refusal
 * finds its row.
 */
export function writeRule(rule: Rule, counting = false): { json: Json; places: Map<string, string> } {
  const places = new Map<string, string>();
  const write = (group: Group, at: number[]): Json => {
    const items: Json[] = [];
    for (const clause of group.items) {
      if (isGroup(clause)) {
        const inner = write(clause, [...at, items.length]);
        const list = (inner.any ?? inner.all) as unknown[];
        if (counting && list.length === 0) continue;
        places.set([...at, items.length].join("."), clause.key);
        items.push(inner);
      } else {
        if (counting && !complete(clause)) continue;
        places.set([...at, items.length].join("."), clause.key);
        const condition: Json = { field: clause.field, op: clause.op };
        if (clause.values.length) condition.values = clause.values;
        if (clause.op === "in_last" || clause.op === "not_in_last") condition.unit = clause.unit ?? "days";
        items.push(condition);
      }
    }
    return { [group.any ? "any" : "all"]: items };
  };
  const json: Json = {
    version: 1,
    kind: rule.kind,
    match: write(rule.match, []),
    sort: { by: rule.sort, descending: rule.descending },
  };
  if (rule.limit !== null) json.limit = rule.limit;
  return { json, places };
}

/** The clause at a refusal's place, by its key. */
export function keyAt(places: Map<string, string>, at: unknown): string | undefined {
  if (!Array.isArray(at) || at.length === 0 || !at.every((n) => typeof n === "number")) return undefined;
  return places.get(at.join("."));
}

/** The rule with one clause changed, found by its key. */
export function changed(group: Group, key: string, change: (clause: Clause) => Clause | null): Group {
  const items: Clause[] = [];
  for (const clause of group.items) {
    if (clause.key === key) {
      const next = change(clause);
      if (next) items.push(next);
    } else items.push(isGroup(clause) ? changed(clause, key, change) : clause);
  }
  return { ...group, items };
}

/** How deep a clause sits: 1 for the rule's own group. */
export function depthOf(group: Group, key: string, depth = 1): number | null {
  if (group.key === key) return depth;
  for (const clause of group.items) {
    if (isGroup(clause)) {
      const found = depthOf(clause, key, depth + 1);
      if (found !== null) return found;
    }
  }
  return null;
}

/** The first condition with nothing chosen, for Save's check. */
export function firstIncomplete(group: Group): Condition | undefined {
  return conditions(group).find(({ condition }) => !complete(condition))?.condition;
}

/* ---- In words ---- */

/**
 * What a library is called by its id, among those this profile sees: "…"
 * till they're read, and nothing for one that isn't there.
 */
export function libraryNames(libraries: readonly { id: string; name: string }[] | undefined) {
  return (id: string) => (libraries ? libraries.find((l) => l.id === id)?.name : "…");
}

/** A word from the collections area, made at run time (each key is in English: testSetup.ts checks). */
function say(key: string, options?: Record<string, unknown>): string {
  return (t as unknown as (key: string, options?: Record<string, unknown>) => string)(`collections:${key}`, options);
}

function has(key: string): boolean {
  return i18n.exists(`collections:${key}`);
}

/** A field's name in the select: "Genre". */
export function fieldName(field: string): string {
  return has(`rules.fields.${field}`) ? say(`rules.fields.${field}`) : field;
}

/** A comparison's name in the select: "is at least". */
export function opName(op: string): string {
  return has(`rules.ops.${op}`) ? say(`rules.ops.${op}`) : op;
}

/** A choice's name: "4K", "Unwatched". */
export function choiceName(value: string): string {
  return has(`rules.choices.${value}`) ? say(`rules.choices.${value}`) : value;
}

/** A kind, counted: "movies", "1 movie". */
export function kindWord(kind: string, n?: number): string {
  const key = KINDS.includes(kind as (typeof KINDS)[number]) ? kind : "title";
  return n === undefined ? say(`rules.kinds.${key}`) : say(`rules.counted.${key}`, { count: n, shown: count(n) });
}

/** A sort in words, as the rule's lead says it: "newest added first". */
export function sortWords(sort: string, descending: boolean): string {
  if (sort === "random") return say("rules.sorts.random");
  const key = `rules.sorts.${sort}_${descending ? "desc" : "asc"}`;
  return has(key) ? say(key) : sort;
}

/** One value as words say it, within quotes for names. */
function valueWords(spec: FieldSpec | undefined, value: Value, names: (id: string) => string | undefined): string {
  if (!spec) return String(value);
  switch (spec.values) {
    case "text":
    case "tag":
    case "person":
      return say("rules.quoted", { value: String(value) });
    case "collection":
      return say("rules.quoted", { value: names(String(value)) ?? say("rules.aCollection") });
    // Deleted, or no longer this profile's to see: both read the same.
    case "library": {
      const name = names(String(value));
      return name === undefined ? say("rules.missingLibrary") : say("rules.quoted", { value: name });
    }
    case "choice":
      return choiceName(String(value));
    case "language":
      return languageName(String(value));
    case "stars":
      return starWords(Number(value));
    case "minutes":
      return say("rules.minutes", { count: Number(value), shown: count(Number(value)) });
    case "rating":
      return Number(value).toLocaleString(locale(), { maximumFractionDigits: 1 });
    case "votes":
      return count(Number(value));
    case "date": {
      const day = String(value);
      const parsed = /^\d{4}-\d{2}-\d{2}$/.test(day) ? new Date(`${day}T12:00:00`) : null;
      return parsed && !Number.isNaN(parsed.getTime()) ? date(parsed, { dateStyle: "medium" }) : day;
    }
    case "year":
    case "decade":
      return String(value);
    default:
      return typeof value === "number" ? count(value) : String(value);
  }
}

/** A condition's values in words: "“Thriller” or “Horror”", "1990 and 1999", "30 days". */
function valuesWords(
  condition: Condition,
  spec: FieldSpec | undefined,
  names: (id: string) => string | undefined,
): string {
  if (condition.op === "in_last" || condition.op === "not_in_last") {
    const n = Number(condition.values[0] ?? 0);
    return say(`rules.units.${UNITS.includes(condition.unit as (typeof UNITS)[number]) ? condition.unit : "days"}`, {
      count: n,
      shown: count(n),
    });
  }
  const shown = condition.values.map((value) => valueWords(spec, value, names));
  if (condition.op === "between") return say("rules.between", { from: shown[0] ?? "", to: shown[1] ?? "" });
  return orList(shown);
}

/** A condition in words: "genre is “Thriller” or “Horror”", "the person looking hasn’t watched it". */
export function conditionWords(
  condition: Condition,
  names: (id: string) => string | undefined = () => undefined,
): string {
  const spec = fieldSpec(condition.field);
  const value = valuesWords(condition, spec, names);
  // About the person looking: as the viewer, never "watch state".
  // Several states: each said as the viewer, "or" for is and "and" for is not.
  const states = condition.values.map((v) => `rules.viewer.watch_state.${condition.op}_${String(v)}`);
  if (condition.field === "watch_state" && states.length > 0 && states.every(has))
    return states.map((key) => say(key)).join(say(condition.op === "is_not" ? "rules.joinAnd" : "rules.joinOr"));
  if (condition.field === "in_my_list")
    return say(condition.values[0] === false ? "rules.viewer.notInMyList" : "rules.viewer.inMyList");
  if (condition.field === "hdr") return say(condition.values[0] === false ? "rules.notHdr" : "rules.hdr");
  if (condition.field === "my_rating" && (condition.op === "set" || condition.op === "not_set"))
    return say(`rules.viewer.my_rating_${condition.op}`);
  if (spec?.viewer && has(`rules.viewer.${condition.field}`))
    return say(`rules.viewer.${condition.field}`, { op: opName(condition.op), value });
  return say("rules.condition", {
    field: say(`rules.fieldWords.${has(`rules.fieldWords.${condition.field}`) ? condition.field : "other"}`),
    op: opName(condition.op),
    value,
  });
}

/** A group in words, its own all or any joining it: brackets only within a line's group. */
function groupWords(group: Group, names: (id: string) => string | undefined, nested: boolean): string {
  const parts = group.items.map((clause) =>
    isGroup(clause) ? groupWords(clause, names, true) : conditionWords(clause, names),
  );
  const joined = parts.join(say(group.any ? "rules.joinOr" : "rules.joinAnd"));
  return nested && parts.length > 1 ? say("rules.bracketed", { words: joined }) : joined;
}

/**
 * The rule in words: a lead ("The first 20 movies, newest added first,
 * where:"; "where any of these:" for any) and a line for each clause at
 * the top. A rule with no condition is its lead alone ("Every movie, …").
 */
export function ruleWords(
  rule: Rule,
  names: (id: string) => string | undefined = () => undefined,
  counting = false,
): { lead: string; lines: string[]; named: string[] } {
  const pruned = counting ? prune(rule.match) : rule.match;
  const lines = pruned.items.map((clause) =>
    isGroup(clause) ? groupWords(clause, names, false) : conditionWords(clause, names),
  );
  const kind = kindWord(rule.kind);
  const sorted = sortWords(rule.sort, rule.descending);
  const which =
    rule.limit !== null
      ? say("rules.lead.first", { counted: kindWord(rule.kind, rule.limit) })
      : say("rules.lead.all", { kind });
  const lead =
    lines.length === 0
      ? say("rules.lead.nothingElse", { which, sorted })
      : say(pruned.any && lines.length > 1 ? "rules.lead.whereAny" : "rules.lead.where", { which, sorted });
  // What the lines quote, which can be long: a label, a person, a collection's name.
  const named = conditions(pruned).flatMap(({ condition }) => {
    const words = condition.values.filter((value) => typeof value === "string");
    const byId = ["collection", "library"].includes(fieldSpec(condition.field)?.values ?? "");
    // One that isn't here is said without a name.
    return byId ? words.flatMap((id) => names(id) ?? []) : words;
  });
  return { lead, lines, named };
}

/** A group without its conditions that have nothing chosen, nor groups left empty. */
function prune(group: Group): Group {
  return {
    ...group,
    items: group.items
      .map((clause) => (isGroup(clause) ? prune(clause) : clause))
      .filter((clause) => (isGroup(clause) ? clause.items.length > 0 : complete(clause))),
  };
}
