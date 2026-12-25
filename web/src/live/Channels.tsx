// Settings → Live TV → Channels, the lineup (DESIGN.md#settings--live-tv,
// live.md#the-lineup): filters (provider, region, group, name or number),
// then a segmented state with counts that follow the filter, never the
// page; a row a channel with its feeds; choosing channels to merge, keep
// apart, hide or show, a page at a time or everything matching (rows
// unticked after that are left out); Split off a feed; and a channel's own
// Edit. Paged, 50 a page, so a 25,000-channel lineup reads as easily as 40.
import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useMemo, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { api, call } from "../api";
import { inTurn } from "../askedAs";
import { caseless } from "../caseless";
import { count } from "../format";
import { AreaHead, asError, useFlash, useSay } from "../settings/common";
import {
  AskFirst,
  Button,
  cx,
  Dialog,
  DialogCancel,
  DialogFoot,
  DialogSave,
  EmptyState,
  Field,
  Icon,
  IconButton,
  Notice,
  Problem,
  Skeleton,
  Spinner,
  Switch,
} from "../ui";
import {
  adminGroupsQuery,
  filterBody,
  guidesQuery,
  isLarge,
  lineupQuery,
  liveKey,
  MERGE_AT_MOST,
  NO_REGION,
  noFilter,
  PER_PAGE,
  providersQuery,
  type EditorChannel,
  type EditorFeed,
  type Filter,
  type GroupEdit,
  type Guide,
  type Provider,
} from "./data";
import { ChannelLogo, Chevron, kindIcon, LiveTabs, Pill, Sent, useTyped } from "./parts";
import { byRegion, RegionTag, regionName, regionedName, sameRegion, tagsWhereAlike, taggedName } from "./region";
import { NoProvider } from "./NoProvider";

type State = Filter["state"];
const STATES: State[] = ["", "shown", "hidden", "no_guide", "offline"];
type Picked = { all: false; ids: Set<string> } | { all: true; except: Set<string>; total: number };
const none: Picked = { all: false, ids: new Set() };

export function ChannelsPage() {
  const providers = useQuery(providersQuery);
  if (providers.error) return <Problem error={providers.error} retry={() => void providers.refetch()} />;
  if (!providers.data) return <Skeleton className="h-96 w-full" />;
  const large = providers.data.items.some((p) => p.large || isLarge(p.channels, p.groups));
  return <Lineup providers={providers.data.items} large={large} />;
}

