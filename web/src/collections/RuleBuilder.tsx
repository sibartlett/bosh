// The rule builder (DESIGN.md#collections-and-playlists, The rule): what
// it lists, then "Titles that match [All | Any] of these", each condition a
// row (the field, how it compares, the value, and × named for what it
// removes), the group's word between rows so the rule reads down the page
// as a sentence, and Add a condition and Add a group at each group's foot.
// A group is a box on `sunken`, a group inside it on `paper`, so nesting
// reads by its edges; the builder offers three levels, and a deeper rule
// (from a tool or the API) is drawn the same, further in. Conditions about
// the person looking sit on `tint-soft`. A refused condition has the
// danger edge and the server's words under it.
import { useQuery } from "@tanstack/react-query";
import { useId, useState, type KeyboardEvent } from "react";
import { useTranslation } from "react-i18next";
import { api, call } from "../api";
import { Icon } from "../ui";
import { starWords } from "../myList/myList";
import type { Collection } from "./data";
import {
  changed,
  choiceName,
  conditionWords,
  FIELD_GROUPS,
  fieldName,
  fieldSpec,
  holdsKind,
  isGroup,
  LANGUAGES,
  newCondition,
  newKey,
  opName,
  UNITS,
  valuesWanted,
  withOp,
  type Clause,
  type Condition,
  type Group,
  type Value,
} from "./rules";
import { languageName } from "../names";

/** The levels of groups the builder offers. */
const LEVELS = 3;

export interface BuilderContext {
  /** The library a collection's rule looks in; none for a playlist's. */
  library?: string;
  /** Labels are offered (administrators and an account's main profile). */
  labels: boolean;
  /** The kind the rule finds: some fields are for one kind only. */
  kind?: string;
  /** The library's collections, for "Collection is …". */
  collections: Collection[];
  /** The libraries this profile sees, for "Library is …" in a playlist's; none till they're read. */
  libraries?: { id: string; name: string; kind: string }[];
  /** What a collection or a library is called, by its id. */
  names: (id: string) => string | undefined;
  /** What's wrong with a condition, by its key. */
  problems: Record<string, string>;
}

/** The decades offered: the 1900s to this one. */
function decades(): number[] {
  const now = Math.floor(new Date().getFullYear() / 10) * 10;
  const out: number[] = [];
  for (let d = now; d >= 1900; d -= 10) out.push(d);
  return out;
}

/** The libraries that hold what the rule lists. */
function librariesFor(context: BuilderContext) {
  return (context.libraries ?? []).filter((l) => holdsKind(l.kind, context.kind));
}

/** The fields this rule may offer. */
function offered(context: BuilderContext): { name: string; fields: string[] }[] {
  return FIELD_GROUPS.map((group) => ({
    name: group.name,
    fields: group.fields.filter(
      (field) =>
        (field !== "label" || context.labels) &&
        (field !== "collection" || !!context.library) &&
        // A collection is one library's already.
        (field !== "library" || (!context.library && librariesFor(context).length > 0)) &&
        (fieldSpec(field)?.kinds?.includes(context.kind ?? "") ?? true),
    ),
  })).filter((group) => group.fields.length > 0);
}

