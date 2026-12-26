// Settings → Live TV → Groups (DESIGN.md#settings--live-tv): a row a group
// (grip, checkbox, the name and where it comes from in the mono face,
// Rename, a Shown switch, ↑ ↓), the order everyone sees; choosing two or
// more merges them. A large provider's groups by region instead, shown or
// hidden a region or a group at a time, with Start here (up to 8). Under
// it, Providers' order: Sort a provider's groups A to Z.
import { useMutation, useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { useEffect, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { api, call } from "../api";
import { itemsOrder, showAhead, type Part } from "../queries";
import { count } from "../format";
import { locale } from "../i18n";
import { AreaHead, asError, Section, useFlash, useSay } from "../settings/common";
import {
  Button,
  cx,
  Dialog,
  DialogFoot,
  DialogSave,
  EmptyState,
  Field,
  Icon,
  Notice,
  Problem,
  Segmented,
  Skeleton,
  Switch,
} from "../ui";
import {
  adminGroupsQuery,
  LISTED_AT_MOST,
  liveKey,
  providersQuery,
  START_AT_MOST,
  type GroupEdit,
  type Provider,
} from "./data";
import { byRegion, finds, regionNames, tagsWhereAlike, taggedName } from "./region";
import { Chevron, Grip, LiveTabs, MoveButtons, Pill, RegionTag, Sent, useReorder, useTyped } from "./parts";
import { NoProvider } from "./NoProvider";

type Change = { hidden?: boolean; name?: string; seen?: boolean; start_here?: boolean };

type Groups = { items: GroupEdit[] };

/** The groups' order, with each one's place in the order set by hand. */
const groupsOrder: Part<Groups, Pick<GroupEdit, "id" | "admin_position">[]> = {
  of: ({ items }) => items.map(({ id, admin_position }) => ({ id, admin_position })),
  put: (data, order) => {
    const places = new Map(order.map(({ id, admin_position }) => [id, admin_position]));
    const { items } = itemsOrder.put(
      data,
      order.map(({ id }) => id),
    ) as Groups;
    return {
      ...data,
      items: items.map((g) => (places.has(g.id) ? { ...g, admin_position: places.get(g.id) } : g)),
    };
  },
};

/** The changes shown ahead of their answers, the first first: what each makes, and what its groups were `before`. */
const ahead: { to: Partial<GroupEdit>; before: Map<string, GroupEdit> }[] = [];

/**
 * Shows `ids` as a change makes them (`to`), ahead of its answer. Gives
 * what's called once it's answered, or `failed`: then what it changed is put
 * back, but what a later change has made of that stays: saved, or to be put
 * back to the same if that fails too.
 */
async function showChange(client: QueryClient, ids: string[], to: Partial<GroupEdit>) {
  const { queryKey } = adminGroupsQuery;
  await client.cancelQueries({ queryKey });
  const items = client.getQueryData<Groups>(queryKey)?.items ?? [];
  const mine = { to, before: new Map(items.filter((g) => ids.includes(g.id)).map((g) => [g.id, g])) };
  const show = (change: (g: GroupEdit) => GroupEdit) =>
    client.setQueryData<Groups>(queryKey, (now) => now && { ...now, items: now.items.map(change) });
  show((g) => (mine.before.has(g.id) ? { ...g, ...to } : g));
  ahead.push(mine);
  return (failed: boolean) => {
    const at = ahead.indexOf(mine);
    ahead.splice(at, 1);
    const later = ahead.slice(at);
    if (!failed) {
      // The server has it now, whatever comes of those before.
      for (const { before } of ahead.slice(0, at))
        for (const [id, was] of before) if (mine.before.has(id)) before.set(id, { ...was, ...to });
      return;
    }
    for (const [id, was] of mine.before)
      for (const key of Object.keys(to) as (keyof GroupEdit)[]) {
        const since = later.find((change) => key in change.to && change.before.has(id));
        if (since) since.before.set(id, { ...since.before.get(id)!, [key]: was[key] });
        else show((g) => (g.id === id ? { ...g, [key]: was[key] } : g));
      }
  };
}

/** Changing groups, read again after: the lineup and the groups list follow them. */
function useGroupChange() {
  const client = useQueryClient();
  const say = useSay();
  return useMutation({
    mutationFn: ({ id, change }: { id: string; change: Change; said?: string }) =>
      call(api.PATCH("/api/v1/live/admin/groups/{id}", { params: { path: { id } }, body: change })),
    onMutate: ({ id, change }) =>
      showChange(client, [id], {
        ...(change.hidden !== undefined && { hidden: change.hidden }),
        ...(change.name && { name: change.name, renamed: true }),
        ...(change.start_here !== undefined && { start_here: change.start_here }),
        ...(change.seen && { is_new: false }),
      }),
    onSuccess: (_answer, { said }) => {
      if (said) say(said);
    },
    onSettled: (_answer, error, _change, answered) => {
      answered?.(!!error);
      void client.invalidateQueries({ queryKey: liveKey });
    },
  });
}

/** Many groups hidden, shown or marked seen: one call and one rebuild, made whole or not at all. */
function useGroupsChange() {
  const client = useQueryClient();
  const say = useSay();
  return useMutation({
    // The server takes every group there can be at once.
    mutationFn: async ({ ids, ...change }: { ids: string[]; hidden?: boolean; seen?: boolean; said?: string }) => {
      await call(
        api.POST("/api/v1/live/admin/groups/bulk", { body: { ids, hidden: change.hidden, seen: change.seen } }),
      );
    },
    onMutate: ({ ids, hidden, seen }) =>
      showChange(client, ids, {
        ...(hidden !== undefined && { hidden, is_new: false }),
        ...(hidden && { start_here: false }),
        ...(seen && { is_new: false }),
      }),
    onSuccess: (_answer, { said }) => {
      if (said) say(said);
    },
    onSettled: (_answer, error, _change, answered) => {
      answered?.(!!error);
      void client.invalidateQueries({ queryKey: liveKey });
    },
  });
}

export function GroupsPage() {
  const flash = useFlash();
  const providers = useQuery(providersQuery);
  const groups = useQuery(adminGroupsQuery);
  const items = groups.data?.items ?? [];
  const list = providers.data?.items ?? [];
  const largeIds = new Set(list.filter((p) => p.large).map((p) => p.id));
  // A group only a large provider has is its; one any other provider has is in the ordered list.
  const isLargeOnly = (g: GroupEdit) => g.providers.length > 0 && g.providers.every((p) => largeIds.has(p));
  const small = items.filter((g) => !isLargeOnly(g));
  const large = list.filter((p) => p.large);
  const error = providers.error ?? groups.error;
  return (
    <div className="flex flex-col gap-section" aria-busy={groups.isPending || undefined}>
      <AreaHead area="live-tv" />
      <LiveTabs />
      {flash && <Notice tone="good" title={flash} />}
      {error && <Problem error={error} retry={() => void Promise.all([providers.refetch(), groups.refetch()])} />}
      {(groups.isPending || providers.isPending) && <Skeleton className="h-80 w-full max-w-[52rem]" />}
      {providers.data && list.length === 0 && <NoProvider level={2} />}
      <NewGroups groups={items} />
      {groups.data && list.length > 0 && (
        <>
          {small.length > 0 && <Ordered groups={small} providers={list} heading={large.length > 0} />}
          {large.map((p) => (
            <LargeGroups
              key={p.id}
              provider={p}
              groups={items.filter((g) => g.providers.includes(p.id) && isLargeOnly(g))}
            />
          ))}
          <ProvidersOrder providers={list} />
        </>
      )}
    </div>
  );
}

/** New groups since the last look: said once, then marked seen. */
function NewGroups({ groups }: { groups: GroupEdit[] }) {
  const { t } = useTranslation("live");
  const change = useGroupsChange();
  const fresh = groups.filter((g) => g.is_new);
  if (fresh.length === 0) return null;
  const tagOf = tagsWhereAlike(fresh);
  const names = fresh.map((g) => taggedName(g.name, tagOf(g)));
  return (
    <>
      <Notice
        className="max-w-[56rem]"
        tone="trouble"
        icon="plus"
        title={t("groups.newTitle", { count: fresh.length, shown: count(fresh.length) })}
        live={false}
        action={
          <Button
            kind="secondary"
            busy={change.isPending && t("saving")}
            onClick={() => change.mutate({ ids: fresh.map((g) => g.id), seen: true })}
          >
            {t("groups.seen", { count: fresh.length })}
          </Button>
        }
      >
        {fresh.length > 3
          ? t("groups.newLineMore", {
              names: names.slice(0, 3).join(", "),
              count: fresh.length - 3,
              shown: count(fresh.length - 3),
            })
          : t("groups.newLine", { names: names.join(", ") })}
      </Notice>
      {change.error != null && <Problem error={asError(change.error)} />}
    </>
  );
}

/** The groups everyone sees, in order: drag, or the arrows. */
function Ordered({ groups, providers, heading }: { groups: GroupEdit[]; providers: Provider[]; heading: boolean }) {
  const { t } = useTranslation("live");
  const client = useQueryClient();
  const say = useSay();
  const change = useGroupChange();
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [renaming, setRenaming] = useState<GroupEdit | null>(null);
  const [merging, setMerging] = useState(false);
  const byHand = groups.some((g) => g.admin_position != null);
  const order = useMutation({
    scope: { id: "live-group-order" },
    mutationFn: (ids: string[]) => call(api.PUT("/api/v1/live/admin/groups/order", { body: { ids } })),
    onMutate: async (ids) => {
      const { queryKey } = adminGroupsQuery;
      await client.cancelQueries({ queryKey });
      // The providers' own order is known once it's read again.
      const order = ids.length
        ? ids.map((id, n) => ({ id, admin_position: n + 1 }))
        : groupsOrder.of(client.getQueryData<Groups>(queryKey) ?? { items: [] });
      return showAhead(client, queryKey, groupsOrder, order);
    },
    onSuccess: (_answer, ids) => say(ids.length ? t("groups.orderSaid") : t("groups.providersOrderSaid")),
    onSettled: (_answer, error, _ids, answered) => {
      answered?.(!error);
      void client.invalidateQueries({ queryKey: liveKey });
    },
  });
  const reorder = useReorder(
    groups.map((g) => g.id),
    (ids) => order.mutate(ids),
  );
  const names = new Map(providers.map((p) => [p.id, p.name]));
  const tagOf = tagsWhereAlike(groups);
  const said = (g: GroupEdit) => taggedName(g.name, tagOf(g));
  const smallNames = providers.filter((p) => !p.large).map((p) => p.name);
  return (
    <section aria-labelledby="live-groups-h" className="flex max-w-[56rem] flex-col gap-4">
      {heading ? (
        <h2 id="live-groups-h" className="font-display text-subheading">
          {t("groups.from", { names: new Intl.ListFormat([locale()], { type: "conjunction" }).format(smallNames) })}
        </h2>
      ) : (
        <h2 id="live-groups-h" className="sr-only">
          {t("tabs.groups")}
        </h2>
      )}
      <p id="live-g-help" className="text-base text-ink-soft">
        {t("groups.orderLine")}{" "}
        {byHand ? (
          <button
            type="button"
            className="min-h-11 cursor-pointer font-semibold text-primary-strong underline-offset-2 hover:underline"
            onClick={() => order.mutate([])}
          >
            {t("groups.providersOrder")}
          </button>
        ) : (
          t("groups.providersOrderNow")
        )}
      </p>
      {picked.size > 0 && (
        <div
          role="region"
          aria-label={t("groups.chosenLabel")}
          className="live-bulk flex flex-wrap items-center gap-2 rounded-lg border border-line bg-raised p-3 shadow-sm"
        >
          <strong className="mr-2 font-semibold" role="status">
            {t("groups.chosen", { count: picked.size })}
          </strong>
          <Button kind="secondary" icon="merge" disabled={picked.size < 2} onClick={() => setMerging(true)}>
            {t("groups.merge")}
          </Button>
          <Button kind="quiet" onClick={() => setPicked(new Set())}>
            {t("channels.bulk.clear")}
          </Button>
        </div>
      )}
      {(order.error ?? change.error) != null && <Problem error={asError(order.error ?? change.error)} />}
      <ol aria-describedby="live-g-help" className="flex flex-col divide-y divide-line border-y border-line">
        {groups.map((g, n) => (
          <li
            key={g.id}
            {...reorder.row(g.id)}
            className={cx(
              "live-row flex flex-wrap items-center gap-x-3 gap-y-1 py-2",
              g.hidden && "text-muted",
              reorder.dragging === g.id && "live-dragging",
              reorder.over === g.id && reorder.dragging !== g.id && "live-over",
            )}
          >
            <Grip {...reorder.grip(g.id)} title={t("order.drag")} />
            <label className="grid size-11 shrink-0 cursor-pointer place-items-center">
              <input
                type="checkbox"
                checked={picked.has(g.id)}
                onChange={(e) => {
                  const next = new Set(picked);
                  if (e.target.checked) next.add(g.id);
                  else next.delete(g.id);
                  setPicked(next);
                }}
                className="size-5 accent-primary"
              />
              <span className="sr-only">{t("groups.pick", { name: said(g) })}</span>
            </label>
            <span className="grid min-w-0 flex-[1_1_14rem] leading-snug">
              <strong className="flex flex-wrap items-center gap-2 font-medium">
                <RegionTag region={g.region} />
                {g.name}
                {g.is_new && <Pill tone="ok">{t("groups.new")}</Pill>}
              </strong>
              <small className="text-sm text-muted">
                {t("groups.channels", { count: g.channels, shown: count(g.channels) })}
                {g.providers.length > 0 && (
                  <>
                    {" · "}
                    {g.providers.length > 1
                      ? t("groups.fromMerged", { names: g.providers.map((p) => names.get(p) ?? "").join(", ") })
                      : t("groups.fromOne", { name: names.get(g.providers[0] ?? "") ?? "" })}
                  </>
                )}
              </small>
            </span>
            <Button
              kind="quiet"
              icon="pencil"
              aria-label={t("groups.renameName", { name: said(g) })}
              onClick={() => setRenaming(g)}
            >
              {t("groups.rename")}
            </Button>
            <Switch
              label={t("groups.shown")}
              name={t("groups.showName", { name: said(g) })}
              checked={!g.hidden}
              labelClass="text-sm"
              onChange={(on) => {
                const name = said(g);
                change.mutate({
                  id: g.id,
                  change: { hidden: !on },
                  said: on ? t("groups.shownSaid", { name }) : t("groups.hiddenSaid", { name }),
                });
              }}
            />
            <MoveButtons
              name={said(g)}
              first={n === 0}
              last={n === groups.length - 1}
              busy={order.isPending}
              onMove={(by) => reorder.by(g.id, by)}
            />
          </li>
        ))}
      </ol>
      {renaming && <RenameGroup group={renaming} called={said(renaming)} onClose={() => setRenaming(null)} />}
      {merging && (
        <MergeGroups
          groups={groups.filter((g) => picked.has(g.id))}
          onClose={() => setMerging(false)}
          onDone={() => {
            setMerging(false);
            setPicked(new Set());
          }}
        />
      )}
    </section>
  );
}

function RenameGroup({ group, called, onClose }: { group: GroupEdit; called: string; onClose: () => void }) {
  const { t } = useTranslation("live");
  const say = useSay();
  const change = useGroupChange();
  const [name, setName] = useState(group.name);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const next = name.trim();
    if (!next || next === group.name) return onClose();
    change.mutate(
      { id: group.id, change: { name: next } },
      {
        onSuccess: () => {
          say(t("groups.renamedSaid", { name: next }));
          onClose();
        },
      },
    );
  };
  return (
    <Dialog
      open
      onClose={onClose}
      title={t("groups.renameTitle", { name: called })}
      editor={{ saving: change.isPending }}
    >
      <form onSubmit={submit} noValidate className="flex flex-col gap-5">
        <Field
          label={t("groups.name")}
          value={name}
          onChange={(e) => setName(e.target.value)}
          maxLength={100}
          autoComplete="off"
          hint={t("groups.renameHint")}
          autoFocus
        />
        {change.error != null && <Problem error={asError(change.error)} />}
        <DialogFoot cancel={t("cancel")}>
          <DialogSave busy={change.isPending && t("saving")}>{t("groups.rename")}</DialogSave>
        </DialogFoot>
      </form>
    </Dialog>
  );
}

function MergeGroups({ groups, onClose, onDone }: { groups: GroupEdit[]; onClose: () => void; onDone: () => void }) {
  const { t } = useTranslation("live");
  const client = useQueryClient();
  const say = useSay();
  const [keep, setKeep] = useState(groups[0]?.id ?? "");
  const kept = groups.find((g) => g.id === keep);
  const tagOf = tagsWhereAlike(groups);
  const merge = useMutation({
    mutationFn: () =>
      call(
        api.POST("/api/v1/live/admin/groups/merge", {
          body: { groups: [keep, ...groups.filter((g) => g.id !== keep).map((g) => g.id)] },
        }),
      ),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: liveKey });
      say(t("groups.mergedSaid", { count: groups.length, name: kept?.name ?? "" }));
      onDone();
    },
  });
  return (
    <Dialog
      open
      onClose={onClose}
      title={t("groups.mergeTitle", { count: groups.length })}
      description={t("groups.mergeLine")}
    >
      <fieldset className="flex flex-col gap-1">
        <legend className="mb-2 text-sm font-semibold text-ink-soft">{t("groups.keepName")}</legend>
        {groups.map((g) => (
          <label key={g.id} className="flex min-h-11 cursor-pointer items-center gap-3 rounded-md px-2 hover:bg-well">
            <input
              type="radio"
              name="live-gkeep"
              checked={keep === g.id}
              onChange={() => setKeep(g.id)}
              className="size-5 accent-primary"
            />
            <RegionTag region={tagOf(g)} />
            <span>{g.name}</span>
            <small className="text-sm text-muted">
              {t("groups.channels", { count: g.channels, shown: count(g.channels) })}
            </small>
          </label>
        ))}
      </fieldset>
      {merge.error != null && <Problem error={asError(merge.error)} />}
      <DialogFoot cancel={t("cancel")}>
        <Button kind="primary" icon="merge" busy={merge.isPending && t("saving")} onClick={() => merge.mutate()}>
          {t("groups.merge")}
        </Button>
      </DialogFoot>
    </Dialog>
  );
}

