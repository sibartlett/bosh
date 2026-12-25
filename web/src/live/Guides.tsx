// Settings → Live TV → Guides (DESIGN.md#settings--live-tv): a card a
// guide (the providers' own, XMLTV by address or by a file on the server,
// Schedules Direct), each with what it lists and when it was fetched,
// Fetch now, and its edit; their order; Add a guide; and the days kept
// ahead. A lapsed Schedules Direct account says what that means.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { Link, useNavigate } from "react-router";
import { api, call, Failure } from "../api";
import { count, when } from "../format";
import { AreaHead, asError, fieldError, Section, useFlash, useSay } from "../settings/common";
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
  Segmented,
  Skeleton,
} from "../ui";
import {
  DAYS,
  guideKind,
  guidesQuery,
  healthOf,
  isoDay,
  liveKey,
  liveSettingsQuery,
  SD,
  sdAccountQuery,
  knownTrouble,
  troubleWords,
  type Connection,
  type Guide,
} from "./data";
import { Facts, Grip, kindIcon, LiveTabs, MoveButtons, Pill, useReorder } from "./parts";

function isSd(integration: string) {
  return integration === SD || integration === "schedules_direct";
}

export function GuidesPage() {
  const { t } = useTranslation("live");
  const client = useQueryClient();
  const say = useSay();
  const flash = useFlash();
  const guides = useQuery(guidesQuery);
  const connections = useQuery(connectionsQuery);
  const items = guides.data?.items ?? [];
  const sdConnection = connections.data?.items.find((c) => isSd(c.integration));
  const account = useQuery({ ...sdAccountQuery(sdConnection?.id ?? ""), enabled: Boolean(sdConnection) });
  const [adding, setAdding] = useState<"kinds" | "xmltv" | null>(null);
  const [editing, setEditing] = useState<Guide | null>(null);
  const order = useMutation({
    scope: { id: "live-guide-order" },
    mutationFn: (ids: string[]) => call(api.PUT("/api/v1/live/guides/order", { body: { ids } })),
    onMutate: async (ids) => {
      await client.cancelQueries({ queryKey: guidesQuery.queryKey });
      const before = client.getQueryData(guidesQuery.queryKey);
      client.setQueryData(guidesQuery.queryKey, {
        items: ids.map((id) => items.find((g) => g.id === id)).filter(Boolean),
      });
      return { before };
    },
    onError: (_error, _ids, context) => {
      client.setQueryData(guidesQuery.queryKey, context?.before);
      void client.invalidateQueries({ queryKey: guidesQuery.queryKey });
    },
    onSuccess: () => say(t("guides.orderSaid")),
  });
  const reorder = useReorder(
    items.map((g) => g.id),
    (ids) => order.mutate(ids),
  );
  const byId = new Map((connections.data?.items ?? []).map((c) => [c.id, c]));
  return (
    <div className="flex flex-col gap-section" aria-busy={guides.isPending || undefined}>
      <AreaHead
        area="live-tv"
        action={
          <Button kind="primary" icon="plus" onClick={() => setAdding("kinds")}>
            {t("guides.add")}
          </Button>
        }
      />
      <LiveTabs />
      {flash && <Notice tone="good" title={flash} />}
      {guides.error && <Problem error={guides.error} retry={() => void guides.refetch()} />}
      {order.error && <Problem error={asError(order.error)} />}
      {guides.isPending && <Skeleton className="h-56 w-full max-w-[52rem]" />}
      {guides.data && items.length === 0 && (
        <p className="max-w-[44rem] rounded-lg bg-sunken px-5 py-4 text-base text-ink-soft">{t("guides.none")}</p>
      )}
      {items.length > 0 && (
        <div className="flex max-w-[52rem] flex-col gap-stack">
          <p id="live-guide-order" className="text-base text-ink-soft">
            {t("guides.order")}
          </p>
          <ol aria-describedby="live-guide-order" className="flex flex-col gap-stack">
            {items.map((guide, n) => (
              <li
                key={guide.id}
                {...reorder.row(guide.id)}
                className={cx(
                  reorder.dragging === guide.id && "live-dragging",
                  reorder.over === guide.id && reorder.dragging !== guide.id && "live-over",
                  "rounded-lg",
                )}
              >
                <GuideCard
                  guide={guide}
                  connection={byId.get(guide.id)}
                  lapsed={isSd(guide.integration) ? account.data?.lapsed : undefined}
                  expires={isSd(guide.integration) ? account.data?.expires : undefined}
                  first={n === 0}
                  last={n === items.length - 1}
                  moving={order.isPending}
                  grip={reorder.grip(guide.id)}
                  onMove={(by) => reorder.by(guide.id, by)}
                  onEdit={() => setEditing(guide)}
                />
              </li>
            ))}
          </ol>
        </div>
      )}
      <DaysAhead />
      {adding === "kinds" && (
        <AddGuide sd={sdConnection} onClose={() => setAdding(null)} onXmltv={() => setAdding("xmltv")} />
      )}
      {adding === "xmltv" && <XmltvDialog onClose={() => setAdding(null)} />}
      {editing && (
        <XmltvDialog
          guide={editing}
          connection={byId.get(editing.id)}
          loading={connections.isPending}
          onClose={() => setEditing(null)}
        />
      )}
    </div>
  );
}

