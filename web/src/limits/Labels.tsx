// Labels in limits (DESIGN.md#the-limits-editor): one component for a
// profile's limits and a new invitation. A summary row, "None" or "Hides
// 1 label · Shows 1 past the age limit", with a disclosure button; the
// lists collapsed while nothing is set and open once labels are, the
// choice remembered for the visit. Labels follow the age limit: with one,
// shown labels show works past it, as well as the rest or instead of it;
// without one, the list becomes "Only show", and labels left from a
// removed age limit are drawn idle.
import { useId, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { t } from "../i18n";
import { Section } from "../settings/common";
import { cx, Icon } from "../ui";
import { hasLabel, LABELS_AT_MOST, sameLabel, shownApply, type ShowMode } from "./data";

export type LabelChoice = { hidden: string[]; shown: string[]; show: ShowMode };

/** Whether each scope's lists are open, as toggled this visit. */
const opened = new Map<string, boolean>();

/** Forgets which lists were opened, as a new visit would: for tests. */
export function forgetLabelsOpened() {
  opened.clear();
}

export const quoted = (labels: readonly string[]) => labels.map((l) => `“${l}”`);

/** The summary row's words: "None", or what hides and shows. Idle labels are left out. */
export function labelsLine(choice: LabelChoice, hasAge: boolean, locked: readonly string[] = []): string | null {
  const hides = choice.hidden.filter((l) => !hasLabel(locked, l)).length + locked.length;
  const parts: string[] = [];
  if (hides) parts.push(t("limits:labels.hides", { count: hides }));
  if (shownApply(choice.shown, choice.show, hasAge)) {
    parts.push(
      choice.show === "instead"
        ? t("limits:labels.onlyLabeled", { labels: orList(quoted(choice.shown)) })
        : t("limits:labels.showsPast", { count: choice.shown.length }),
    );
  }
  return parts.length ? parts.join(" · ") : null;
}

/** "“A” or “B”". */
export function orList(items: readonly string[]): string {
  if (items.length < 2) return items.join("");
  return t("limits:labels.or", { items: items.slice(0, -1).join(t("common:list.separator")), last: items.at(-1) });
}

export function Labels(props: {
  /** Where it is, for the remembered open state: "limits:<profile>" or "invitation". */
  scope: string;
  /** Its heading's id, where a jump list links to it. */
  headingId?: string;
  value: LabelChoice;
  /** Whether an age limit applies: shown labels show past it. */
  hasAge: boolean;
  /** The main profile's hidden labels, which hide here too and can't be taken off. */
  locked?: string[];
  /** The main profile's name, where it caps this one. */
  lockedBy?: string;
  /** The profile's name; none for an invitation ("they"). */
  subject: string | null;
  /** Whether the one setting them is an administrator, whose own tags they are. */
  admin: boolean;
  /** The server's labels, to add from. */
  available: readonly string[];
  onChange: (next: LabelChoice) => void;
  saved?: boolean;
  error?: string;
}) {
  const { t } = useTranslation("limits");
  const id = useId();
  const { value, hasAge, subject } = props;
  const locked = props.locked ?? [];
  const anySet = value.hidden.length > 0 || value.shown.length > 0 || locked.length > 0;
  const [open, setOpen] = useState(() => opened.get(props.scope) ?? anySet);
  const line = labelsLine(value, hasAge, locked);
  const who = subject ?? t("labels.them");
  const toggle = () => {
    opened.set(props.scope, !open);
    setOpen(!open);
  };
  const idle = !hasAge && value.shown.length > 0 && value.show === "as_well";
  const taken = [...locked, ...value.hidden, ...value.shown];
  const left = props.available.filter((l) => !hasLabel(taken, l));
  const add = (list: "hidden" | "shown", label: string) => {
    if (!label || hasLabel(value[list], label)) return;
    const next = { ...value, [list]: [...value[list], label] };
    // The first label shown with no age limit to show past: only these.
    if (list === "shown" && value.shown.length === 0 && !hasAge) next.show = "instead";
    props.onChange(next);
  };
  const remove = (list: "hidden" | "shown", label: string) => {
    const next = { ...value, [list]: value[list].filter((l) => !sameLabel(l, label)) };
    if (list === "shown" && next.shown.length === 0) next.show = "as_well";
    props.onChange(next);
  };
  const intro = [
    props.admin ? t("labels.introAdmin") : t("labels.introMain"),
    hasAge ? t("labels.useAge", { who }) : t("labels.useNoAge", { who }),
    subject
      ? props.admin
        ? t("labels.neverReads", { name: subject })
        : t("labels.neverReadsMain", { name: subject })
      : t("labels.neverReadsThey"),
  ].join(" ");
  return (
    <Section id={props.headingId ?? `${id}-h`} title={t("labels.title")} saved={props.saved}>
      <p className="text-base text-ink-soft">{intro}</p>
      <div className="flex flex-wrap items-center justify-between gap-3 rounded-md border border-line bg-sunken py-2.5 pr-3 pl-3.5">
        <span className="text-base text-ink">{line ?? t("labels.none")}</span>
        <button
          type="button"
          aria-expanded={open}
          aria-controls={`${id}-body`}
          onClick={toggle}
          className="inline-flex min-h-9 cursor-pointer items-center rounded-md border border-line-control px-3 text-sm font-semibold text-ink hover:bg-well pointer-coarse:min-h-11"
        >
          {open ? t("labels.done") : anySet ? t("labels.change") : t("labels.add")}
        </button>
      </div>
      {props.error && (
        <p role="alert" className="flex items-center gap-1.5 text-sm text-danger">
          <Icon name="alert" className="size-4" />
          {props.error}
        </p>
      )}
      <div id={`${id}-body`} hidden={!open} className="flex flex-col gap-5">
        <Group
          icon="hidden"
          heading={t("labels.hideTitle")}
          hint={subject ? t("labels.hideHint", { name: subject }) : t("labels.hideHintThey")}
        >
          <Chips
            kind="hide"
            labels={[...locked, ...value.hidden.filter((l) => !hasLabel(locked, l))]}
            locked={locked}
            onRemove={(l) => remove("hidden", l)}
          />
          <AddLabel
            list="hidden"
            left={left}
            full={value.hidden.length >= LABELS_AT_MOST}
            none={props.available.length === 0}
            onAdd={(l) => add("hidden", l)}
          />
        </Group>
        {hasAge ? (
          <Group icon="check" heading={t("labels.alsoTitle")} hint={t("labels.alsoHint")}>
            <Chips kind="show" labels={value.shown} onRemove={(l) => remove("shown", l)} />
            <AddLabel
              list="shown"
              left={left}
              full={value.shown.length >= LABELS_AT_MOST}
              none={props.available.length === 0}
              onAdd={(l) => add("shown", l)}
            />
            {value.shown.length > 0 && (
              <ModeChoice
                value={value.show}
                who={who}
                subject={subject}
                onChange={(show) => props.onChange({ ...value, show })}
              />
            )}
          </Group>
        ) : (
          <Group
            icon="check"
            heading={t("labels.onlyTitle")}
            hint={idle ? undefined : subject ? t("labels.onlyHint", { name: subject }) : t("labels.onlyHintThey")}
          >
            <Chips kind="show" idle={idle} labels={value.shown} onRemove={(l) => remove("shown", l)} />
            <AddLabel
              list="shown"
              left={left}
              full={value.shown.length >= LABELS_AT_MOST}
              none={props.available.length === 0}
              onAdd={(l) => add("shown", l)}
            />
            {idle && (
              <p className="flex items-start gap-2 text-sm text-muted">
                <Icon name="clock" className="mt-0.5 size-4" />
                <span>
                  {t("labels.idle")}{" "}
                  <button
                    type="button"
                    onClick={() => props.onChange({ ...value, show: "instead" })}
                    className="cursor-pointer font-semibold text-primary-strong underline pointer-coarse:min-h-11"
                  >
                    {t("labels.idleOnly")}
                  </button>
                </span>
              </p>
            )}
          </Group>
        )}
        {((value.hidden.length > 0 && value.shown.length > 0) || props.lockedBy) && (
          <p className="flex items-start gap-2 text-sm text-ink-soft">
            <Icon name="alert" className="mt-0.5 size-4" />
            <span>
              {[
                value.hidden.length > 0 && value.shown.length > 0 ? t("labels.bothHide") : "",
                props.lockedBy ? t("labels.cantPastMain", { who, main: props.lockedBy }) : "",
              ]
                .filter(Boolean)
                .join(" ")}
            </span>
          </p>
        )}
      </div>
    </Section>
  );
}

function Group(props: { icon: "hidden" | "check"; heading: string; hint?: string; children: ReactNode }) {
  const id = useId();
  return (
    <div role="group" aria-labelledby={id} className="flex flex-col gap-2">
      <h3 id={id} className="flex items-center gap-2 text-md font-semibold">
        <Icon name={props.icon} className="size-5 text-ink-soft" />
        {props.heading}
      </h3>
      {props.hint && <p className="text-sm text-muted">{props.hint}</p>}
      {props.children}
    </div>
  );
}

function Chips(props: {
  kind: "hide" | "show";
  labels: string[];
  locked?: string[];
  idle?: boolean;
  onRemove: (label: string) => void;
}) {
  const { t } = useTranslation("limits");
  if (!props.labels.length) return <p className="text-sm text-muted">{t("labels.none")}</p>;
  return (
    <ul className="flex flex-wrap gap-2">
      {props.labels.map((label) => {
        const locked = props.locked ? hasLabel(props.locked, label) : false;
        return (
          <li
            key={label}
            className={cx(
              "inline-flex min-h-9 items-center gap-1.5 rounded-full pl-3 text-sm font-medium",
              locked ? "pr-3" : "pr-1",
              props.idle
                ? "bg-well text-ink-soft"
                : props.kind === "hide"
                  ? "bg-danger-soft text-danger"
                  : "bg-tint-soft text-primary-strong",
            )}
          >
            <Icon name={props.kind === "hide" ? "hidden" : "check"} className="size-4" />
            <span>{label}</span>
            {locked ? (
              <>
                <span className="sr-only">{t("labels.setByMain")}</span>
                <Icon name="lock" className="size-3.5 opacity-80" />
              </>
            ) : (
              <button
                type="button"
                onClick={() => props.onRemove(label)}
                aria-label={
                  props.kind === "hide" ? t("labels.stopHiding", { label }) : t("labels.stopShowing", { label })
                }
                className="grid size-7 cursor-pointer place-items-center rounded-full hover:bg-raised/60 pointer-coarse:size-11"
              >
                <Icon name="close" className="size-4" />
              </button>
            )}
          </li>
        );
      })}
    </ul>
  );
}

function AddLabel(props: {
  list: "hidden" | "shown";
  left: readonly string[];
  full: boolean;
  none: boolean;
  onAdd: (label: string) => void;
}) {
  const { t } = useTranslation("limits");
  const id = useId();
  if (props.none) return <p className="text-sm text-muted">{t("labels.noneOnServer")}</p>;
  if (!props.left.length || props.full) return null;
  return (
    <div className="flex max-w-[18rem] flex-col">
      <label htmlFor={id} className="sr-only">
        {props.list === "hidden" ? t("labels.addHide") : t("labels.addShow")}
      </label>
      <select
        id={id}
        value=""
        onChange={(event) => props.onAdd(event.target.value)}
        className="block h-11 w-full rounded-sm border border-line-control bg-raised px-3 text-md text-ink"
      >
        <option value="">{t("labels.addOne")}</option>
        {props.left.map((label) => (
          <option key={label} value={label}>
            {label}
          </option>
        ))}
      </select>
    </div>
  );
}

function ModeChoice(props: {
  value: ShowMode;
  who: string;
  subject: string | null;
  onChange: (mode: ShowMode) => void;
}) {
  const { t } = useTranslation("limits");
  const name = useId();
  const choices: { value: ShowMode; label: string; line: string }[] = [
    { value: "as_well", label: t("labels.asWell"), line: t("labels.asWellLine", { who: props.who }) },
    {
      value: "instead",
      label: t("labels.instead"),
      line: props.subject ? t("labels.insteadLine", { name: props.subject }) : t("labels.insteadLineThey"),
    },
  ];
  return (
    <fieldset className="flex flex-col gap-1">
      <legend className="sr-only">{t("labels.modeLegend")}</legend>
      {choices.map((choice) => (
        <label key={choice.value} className="flex min-h-11 cursor-pointer items-start gap-3 py-1.5">
          <input
            type="radio"
            name={name}
            value={choice.value}
            checked={props.value === choice.value}
            onChange={() => props.onChange(choice.value)}
            className="mt-1 size-4 accent-primary"
          />
          <span className="flex flex-col">
            <span className="text-md text-ink">{choice.label}</span>
            <small className="text-sm text-muted">{choice.line}</small>
          </span>
        </label>
      ))}
    </fieldset>
  );
}