type GroupState = "all" | "shown" | "hidden";

/** A large provider's groups, by region: a region or a group at a time, and where profiles start. */
function LargeGroups({ provider, groups }: { provider: Provider; groups: GroupEdit[] }) {
  const { t } = useTranslation("live");
  const change = useGroupChange();
  const [typed, find, setTyped] = useTyped("", 150);
  const [state, setState] = useState<GroupState>("all");
  const [open, setOpen] = useState<Set<string>>(new Set());
  const shownGroups = groups.filter((g) => !g.hidden);
  const starts = groups.filter((g) => g.start_here);
  const startTag = tagsWhereAlike(starts);
  // The server's cap is over every provider's groups, not this one's.
  const everyStart = (useQuery(adminGroupsQuery).data?.items ?? []).filter((g) => g.start_here).length;
  const sum = (list: GroupEdit[]) => list.reduce((n, g) => n + g.channels, 0);
  const regions = byRegion(groups);
  const nameOf = regionNames(regions.map((r) => r.region));
  const fits = (g: GroupEdit) => state === "all" || (state === "shown") === !g.hidden;
  const many = useGroupsChange();
  const setMany = (list: GroupEdit[], hidden: boolean, said: string) => {
    const ids = list.filter((g) => g.hidden !== hidden).map((g) => g.id);
    if (ids.length) many.mutate({ ids, hidden, said });
  };
  const startsId = `live-start-${provider.id}`;
  // Focus stays sensible: a Start here chip removed sends focus to the box's heading.
  const [focusStart, setFocusStart] = useState(false);
  useEffect(() => {
    if (focusStart) {
      document.getElementById(startsId)?.focus();
      setFocusStart(false);
    }
  }, [focusStart, startsId]);
  let listed = 0;
  const rows = regions.map(({ region, groups: list }) => {
    const regionHit = finds(find, region);
    const hits = list.filter((g) => fits(g) && (regionHit || finds(find, region, g.name)));
    if (hits.length === 0) return null;
    const on = list.filter((g) => !g.hidden);
    const key = region || "-";
    const isOpen = open.has(key) || (Boolean(find.trim()) && !regionHit);
    const show = isOpen ? hits.slice(0, Math.max(0, LISTED_AT_MOST - listed)) : [];
    listed += show.length;
    const tagOf = tagsWhereAlike(show.length > 0 ? list : []);
    const name = nameOf(region);
    return (
      <li key={key} className="border-b border-line">
        <div className="flex flex-wrap items-center gap-2 py-1 pr-1 pl-1">
          <button
            type="button"
            aria-expanded={isOpen}
            aria-controls={`live-gg-${provider.id}-${key}`}
            onClick={() => {
              const next = new Set(open);
              if (next.has(key)) next.delete(key);
              else next.add(key);
              setOpen(next);
            }}
            className="flex min-h-[52px] min-w-0 flex-[1_1_16rem] cursor-pointer items-center gap-3 rounded-md px-2 py-1.5 text-left hover:bg-well"
          >
            <span
              aria-hidden="true"
              className={cx(
                "grid h-7 w-10 shrink-0 place-items-center rounded-sm font-mono text-xs font-semibold",
                on.length ? "bg-tint text-primary-strong" : "bg-well text-ink-soft",
              )}
            >
              {region || "—"}
            </span>
            <span className="grid min-w-0 flex-1 leading-snug">
              <strong className="font-medium">{name}</strong>
              <small className="text-sm text-muted tabular-nums">
                {t("groups.regionCounts", {
                  on: count(on.length),
                  groups: count(list.length),
                  onChannels: count(sum(on)),
                  channels: count(sum(list)),
                  count: list.length,
                })}
              </small>
            </span>
            <Chevron open={isOpen} />
          </button>
          <span className="flex gap-1">
            <Button
              kind="quiet"
              disabled={on.length === list.length}
              aria-label={t("groups.showAllIn", { name })}
              onClick={() => {
                setMany(list, false, t("groups.regionShownSaid", { name, count: list.length }));
              }}
            >
              {t("groups.showAll")}
            </Button>
            <Button
              kind="quiet"
              disabled={on.length === 0}
              aria-label={t("groups.hideAllIn", { name })}
              onClick={() => {
                setMany(list, true, t("groups.regionHiddenSaid", { name }));
              }}
            >
              {t("groups.hideAll")}
            </Button>
          </span>
        </div>
        <ul id={`live-gg-${provider.id}-${key}`} hidden={!isOpen} className="flex flex-col pb-3 pl-4 sm:pl-[68px]">
          {show.map((g) => {
            const full = !g.start_here && everyStart >= START_AT_MOST;
            return (
              <li
                key={g.id}
                className={cx("flex min-h-11 flex-wrap items-center gap-x-3 gap-y-1 py-1", g.hidden && "text-muted")}
              >
                <span className="grid min-w-0 flex-[1_1_12rem] leading-snug">
                  <span className="flex flex-wrap items-center gap-2">
                    <RegionTag region={tagOf(g)} />
                    <Sent>{g.name}</Sent>
                  </span>
                  <small className="text-xs text-muted">
                    {t("groups.channels", { count: g.channels, shown: count(g.channels) })}
                  </small>
                </span>
                <Button
                  kind="quiet"
                  icon="home"
                  aria-pressed={g.start_here}
                  disabled={!g.start_here && (g.hidden || full)}
                  title={
                    g.hidden ? t("groups.showFirst") : full ? t("groups.upTo", { count: START_AT_MOST }) : undefined
                  }
                  className={cx(g.start_here && "bg-tint text-primary-strong")}
                  onClick={() => change.mutate({ id: g.id, change: { start_here: !g.start_here } })}
                >
                  {t("groups.startHere")}
                </Button>
                <Switch
                  label={t("groups.shown")}
                  name={t("groups.showName", { name: taggedName(g.name, tagOf(g)) })}
                  checked={!g.hidden}
                  labelClass="text-sm"
                  onChange={(on) =>
                    change.mutate({ id: g.id, change: on ? { hidden: false } : { hidden: true, start_here: false } })
                  }
                />
              </li>
            );
          })}
          {isOpen && show.length < hits.length && (
            <li className="py-2 text-sm text-muted">
              {t("choose.more", { count: hits.length - show.length, shown: count(hits.length - show.length) })}
            </li>
          )}
        </ul>
      </li>
    );
  });
  const any = rows.some(Boolean);
  return (
    <Section
      id={`live-lg-${provider.id}`}
      title={t("groups.largeTitle", { name: provider.name })}
      badge={<Pill>{t("groups.shownOf", { shown: count(shownGroups.length), all: count(groups.length) })}</Pill>}
    >
      <p className="max-w-[65ch] text-base text-pretty text-ink-soft">
        {t("groups.largeLine", { shown: count(sum(shownGroups)), all: count(sum(groups)) })}{" "}
        <Link
          to={`/settings/live-tv/providers/${provider.id}/choose`}
          className="tap-line font-semibold text-primary-strong underline"
        >
          {t("groups.chooseByRegion")}
        </Link>
      </p>
      {(change.error ?? many.error) != null && <Problem error={asError(change.error ?? many.error)} />}
      <div className="flex flex-col gap-2 rounded-lg bg-sunken px-4 py-3">
        <h3 id={startsId} tabIndex={-1} className="text-md font-semibold">
          {t("groups.startHere")}
        </h3>
        <p className="text-sm text-ink-soft">{t("groups.startLine", { count: START_AT_MOST })}</p>
        <ul aria-labelledby={startsId} className="flex flex-wrap gap-2">
          {starts.length ? (
            starts.map((g) => (
              <li
                key={g.id}
                className="inline-flex min-h-9 items-center gap-1.5 rounded-full bg-tint py-1 pr-1 pl-3 text-sm font-semibold text-primary-strong"
              >
                <Icon name="home" className="size-4" />
                <RegionTag region={startTag(g)} />
                <span>{g.name}</span>
                <button
                  type="button"
                  aria-label={t("groups.unstart", { name: taggedName(g.name, startTag(g)) })}
                  onClick={() => {
                    change.mutate({ id: g.id, change: { start_here: false } });
                    setFocusStart(true);
                  }}
                  className="tap-room grid size-8 cursor-pointer place-items-center rounded-full hover:bg-tint-soft pointer-coarse:size-11"
                >
                  <Icon name="close" className="size-4" />
                </button>
              </li>
            ))
          ) : (
            <li className="text-sm text-muted">{t("groups.noStarts")}</li>
          )}
        </ul>
      </div>
      <div className="flex flex-wrap items-end gap-x-4 gap-y-3">
        <Field
          label={t("groups.find")}
          type="search"
          required={false}
          value={typed}
          onChange={(e) => setTyped(e.target.value)}
          autoComplete="off"
          className="max-w-[24rem] flex-[1_1_16rem]"
        />
        <Segmented<GroupState>
          legend={t("groups.stateLabel")}
          quietLegend
          value={state}
          onChange={setState}
          choices={[
            { value: "all", label: t("groups.states.all", { count: count(groups.length) }) },
            { value: "shown", label: t("groups.states.shown", { count: count(shownGroups.length) }) },
            { value: "hidden", label: t("groups.states.hidden", { count: count(groups.length - shownGroups.length) }) },
          ]}
        />
      </div>
      {any ? (
        <ul aria-label={t("groups.regionsOf", { name: provider.name })} className="border-t border-line">
          {rows}
        </ul>
      ) : (
        <EmptyState icon="search" title={t("groups.noneFound")}>
          {t("groups.noneFoundLine")}
        </EmptyState>
      )}
    </Section>
  );
}