function Lineup({ providers, large }: { providers: Provider[]; large: boolean }) {
  const { t } = useTranslation("live");
  const client = useQueryClient();
  const say = useSay();
  const flash = useFlash();
  const groups = useQuery(adminGroupsQuery);
  const guides = useQuery(guidesQuery);
  // A large lineup opens on what's shown, not 25,000 rows.
  const [filter, setFilter] = useState<Filter>(() => ({ ...noFilter, state: large ? "shown" : "" }));
  const [typed, q, setTyped] = useTyped("", 300);
  const [picked, setPicked] = useState<Picked>(none);
  const [open, setOpen] = useState<Set<string>>(new Set());
  const [editing, setEditing] = useState<EditorChannel | null>(null);
  const [merging, setMerging] = useState<EditorChannel[] | null>(null);
  const [splitting, setSplitting] = useState<{ channel: EditorChannel; feed: EditorFeed } | null>(null);
  const [done, setDone] = useState<string | null>(null);
  const shown = useMemo(() => ({ ...filter, q }), [filter, q]);
  // The page is the filter's: another filter starts on page 1 at once,
  // never asking for this page of it first.
  const [paged, setPaged] = useState<{ filter: Filter | null; page: number }>({ filter: null, page: 1 });
  const page = paged.filter === shown ? paged.page : 1;
  const setPage = (to: number) => setPaged({ filter: shown, page: to });
  const lineup = useQuery({ ...lineupQuery(shown, page), placeholderData: keepPreviousData });
  // Another filter's or page's channels are on their way, or a name is
  // still being typed: the last answer stays, dimmed, and says so.
  const updating = lineup.isPlaceholderData || typed !== q;
  // A filter changed: nothing chosen.
  useEffect(() => {
    setPicked(none);
  }, [shown]);
  const data = lineup.data;
  const items = data?.items ?? [];
  const total = data?.total ?? 0;
  const pages = Math.max(1, Math.ceil(total / PER_PAGE));
  // A change that shrinks the lineup can leave this page past the last.
  useEffect(() => {
    if (data && page > pages) setPaged({ filter: shown, page: pages });
  }, [data, page, pages, shown]);
  const groupById = new Map((groups.data?.items ?? []).map((g) => [g.id, g]));
  const guideById = new Map((guides.data?.items ?? []).map((g) => [g.id, g]));
  const providerById = new Map(providers.map((p) => [p.id, p]));
  const isPicked = (id: string) => (picked.all ? !picked.except.has(id) : picked.ids.has(id));
  const pickedCount = picked.all ? picked.total - picked.except.size : picked.ids.size;
  const pageAll = items.length > 0 && items.every((c) => isPicked(c.id));
  const pick = (ids: string[], on: boolean) => {
    if (picked.all) {
      const except = new Set(picked.except);
      for (const id of ids) {
        if (on) except.delete(id);
        else except.add(id);
      }
      setPicked(except.size >= picked.total ? none : { ...picked, except });
    } else {
      const next = new Set(picked.ids);
      for (const id of ids) {
        if (on) next.add(id);
        else next.delete(id);
      }
      setPicked({ all: false, ids: next });
    }
  };
  // What was chosen, as these rows (when each was seen): for merge and keep apart.
  const [seen, setSeen] = useState<Map<string, EditorChannel>>(new Map());
  useEffect(() => {
    if (!items.length) return;
    setSeen((before) => {
      const next = new Map(before);
      for (const c of items) next.set(c.id, c);
      return next;
    });
  }, [items]);
  const chosenRows = picked.all
    ? []
    : [...picked.ids].map((id) => seen.get(id)).filter((c): c is EditorChannel => Boolean(c));
  const changed = (words: string) => {
    setPicked(none);
    void client.invalidateQueries({ queryKey: liveKey });
    setDone(words);
    say(words);
  };
  const bulk = useMutation({
    mutationFn: (hidden: boolean) =>
      call(
        api.POST("/api/v1/live/lineup/bulk", {
          body: picked.all
            ? {
                all_matching: filterBody(shown) as unknown as Record<string, never>,
                except: [...picked.except],
                hidden,
              }
            : { ids: [...picked.ids], hidden },
        }),
      ),
    onSuccess: (answer, hidden) =>
      changed(
        hidden
          ? t("channels.hidSaid", { count: answer.changed, shown: count(answer.changed) })
          : t("channels.showedSaid", { count: answer.changed, shown: count(answer.changed) }),
      ),
  });
  const apart = useMutation({
    mutationFn: ([a, b]: EditorChannel[]) =>
      call(api.POST("/api/v1/live/lineup/apart", { body: { a: a?.id ?? "", b: b?.id ?? "" } })),
    onSuccess: (_answer, [a, b]) => changed(t("channels.apartSaid", { a: a?.name ?? "", b: b?.name ?? "" })),
  });
  const set = (next: Partial<Filter>) => setFilter((f) => ({ ...f, ...next }));
  const counts = data?.counts;
  const stateCount = (s: State) =>
    counts ? (s === "" ? counts.all : s === "no_guide" ? counts.no_guide : counts[s]) : undefined;
  // A region's groups; No region's are the groups without one.
  const everyRegion = byRegion(groups.data?.items ?? []);
  const regions = everyRegion.filter((r) => r.region);
  const region = everyRegion.find((r) =>
    filter.region === NO_REGION ? !r.region : sameRegion(r.region, filter.region),
  );
  const groupChoices = large ? (region?.groups ?? []) : (groups.data?.items ?? []);
  const groupTag = tagsWhereAlike(groupChoices);
  const tooMany = pickedCount > MERGE_AT_MOST;
  const error = bulk.error ?? apart.error;
  if (providers.length === 0) {
    return (
      <div className="flex flex-col gap-section">
        <AreaHead area="live-tv" />
        <LiveTabs />
        <NoProvider level={2} />
      </div>
    );
  }
  return (
    <div className="flex flex-col gap-6" aria-busy={lineup.isFetching || undefined}>
      <AreaHead area="live-tv" />
      <LiveTabs />
      {flash && <Notice tone="good" title={flash} />}
      {done && <Notice tone="good" title={done} live={false} />}
      <div className={cx("grid items-start gap-3", large ? "sm:grid-cols-2 lg:grid-cols-4" : "sm:grid-cols-3")}>
        <Field label={t("channels.filter.provider")} required={false}>
          {(control) => (
            <select {...control} value={filter.provider} onChange={(e) => set({ provider: e.target.value })}>
              <option value="">{t("channels.filter.everyProvider")}</option>
              {providers.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name}
                </option>
              ))}
            </select>
          )}
        </Field>
        {large && (
          <Field label={t("channels.filter.region")} required={false}>
            {(control) => (
              <select
                {...control}
                value={region?.region || filter.region}
                onChange={(e) => set({ region: e.target.value, group: "" })}
              >
                <option value="">{t("channels.filter.everyRegion")}</option>
                {regions.map((r) => (
                  <option key={r.region} value={r.region}>
                    {taggedName(regionName(r.region), r.region)}
                  </option>
                ))}
                <option value={NO_REGION}>{regionName(null)}</option>
              </select>
            )}
          </Field>
        )}
        <Field
          label={t("channels.filter.group")}
          required={false}
          hint={large && !filter.region ? t("channels.filter.regionFirst") : undefined}
        >
          {(control) => (
            <select
              {...control}
              value={filter.group}
              disabled={large && !filter.region}
              onChange={(e) => set({ group: e.target.value })}
            >
              <option value="">{t("channels.filter.everyGroup")}</option>
              {groupChoices.map((g) => (
                <option key={g.id} value={g.id}>
                  {taggedName(g.name, groupTag(g))}
                </option>
              ))}
            </select>
          )}
        </Field>
        <Field
          label={t("channels.filter.find")}
          type="search"
          required={false}
          value={typed}
          onChange={(e) => setTyped(e.target.value)}
          autoComplete="off"
        />
      </div>
      <fieldset className="flex flex-wrap gap-1 self-start rounded-md bg-well p-1">
        <legend className="sr-only">{t("channels.states.label")}</legend>
        {STATES.map((s) => (
          <label
            key={s || "all"}
            className={cx(
              "inline-flex min-h-11 cursor-pointer items-center gap-1.5 rounded-sm px-3 text-sm font-semibold has-[:focus-visible]:outline-3 has-[:focus-visible]:outline-offset-2 has-[:focus-visible]:outline-focus",
              filter.state === s ? "bg-raised text-ink shadow-sm" : "text-ink-soft hover:text-ink",
            )}
          >
            <input
              type="radio"
              name="live-state"
              value={s}
              checked={filter.state === s}
              onChange={() => set({ state: s })}
              className="sr-only"
            />
            {t(`channels.states.${s || "all"}`)}
            {stateCount(s) !== undefined && (
              <small className={cx("text-xs font-normal text-muted tabular-nums", updating && "opacity-50")}>
                {count(stateCount(s) ?? 0)}
              </small>
            )}
          </label>
        ))}
      </fieldset>
      {filter.state === "no_guide" && counts && counts.no_guide > 0 && (
        <Notice
          tone="trouble"
          icon="guide"
          title={t("channels.noGuideTitle", { count: counts.no_guide, shown: count(counts.no_guide) })}
          live={false}
        >
          {t("channels.noGuideLine")}
        </Notice>
      )}
      {pickedCount > 0 && (
        <div
          role="region"
          aria-label={t("channels.bulk.label")}
          className="live-bulk flex flex-wrap items-center gap-2 rounded-lg border border-line bg-raised p-3 shadow-sm"
        >
          <strong className="mr-2 font-semibold tabular-nums" role="status">
            {picked.all
              ? picked.except.size
                ? t("channels.bulk.allBut", {
                    count: pickedCount,
                    shown: count(pickedCount),
                    but: count(picked.except.size),
                  })
                : t("channels.bulk.all", { count: pickedCount, shown: count(pickedCount) })
              : t("channels.bulk.chosen", { count: pickedCount, shown: count(pickedCount) })}
          </strong>
          <Button
            kind="secondary"
            icon="merge"
            disabled={updating || picked.all || pickedCount < 2 || tooMany || chosenRows.length !== pickedCount}
            aria-describedby={tooMany ? "live-merge-why" : undefined}
            onClick={() => setMerging(chosenRows)}
          >
            {t("channels.bulk.merge")}
          </Button>
          {!picked.all && pickedCount === 2 && chosenRows.length === 2 && (
            <Button
              kind="secondary"
              icon="apart"
              disabled={updating}
              busy={apart.isPending && t("saving")}
              onClick={() => apart.mutate(chosenRows)}
            >
              {t("channels.bulk.apart")}
            </Button>
          )}
          <Button
            kind="secondary"
            icon="hidden"
            busy={bulk.isPending && bulk.variables && t("saving")}
            disabled={updating}
            onClick={() => bulk.mutate(true)}
          >
            {t("channels.bulk.hide")}
          </Button>
          <Button
            kind="secondary"
            icon="eye"
            busy={bulk.isPending && bulk.variables === false && t("saving")}
            disabled={updating}
            onClick={() => bulk.mutate(false)}
          >
            {t("channels.bulk.show")}
          </Button>
          <Button kind="quiet" onClick={() => setPicked(none)}>
            {t("channels.bulk.clear")}
          </Button>
          {tooMany && (
            <small id="live-merge-why" className="w-full text-sm text-muted">
              {t("channels.bulk.mergeWhy", { most: MERGE_AT_MOST })}
            </small>
          )}
        </div>
      )}
      {error != null && <Problem error={asError(error)} />}
      {lineup.error && <Problem error={lineup.error} retry={() => void lineup.refetch()} />}
      {!data && lineup.isPending && <Skeleton className="h-96 w-full" />}
      {data && (
        <div className="flex flex-col gap-3" aria-busy={updating || undefined}>
          <div className="flex flex-wrap items-center gap-x-5 gap-y-2">
            <label className="inline-flex min-h-11 cursor-pointer items-center gap-2.5 text-sm font-semibold">
              <input
                type="checkbox"
                checked={pageAll}
                disabled={!items.length || updating}
                onChange={(e) =>
                  pick(
                    items.map((c) => c.id),
                    e.target.checked,
                  )
                }
                className="size-5 accent-primary"
              />
              {t("channels.pickPage")}
            </label>
            {pageAll && !picked.all && total > items.length && !updating && (
              <button
                type="button"
                className="min-h-11 cursor-pointer text-sm font-semibold text-primary-strong underline-offset-2 hover:underline"
                onClick={() => {
                  // The bulk bar's status says it.
                  setPicked({ all: true, except: new Set(), total });
                }}
              >
                {t("channels.pickAll", { count: total, shown: count(total) })}
              </button>
            )}
            <p className="ml-auto text-sm text-ink-soft tabular-nums">
              {updating ? (
                <span className="inline-flex items-center gap-2">
                  <Spinner />
                  {t("channels.updating")}
                </span>
              ) : total ? (
                t("channels.showing", {
                  from: count((page - 1) * PER_PAGE + 1),
                  to: count((page - 1) * PER_PAGE + items.length),
                  total: count(total),
                  count: total,
                })
              ) : (
                t("channels.noneMatching")
              )}{" "}
              {counts && !updating && (
                <span className="text-muted">
                  {t("channels.shownHidden", { shown: count(counts.shown), hidden: count(counts.hidden) })}
                </span>
              )}
            </p>
          </div>
          {/* The last answer, while another comes: dimmed, its rows not to act
              on. The empty state's button and the pager stay live, so focus
              on them isn't lost. */}
          <div className={cx("transition-opacity motion-reduce:transition-none", updating && "opacity-50")}>
            {items.length ? (
              <ul className="flex flex-col divide-y divide-line border-y border-line" inert={updating}>
                {items.map((c) => (
                  <ChannelRow
                    key={c.id}
                    channel={c}
                    group={c.group ? groupById.get(c.group) : undefined}
                    guide={c.guide ? guideById.get(c.guide) : undefined}
                    providers={providerById}
                    picked={isPicked(c.id)}
                    open={open.has(c.id)}
                    onPick={(on) => pick([c.id], on)}
                    onOpen={() => {
                      const next = new Set(open);
                      if (next.has(c.id)) next.delete(c.id);
                      else next.add(c.id);
                      setOpen(next);
                    }}
                    onEdit={() => setEditing(c)}
                    onSplit={(feed) => setSplitting({ channel: c, feed })}
                  />
                ))}
              </ul>
            ) : (
              <EmptyState
                icon="search"
                title={t("channels.noneTitle")}
                action={
                  <Button
                    kind="secondary"
                    onClick={() => {
                      setFilter(noFilter);
                      setTyped("");
                    }}
                  >
                    {t("channels.showEvery")}
                  </Button>
                }
              >
                {large ? t("channels.noneLineLarge") : t("channels.noneLine")}
              </EmptyState>
            )}
          </div>
          {/* Another filter's pages aren't known till it's answered. */}
          {pages > 1 && !(updating && paged.filter !== shown) && <Pager page={page} pages={pages} onPage={setPage} />}
        </div>
      )}
      {editing && (
        <EditChannel
          channel={editing}
          groups={groups.data?.items ?? []}
          guides={guides.data?.items ?? []}
          onClose={() => setEditing(null)}
          onDone={(words) => {
            setEditing(null);
            changed(words);
          }}
        />
      )}
      {merging && (
        <MergeDialog
          channels={merging}
          guides={guideById}
          onClose={() => setMerging(null)}
          onDone={(words) => {
            setMerging(null);
            changed(words);
          }}
        />
      )}
      {splitting && (
        <SplitDialog
          {...splitting}
          provider={providerById.get(splitting.feed.provider)}
          onClose={() => setSplitting(null)}
          onDone={(words) => {
            setSplitting(null);
            changed(words);
          }}
        />
      )}
    </div>
  );
}