function GuideCard(props: {
  guide: Guide;
  connection?: Connection;
  lapsed?: boolean;
  expires?: string | null;
  first: boolean;
  last: boolean;
  moving: boolean;
  grip: ReturnType<ReturnType<typeof useReorder>["grip"]>;
  onMove: (by: number) => void;
  onEdit: () => void;
}) {
  const { t } = useTranslation("live");
  const say = useSay();
  const g = props.guide;
  const sd = isSd(g.integration);
  const own = g.integration === "xtream" || g.integration === "hdhomerun";
  const fetch = useMutation({
    mutationFn: () => call(api.POST("/api/v1/live/guides/{id}/refresh", { params: { path: { id: g.id } } })),
    onSuccess: () => say(t("guides.fetchingSaid", { name: g.name })),
  });
  const health = healthOf(props.connection);
  const trouble = g.refresh_error ?? (health.state === "trouble" ? (health.reason ?? "cant_connect") : null);
  const status = props.lapsed ? (
    <Pill icon="alert" tone="caution">
      {t("guides.status.lapsed")}
    </Pill>
  ) : trouble ? (
    <Pill icon="offline">{t("guides.status.trouble")}</Pill>
  ) : g.refreshed ? (
    <Badge tone="ok">{t("guides.status.working")}</Badge>
  ) : (
    <Pill icon="clock">{t("guides.status.reading")}</Pill>
  );
  return (
    <article
      aria-labelledby={`live-g-${g.id}`}
      className="flex flex-col gap-4 rounded-lg border border-line bg-raised p-4"
    >
      <div className="flex flex-wrap items-center gap-3">
        <Grip {...props.grip} title={t("order.drag")} />
        <span className="grid size-10 shrink-0 place-items-center rounded-full bg-tint-soft text-primary-soft">
          <Icon name={sd ? "guide" : kindIcon(g.integration)} className="size-5" />
        </span>
        <div className="min-w-0 flex-[1_1_14rem]">
          <h2 id={`live-g-${g.id}`} className="font-display text-subheading">
            {g.name}
          </h2>
          <p className="text-sm text-muted">
            {guideKind(g.integration)}
            {sd && props.expires && !props.lapsed && ` · ${t("guides.paidTo", { date: isoDay(props.expires) })}`}
          </p>
        </div>
        {status}
        <MoveButtons name={g.name} first={props.first} last={props.last} busy={props.moving} onMove={props.onMove} />
        <div className="flex flex-wrap gap-2 max-sm:w-full">
          <Button
            kind="secondary"
            icon="scan"
            busy={fetch.isPending && t("guides.fetching")}
            disabled={fetch.isSuccess}
            onClick={() => fetch.mutate()}
          >
            {fetch.isSuccess ? t("guides.queued") : t("guides.fetch")}
          </Button>
          {sd ? (
            <Link className={buttonClass("quiet")} to="/settings/live-tv/guides/sd/lineups">
              <Icon name="pencil" className="size-5" />
              {t("guides.lineups")}
            </Link>
          ) : own ? null : (
            <Button
              kind="quiet"
              icon="pencil"
              aria-label={t("guides.editName", { name: g.name })}
              onClick={props.onEdit}
            >
              {t("guides.edit")}
            </Button>
          )}
        </div>
      </div>
      {fetch.error != null && <Notice tone="problem" title={asError(fetch.error).message} live={false} />}
      {props.lapsed && (
        <Notice tone="trouble" icon="alert" title={t("guides.lapsedTitle")} live={false}>
          {t("guides.lapsedLine")}
        </Notice>
      )}
      {!props.lapsed && trouble && (
        <Notice tone="trouble" icon="offline" title={troubleWords(trouble)} live={false}>
          {t("guides.troubleLine")}
        </Notice>
      )}
      <Facts
        items={[
          {
            term: t("guides.facts.lists"),
            value: (
              <span>
                {t("guides.lists", { count: g.channels, shown: count(g.channels) })}{" "}
                <span className="text-muted">{t("guides.usedBy", { count: g.used_by, shown: count(g.used_by) })}</span>
                {sd && (
                  <>
                    {" · "}
                    <Link
                      to="/settings/live-tv/guides/sd/match"
                      className="tap-line font-semibold text-primary-strong underline"
                    >
                      {t("guides.match")}
                    </Link>
                  </>
                )}
              </span>
            ),
          },
          {
            term: t("guides.facts.fetched"),
            value: g.refreshed ? when(new Date(g.refreshed).toISOString()) : t("providers.notYet"),
          },
          ...(own ? [{ term: t("guides.facts.from"), value: t("guides.fromProvider") }] : []),
        ]}
      />
    </article>
  );
}

