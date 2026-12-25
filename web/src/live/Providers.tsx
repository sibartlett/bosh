// Settings → Live TV → Providers (DESIGN.md#settings--live-tv): a card a
// provider, in the order feeds are picked in, with its health, Test, its
// limit and reserve, its subscription and last refresh; a large one says
// how much of it is shown. Edit changes its name, sign-in, limit, reserve
// and refreshes, and removes it. With none, the way to add one.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { api, call } from "../api";
import { inTurn } from "../askedAs";
import { andList, count, size, when } from "../format";
import { t } from "../i18n";
import { moveQuery } from "../movingIn/data";
import { RulesReady } from "../movingIn/MoveAgain";
import type { components } from "../schema";
import { AreaHead, asError, fieldError, Section, useEdited, useFlash, useSay } from "../settings/common";
import { connectionsQuery } from "../settings/tmdb";
import {
  AskFirst,
  Badge,
  Button,
  buttonClass,
  cx,
  Dialog,
  DialogCancel,
  DialogFoot,
  DialogRemove,
  DialogSave,
  Field,
  Icon,
  Notice,
  NumberStepper,
  Problem,
  Skeleton,
  useErrorFocus,
} from "../ui";
import {
  adminGroupsQuery,
  BUFFER,
  BUFFER_MB_A_MINUTE,
  channelsWords,
  factsLine,
  healthOf,
  kindName,
  lineupWords,
  liveKey,
  liveSettingsQuery,
  outOfReach,
  providersQuery,
  troubleWords,
  whyNotOpen,
  day,
  type Connection,
  type Fact,
  type LiveSettings,
  type SettingsChange,
  type Provider,
} from "./data";
import { NoProvider } from "./NoProvider";
import { OpenProblem } from "./OpenProblem";
import { Facts, Grip, kindIcon, LiveTabs, MoveButtons, Pill, useReorder } from "./parts";

type ConnectionUse = components["schemas"]["ConnectionUse"];

/** Hours between refreshes, as Edit offers them. */
const REFRESHES = [6, 12, 24, 48, 168];

/** A meter draws one mark a connection, up to this many; more is said in words alone. */
const METER_AT_MOST = 12;

/** A connection in use: its channel and who holds it ("Seven: Simon, Ana"). */
function holdingWords(use: ConnectionUse): string {
  if (use.holder === "retry" || !use.channel) return t("live:providers.use.retry");
  const who =
    use.holder === "recording"
      ? t("live:providers.use.recording")
      : use.holder === "idle"
        ? t("live:providers.use.idle")
        : use.viewers.length > 0
          ? andList(use.viewers)
          : t("live:providers.use.someone");
  return t("live:providers.use.of", { channel: use.channel, who });
}

