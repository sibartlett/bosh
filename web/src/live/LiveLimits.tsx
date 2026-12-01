// Live TV on a profile's limits (DESIGN.md#the-limits-editor, live.md#who-sees-what):
// Watch Live TV, its channel groups (every group, or only these: a list,
// or with a large lineup the chosen ones as chips above a picker by
// region), and Record programs. Narrow, never widen: what the main profile
// can't have is grayed, and a profile left with no group both allow is
// told it has no Live TV (#272).
import { useQuery } from "@tanstack/react-query";
import { useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { Failure } from "../api";
import { count } from "../format";
import { locale } from "../i18n";
import { Section } from "../settings/common";
import { cx, Field, Icon, Notice, Skeleton, Switch } from "../ui";
import type { Limits } from "../limits/data";
import { byRegion, finds, myGroupsQuery, regionName, type GroupView } from "./data";
import { Chevron, RegionTag, TriBox, useTyped } from "./parts";

/** Past this many groups, the picker: chips, Find, and regions. */
const LISTED = 12;
/** Groups listed under one open region, at most. */
const REGION_AT_MOST = 200;
/** Chips shown before Show all. */
const CHIPS = 24;

export function LivePart(props: {
  id: string;
  limits: Limits;
  top: Limits | null;
  main: string | null;
  name: string;
  saved: boolean;
  error?: string;
  onChange: (next: Limits, words?: string) => void;
}) {
  const { t } = useTranslation("live");
  const { limits, top } = props;
  // The groups as the signed-in profile sees them: an administrator, every shown group; a main profile, its own.
  const groups = useQuery({ ...myGroupsQuery, retry: false });
  const missing = groups.error instanceof Failure && (groups.error.status === 503 || groups.error.status === 403);
  const all = groups.data?.items ?? [];
  const watchLocked = Boolean(top && !top.live_tv.watch);
  const recordLocked = Boolean(top && !top.live_tv.record);
  const topGroups = top?.live_groups ?? null;
  const allowed = (id: string) => !topGroups || topGroups.includes(id);
  const watch = limits.live_tv.watch && !watchLocked;
  const every = limits.live_groups === null;
  const listed = new Set(all.map((g) => g.id));
  const chosen = new Set((limits.live_groups ?? []).filter((id) => listed.has(id) && allowed(id)));
  // Saved groups not listed now (hidden for a while by an administrator) stay saved.
  const unlisted = groups.data ? (limits.live_groups ?? []).filter((id) => !listed.has(id)) : [];
  // Groups chosen, none of them the main profile's: no Live TV, not an empty guide.
  const noOverlap = Boolean(watch && topGroups && limits.live_groups && chosen.size === 0 && groups.data);
  const radio = useId();
  const setGroups = (next: string[] | null, words?: string) => props.onChange({ ...limits, live_groups: next }, words);
  const choose = (everyOne: boolean) => {
    if (everyOne === every) return;
    if (everyOne) return setGroups(null);
    // Only these starts with the main profile's groups, or this server's Start here groups, or them all.
    const start = all.filter((g) => g.start_here && allowed(g.id)).map((g) => g.id);
    setGroups(
      topGroups
        ? [...topGroups]
        : all.length > LISTED && start.length
          ? start
          : all.filter((g) => allowed(g.id)).map((g) => g.id),
    );
  };
  const toggle = (ids: string[], on: boolean) => {
    const next = new Set(chosen);
    for (const id of ids) {
      if (on && allowed(id)) next.add(id);
      else next.delete(id);
    }
    if (next.size === 0) {
      setGroups([...unlisted, ...chosen], t("limits.keepOne"));
      return;
    }
    setGroups([...unlisted, ...next]);
  };
  return (
    <Section id={props.id} title={t("limits.title")} saved={props.saved}>
      <Switch
        label={t("limits.watch")}
        checked={watch}
        disabled={watchLocked}
        hint={
          watchLocked
            ? t("limits.lockedOff", { main: props.main, name: props.name })
            : watch
              ? t("limits.watchOn")
              : t("limits.watchOff", { name: props.name })
        }
        onChange={(on) =>
          props.onChange(
            { ...limits, live_tv: { ...limits.live_tv, watch: on } },
            on ? t("limits.onSaid") : t("limits.offSaid"),
          )
        }
      />
      {watch && (
        <>
          {groups.isPending && <Skeleton className="h-24 w-full" />}
          {missing && <p className="text-sm text-muted">{t("limits.noLive")}</p>}
          {groups.data && (
            <fieldset className="flex flex-col gap-1">
              <legend className="mb-1 text-sm font-semibold text-ink-soft">{t("limits.groups")}</legend>
              <Radio
                name={radio}
                checked={every}
                disabled={Boolean(topGroups)}
                label={t("limits.every")}
                line={
                  topGroups
                    ? t("limits.everyMain", { main: props.main })
                    : all.length > LISTED
                      ? t("limits.everyShown")
                      : t("limits.everyLine")
                }
                onChange={() => choose(true)}
              />
              <Radio
                name={radio}
                checked={!every}
                label={t("limits.only")}
                line={every && all.length > LISTED && all.some((g) => g.start_here) ? t("limits.onlyStart") : undefined}
                onChange={() => choose(false)}
              />
              {all.length <= LISTED ? (
                <ul className="ml-7 flex flex-col">
                  {all.map((g) => {
                    const ok = allowed(g.id);
                    return (
                      <li key={g.id}>
                        <label
                          className={cx(
                            "flex min-h-11 items-start gap-3 py-1.5",
                            ok && !every ? "cursor-pointer" : "cursor-default",
                          )}
                        >
                          <input
                            type="checkbox"
                            checked={ok && (every || chosen.has(g.id))}
                            disabled={!ok || every}
                            onChange={(e) => toggle([g.id], e.target.checked)}
                            className="mt-1 size-4 accent-primary"
                          />
                          <span className={cx("flex flex-col", !ok && "opacity-60")}>
                            <span className="text-md text-ink">{g.name}</span>
                            <small className="text-sm text-muted">
                              {ok
                                ? t("groups.channels", { count: g.channels, shown: count(g.channels) })
                                : t("limits.notMain", { main: props.main })}
                            </small>
                          </span>
                        </label>
                      </li>
                    );
                  })}
                </ul>
              ) : (
                !every && (
                  <Picker
                    groups={all.filter((g) => allowed(g.id))}
                    chosen={chosen}
                    main={topGroups ? props.main : null}
                    onToggle={toggle}
                  />
                )
              )}
              <p className="mt-1 text-sm text-muted">{t("limits.hiddenLine")}</p>
            </fieldset>
          )}
          {noOverlap && (
            <Notice tone="trouble" icon="alert" live={false} title={t("limits.noOverlapTitle", { name: props.name })}>
              {t("limits.noOverlapLine", { main: props.main, name: props.name })}
            </Notice>
          )}
          <Switch
            label={t("limits.record")}
            checked={limits.live_tv.record && !recordLocked}
            disabled={recordLocked}
            hint={
              recordLocked
                ? t("limits.lockedOff", { main: props.main, name: props.name })
                : limits.live_tv.record
                  ? t("limits.recordOn")
                  : t("limits.recordOff")
            }
            onChange={(on) => props.onChange({ ...limits, live_tv: { ...limits.live_tv, record: on } })}
          />
        </>
      )}
      {props.error && (
        <p role="alert" className="flex items-center gap-1.5 text-sm text-danger">
          <Icon name="alert" className="size-4" />
          {props.error}
        </p>
      )}
    </Section>
  );
}

function Radio(props: {
  name: string;
  checked: boolean;
  disabled?: boolean;
  label: string;
  line?: string;
  onChange: () => void;
}) {
  return (
    <label
      className={cx(
        "flex min-h-11 items-start gap-3 py-1.5",
        props.disabled ? "cursor-default opacity-60" : "cursor-pointer",
      )}
    >
      <input
        type="radio"
        name={props.name}
        checked={props.checked}
        disabled={props.disabled}
        onChange={props.onChange}
        className="mt-1 size-4 accent-primary"
      />
      <span className="flex flex-col">
        <span className="text-md text-ink">{props.label}</span>
        {props.line && <small className="text-sm text-muted">{props.line}</small>}
      </span>
    </label>
  );
}

/** A large lineup's groups: the chosen as chips, then Find and the regions, each with its tri-state box. */
function Picker(props: {
  groups: GroupView[];
  chosen: Set<string>;
  main: string | null;
  onToggle: (ids: string[], on: boolean) => void;
}) {
  const { t } = useTranslation("live");
  const [typed, find, setTyped] = useTyped("", 150);
  const [open, setOpen] = useState<Set<string>>(new Set());
  const [allChips, setAllChips] = useState(false);
  const countId = useId();
  const picked = props.groups.filter((g) => props.chosen.has(g.id));
  const channels = picked.reduce((n, g) => n + g.channels, 0);
  const chips = allChips ? picked : picked.slice(0, CHIPS);
  const rows = byRegion(props.groups).map(({ region, groups }) => {
    const regionHit = finds(find, region);
    const hits = regionHit ? groups : groups.filter((g) => finds(find, region, g.name));
    if (!hits.length) return null;
    const on = groups.filter((g) => props.chosen.has(g.id));
    const key = region || "-";
    const isOpen = open.has(key) || (Boolean(find.trim()) && !regionHit);
    const name = regionName(region);
    return (
      <li key={key} className="border-b border-line">
        <div className="flex items-center gap-2 py-1 pl-1">
          <TriBox
            checked={on.length === groups.length}
            mixed={on.length > 0 && on.length < groups.length}
            label={t("choose.allOf", { name })}
            onChange={(checked) =>
              props.onToggle(
                groups.map((g) => g.id),
                checked,
              )
            }
          />
          <button
            type="button"
            aria-expanded={isOpen}
            aria-controls={`live-lr-${key}`}
            onClick={() => {
              const next = new Set(open);
              if (next.has(key)) next.delete(key);
              else next.add(key);
              setOpen(next);
            }}
            className="flex min-h-11 min-w-0 flex-1 cursor-pointer items-center gap-3 rounded-md px-2 py-1 text-left hover:bg-well"
          >
            <span className="grid min-w-0 flex-1 leading-snug">
              <strong className="font-medium">{name}</strong>
              <small className="text-sm text-muted tabular-nums">
                {on.length
                  ? t("limits.regionSome", {
                      on: count(on.length),
                      groups: count(groups.length),
                      channels: count(groups.reduce((n, g) => n + g.channels, 0)),
                    })
                  : t("choose.regionCounts", {
                      groups: count(groups.length),
                      channels: count(groups.reduce((n, g) => n + g.channels, 0)),
                      count: groups.length,
                    })}
              </small>
            </span>
            <Chevron open={isOpen} />
          </button>
        </div>
        <ul id={`live-lr-${key}`} hidden={!isOpen} className="flex flex-col pb-2 pl-9">
          {isOpen &&
            hits.slice(0, REGION_AT_MOST).map((g) => (
              <li key={g.id}>
                <label className="flex min-h-11 cursor-pointer items-center gap-3 py-1">
                  <input
                    type="checkbox"
                    checked={props.chosen.has(g.id)}
                    onChange={(e) => props.onToggle([g.id], e.target.checked)}
                    className="size-4 accent-primary"
                  />
                  <span className="text-md">{g.name}</span>
                  <small className="text-sm text-muted">
                    {t("groups.channels", { count: g.channels, shown: count(g.channels) })}
                  </small>
                </label>
              </li>
            ))}
          {isOpen && hits.length > REGION_AT_MOST && (
            <li className="py-1 text-sm text-muted">
              {t("choose.more", { count: hits.length - REGION_AT_MOST, shown: count(hits.length - REGION_AT_MOST) })}
            </li>
          )}
        </ul>
      </li>
    );
  });
  const any = rows.some(Boolean);
  return (
    <div className="ml-7 flex flex-col gap-3">
      <p id={countId} className="text-base font-semibold tabular-nums">
        {t("limits.picked", { groups: count(picked.length), channels: count(channels), count: picked.length })}
      </p>
      <ul aria-labelledby={countId} className="flex flex-wrap gap-2">
        {chips.map((g) => (
          <li
            key={g.id}
            className="inline-flex min-h-9 items-center gap-1.5 rounded-full bg-tint py-1 pr-1 pl-3 text-sm font-semibold text-primary-strong"
          >
            <Icon name="tv" className="size-4" />
            <RegionTag region={g.region} />
            <span>{g.name}</span>
            <button
              type="button"
              aria-label={t("limits.takeOut", { name: g.name })}
              onClick={() => props.onToggle([g.id], false)}
              className="grid size-8 cursor-pointer place-items-center rounded-full hover:bg-tint-soft pointer-coarse:size-11"
            >
              <Icon name="close" className="size-4" />
            </button>
          </li>
        ))}
        {picked.length > chips.length && (
          <li>
            <button
              type="button"
              onClick={() => setAllChips(true)}
              className="min-h-9 cursor-pointer text-sm font-semibold text-primary-strong underline-offset-2 hover:underline"
            >
              {t("limits.showAll", { count: picked.length, shown: count(picked.length) })}
            </button>
          </li>
        )}
      </ul>
      <Field
        label={t("limits.find")}
        type="search"
        required={false}
        value={typed}
        onChange={(e) => setTyped(e.target.value)}
        placeholder={t("limits.findPlaceholder")}
        autoComplete="off"
        className="max-w-[24rem]"
      />
      {any ? (
        <ul aria-label={t("limits.byRegion")} className="border-t border-line">
          {rows}
        </ul>
      ) : (
        <p className="text-sm text-muted">{t("limits.noneFound", { find: find.trim() })}</p>
      )}
      <p className="text-sm text-muted">
        {props.main
          ? t("limits.countMain", { count: props.groups.length, shown: count(props.groups.length), main: props.main })
          : t("limits.count", { count: props.groups.length, shown: count(props.groups.length) })}
      </p>
    </div>
  );
}

/**
 * The Live TV line of What … sees, worded here (the server words the
 * others): three groups named and the rest counted. Nothing when it's all
 * of Live TV.
 */
export function LiveSeesLine({ limits, top }: { limits: Limits; top?: Limits | null }) {
  const { t } = useTranslation("live");
  const groups = useQuery({ ...myGroupsQuery, retry: false });
  // What it has: only groups both it and its main profile allow.
  const topIds = top?.live_groups ?? null;
  const ids = topIds ? (limits.live_groups ?? topIds).filter((id) => topIds.includes(id)) : limits.live_groups;
  const record = limits.live_tv.record && (top?.live_tv.record ?? true);
  let text: string | null = null;
  if (!limits.live_tv.watch || (top && !top.live_tv.watch) || (ids && ids.length === 0)) text = t("limits.line.none");
  else if (ids) {
    const byId = new Map((groups.data?.items ?? []).map((g) => [g.id, g.name]));
    const names = ids.map((id) => byId.get(id)).filter((name): name is string => Boolean(name));
    const list = (items: string[]) => new Intl.ListFormat([locale()], { type: "conjunction" }).format(items);
    if (names.length === 0)
      text = t(record ? "limits.line.count" : "limits.line.countNoRecord", {
        count: ids.length,
        shown: count(ids.length),
      });
    // Every one named, or names and a count of the rest (those it can't name too).
    else if (ids.length <= 3 && names.length === ids.length)
      text = t(record ? "limits.line.some" : "limits.line.someNoRecord", { names: list(names) });
    else {
      const rest = ids.length - Math.min(3, names.length);
      text = t(record ? "limits.line.many" : "limits.line.manyNoRecord", {
        names: names.slice(0, 3).join(", "),
        count: rest,
        shown: count(rest),
      });
    }
  } else if (!record) text = t("limits.line.withoutRecording");
  if (!text) return null;
  return (
    <li className="flex items-start gap-2.5 text-sm text-ink">
      <Icon name="antenna" className="mt-0.5 size-4 text-ink-soft" />
      <span>{text}</span>
    </li>
  );
}