function ChannelRow(props: {
  channel: EditorChannel;
  group?: GroupEdit;
  guide?: Guide;
  providers: Map<string, Provider>;
  picked: boolean;
  open: boolean;
  onPick: (on: boolean) => void;
  onOpen: () => void;
  onEdit: () => void;
  onSplit: (feed: EditorFeed) => void;
}) {
  const { t } = useTranslation("live");
  const c = props.channel;
  const hidden = !c.shown;
  // The editor lists hidden channels too: every region is said, twin or not.
  const spoken = regionedName(c.name, c.region);
  return (
    <li className={cx("live-row", props.picked && "bg-tint-soft")}>
      <div data-nav-row="" className="flex flex-wrap items-center gap-x-3 gap-y-1 py-2 pr-1 pl-1">
        <label className="grid size-11 shrink-0 cursor-pointer place-items-center">
          <input
            type="checkbox"
            checked={props.picked}
            onChange={(e) => props.onPick(e.target.checked)}
            className="size-5 accent-primary"
          />
          <span className="sr-only">{t("channels.pick", { name: spoken })}</span>
        </label>
        <ChannelLogo id={c.id} name={c.name} logo={c.logo} plate={c.logo_plate} offline={c.offline} />
        <span className={cx("grid min-w-0 flex-[1_1_12rem] leading-snug", hidden && "text-muted")}>
          <strong className="font-medium">
            {c.number && <b className="mr-1.5 font-semibold tabular-nums">{c.number}</b>}
            <RegionTag region={c.region} className="mr-1.5" />
            {c.name}
          </strong>
          <small className="truncate text-sm text-muted">{props.group?.name ?? t("channels.noGroup")}</small>
        </span>
        <span className="grid min-w-0 text-sm leading-snug max-sm:order-last max-sm:basis-full max-sm:pl-[6.5rem] sm:w-60 sm:flex-none">
          {c.guide ? (
            <>
              <small className="text-xs text-muted">{t("channels.guide")}</small>
              <span className="truncate">
                {c.guide_channel
                  ? t("channels.guideIn", { channel: c.guide_channel, guide: props.guide?.name ?? "" })
                  : props.guide?.name}
              </span>
            </>
          ) : (
            <span>
              <Pill tone="caution">{t("channels.noGuide")}</Pill>
            </span>
          )}
        </span>
        <span className="flex flex-wrap gap-1.5 sm:w-44 sm:flex-none sm:justify-end">
          {hidden && <Pill icon="hidden">{c.hidden ? t("channels.hidden") : t("channels.groupHidden")}</Pill>}
          {c.offline && <Pill icon="offline">{t("channels.offline")}</Pill>}
          {c.apart.length > 0 && <Pill icon="apart">{t("channels.apart")}</Pill>}
          {c.set.length > 0 && <Pill icon="pencil">{t("channels.yours")}</Pill>}
        </span>
        <Button
          kind="quiet"
          aria-expanded={props.open}
          aria-controls={`live-f-${c.id}`}
          onClick={props.onOpen}
          className="ml-auto"
        >
          {t("channels.feeds", { count: c.feeds.length, shown: count(c.feeds.length) })}
          <Chevron open={props.open} />
        </Button>
        <IconButton
          icon="pencil"
          label={t("channels.edit", { name: spoken })}
          onClick={props.onEdit}
          className="pointer-coarse:size-11"
        />
      </div>
      <ul id={`live-f-${c.id}`} hidden={!props.open} className="flex flex-col gap-1 pb-3 pl-14">
        {c.feeds.map((f) => {
          const p = props.providers.get(f.provider);
          return (
            <li
              key={`${f.provider}-${f.feed_id}`}
              className="flex min-h-11 flex-wrap items-center gap-x-3 gap-y-1 text-sm"
            >
              <span className="inline-flex items-center gap-1.5 font-semibold text-ink-soft">
                <Icon name={kindIcon(p?.integration ?? "")} className="size-4" />
                {p?.name ?? t("channels.goneProvider")}
              </span>
              <Sent>{f.name}</Sent>
              {f.quality && <Pill>{f.quality}</Pill>}
              <span className={cx("text-xs font-semibold", f.missing ? "text-muted" : "text-primary-strong")}>
                {f.missing ? t("channels.feedMissing") : t("channels.feedThere")}
              </span>
              {f.pinned !== "none" && (
                <Pill icon="apart">{f.pinned === "alone" ? t("channels.splitOff") : t("channels.held")}</Pill>
              )}
              {c.feeds.length > 1 && (
                <Button
                  kind="quiet"
                  icon="split"
                  className="ml-auto"
                  aria-label={t("channels.splitName", { feed: f.name, name: c.name })}
                  onClick={() => props.onSplit(f)}
                >
                  {t("channels.split")}
                </Button>
              )}
            </li>
          );
        })}
      </ul>
    </li>
  );
}

