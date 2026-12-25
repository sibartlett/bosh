import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link, useLocation, useNavigate } from "react-router";
import { api, call } from "../api";
import { AskFirst, Badge, Button, buttonClass, Field, fieldsOf, Icon, Notice, Problem, Skeleton } from "../ui";
import { areaName } from "./areas";
import { AreaHead, callWithReason, reasonOf, Section, useSay } from "./common";
import { connectionReason } from "./connectionReasons";
import { SetByEnvironment } from "./setBy";
import { connectionsQuery, type Connection } from "./tmdb";

const hub = "/settings/connections";
const path = hub + "/smtp";
const ports = { STARTTLS: "587", TLS: "465" };
const smtp = (items: Connection[]) => items.find((c) => c.integration === "smtp");

export function MailSection({ items }: { items: Connection[] }) {
  const { t } = useTranslation("settings");
  const words = useWords();
  const saved = smtp(items);
  const offline = saved?.health?.state === "offline";
  return (
    <Section
      id="mail-server"
      title={t("mail.title")}
      badge={offline && <Badge tone="danger">{t("connections.badge.notWorking")}</Badge>}
    >
      {offline && (
        <Notice tone="problem" title={t("mail.notWorking")}>
          {words(saved.health?.reason)}
        </Notice>
      )}
      <p className="text-base [overflow-wrap:anywhere] text-ink-soft">
        {saved ? String(saved.config.from) : t("mail.line")}
      </p>
      <Link className={buttonClass("secondary") + " self-start"} to={path}>
        {saved ? t("mail.manage") : t("mail.setup")}
      </Link>
      {saved && <Link to="/settings/notifications#email">{t("notifiers.name.email")}</Link>}
    </Section>
  );
}

const messages = {
  "smtp.sign_in": "mail.signIn",
  "smtp.encryption": "mail.secure",
  "smtp.invalid": "mail.invalid",
  "smtp.storage": "mail.storage",
  dns_down: "mail.dnsDown",
  name_not_found: "mail.notFound",
  not_answering: "mail.notAnswering",
  rate_limited: "mail.limit",
  "smtp.refused": "mail.refused",
  "smtp.exists": "mail.reload",
  "smtp.unavailable": "mail.reload",
  secrets_unreadable: "mail.reload",
} as const;

/**
 * Why the mail server isn't working, in words: a reason not known here is a
 * failed connection. With none it was the server's DNS, back now, and Bosh
 * waits for its own next try.
 */
function useWords() {
  const { t } = useTranslation("settings");
  return (reason?: string | null) => {
    if (!reason) return t("connections.triesAgain");
    if (Object.hasOwn(messages, reason)) return t(messages[reason as keyof typeof messages]);
    // Why Bosh can't start the connection itself, whatever it connects to.
    const ours = reason === "not_readable" || reason === "integration_missing";
    return (ours && connectionReason(reason, t("mail.named"))) || t("mail.failed");
  };
}

function Failure({ error, reason }: { error?: Error; reason?: string | null }) {
  const { t } = useTranslation("settings");
  const words = useWords();
  const code = error ? reasonOf(error) : reason;
  if (error && !code) return <Problem error={error} />;
  return (
    <p role="alert" className="flex items-start gap-1.5 text-base text-danger">
      <Icon name="alert" className="mt-1 size-4" />
      <span className="min-w-0">
        {!code && t("mail.notWorking")} {words(code)}
      </span>
    </p>
  );
}

type Back = { to: string; label: string; state?: unknown };

export function MailPage({ edit = false }: { edit?: boolean }) {
  const { t } = useTranslation("settings");
  const connections = useQuery(connectionsQuery);
  const saved = smtp(connections.data?.items ?? []);
  // One the server's environment sets isn't replaced here.
  const replacing = edit && !!saved && !saved.set_by;
  // Adding one stays at this address, so the shell doesn't move focus.
  const [adding, setAdding] = useState(false);
  const save = useMailSave(saved);
  const remove = useMailRemove();
  const { state } = useLocation();
  // Replacing one goes back to its page, which still knows where the person came from.
  const back: Back = replacing
    ? { to: path, label: t("mail.title"), state }
    : state?.notifications
      ? { to: "/settings/notifications#email", label: t("notifiers.name.email") }
      : { to: hub, label: areaName("connections") };
  return (
    <div className="flex max-w-[36rem] flex-col gap-6">
      <AreaHead area="connections" guide="smtp" title={replacing ? t("mail.replacing") : t("mail.title")} back={back} />
      {saved && <Link to="/settings/notifications#email">{t("notifiers.manage")}</Link>}
      {connections.error && !connections.data ? (
        <Problem error={connections.error} retry={() => void connections.refetch()} />
      ) : !connections.data ? (
        <Skeleton className="h-56" />
      ) : saved && !replacing ? (
        <Saved key={saved.id} saved={saved} remove={remove} focused={adding} state={state} />
      ) : (
        <MailForm key={saved?.id ?? "new"} saved={saved} back={back} save={save} setAdding={setAdding} />
      )}
    </div>
  );
}