/** Add a guide: the kinds, XMLTV or Schedules Direct. */
function AddGuide({ sd, onClose, onXmltv }: { sd?: Connection; onClose: () => void; onXmltv: () => void }) {
  const { t } = useTranslation("live");
  const navigate = useNavigate();
  const card =
    "flex w-full cursor-pointer flex-col items-start gap-1.5 rounded-lg border border-line bg-raised p-4 text-left hover:bg-well";
  return (
    <Dialog open onClose={onClose} title={t("guides.addTitle")} description={t("guides.addLine")}>
      <div className="grid gap-3">
        <button type="button" className={card} onClick={onXmltv}>
          <Icon name="guide" className="size-6 text-ink-soft" />
          <strong className="text-md font-semibold">{t("guides.kinds.xmltv")}</strong>
          <small className="text-sm text-ink-soft">{t("guides.xmltvLine")}</small>
        </button>
        <button
          type="button"
          className={card}
          onClick={() => {
            onClose();
            navigate(sd ? "/settings/live-tv/guides/sd/lineups" : "/settings/live-tv/guides/sd");
          }}
        >
          <Icon name="antenna" className="size-6 text-ink-soft" />
          <strong className="text-md font-semibold">{t("guides.kinds.schedulesdirect")}</strong>
          <small className="text-sm text-ink-soft">{sd ? t("guides.sdAdded") : t("guides.sdLine")}</small>
        </button>
      </div>
      <div className="flex justify-end">
        <Button kind="secondary" onClick={onClose}>
          {t("cancel")}
        </Button>
      </div>
    </Dialog>
  );
}

type Source = "address" | "file";