export function GroupBox(props: {
  group: Group;
  depth: number;
  context: BuilderContext;
  onChange: (group: Group) => void;
  /** Removes this group; none for the rule's own. */
  onRemove?: () => void;
}) {
  const { t } = useTranslation("collections");
  const { group, depth, context } = props;
  const set = (key: string, change: (clause: Clause) => Clause | null) => props.onChange(changed(group, key, change));
  const join = t(group.any ? "builder.or" : "builder.and");
  const matchId = useId();
  return (
    <div className={`cl-group depth-${Math.min(depth, 3)}`} role="group" aria-labelledby={matchId}>
      <div className="cl-match">
        <span id={matchId} className="sr-only">
          {depth === 1 ? t("builder.matchLabel") : t("builder.groupLabel")}
        </span>
        <span aria-hidden="true">{depth === 1 ? t("builder.titlesThatMatch") : t("builder.match")}</span>
        <fieldset className="cl-seg small">
          <legend className="sr-only">{t("builder.allOrAny")}</legend>
          {[false, true].map((any) => (
            <label key={String(any)}>
              <input
                type="radio"
                name={`${matchId}-join`}
                checked={group.any === any}
                onChange={() => props.onChange({ ...group, any })}
              />
              <span>{any ? t("builder.any") : t("builder.all")}</span>
            </label>
          ))}
        </fieldset>
        <span aria-hidden="true">{t("builder.ofThese")}</span>
        {props.onRemove && (
          <button
            type="button"
            className="cl-x"
            aria-label={t("builder.removeGroup")}
            title={t("builder.removeGroup")}
            onClick={props.onRemove}
          >
            <Icon name="close" />
          </button>
        )}
      </div>
      {group.items.length > 0 && (
        <ul className="cl-items">
          {group.items.map((clause, i) => (
            <li key={clause.key} className="cl-item">
              {i > 0 && (
                <span className="cl-join" aria-hidden="true">
                  {join}
                </span>
              )}
              {isGroup(clause) ? (
                <GroupBox
                  group={clause}
                  depth={depth + 1}
                  context={context}
                  onChange={(next) => set(clause.key, () => next)}
                  onRemove={() => set(clause.key, () => null)}
                />
              ) : (
                <ConditionRow
                  condition={clause}
                  context={context}
                  onChange={(next) => set(clause.key, () => next)}
                  onRemove={() => set(clause.key, () => null)}
                />
              )}
            </li>
          ))}
        </ul>
      )}
      <div className="cl-adds">
        <button type="button" onClick={() => props.onChange({ ...group, items: [...group.items, newCondition()] })}>
          <Icon name="plus" />
          {t("builder.addCondition")}
        </button>
        {depth < LEVELS && (
          <button
            type="button"
            onClick={() =>
              props.onChange({
                ...group,
                items: [...group.items, { key: newKey(), any: !group.any, items: [newCondition()] }],
              })
            }
          >
            <Icon name="plus" />
            {t("builder.addGroup")}
          </button>
        )}
      </div>
    </div>
  );
}

function ConditionRow(props: {
  condition: Condition;
  context: BuilderContext;
  onChange: (condition: Condition) => void;
  onRemove: () => void;
}) {
  const { t } = useTranslation("collections");
  const { condition, context } = props;
  const spec = fieldSpec(condition.field);
  const id = useId();
  const problem = context.problems[condition.key];
  const groups = offered(context);
  // A field this profile isn't offered (a label, from another's rule) still shows as it is.
  const known = groups.some((g) => g.fields.includes(condition.field));
  const removing = conditionWords(condition, context.names);
  return (
    <div
      className={["cl-cond", spec?.viewer ? "viewer" : null, problem ? "bad" : null].filter(Boolean).join(" ")}
      id={`cond-${condition.key}`}
      data-condition={condition.key}
    >
      <div className="cl-cond-fields">
        <span className="cl-f">
          <label className="sr-only" htmlFor={`${id}-field`}>
            {t("builder.field")}
          </label>
          <select
            id={`${id}-field`}
            value={condition.field}
            onChange={(event) => {
              const next = newCondition(event.target.value);
              props.onChange({ ...next, key: condition.key });
            }}
          >
            {!known && <option value={condition.field}>{fieldName(condition.field)}</option>}
            {groups.map((group) => (
              <optgroup key={group.name} label={t(`builder.groups.${group.name as "title"}`)}>
                {group.fields.map((field) => (
                  <option key={field} value={field}>
                    {fieldName(field)}
                  </option>
                ))}
              </optgroup>
            ))}
          </select>
        </span>
        <span className="cl-op">
          <label className="sr-only" htmlFor={`${id}-op`}>
            {t("builder.compares")}
          </label>
          <select
            id={`${id}-op`}
            value={condition.op}
            onChange={(event) => props.onChange(withOp(condition, event.target.value))}
          >
            {(spec?.ops ?? [condition.op]).map((op) => (
              <option key={op} value={op}>
                {opName(op)}
              </option>
            ))}
          </select>
        </span>
        {spec && valuesWanted(spec, condition.op) !== 0 && (
          <span className="cl-v">
            <ValueEditor
              id={id}
              condition={condition}
              context={context}
              onChange={props.onChange}
              invalid={!!problem}
              describedBy={problem ? `${id}-problem` : undefined}
            />
          </span>
        )}
      </div>
      <button
        type="button"
        className="cl-x"
        aria-label={t("builder.remove", { what: removing })}
        title={t("builder.removeShort")}
        onClick={props.onRemove}
      >
        <Icon name="close" />
      </button>
      {spec?.viewer && (
        <p className="cl-cond-note">
          <Icon name="person" />
          {t("builder.viewerNote")}
        </p>
      )}
      {problem && (
        <p className="field-error" id={`${id}-problem`}>
          <Icon name="alert" />
          {problem}
        </p>
      )}
    </div>
  );
}