function useMailChange() {
  const client = useQueryClient();
  return async (saved?: Connection) => {
    void client.invalidateQueries({ queryKey: ["notification-services"] });
    await client.cancelQueries({ queryKey: connectionsQuery.queryKey });
    client.setQueryData(connectionsQuery.queryKey, (list: { items: Connection[] } | undefined) => {
      if (!list) return list;
      const items = list.items.filter((c) => c.integration !== "smtp");
      if (saved) items.push(saved);
      return { ...list, items };
    });
    void client.invalidateQueries({ queryKey: connectionsQuery.queryKey });
  };
}

/**
 * Tests and saves the mail server. The page's, not the form's, which goes
 * once the connection is listed, before the page has said so.
 */
function useMailSave(saved?: Connection) {
  const changed = useMailChange();
  return useMutation({
    gcTime: 0,
    mutationFn: (values: Record<string, string>) => {
      // A pasted name often brings a space.
      const settings = { ...values, host: values.host!.trim(), port: Number(values.port) };
      return saved
        ? callWithReason(
            api.PATCH("/api/v1/connections/{id}", { params: { path: { id: saved.id } }, body: { settings } }),
          )
        : callWithReason(api.POST("/api/v1/connections", { body: { integration: "smtp", settings } }));
    },
    onSuccess: (answer) => changed(answer.connection),
  });
}

/** Disconnects it. The page's too: what it's asked on goes once the connection isn't listed. */
function useMailRemove() {
  const changed = useMailChange();
  return useMutation({
    gcTime: 0,
    mutationFn: (id: string) => call(api.DELETE("/api/v1/connections/{id}", { params: { path: { id } } })),
    onSuccess: () => changed(),
  });
}

function MailForm(props: {
  saved?: Connection;
  back: Back;
  save: ReturnType<typeof useMailSave>;
  setAdding: (adding: boolean) => void;
}) {
  const { saved, back, save, setAdding } = props;
  const { t } = useTranslation("settings");
  const navigate = useNavigate();
  // Says where Back goes.
  const { state } = useLocation();
  const [encryption, setEncryption] = useState<keyof typeof ports>(
    saved?.config.encryption === "TLS" ? "TLS" : "STARTTLS",
  );
  const [port, setPort] = useState(String(saved?.config.port ?? ports[encryption]));
  return (
    <form
      autoComplete="off"
      className="flex flex-col gap-4"
      onInput={() => {
        if (save.isError) save.reset();
      }}
      onSubmit={(event) => {
        const values = fieldsOf(event);
        if (save.isPending) return;
        // From the start: the connection may be listed before the answer comes.
        setAdding(!saved);
        save.mutate(values, {
          onError: () => setAdding(false),
          // Not once the page has been left.
          onSuccess: () => void navigate(path, { replace: true, state: { ...state, said: t("mail.connected") } }),
        });
      }}
    >
      <p className="text-base text-ink-soft">{saved ? t("mail.keep") : t("mail.intro")}</p>
      <fieldset disabled={save.isPending} className="flex min-w-0 flex-col gap-4">
        <Field
          name="host"
          label={t("mail.host")}
          autoCapitalize="none"
          spellCheck={false}
          defaultValue={String(saved?.config.host ?? "")}
          placeholder={t("mail.exampleHost")}
        />
        <div className="grid grid-cols-[minmax(0,1fr)_7rem] gap-3">
          <Field label={t("mail.encryption")}>
            {(control) => (
              <select
                {...control}
                name="encryption"
                value={encryption}
                onChange={(e) => {
                  const next = e.target.value as keyof typeof ports;
                  if (port === ports[encryption]) setPort(ports[next]);
                  setEncryption(next);
                }}
              >
                <option value="STARTTLS">{t("mail.starttls")}</option>
                <option value="TLS">{t("mail.tls")}</option>
              </select>
            )}
          </Field>
          <Field
            name="port"
            label={t("mail.port")}
            type="number"
            min={1}
            max={65535}
            value={port}
            onChange={(e) => setPort(e.target.value)}
          />
        </div>
        <Field
          name="from"
          type="email"
          label={t("mail.fromAddress")}
          placeholder={t("mail.exampleFrom")}
          defaultValue={String(saved?.config.from ?? "")}
        />
        <Field
          className="mt-2 border-t border-line pt-5"
          name="username"
          label={t("mail.username")}
          autoCapitalize="none"
          spellCheck={false}
        />
        <Field name="password" label={t("mail.password")} type="password" autoComplete="new-password" />
      </fieldset>
      {save.error && <Failure error={save.error} />}
      <div className="flex flex-wrap gap-3">
        <Button type="submit" kind="primary" busy={save.isPending && t("mail.testing")}>
          {t("mail.save")}
        </Button>
        {!save.isPending && (
          <Link to={back.to} state={back.state} className={buttonClass("quiet")}>
            {t("mail.cancel")}
          </Link>
        )}
      </div>
    </form>
  );
}

