// Settings → Connections: TMDB's key, notification services, the mail server
// (MailServer.tsx), and Radarr and Sonarr. Setup lets you skip TMDB's key: whether one is built into this copy, yours (by its last four
// characters, never more), or none, with what's missing without it. A key
// is checked with TMDB before it's kept.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { Trans, useTranslation } from "react-i18next";
import { api, call } from "../api";
import {
  AskFirst,
  Badge,
  Button,
  buttonClass,
  Field,
  Icon,
  Notice,
  Problem,
  Skeleton,
  useErrorFocus,
  useSent,
} from "../ui";
import { Link } from "react-router";
import { andList } from "../format";
import { AddServices } from "./NotifierArea";
import { MailSection } from "./MailServer";
import { fulfillers, SERVICE_NAME, SERVICES } from "./AutomationArea";
import { refreshRequests } from "../requests/data";
import { AreaHead, Section, useSay } from "./common";
import { SetByEnvironment } from "./setBy";
import {
  connectionsQuery,
  integrationsQuery,
  KEY,
  notKept,
  TmdbCredit,
  tmdbOf,
  tmdbReason,
  useSaveTmdbKey,
  type Connection,
} from "./tmdb";

export function ConnectionsArea() {
  const { t } = useTranslation("settings");
  const integrations = useQuery(integrationsQuery);
  const connections = useQuery(connectionsQuery);
  const error = integrations.error ?? connections.error;
  const { builtIn, connection: tmdb } = tmdbOf(integrations.data, connections.data);
  const notifiers =
    connections.data?.items.filter((c) => c.integration === "ntfy" || c.integration === "discord") ?? [];
  const loading = integrations.isPending || connections.isPending;
  return (
    <div className="flex flex-col gap-section" aria-busy={loading || undefined}>
      <AreaHead area="connections" />
      {error && (
        <Problem
          error={error}
          retry={() => {
            void integrations.refetch();
            void connections.refetch();
          }}
        />
      )}
      {loading && !error && <Skeleton className="h-56 w-full max-w-[44rem]" />}
      {integrations.data && connections.data && <Tmdb builtIn={builtIn} connection={tmdb} />}
      {connections.data && integrations.data?.items.some((i) => i.id === "smtp") && (
        <MailSection items={connections.data.items} />
      )}
      {connections.data && (
        <Section id="notifiers" title={t("areas.notifications.name")}>
          {notifiers
            .filter((c) => c.health?.state === "offline")
            .map((c) => {
              const name = t(`notifiers.name.${c.integration}`, { defaultValue: c.integration });
              const reason = c.health?.reason;
              return (
                <Notice key={c.id} tone="problem" title={t("notifiers.notWorking", { name })}>
                  {reason === "dns_down" || reason === "name_not_found"
                    ? t(`notifiers.reasons.${reason}`, { name })
                    : t("connections.triesAgain")}
                </Notice>
              );
            })}
          {notifiers.length > 0 ? (
            <Link to="/settings/notifications">
              {notifiers.map((c) => t(`notifiers.name.${c.integration}`, { defaultValue: c.integration })).join(", ")}
            </Link>
          ) : (
            <AddServices />
          )}
        </Section>
      )}
      {connections.data && <Fulfillers connections={fulfillers(connections.data.items)} />}
    </div>
  );
}

/** Radarr and Sonarr: the first is added here; once there, they're in Automation. */
function Fulfillers({ connections }: { connections: Connection[] }) {
  const { t } = useTranslation("settings");
  return (
    <Section id="connections-fulfillers" title={t("automation.services")}>
      {connections.length > 0 ? (
        <p className="text-base text-ink-soft">
          <Trans
            t={t}
            i18nKey="automation.inAutomation"
            values={{ names: andList(connections.map((c) => c.name)) }}
            components={{ link: <Link className="tap-line" to="/settings/automation" /> }}
          />
        </p>
      ) : (
        <>
          <p className="max-w-[44rem] text-base text-ink-soft">{t("automation.first")}</p>
          <div className="flex flex-wrap gap-3">
            {SERVICES.map((service) => (
              <Link key={service} className={buttonClass("secondary")} to={`/settings/automation/new/${service}`}>
                <Icon name="plus" />
                {t("automation.add", { name: SERVICE_NAME[service] })}
              </Link>
            ))}
          </div>
        </>
      )}
    </Section>
  );
}