/** Providers' order: a provider's groups sorted A to Z, in the places its groups take. */
function ProvidersOrder({ providers }: { providers: Provider[] }) {
  const { t } = useTranslation("live");
  const client = useQueryClient();
  const say = useSay();
  const sort = useMutation({
    mutationFn: ({ id, on }: { id: string; on: boolean }) =>
      call(api.PATCH("/api/v1/live/providers/{id}", { params: { path: { id } }, body: { sort_groups: on } })),
    onSuccess: (_answer, { on }) => {
      void client.invalidateQueries({ queryKey: liveKey });
      say(on ? t("groups.sortedSaid") : t("groups.unsortedSaid"));
    },
  });
  return (
    <Section id="live-az" title={t("groups.providersTitle")}>
      <p className="max-w-[65ch] text-base text-pretty text-ink-soft">{t("groups.providersLine")}</p>
      {providers.map((p) => (
        <Switch
          key={p.id}
          label={t("groups.sortAz", { name: p.name })}
          checked={sort.isPending && sort.variables?.id === p.id ? sort.variables.on : p.sort_groups}
          hint={t("groups.groupCount", { count: p.groups, shown: count(p.groups) })}
          onChange={(on) => sort.mutate({ id: p.id, on })}
        />
      ))}
      {sort.error != null && <Problem error={asError(sort.error)} />}
    </Section>
  );
}