/** `state` goes along to the form that replaces it, so Back still leads where the person came from. */
function Saved(props: {
  saved: Connection;
  remove: ReturnType<typeof useMailRemove>;
  focused: boolean;
  state: unknown;
}) {
  const { saved, remove, focused, state } = props;
  const { t } = useTranslation("settings");
  const navigate = useNavigate();
  const say = useSay();
  const changed = useMailChange();
  const [asking, setAsking] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const params = { path: { id: saved.id } };
  const test = useMutation({
    mutationFn: () => callWithReason(api.PATCH("/api/v1/connections/{id}", { params, body: {} })),
    // The last test's words mustn't outlast it.
    onMutate: () => say(""),
    onSuccess: (answer) => {
      say(t("mail.success"));
      return changed(answer.connection);
    },
  });
  const { host, port, encryption, from } = saved.config;
  return (
    <>
      <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-6 gap-y-3 text-base [overflow-wrap:anywhere]">
        <dt className="text-ink-soft">{t("mail.host")}</dt>
        <dd>{String(host)}</dd>
        <dt className="text-ink-soft">{t("mail.port")}</dt>
        <dd>{t("mail.portValue", { port: String(port), encryption: String(encryption) })}</dd>
        <dt className="text-ink-soft">{t("mail.from")}</dt>
        <dd>{String(from)}</dd>
      </dl>
      {saved.set_by && <SetByEnvironment group="BOSH_SMTP_…" />}
      <div className="flex flex-wrap gap-2">
        <Button
          kind="secondary"
          autoFocus={focused}
          busy={test.isPending && t("mail.testing")}
          onClick={() => test.mutate()}
        >
          {t("mail.test")}
        </Button>
        {!saved.set_by && (
          <>
            <Link className={buttonClass("quiet")} to={path + "/edit"} state={state}>
              {t("mail.replace")}
            </Link>
            <Button ref={trigger} disabled={test.isPending} kind="quiet-danger" onClick={() => setAsking(true)}>
              {t("mail.disconnect")}
            </Button>
          </>
        )}
      </div>
      {test.error ? (
        <Failure error={test.error} />
      ) : saved.health?.state === "offline" ? (
        <Failure reason={saved.health.reason} />
      ) : (
        test.isSuccess && <p>{t("mail.success")}</p>
      )}
      {asking && (
        <AskFirst
          title={t("mail.ask")}
          confirm={t("mail.confirm")}
          busy={remove.isPending && t("mail.removing")}
          error={remove.error}
          onConfirm={() =>
            remove.mutate(saved.id, {
              // Not once the page has been left.
              onSuccess: () => void navigate(hub, { replace: true, state: { said: t("mail.disconnected") } }),
            })
          }
          onCancel={() => {
            setAsking(false);
            remove.reset();
            trigger.current?.focus();
          }}
        >
          <p>{t("mail.warning")}</p>
        </AskFirst>
      )}
    </>
  );
}