/** Previous, the first, the last and the ones beside this one, Next. */
function Pager({ page, pages, onPage }: { page: number; pages: number; onPage: (page: number) => void }) {
  const { t } = useTranslation("live");
  const nums = [...new Set([1, page - 1, page, page + 1, pages])]
    .filter((n) => n >= 1 && n <= pages)
    .sort((a, b) => a - b);
  let previous = 0;
  const go = (n: number) => {
    onPage(n);
    window.scrollTo?.({ top: 0 });
  };
  return (
    <nav aria-label={t("channels.pages")} className="flex flex-wrap items-center justify-center gap-1 pt-2">
      <Button kind="quiet" icon="left" disabled={page === 1} onClick={() => go(page - 1)}>
        {t("channels.previous")}
      </Button>
      <ol className="flex flex-wrap items-center gap-1">
        {nums.flatMap((n) => {
          const gap = n - previous > 1;
          previous = n;
          return [
            gap && (
              <li key={`gap-${n}`} aria-hidden="true" className="px-1 text-muted">
                …
              </li>
            ),
            <li key={n}>
              <button
                type="button"
                aria-current={n === page ? "page" : undefined}
                aria-label={t("channels.page", { page: n })}
                onClick={() => go(n)}
                className={cx(
                  "grid min-h-11 min-w-11 cursor-pointer place-items-center rounded-sm px-2 text-sm font-semibold tabular-nums",
                  n === page ? "bg-primary text-on-night" : "text-ink-soft hover:bg-well",
                )}
              >
                {count(n)}
              </button>
            </li>,
          ];
        })}
      </ol>
      <Button kind="quiet" disabled={page === pages} onClick={() => go(page + 1)}>
        {t("channels.next")}
        <Icon name="right" className="size-5" />
      </Button>
    </nav>
  );
}