export function ProvidersPage() {
  const { t } = useTranslation("live");
  const client = useQueryClient();
  const say = useSay();
  const flash = useFlash();
  // A provider removed here: the page stays, so its notice is kept here.
  const [removed, setRemoved] = useState<string | null>(null);
  const providers = useQuery(providersQuery);
  const connections = useQuery(connectionsQuery);
  const move = useQuery(moveQuery);
  const items = providers.data?.items ?? [];
  const [orderSaved, setOrderSaved] = useState(false);
  const order = useMutation({
    scope: { id: "live-provider-order" },
    mutationFn: (ids: string[]) => call(api.PUT("/api/v1/live/providers/order", { body: { ids } })),
    onMutate: async (ids) => {
      setOrderSaved(false);
      await client.cancelQueries({ queryKey: providersQuery.queryKey });
      const before = client.getQueryData(providersQuery.queryKey);
      const moved = ids.map((id) => items.find((p) => p.id === id)).filter((p): p is Provider => Boolean(p));
      client.setQueryData(providersQuery.queryKey, { items: moved });
      return { before, moved };
    },
    onError: (_error, _ids, context) => {
      client.setQueryData(providersQuery.queryKey, context?.before);
      void client.invalidateQueries({ queryKey: providersQuery.queryKey });
    },
    onSuccess: (_answer, _ids, context) => {
      setOrderSaved(true);
      say(t("providers.orderSaid", { names: (context?.moved ?? []).map((p) => p.name).join(t("providers.then")) }));
      void client.invalidateQueries({ queryKey: liveKey });
    },
  });
  const reorder = useReorder(
    items.map((p) => p.id),
    (ids) => order.mutate(ids),
  );
  const byId = new Map((connections.data?.items ?? []).map((c) => [c.id, c]));
  return (
    <div className="flex flex-col gap-section" aria-busy={providers.isPending || undefined}>
      <AreaHead
        area="live-tv"
        action={
          items.length > 0 && (
            <Link className={buttonClass("primary")} to="/settings/live-tv/providers/new">
              <Icon name="plus" className="size-5" />
              {t("providers.add")}
            </Link>
          )
        }
      />
      <LiveTabs />
      {(removed ?? flash) && <Notice tone="good" title={removed ?? flash} />}
      <RulesReady move={move.data} />
      {providers.error && <Problem error={providers.error} retry={() => void providers.refetch()} />}
      {order.error && <Problem error={asError(order.error)} />}
      {providers.isPending && <Skeleton className="h-56 w-full max-w-[52rem]" />}
      {providers.data && items.length === 0 && <NoProvider />}
      {items.length > 0 && (
        <div className="flex max-w-[52rem] flex-col gap-stack">
          <p id="live-order-help" className="flex flex-wrap items-center gap-2 text-base text-ink-soft">
            {t("providers.order")}
            {orderSaved && (
              <span className="inline-flex items-center gap-1 text-sm text-primary-strong" aria-hidden="true">
                <Icon name="check" className="size-4" />
                {t("saved")}
              </span>
            )}
          </p>
          <ol aria-describedby="live-order-help" className="flex flex-col gap-stack">
            {items.map((provider, n) => (
              <li
                key={provider.id}
                {...reorder.row(provider.id)}
                className={cx(
                  reorder.dragging === provider.id && "live-dragging",
                  reorder.over === provider.id && reorder.dragging !== provider.id && "live-over",
                  "rounded-lg",
                )}
              >
                <ProviderCard
                  provider={provider}
                  connection={byId.get(provider.id)}
                  first={n === 0}
                  last={n === items.length - 1}
                  moving={order.isPending}
                  grip={reorder.grip(provider.id)}
                  onMove={(by) => reorder.by(provider.id, by)}
                  onRemoved={(words) => {
                    setRemoved(words);
                    say(words);
                  }}
                />
              </li>
            ))}
          </ol>
        </div>
      )}
      {items.length > 0 && <PauseBuffer />}
    </div>
  );
}