/** An XMLTV guide, added or edited: by address (kept as a secret) or by a file on the server. */
function XmltvDialog({
  guide,
  connection,
  loading,
  onClose,
}: {
  guide?: Guide;
  connection?: Connection;
  /** Where the guide comes from isn't known yet. */
  loading?: boolean;
  onClose: () => void;
}) {
  const { t } = useTranslation("live");
  const client = useQueryClient();
  const say = useSay();
  const [name, setName] = useState(guide?.name ?? "");
  const [address, setAddress] = useState("");
  // What it's set to now, which may load only once the dialog's open:
  // shown until another is chosen or typed.
  const file = typeof connection?.config.file === "string" ? connection.config.file : "";
  const from: Source = guide && file ? "file" : "address";
  const [chosen, setSource] = useState<Source | null>(null);
  const [typed, setPath] = useState<string | null>(null);
  const source = chosen ?? from;
  const path = typed ?? file;
  const [empty, setEmpty] = useState(false);
  const [removing, setRemoving] = useState(false);
  const hadAddress = Boolean(connection?.secrets_set.includes("address"));
  // The name it opened with: a refetch under it isn't a change.
  const [named] = useState(name);
  const done = (words: string) => {
    void client.invalidateQueries({ queryKey: liveKey });
    void client.invalidateQueries({ queryKey: connectionsQuery.queryKey });
    say(words);
    onClose();
  };
  const save = useMutation({
    mutationFn: async () => {
      const settings =
        source === "address"
          ? { address: address.trim() || undefined, file: guide ? null : undefined }
          : { file: path.trim(), address: guide && hadAddress ? null : undefined };
      if (guide) {
        return call(
          api.PATCH("/api/v1/connections/{id}", {
            params: { path: { id: guide.id } },
            body: { name: name.trim() && name.trim() !== guide.name ? name.trim() : undefined, settings },
          }),
        );
      }
      return call(
        api.POST("/api/v1/connections", { body: { integration: "xmltv", name: name.trim() || null, settings } }),
      );
    },
    onSuccess: (answer) =>
      done(guide ? t("guides.savedSaid") : t("guides.addedSaid", { name: answer.connection.name })),
  });
  const remove = useMutation({
    mutationFn: () => call(api.DELETE("/api/v1/connections/{id}", { params: { path: { id: guide?.id ?? "" } } })),
    onSuccess: () => done(t("guides.removedSaid", { name: guide?.name ?? "" })),
  });
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (loading) return;
    const missing = source === "address" ? !address.trim() && !(guide && hadAddress) : !path.trim();
    setEmpty(missing);
    if (!missing && !save.isPending) save.mutate();
  };
  const why = save.error instanceof Failure ? knownTrouble(save.error.reason) : null;
  if (removing && guide) {
    return (
      <AskFirst
        title={t("guides.ask.title", { name: guide.name })}
        confirm={t("guides.ask.confirm")}
        busy={remove.isPending && t("guides.ask.removing")}
        error={remove.error}
        onConfirm={() => remove.mutate()}
        onCancel={() => setRemoving(false)}
      >
        <p>{t("guides.ask.body", { count: guide.used_by, shown: count(guide.used_by) })}</p>
      </AskFirst>
    );
  }
  return (
    <Dialog
      open
      onClose={onClose}
      title={guide ? guide.name : t("guides.xmltvTitle")}
      editor={{
        saving: save.isPending,
        // Only the source shown is saved, so only it counts.
        dirty: name !== named || source !== from || (source === "address" ? address.trim() !== "" : path !== file),
      }}
    >
      <form onSubmit={submit} noValidate className="flex flex-col gap-5">
        <Field
          label={t("guides.form.name")}
          required={false}
          value={name}
          onChange={(e) => setName(e.target.value)}
          placeholder={t("guides.form.namePlaceholder")}
          autoComplete="off"
        />
        {loading ? (
          <Skeleton className="h-40 w-full" />
        ) : (
          <>
            <Segmented<Source>
              legend={t("guides.form.source")}
              value={source}
              onChange={(next) => {
                setSource(next);
                setEmpty(false);
              }}
              choices={[
                { value: "address", label: t("add.byAddress") },
                { value: "file", label: t("add.byFile") },
              ]}
            />
            {source === "address" ? (
              <Field
                label={t("guides.form.address")}
                value={address}
                required={!(guide && hadAddress)}
                onChange={(e) => setAddress(e.target.value)}
                placeholder={t("guides.form.addressPlaceholder")}
                hint={guide && hadAddress ? t("guides.form.keepAddress") : t("guides.form.addressHint")}
                error={empty ? t("add.needed") : fieldError(save.error, "settings")}
                spellCheck={false}
                autoCapitalize="none"
                autoComplete="off"
                inputMode="url"
                className="[&_input]:font-mono"
              />
            ) : (
              <Field
                label={t("guides.form.file")}
                value={path}
                onChange={(e) => setPath(e.target.value)}
                placeholder={t("guides.form.filePlaceholder")}
                hint={t("guides.form.fileHint")}
                error={empty ? t("add.needed") : fieldError(save.error, "settings")}
                spellCheck={false}
                autoCapitalize="none"
                autoComplete="off"
                className="[&_input]:font-mono"
              />
            )}
          </>
        )}
        {save.error != null &&
          !fieldError(save.error, "settings") &&
          // Why it didn't open, where the server says: what's at the address isn't a guide, or it stopped part way.
          (why ? (
            <Notice tone="problem" alert title={why}>
              {asError(save.error).message}
            </Notice>
          ) : (
            <Problem error={asError(save.error)} />
          ))}
        <DialogFoot sticky>
          {guide && <DialogRemove onClick={() => setRemoving(true)}>{t("guides.remove")}</DialogRemove>}
          <DialogCancel kind="secondary">{t("cancel")}</DialogCancel>
          <DialogSave
            ready={loading ? false : undefined}
            busy={save.isPending && (guide ? t("saving") : t("guides.adding"))}
          >
            {guide ? t("save") : t("guides.addIt")}
          </DialogSave>
        </DialogFoot>
      </form>
    </Dialog>
  );
}

/** Days kept ahead: 1 to 14, saved as it changes. */
function DaysAhead() {
  const { t } = useTranslation("live");
  const client = useQueryClient();
  const say = useSay();
  const settings = useQuery(liveSettingsQuery);
  const [saved, setSaved] = useState(false);
  const [revision, setRevision] = useState(0);
  const save = useMutation({
    scope: { id: "live-days" },
    mutationFn: (days: number) => call(api.PUT("/api/v1/live/settings", { body: { days_ahead: days } })),
    onSuccess: (answer) => {
      client.setQueryData(liveSettingsQuery.queryKey, answer);
      setSaved(true);
      say(t("guides.daysSaid", { count: answer.days_ahead }));
    },
    onError: () => setRevision((n) => n + 1),
  });
  return (
    <Section id="live-days" title={t("guides.days")} saved={saved}>
      {settings.error && <Problem error={settings.error} retry={() => void settings.refetch()} />}
      {settings.data && (
        <NumberStepper
          label={t("guides.daysLabel")}
          value={settings.data.days_ahead}
          min={DAYS.min}
          max={DAYS.max}
          revision={revision}
          hint={t("guides.daysHint")}
          onChange={(n) => {
            setSaved(false);
            save.mutate(n);
          }}
        />
      )}
      {save.error != null && <Problem error={asError(save.error)} />}
    </Section>
  );
}