/** The value's control, by what the field holds and how it compares. */
function ValueEditor(props: {
  id: string;
  condition: Condition;
  context: BuilderContext;
  onChange: (condition: Condition) => void;
  invalid: boolean;
  describedBy?: string;
}) {
  const { t } = useTranslation("collections");
  const { condition, context, id } = props;
  const spec = fieldSpec(condition.field)!;
  const values = condition.values;
  const set = (next: Value[], unit?: string) =>
    props.onChange({ ...condition, values: next, ...(unit ? { unit } : {}) });
  const aria = { "aria-invalid": props.invalid || undefined, "aria-describedby": props.describedBy };
  const label = t("builder.value", { field: fieldName(condition.field) });
  // "In the last 30 days": a number and a unit.
  if (condition.op === "in_last" || condition.op === "not_in_last") {
    return (
      <span className="cl-pair">
        <input
          type="number"
          min={1}
          max={100000}
          inputMode="numeric"
          aria-label={label}
          {...aria}
          value={values[0] === undefined ? "" : String(values[0])}
          onChange={(event) => set(event.target.value ? [Number(event.target.value)] : [], condition.unit)}
        />
        <select
          aria-label={t("builder.unit")}
          value={condition.unit ?? "days"}
          onChange={(event) => set(values, event.target.value)}
        >
          {UNITS.map((unit) => (
            <option key={unit} value={unit}>
              {t(`builder.units.${unit}`)}
            </option>
          ))}
        </select>
      </span>
    );
  }
  const wanted = valuesWanted(spec, condition.op);
  const single = (at: number, input: "number" | "date" | "stars" | "flag" | "text") => {
    const value = values[at];
    const change = (next: Value | undefined) => {
      if (wanted === 2) {
        const list: Value[] = [values[0] ?? "", values[1] ?? ""];
        list[at] = next ?? "";
        set(list);
      } else set(next === undefined ? [] : [next]);
    };
    const name =
      wanted === 2
        ? at === 0
          ? t("builder.from", { field: fieldName(condition.field) })
          : t("builder.to", { field: fieldName(condition.field) })
        : label;
    if (input === "flag")
      return (
        <select
          aria-label={name}
          {...aria}
          value={value === false ? "no" : "yes"}
          onChange={(event) => change(event.target.value === "yes")}
        >
          <option value="yes">{t("builder.yes")}</option>
          <option value="no">{t("builder.no")}</option>
        </select>
      );
    if (input === "stars")
      return (
        <select
          aria-label={name}
          {...aria}
          value={value === undefined ? "" : String(value)}
          onChange={(event) => change(event.target.value ? Number(event.target.value) : undefined)}
        >
          <option value="">{t("builder.choose")}</option>
          {[1, 2, 3, 4, 5, 6, 7, 8, 9, 10].map((n) => (
            <option key={n} value={n}>
              {starWords(n)}
            </option>
          ))}
        </select>
      );
    // "Title contains …": words, kept as they're typed.
    if (input === "text")
      return (
        <input
          type="text"
          aria-label={name}
          {...aria}
          value={typeof value === "string" ? value : value === undefined ? "" : String(value)}
          onChange={(event) => change(event.target.value === "" ? undefined : event.target.value)}
        />
      );
    if (input === "date")
      return (
        <input
          type="date"
          aria-label={name}
          {...aria}
          value={typeof value === "string" ? value : ""}
          onChange={(event) => change(event.target.value || undefined)}
        />
      );
    return (
      <input
        type="number"
        inputMode="decimal"
        aria-label={name}
        {...aria}
        step={spec.values === "rating" ? 0.1 : 1}
        value={value === undefined || value === "" ? "" : String(value)}
        onChange={(event) => change(event.target.value === "" ? undefined : Number(event.target.value))}
      />
    );
  };
  const unitWord =
    spec.values === "minutes" ? t("builder.minutesUnit") : spec.values === "rating" ? t("builder.ratingUnit") : null;
  if (wanted !== "many") {
    const input =
      spec.values === "date"
        ? "date"
        : spec.values === "stars"
          ? "stars"
          : spec.values === "flag"
            ? "flag"
            : spec.values === "text" || spec.values === "tag" || spec.values === "person"
              ? "text"
              : "number";
    return (
      <span className="cl-pair">
        {single(0, input)}
        {wanted === 2 && (
          <>
            <span>{t("builder.and")}</span>
            {single(1, input)}
          </>
        )}
        {unitWord && <span className="cl-unit">{unitWord}</span>}
      </span>
    );
  }
  // Choices: each a toggle.
  if (spec.values === "choice")
    return (
      <span className="cl-choices" role="group" aria-label={label}>
        {(spec.choices ?? []).map((choice) => {
          const on = values.includes(choice);
          return (
            <button
              key={choice}
              type="button"
              className="cl-choice"
              aria-pressed={on}
              onClick={() => set(on ? values.filter((v) => v !== choice) : [...values, choice])}
            >
              {choiceName(choice)}
            </button>
          );
        })}
      </span>
    );
  if (spec.values === "collection")
    return (
      <Chips
        id={id}
        label={label}
        values={values}
        aria={aria}
        shown={(v) => context.collections.find((c) => c.id === v)?.title ?? String(v)}
        onChange={set}
        picker={{
          options: context.collections
            .filter((c) => c.made?.kind !== "smart")
            .map((c) => ({ value: c.id, label: c.title })),
          choose: t("builder.chooseCollection"),
        }}
      />
    );
  if (spec.values === "library")
    return (
      <Chips
        id={id}
        label={label}
        values={values}
        aria={aria}
        shown={(v) => context.names(String(v)) ?? t("builder.missingLibrary")}
        onChange={set}
        picker={{
          options: librariesFor(context).map((l) => ({ value: l.id, label: l.name })),
          choose: t("builder.chooseLibrary"),
        }}
      />
    );
  if (spec.values === "language")
    return (
      <Chips
        id={id}
        label={label}
        values={values}
        aria={aria}
        shown={(v) => languageName(String(v))}
        onChange={set}
        picker={{
          options: LANGUAGES.map((code) => ({ value: code, label: languageName(code) })),
          choose: t("builder.chooseLanguage"),
        }}
      />
    );
  if (spec.values === "decade")
    return (
      <Chips
        id={id}
        label={label}
        values={values}
        aria={aria}
        shown={(v) => t("builder.decade", { decade: v })}
        onChange={set}
        picker={{
          options: decades().map((d) => ({ value: d, label: t("builder.decade", { decade: d }) })),
          choose: t("builder.chooseDecade"),
        }}
      />
    );
  return (
    <Chips
      id={id}
      label={label}
      values={values}
      aria={aria}
      onChange={set}
      suggest={condition.field === "genre" ? context.library : undefined}
    />
  );
}