function ProviderCard(props: {
  provider: Provider;
  connection?: Connection;
  first: boolean;
  last: boolean;
  moving: boolean;
  grip: ReturnType<ReturnType<typeof useReorder>["grip"]>;
  onMove: (by: number) => void;
  onRemoved: (words: string) => void;
}) {
  const { t } = useTranslation("live");
  const say = useSay();
  const { provider: p } = props;
  const [editing, setEditing] = useState(false);
  const groups = useQuery({ ...adminGroupsQuery, enabled: p.large });
  const test = useMutation({
    mutationFn: () =>
      call(
        api.POST("/api/v1/live/providers/test", { body: { integration: p.integration, provider: p.id, settings: {} } }),
      ),
    onSuccess: (answer) => say(factsLine(answer.facts as Fact[])),
    onError: (error) => say([asError(error).message, whyNotOpen(error)].filter(Boolean).join(" ")),
  });
  const health = healthOf(props.connection);
  const lapsed = p.subscription === "expired" || p.subscription === "disabled";
  const trouble = p.refresh_error ?? (health.state === "trouble" ? (health.reason ?? "cant_connect") : null);
  const mine = (groups.data?.items ?? []).filter((g) => g.providers.includes(p.id));
  const shownGroups = mine.filter((g) => !g.hidden);
  const status = p.choosing ? (
    <Pill tone="caution">{t("providers.status.choosing")}</Pill>
  ) : lapsed ? (
    <Pill icon="offline">{t("providers.status.lapsed")}</Pill>
  ) : trouble ? (
    <Pill icon="offline">{t(outOfReach(trouble) ? "providers.status.trouble" : "providers.status.attention")}</Pill>
  ) : p.refreshed === null || p.refreshed === undefined ? (
    <Pill icon="clock">{t("providers.status.reading")}</Pill>
  ) : (
    <Badge tone="ok">{t("providers.status.working")}</Badge>
  );
  // A tuner is one lineup, so its groups go unsaid.
  const lineup = lineupWords(p.channels, p.integration === "hdhomerun" ? 0 : p.groups);
  const line = t("providers.line", { kind: kindName(p.integration), lineup });
  // As the server counts: set here, else the provider's own, else 1.
  const limit = p.connection_limit || p.own_limit || 1;
  const used = p.in_use.length;
  const facts = [
    {
      term: t("providers.facts.connections"),
      value: (
        <span className="lva-conn">
          {limit <= METER_AT_MOST && (
            <span
              className="lva-meter"
              role="meter"
              aria-label={t("providers.inUseLabel", { name: p.name })}
              aria-valuemin={0}
              aria-valuemax={limit}
              aria-valuenow={Math.min(used, limit)}
              aria-valuetext={t("providers.inUse", { used: count(used), limit: count(limit) })}
            >
              {Array.from({ length: limit }, (_, i) => (
                <i key={i} className={i < used ? "on" : undefined} />
              ))}
            </span>
          )}
          <span>
            <strong>{t("providers.inUse", { used: count(used), limit: count(limit) })}</strong>
            {used > 0 && <small>{p.in_use.map(holdingWords).join(" · ")}</small>}
          </span>
        </span>
      ),
    },
    {
      term: t("providers.facts.limit"),
      value: (
        <span>
          {p.connection_limit
            ? t("providers.limitSet", { count: p.connection_limit })
            : t(
                `providers.limitOwn.${p.integration === "hdhomerun" ? "tuner" : p.integration === "m3u" ? "playlist" : "account"}`,
              )}{" "}
          <button
            type="button"
            className="tap-room cursor-pointer px-1 font-semibold text-primary-strong underline"
            onClick={() => setEditing(true)}
          >
            {t("providers.change")}
            <span className="sr-only">{` ${t("providers.limitOf", { name: p.name })}`}</span>
          </button>
        </span>
      ),
    },
    {
      term: t("providers.facts.reserve"),
      value: p.reserve ? (
        <span>
          {count(p.reserve)} <span className="text-muted">{t("providers.reserveLine", { count: p.reserve })}</span>
        </span>
      ) : (
        t("providers.reserveNone")
      ),
    },
    ...(p.large && groups.data
      ? [
          {
            term: t("providers.facts.shown"),
            value: (
              <span>
                {t("providers.shown", {
                  channels: channelsWords(shownGroups.reduce((n, g) => n + g.channels, 0)),
                  shown: count(shownGroups.length),
                  groups: count(p.groups),
                  count: p.groups,
                })}{" "}
                <Link
                  to={`/settings/live-tv/providers/${p.id}/choose`}
                  className="tap-line font-semibold text-primary-strong underline"
                >
                  {t("providers.chooseGroups")}
                </Link>
              </span>
            ),
          },
          {
            term: t("providers.facts.newGroups"),
            value: p.new_groups ? (
              <span>
                {t("providers.newGroups", { count: p.new_groups, shown: count(p.new_groups) })}{" "}
                <Link to="/settings/live-tv/groups" className="tap-line font-semibold text-primary-strong underline">
                  {t("providers.lookOver", { count: p.new_groups })}
                </Link>
              </span>
            ) : (
              <span>
                {t("providers.newGroupsWait")} <span className="text-muted">{t("providers.newGroupsWaitLine")}</span>
              </span>
            ),
          },
        ]
      : []),
    ...(p.subscription
      ? [
          {
            term: t("providers.facts.subscription"),
            value: lapsed
              ? t(`providers.subscription.${p.subscription === "disabled" ? "disabled" : "expired"}`)
              : p.expires
                ? t(`providers.subscription.${p.subscription === "trial" ? "trialUntil" : "activeUntil"}`, {
                    date: day(p.expires),
                  })
                : t(`providers.subscription.${p.subscription === "trial" ? "trial" : "active"}`),
          },
        ]
      : []),
    {
      term: t("providers.facts.refreshed"),
      value: (
        <span>
          {p.refreshed ? when(new Date(p.refreshed).toISOString()) : t("providers.notYet")}{" "}
          <span className="text-muted">{t("providers.every", { count: p.refresh_hours })}</span>
        </span>
      ),
    },
  ];
  return (
    <article
      aria-labelledby={`live-p-${p.id}`}
      className="flex flex-col gap-4 rounded-lg border border-line bg-raised p-4"
    >
      <div className="flex flex-wrap items-center gap-3">
        <Grip {...props.grip} title={t("order.drag")} />
        <span className="grid size-10 shrink-0 place-items-center rounded-full bg-tint-soft text-primary-soft">
          <Icon name={kindIcon(p.integration)} className="size-5" />
        </span>
        <div className="min-w-0 flex-[1_1_14rem]">
          <h2 id={`live-p-${p.id}`} className="font-display text-subheading">
            {p.name}
          </h2>
          <p className="text-sm text-muted">{line}</p>
        </div>
        {status}
        <MoveButtons name={p.name} first={props.first} last={props.last} busy={props.moving} onMove={props.onMove} />
        <div className="flex flex-wrap gap-2 max-sm:w-full">
          <Button
            kind="secondary"
            icon="check"
            busy={test.isPending && t("providers.testing")}
            onClick={() => test.mutate()}
          >
            {t("providers.test")}
          </Button>
          <Button
            kind="quiet"
            icon="pencil"
            aria-label={t("providers.editName", { name: p.name })}
            onClick={() => setEditing(true)}
          >
            {t("providers.edit")}
          </Button>
        </div>
      </div>
      {test.data && (
        <Notice tone="good" title={factsLine(test.data.facts as Fact[]) || t("providers.testedOk")} live={false} />
      )}
      {test.error != null && <OpenProblem error={test.error} alert={false} />}
      {p.choosing && (
        <Notice
          tone="trouble"
          icon="info"
          title={t("providers.choosingTitle")}
          live={false}
          action={
            <Link className={buttonClass("secondary")} to={`/settings/live-tv/providers/${p.id}/choose`}>
              {t("providers.choose")}
            </Link>
          }
        >
          {t("providers.choosingLine", { lineup: lineupWords(p.channels, p.groups) })}
        </Notice>
      )}
      {!p.choosing && (trouble || lapsed) && (
        <Notice
          tone="trouble"
          icon="offline"
          title={lapsed ? t("providers.lapsedTitle") : troubleWords(trouble)}
          live={false}
        >
          {lapsed
            ? t("providers.lapsedLine")
            : t("providers.troubleLine", { count: p.channels, shown: count(p.channels) })}
        </Notice>
      )}
      <Facts items={facts} />
      {editing && (
        <EditProvider
          provider={p}
          connection={props.connection}
          onClose={() => setEditing(false)}
          onRemoved={props.onRemoved}
        />
      )}
    </article>
  );
}