/** A channel's own: its name, number, group, guide channel and hidden. Yours stays through refreshes. */
function EditChannel(props: {
  channel: EditorChannel;
  groups: GroupEdit[];
  guides: Guide[];
  onClose: () => void;
  onDone: (words: string) => void;
}) {
  const { t } = useTranslation("live");
  const c = props.channel;
  const [name, setName] = useState(c.name);
  const [number, setNumber] = useState(c.number ?? "");
  const [group, setGroup] = useState(c.group ?? "");
  const [guide, setGuide] = useState(c.guide ?? "");
  const [guideChannel, setGuideChannel] = useState(c.guide_channel ?? "");
  const [hidden, setHidden] = useState(c.hidden);
  const [releasing, setReleasing] = useState(false);
  const [groupFind, setGroupFind] = useState("");
  const save = useMutation({
    mutationFn: () =>
      call(
        api.PATCH("/api/v1/live/lineup/{id}", {
          params: { path: { id: c.id } },
          body: {
            name: name.trim() && name.trim() !== c.name ? name.trim() : undefined,
            number: number.trim() !== (c.number ?? "") ? number.trim() : undefined,
            group: group && group !== c.group ? group : undefined,
            clear_group: !group && c.group ? true : undefined,
            guide: guide && (guide !== c.guide || guideChannel.trim() !== (c.guide_channel ?? "")) ? guide : undefined,
            guide_channel:
              guide && (guide !== c.guide || guideChannel.trim() !== (c.guide_channel ?? ""))
                ? guideChannel.trim()
                : undefined,
            clear_guide: !guide && c.guide ? true : undefined,
            hidden: hidden !== c.hidden ? hidden : undefined,
          },
        }),
      ),
    onSuccess: () => props.onDone(t("channels.editSaid", { name: name.trim() || c.name })),
  });
  // Back to the provider's: what's set here cleared, then its feeds unpinned.
  const release = useMutation({
    mutationFn: () =>
      inTurn([
        () =>
          call(
            api.PATCH("/api/v1/live/lineup/{id}", {
              params: { path: { id: c.id } },
              body: { name: "", number: "", clear_group: true, clear_guide: true },
            }),
          ),
        () => call(api.POST("/api/v1/live/lineup/{id}/release", { params: { path: { id: c.id } } })),
      ]),
    onSuccess: () => props.onDone(t("channels.releasedSaid", { name: c.name })),
  });
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (!save.isPending) save.mutate();
  };
  // A large lineup has thousands of groups: the select lists those matching what's typed.
  const many = props.groups.length > 200;
  const found = caseless(groupFind.trim());
  const groupList = many
    ? props.groups.filter((g) => g.id === group || (found !== "" && caseless(g.name).includes(found))).slice(0, 200)
    : props.groups;
  if (releasing) {
    return (
      <AskFirst
        title={t("channels.release.title", { name: c.name })}
        confirm={t("channels.release.confirm")}
        busy={release.isPending && t("saving")}
        error={release.error}
        onConfirm={() => release.mutate()}
        onCancel={() => setReleasing(false)}
      >
        <p>{t("channels.release.body")}</p>
      </AskFirst>
    );
  }
  return (
    <Dialog
      open
      onClose={props.onClose}
      title={c.name}
      // A change to the channel; finding a group isn't one.
      editor={{
        saving: save.isPending,
        dirty:
          name !== c.name ||
          number !== (c.number ?? "") ||
          group !== (c.group ?? "") ||
          guide !== (c.guide ?? "") ||
          guideChannel !== (c.guide_channel ?? "") ||
          hidden !== c.hidden,
      }}
    >
      <form onSubmit={submit} noValidate className="flex flex-col gap-5">
        <div className="grid gap-4 sm:grid-cols-[8rem_1fr]">
          <Field
            label={t("channels.form.number")}
            required={false}
            value={number}
            onChange={(e) => setNumber(e.target.value)}
            inputMode="decimal"
            autoComplete="off"
          />
          <Field
            label={t("channels.form.name")}
            value={name}
            onChange={(e) => setName(e.target.value)}
            autoComplete="off"
            hint={t("channels.form.nameHint")}
          />
        </div>
        <div className="flex items-center gap-3">
          <ChannelLogo id={c.id} name={c.name} logo={c.logo} plate={c.logo_plate} className="[--logo-w:64px]" />
          <p className="text-sm text-ink-soft">{c.logo ? t("channels.form.logo") : t("channels.form.noLogo")}</p>
        </div>
        {many && (
          <Field
            label={t("channels.form.findGroup")}
            type="search"
            required={false}
            value={groupFind}
            onChange={(e) => setGroupFind(e.target.value)}
            autoComplete="off"
          />
        )}
        <Field label={t("channels.form.group")} required={false}>
          {(control) => (
            <select {...control} value={group} onChange={(e) => setGroup(e.target.value)}>
              <option value="">{t("channels.form.providersGroup")}</option>
              {groupList.map((g) => (
                <option key={g.id} value={g.id}>
                  {g.region ? t("channels.form.groupIn", { name: g.name, region: g.region }) : g.name}
                </option>
              ))}
            </select>
          )}
        </Field>
        <div className="grid gap-4 sm:grid-cols-2">
          <Field label={t("channels.form.guide")} required={false} hint={t("channels.form.guideHint")}>
            {(control) => (
              <select {...control} value={guide} onChange={(e) => setGuide(e.target.value)}>
                <option value="">{t("channels.form.noGuide")}</option>
                {props.guides.map((g) => (
                  <option key={g.id} value={g.id}>
                    {g.name}
                  </option>
                ))}
              </select>
            )}
          </Field>
          <Field
            label={t("channels.form.guideChannel")}
            required={Boolean(guide)}
            disabled={!guide}
            value={guideChannel}
            onChange={(e) => setGuideChannel(e.target.value)}
            spellCheck={false}
            autoCapitalize="none"
            autoComplete="off"
            className="[&_input]:font-mono"
          />
        </div>
        <Switch
          label={t("channels.form.hidden")}
          checked={hidden}
          onChange={setHidden}
          hint={t("channels.form.hiddenHint")}
        />
        {c.set.length > 0 && (
          <div className="flex flex-wrap items-center gap-3 rounded-md bg-sunken px-4 py-3 text-sm">
            <span className="flex-1">{t("channels.form.yours", { count: c.set.length })}</span>
            <Button kind="quiet" onClick={() => setReleasing(true)}>
              {t("channels.release.button")}
            </Button>
          </div>
        )}
        {save.error != null && <Problem error={asError(save.error)} />}
        <DialogFoot sticky>
          <DialogCancel kind="secondary">{t("cancel")}</DialogCancel>
          <DialogSave busy={save.isPending && t("saving")}>{t("save")}</DialogSave>
        </DialogFoot>
      </form>
    </Dialog>
  );
}