function Tmdb({ builtIn, connection }: { builtIn: boolean; connection: Connection | null }) {
  const client = useQueryClient();
  const { t } = useTranslation("settings");
  const say = useSay();
  const [typed, setTyped] = useState("");
  const [empty, setEmpty] = useState(false);
  const [saved, setSaved] = useState(false);
  const [removing, setRemoving] = useState(false);
  const ending = connection?.secret_endings[KEY];
  const yours = Boolean(connection?.secrets_set.includes(KEY));
  const which = yours ? "yours" : builtIn ? "built-in" : "none";

  const done = (words: string) => {
    void client.invalidateQueries({ queryKey: connectionsQuery.queryKey });
    setSaved(true);
    say(words);
  };
  const sent = useSent({ key: typed });
  const save = useSaveTmdbKey(connection, () => {
    if (!sent.changed("key")) setTyped("");
    done(t("connections.took"));
  });
  const remove = useMutation({
    // What may be requested, and from where, follows TMDB.
    onSettled: () => refreshRequests(client),
    mutationFn: async () => {
      if (!connection) return;
      // With Bosh's own key to fall back on, only yours goes; without one,
      // so does the connection.
      if (builtIn) {
        const answer = await call(
          api.PATCH("/api/v1/connections/{id}", {
            params: { path: { id: connection.id } },
            body: { settings: { [KEY]: null } },
          }),
        );
        // Bosh's own key at once, whatever reading the list again finds.
        client.setQueryData(connectionsQuery.queryKey, (list: { items: Connection[] } | undefined) =>
          list
            ? { ...list, items: list.items.map((c) => (c.id === answer.connection.id ? answer.connection : c)) }
            : list,
        );
      } else {
        await call(api.DELETE("/api/v1/connections/{id}", { params: { path: { id: connection.id } } }));
        // Gone at once: the next key saved makes a connection again.
        client.setQueryData(connectionsQuery.queryKey, (list: { items: Connection[] } | undefined) =>
          list ? { ...list, items: list.items.filter((c) => c.id !== connection.id) } : list,
        );
      }
    },
    onSuccess: () => {
      setRemoving(false);
      save.reset();
      setTyped("");
      done(builtIn ? t("connections.removedOwn") : t("connections.removed"));
    },
  });

  const submit = (event: FormEvent) => {
    event.preventDefault();
    const key = typed.trim();
    setEmpty(!key);
    setSaved(false);
    if (!key) return toError();
    if (save.isPending) return;
    sent.send();
    save.mutate(key);
  };
  const [form, toError] = useErrorFocus(save);
  const { ofKey, other } = notKept(save.error);
  // One typed since isn't the one refused: why is said at the foot, and the field isn't marked.
  const marked = sent.changed("key") ? undefined : ofKey;
  const error = empty ? t("connections.empty") : marked;
  const atFoot = other ?? (ofKey ? new Error(ofKey) : undefined);
  const health = connection?.health;
  const badge =
    which === "none" ? (
      <Badge tone="danger">{t("connections.badge.noKey")}</Badge>
    ) : health?.state === "online" || health?.state === "degraded" ? (
      <Badge tone="count">{t("connections.badge.working")}</Badge>
    ) : health?.state === "offline" ? (
      <Badge tone="danger">{t("connections.badge.notWorking")}</Badge>
    ) : (
      <Badge>{t("connections.badge.starting")}</Badge>
    );

  return (
    <Section id="tmdb" title={t("connections.tmdb")} badge={badge} saved={saved}>
      <p className="text-base text-ink-soft">{t("connections.tmdbLine")}</p>
      {which === "none" && (
        <Notice tone="problem" title={t("connections.noKey")}>
          {t("connections.noKeyMore")}
        </Notice>
      )}
      {health?.state === "offline" && (
        <Notice tone="problem" title={t("connections.notWorking")}>
          {(health.reason && tmdbReason(health.reason)) || t("connections.triesAgain")}
        </Notice>
      )}
      <dl className="flex flex-col gap-1">
        <dt className="text-sm font-semibold text-ink-soft">{t("connections.key")}</dt>
        <dd className="text-md">
          {which === "yours" ? (
            ending ? (
              <span>
                <Trans
                  t={t}
                  i18nKey="connections.yoursEnding"
                  components={{ ending: <span className="font-mono">{ending}</span> }}
                />
              </span>
            ) : (
              t("connections.yours")
            )
          ) : which === "built-in" ? (
            t("connections.builtIn")
          ) : (
            t("connections.none")
          )}
        </dd>
      </dl>
      {which === "built-in" && <p className="text-base text-ink-soft">{t("connections.builtInLine")}</p>}
      {connection?.set_by ? (
        <SetByEnvironment variables={["BOSH_TMDB_API_KEY"]} />
      ) : (
        <form ref={form} onSubmit={submit} noValidate className="flex flex-col gap-4">
          <Field
            label={
              which === "none"
                ? t("connections.label.none")
                : which === "yours"
                  ? t("connections.label.yours")
                  : t("connections.label.builtIn")
            }
            type="password"
            value={typed}
            autoComplete="off"
            spellCheck={false}
            autoCapitalize="none"
            className="[&_input]:font-mono"
            error={error}
            hint={t("connections.hint")}
            onChange={(event) => {
              setTyped(event.target.value);
              if (ofKey) save.reset();
            }}
          />
          {atFoot && !error && <Problem error={atFoot} />}
          <div className="flex flex-wrap items-center gap-3">
            <Button type="submit" kind="secondary" busy={save.isPending && t("connections.checking")}>
              {t("connections.save")}
            </Button>
            <a
              className={buttonClass("quiet")}
              href="https://www.themoviedb.org/settings/api"
              target="_blank"
              rel="noopener noreferrer"
            >
              {t("connections.getKey")}
              <span className="sr-only">{` ${t("newTab")}`}</span>
            </a>
            {which === "yours" && (
              <Button kind="quiet-danger" onClick={() => setRemoving(true)}>
                {t("connections.remove")}
              </Button>
            )}
          </div>
        </form>
      )}
      <TmdbCredit />
      {removing && (
        <AskFirst
          title={t("connections.ask.title")}
          confirm={t("connections.ask.confirm")}
          busy={remove.isPending && t("connections.ask.removing")}
          error={remove.error}
          onConfirm={() => remove.mutate()}
          onCancel={() => {
            setRemoving(false);
            remove.reset();
          }}
        >
          <p>{builtIn ? t("connections.ask.builtIn") : t("connections.ask.none")}</p>
        </AskFirst>
      )}
    </Section>
  );
}