/** The fields of a provider's sign-in, by kind: secrets are never sent back, so they're left empty to keep. */
function signInFields(integration: string): { name: string; secret: boolean; mono?: boolean }[] {
  switch (integration) {
    case "xtream":
      return [
        { name: "server", secret: true, mono: true },
        { name: "username", secret: true },
        { name: "password", secret: true },
      ];
    case "m3u":
      return [{ name: "address", secret: true, mono: true }];
    case "hdhomerun":
      return [{ name: "address", secret: true, mono: true }];
    default:
      return [];
  }
}

function EditProvider({
  provider: p,
  connection,
  onClose,
  onRemoved,
}: {
  provider: Provider;
  connection?: Connection;
  onClose: () => void;
  onRemoved: (words: string) => void;
}) {
  const { t } = useTranslation("live");
  const client = useQueryClient();
  const say = useSay();
  const [name, setName] = useState(p.name);
  const [own, setOwn] = useState(p.connection_limit === null || p.connection_limit === undefined);
  const [limit, setLimit] = useState(p.connection_limit ?? 2);
  const [reserve, setReserve] = useState(p.reserve);
  const [hours, setHours] = useState(p.refresh_hours);
  const [secrets, setSecrets] = useState<Record<string, string>>({});
  const [removing, setRemoving] = useState(false);
  // What it opened with, to tell a change; a refetch under it isn't one.
  const [opened] = useState(() => ({ name, own, limit, reserve, hours }));
  // An M3U playlist doesn't say how many it allows: its limit is always set here.
  const byHand = p.integration === "m3u" || !own;
  // Shown one that isn't set yet, Save sets it.
  const unset = p.integration === "m3u" && opened.own;
  // At least one connection left for anyone; the provider's own limit isn't
  // known here, so only the server's bound holds then.
  const most = byHand ? limit : 1001;
  const kept = Math.min(reserve, Math.max(0, most - 1));
  // As it's saved: 0 is the provider's own limit.
  const limitSet = byHand ? limit : 0;
  const limitChanged = limitSet !== (opened.own && !unset ? 0 : opened.limit);
  const setsLimit = unset || limitChanged;
  const limitsChanged = limitChanged || reserve !== opened.reserve || hours !== opened.hours;
  const save = useMutation({
    mutationFn: () => {
      const typed = Object.fromEntries(Object.entries(secrets).filter(([, v]) => v.trim()));
      const connection = () =>
        call(
          api.PATCH("/api/v1/connections/{id}", {
            params: { path: { id: p.id } },
            body: {
              name: name.trim() !== opened.name ? name.trim() : undefined,
              settings: Object.keys(typed).length ? typed : undefined,
            },
          }),
        );
      const limits = () =>
        call(
          api.PATCH("/api/v1/live/providers/{id}", {
            params: { path: { id: p.id } },
            // Only what was changed, so what another administrator changed meanwhile stays.
            body: {
              connection_limit: setsLimit ? limitSet : undefined,
              // Held under a limit it's saved with, as it's shown.
              reserve: (setsLimit ? kept : reserve) !== opened.reserve ? kept : undefined,
              refresh_hours: hours !== opened.hours ? hours : undefined,
            },
          }),
        );
      const connects = name.trim() !== opened.name || Object.keys(typed).length > 0;
      // Not sent as they were after the rest: dropped, there'd be nothing of the change left to lose.
      return inTurn([...(connects ? [connection] : []), ...(setsLimit || limitsChanged ? [limits] : [])]);
    },
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: liveKey });
      void client.invalidateQueries({ queryKey: connectionsQuery.queryKey });
      say(t("providers.savedSaid", { name: name.trim() || p.name }));
      onClose();
    },
  });
  const remove = useMutation({
    mutationFn: () => call(api.DELETE("/api/v1/live/providers/{id}", { params: { path: { id: p.id } } })),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: liveKey });
      void client.invalidateQueries({ queryKey: connectionsQuery.queryKey });
      onClose();
      onRemoved(t("providers.removed", { name: p.name }));
    },
  });
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (!save.isPending) save.mutate();
  };
  const dirty = name !== opened.name || limitsChanged || Object.values(secrets).some((v) => v.trim() !== "");
  if (removing) {
    return (
      <AskFirst
        title={t("providers.ask.title", { name: p.name })}
        confirm={t("providers.ask.confirm", { name: p.name })}
        busy={remove.isPending && t("providers.ask.removing")}
        error={remove.error}
        onConfirm={() => remove.mutate()}
        onCancel={() => {
          setRemoving(false);
          remove.reset();
        }}
      >
        <p>{t("providers.ask.body", { count: p.channels, shown: count(p.channels) })}</p>
      </AskFirst>
    );
  }
  return (
    <Dialog open onClose={onClose} title={p.name} editor={{ saving: save.isPending, dirty }}>
      <form onSubmit={submit} noValidate className="flex flex-col gap-5">
        <Field
          label={t("providers.form.name")}
          value={name}
          onChange={(e) => setName(e.target.value)}
          hint={t("providers.form.nameHint")}
          error={fieldError(save.error, "name")}
          autoComplete="off"
        />
        {signInFields(p.integration).map((field) => (
          <Field
            key={field.name}
            label={t(
              `providers.form.${p.integration === "xtream" ? "xtream" : p.integration === "m3u" ? "m3u" : "hdhomerun"}.${field.name}` as "providers.form.xtream.server",
            )}
            type={field.name === "password" ? "password" : "text"}
            required={false}
            value={secrets[field.name] ?? ""}
            onChange={(e) => setSecrets({ ...secrets, [field.name]: e.target.value })}
            hint={connection?.secrets_set.includes(field.name) ? t("providers.form.keep") : undefined}
            autoComplete="off"
            spellCheck={false}
            autoCapitalize="none"
            className={field.mono ? "[&_input]:font-mono" : undefined}
          />
        ))}
        {p.integration !== "m3u" && (
          <label className="flex min-h-11 cursor-pointer items-start gap-3">
            <input
              type="checkbox"
              checked={own}
              onChange={(e) => setOwn(e.target.checked)}
              className="mt-1 size-4 accent-primary"
            />
            <span className="flex flex-col">
              <span className="text-md">
                {t(`providers.form.ownLimit.${p.integration === "hdhomerun" ? "tuner" : "account"}`)}
              </span>
              <small className="text-sm text-muted">{t("providers.form.ownLimitLine")}</small>
            </span>
          </label>
        )}
        {byHand && (
          <NumberStepper
            label={t("providers.form.limit")}
            value={limit}
            min={1}
            max={1000}
            onChange={(n) => setLimit(n)}
            asTyped
            hint={p.integration === "m3u" ? t("providers.form.limitM3u") : undefined}
          />
        )}
        <NumberStepper
          label={t("providers.form.reserve")}
          value={kept}
          min={0}
          max={Math.max(0, most - 1)}
          onChange={(n) => setReserve(n)}
          asTyped
          hint={t("providers.form.reserveHint")}
        />
        <div className="flex flex-col gap-1.5">
          <label htmlFor={`live-hours-${p.id}`} className="text-sm font-semibold text-ink-soft">
            {t("providers.form.refresh")}
          </label>
          <select
            id={`live-hours-${p.id}`}
            value={String(hours)}
            onChange={(e) => setHours(Number(e.target.value))}
            className="block h-12 w-full rounded-sm border border-line-control bg-raised px-3 text-md text-ink"
          >
            {[...new Set([...REFRESHES, p.refresh_hours])]
              .sort((a, b) => a - b)
              .map((h) => (
                <option key={h} value={h}>
                  {t("providers.form.everyHours", { count: h })}
                </option>
              ))}
          </select>
        </div>
        {save.error != null && <OpenProblem error={save.error} />}
        <DialogFoot sticky>
          <DialogRemove onClick={() => setRemoving(true)}>{t("providers.remove")}</DialogRemove>
          <DialogCancel kind="secondary">{t("cancel")}</DialogCancel>
          <DialogSave ready={dirty || unset} busy={save.isPending && t("saving")}>
            {t("save")}
          </DialogSave>
        </DialogFoot>
      </form>
    </Dialog>
  );
}