/** The library's genres, offered as a genre is typed. */
function useGenres(library: string | undefined) {
  return useQuery({
    queryKey: ["genres", library ?? ""],
    queryFn: () => call(api.GET("/api/v1/libraries/{id}/genres", { params: { path: { id: library ?? "" } } })),
    enabled: !!library,
    staleTime: 60_000,
  });
}

/**
 * Values as chips ("Thriller ×"), with "or…" to add another: typed (Enter
 * or a comma adds it), or chosen from a select where the values are known.
 */
function Chips(props: {
  id: string;
  label: string;
  values: Value[];
  aria: { "aria-invalid"?: true; "aria-describedby"?: string };
  shown?: (value: Value) => string;
  onChange: (values: Value[]) => void;
  picker?: { options: { value: Value; label: string }[]; choose: string };
  /** The library whose genres are suggested. */
  suggest?: string;
}) {
  const { t } = useTranslation("collections");
  const [text, setText] = useState("");
  const genres = useGenres(props.suggest);
  const list = `${props.id}-suggest`;
  const show = props.shown ?? ((v: Value) => String(v));
  const add = (value: Value) => {
    if (typeof value === "string" && !value.trim()) return;
    const clean = typeof value === "string" ? value.trim() : value;
    if (!props.values.includes(clean)) props.onChange([...props.values, clean]);
  };
  const keys = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === "Enter" || event.key === ",") {
      event.preventDefault();
      add(text);
      setText("");
    } else if (event.key === "Backspace" && !text && props.values.length) {
      props.onChange(props.values.slice(0, -1));
    }
  };
  return (
    <span className={props.aria["aria-invalid"] ? "cl-tags bad" : "cl-tags"}>
      {props.values.map((value, i) => (
        <span key={`${String(value)}-${i}`} className="cl-tag">
          <bdi>{show(value)}</bdi>
          <button
            type="button"
            aria-label={t("builder.removeValue", { value: show(value) })}
            onClick={() => props.onChange(props.values.filter((_, j) => j !== i))}
          >
            <Icon name="close" />
          </button>
        </span>
      ))}
      {props.picker ? (
        <select
          aria-label={props.values.length ? t("builder.orAnother", { label: props.label }) : props.label}
          {...props.aria}
          value=""
          onChange={(event) => {
            const option = props.picker?.options.find((o) => String(o.value) === event.target.value);
            if (option) add(option.value);
          }}
        >
          <option value="">{props.values.length ? t("builder.orMore") : props.picker.choose}</option>
          {props.picker.options
            .filter((o) => !props.values.includes(o.value))
            .map((o) => (
              <option key={String(o.value)} value={String(o.value)}>
                {o.label}
              </option>
            ))}
        </select>
      ) : (
        <>
          <input
            type="text"
            aria-label={props.values.length ? t("builder.orAnother", { label: props.label }) : props.label}
            {...props.aria}
            list={props.suggest ? list : undefined}
            placeholder={props.values.length ? t("builder.orMore") : t("builder.type")}
            value={text}
            onChange={(event) => {
              const next = event.target.value;
              // A suggestion picked from the list adds at once.
              if (props.suggest && genres.data?.items.some((g) => g.name === next)) {
                add(next);
                setText("");
              } else setText(next);
            }}
            onKeyDown={keys}
            onBlur={() => {
              if (text.trim()) {
                add(text);
                setText("");
              }
            }}
          />
          {props.suggest && (
            <datalist id={list}>
              {(genres.data?.items ?? [])
                .filter((g) => !props.values.includes(g.name))
                .map((g) => (
                  <option key={g.name} value={g.name} />
                ))}
            </datalist>
          )}
        </>
      )}
    </span>
  );
}