/** Merge 2 to 10 channels into one: which one's name, number and guide it keeps. */
function MergeDialog(props: {
  channels: EditorChannel[];
  guides: Map<string, Guide>;
  onClose: () => void;
  onDone: (words: string) => void;
}) {
  const { t } = useTranslation("live");
  const [keep, setKeep] = useState(props.channels[0]?.id ?? "");
  const kept = props.channels.find((c) => c.id === keep);
  const merge = useMutation({
    mutationFn: () =>
      call(
        api.POST("/api/v1/live/lineup/merge", {
          body: { channels: [keep, ...props.channels.filter((c) => c.id !== keep).map((c) => c.id)] },
        }),
      ),
    onSuccess: () => props.onDone(t("channels.merge.said", { count: props.channels.length, name: kept?.name ?? "" })),
  });
  return (
    <Dialog
      open
      onClose={props.onClose}
      title={t("channels.merge.title", { count: props.channels.length })}
      description={t("channels.merge.line")}
    >
      <fieldset className="flex flex-col gap-1">
        <legend className="mb-2 text-sm font-semibold text-ink-soft">{t("channels.merge.keep")}</legend>
        {props.channels.map((c) => (
          <label
            key={c.id}
            className="flex min-h-11 cursor-pointer items-start gap-3 rounded-md px-2 py-2 hover:bg-well"
          >
            <input
              type="radio"
              name="live-keep"
              value={c.id}
              checked={keep === c.id}
              onChange={() => setKeep(c.id)}
              className="mt-1 size-5 accent-primary"
            />
            <span className="grid leading-snug">
              <span className="font-medium">{[c.number, c.name].filter(Boolean).join(" ")}</span>
              <small className="text-sm text-muted">
                {t("channels.feeds", { count: c.feeds.length, shown: count(c.feeds.length) })} ·{" "}
                {c.guide ? (props.guides.get(c.guide)?.name ?? t("channels.guide")) : t("channels.noGuideLower")}
              </small>
            </span>
          </label>
        ))}
      </fieldset>
      {merge.error != null && <Problem error={asError(merge.error)} />}
      <div className="flex justify-end gap-3">
        <Button kind="secondary" onClick={props.onClose}>
          {t("cancel")}
        </Button>
        <Button kind="primary" busy={merge.isPending && t("saving")} onClick={() => merge.mutate()}>
          {t("channels.merge.confirm")}
        </Button>
      </div>
    </Dialog>
  );
}