/**
 * Watching and recording: the pause buffer each channel playing keeps (and
 * what it costs on disk), which channels Jellyfin's apps list, and the
 * folder recordings are written to.
 */
function PauseBuffer() {
  const { t } = useTranslation("live");
  const client = useQueryClient();
  const say = useSay();
  const settings = useQuery(liveSettingsQuery);
  const [saved, setSaved] = useState(false);
  const [revision, setRevision] = useState(0);
  const save = useMutation({
    scope: { id: "live-buffer" },
    mutationFn: (change: { body: SettingsChange; said: (answer: LiveSettings) => string }) =>
      call(api.PUT("/api/v1/live/settings", { body: change.body })),
    onSuccess: (answer, change) => {
      client.setQueryData(liveSettingsQuery.queryKey, answer);
      setSaved(true);
      say(change.said(answer));
    },
    onError: () => setRevision((n) => n + 1),
  });
  const minutes = settings.data?.buffer_minutes;
  const apps = settings.data?.jellyfin_channels;
  // Empty while it's the default, so saving it unchanged doesn't pin the default's path.
  const [folder, setFolder] = useEdited(
    settings.data?.recordings_folder_set ? settings.data.recordings_folder : "",
    save.isPending ? (save.variables.body.recordings_folder ?? undefined) : undefined,
  );
  const folderError = fieldError(save.error, "recordings_folder");
  const [folderForm] = useErrorFocus(save);
  const saveFolder = (event: FormEvent) => {
    event.preventDefault();
    const text = folder.trim();
    setSaved(false);
    save.mutate({
      body: { recordings_folder: text },
      said: (answer) => t("providers.folderSaid", { folder: answer.recordings_folder }),
    });
  };
  return (
    <Section id="live-buffer" title={t("providers.watching")} saved={saved}>
      {settings.error && <Problem error={settings.error} retry={() => void settings.refetch()} />}
      {minutes !== undefined && (
        <NumberStepper
          label={t("providers.bufferLabel")}
          value={minutes}
          min={BUFFER.min}
          max={BUFFER.max}
          revision={revision}
          hint={t("providers.bufferHint", { size: size(minutes * BUFFER_MB_A_MINUTE * 1_000_000) })}
          onChange={(n) => {
            setSaved(false);
            save.mutate({
              body: { buffer_minutes: n },
              said: (answer) => t("providers.bufferSaid", { count: answer.buffer_minutes }),
            });
          }}
        />
      )}
      {apps !== undefined && (
        <fieldset className="flex flex-col gap-3" aria-describedby="live-apps-hint">
          <legend className="mb-2 text-sm font-semibold text-ink-soft">{t("providers.apps.label")}</legend>
          {(
            [
              ["all", t("providers.apps.all")],
              ["favorites_and_pins", t("providers.apps.favorites")],
            ] as const
          ).map(([value, label]) => (
            <label key={value} className="flex min-h-11 cursor-pointer items-center gap-3">
              <input
                type="radio"
                name="live-apps"
                value={value}
                className="size-5 accent-primary"
                checked={apps === value}
                onChange={() => {
                  setSaved(false);
                  save.mutate({
                    body: { jellyfin_channels: value },
                    said: () => (value === "all" ? t("providers.apps.allSaid") : t("providers.apps.favoritesSaid")),
                  });
                }}
              />
              <span className="text-md text-ink">{label}</span>
            </label>
          ))}
          <p id="live-apps-hint" className="text-sm text-muted">
            {t("providers.apps.hint")}
          </p>
        </fieldset>
      )}
      {settings.data && (
        <form ref={folderForm} className="flex flex-wrap items-start gap-3" onSubmit={saveFolder} noValidate>
          <Field
            label={t("providers.folderLabel")}
            error={folderError}
            hint={t("providers.folderHint")}
            className="min-w-[16rem] flex-1"
          >
            {(control) => (
              <input
                {...control}
                className={cx(control.className, "font-mono")}
                value={folder}
                spellCheck={false}
                autoCapitalize="off"
                autoComplete="off"
                // The default's own path while it's the default; it's only shown, never saved.
                placeholder={
                  (!settings.data.recordings_folder_set && settings.data.recordings_folder) ||
                  t("providers.folderDefault")
                }
                onChange={(event) => setFolder(event.target.value)}
              />
            )}
          </Field>
          <Button
            type="submit"
            kind="secondary"
            className="mt-7"
            busy={save.isPending && save.variables.body.recordings_folder !== undefined && t("providers.folderSaving")}
          >
            {t("providers.folderSave")}
          </Button>
        </form>
      )}
      {save.error != null && !folderError && <Problem error={asError(save.error)} />}
    </Section>
  );
}