/** Split a feed off: it becomes a channel of its own, kept apart for good unless untucked. */
function SplitDialog(props: {
  channel: EditorChannel;
  feed: EditorFeed;
  provider?: Provider;
  onClose: () => void;
  onDone: (words: string) => void;
}) {
  const { t } = useTranslation("live");
  // A split is pinned apart by the server: released, it would merge back at once.
  const split = useMutation({
    mutationFn: () =>
      call(
        api.POST("/api/v1/live/lineup/split", { body: { provider: props.feed.provider, feed_id: props.feed.feed_id } }),
      ),
    onSuccess: () => props.onDone(t("channels.splitSaid", { feed: props.feed.name, name: props.channel.name })),
  });
  return (
    <Dialog
      open
      onClose={props.onClose}
      title={t("channels.splitTitle", { name: props.channel.name })}
      description={t("channels.splitLine", { feed: props.feed.name, provider: props.provider?.name ?? "" })}
    >
      <p className="text-base text-ink-soft">{t("channels.splitKept")}</p>
      {split.error != null && <Problem error={asError(split.error)} />}
      <div className="flex justify-end gap-3">
        <Button kind="secondary" onClick={props.onClose}>
          {t("cancel")}
        </Button>
        <Button kind="primary" icon="split" busy={split.isPending && t("saving")} onClick={() => split.mutate()}>
          {t("channels.splitConfirm")}
        </Button>
      </div>
    </Dialog>
  );
}
