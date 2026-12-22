import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link, useLocation, useNavigate } from "react-router";
import { api, call } from "../api";
import { AskFirst, Button, buttonClass, Field, fieldsOf, Icon, Problem, Skeleton } from "../ui";
import { areaName } from "./areas";
import { AreaHead, callWithReason, reasonOf, Section, useSay } from "./common";
import { connectionsQuery, type Connection } from "./tmdb";

const hub = "/settings/connections";
const path = hub + "/smtp";
const ports = { STARTTLS: "587", TLS: "465" };
const smtp = (items: Connection[]) => items.find((c) => c.integration === "smtp");

export function MailSection({ items }: { items: Connection[] }) {
  const { t } = useTranslation("settings");
  const saved = smtp(items);
  return (
    <Section id="mail-server" title={t("mail.title")}>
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
  rate_limited: "mail.limit",
  "smtp.refused": "mail.refused",
  "smtp.exists": "mail.reload",
  "smtp.unavailable": "mail.reload",
  secrets_unreadable: "mail.reload",
} as const;

function Failure({ error, reason }: { error?: Error; reason?: string | null }) {
  const { t } = useTranslation("settings");
  const code = error ? reasonOf(error) : reason;
  if (error && !code) return <Problem error={error} />;
  const message = t(code && Object.hasOwn(messages, code) ? messages[code as keyof typeof messages] : "mail.failed");
  return (
    <p role="alert" className="flex items-start gap-1.5 text-base text-danger">
      <Icon name="alert" className="mt-1 size-4" />
      <span className="min-w-0">{message}</span>
    </p>
  );
}

export function MailPage({ edit = false }: { edit?: boolean }) {
  const { t } = useTranslation("settings");
  const connections = useQuery(connectionsQuery);
  const saved = smtp(connections.data?.items ?? []);
  const replacing = edit && !!saved;
  const fromNotifications = useLocation().state?.notifications;
  const back = fromNotifications
    ? { to: "/settings/notifications#email", label: t("notifiers.name.email") }
    : replacing
      ? { to: path, label: t("mail.title") }
      : { to: hub, label: areaName("connections") };
  return (
    <div className="flex max-w-[36rem] flex-col gap-6">
      <AreaHead area="connections" guide="smtp" title={replacing ? t("mail.replacing") : t("mail.title")} back={back} />
      {saved && <Link to="/settings/notifications#email">{t("notifiers.manage")}</Link>}
      {connections.error && !connections.data ? (
        <Problem error={connections.error} retry={() => void connections.refetch()} />
      ) : !connections.data ? (
        <Skeleton className="h-56" />
      ) : saved && !edit ? (
        <Saved key={saved.id} saved={saved} />
      ) : (
        <MailForm key={saved?.id ?? "new"} saved={saved} cancel={back.to} />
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

function MailForm({ saved, cancel }: { saved?: Connection; cancel: string }) {
  const { t } = useTranslation("settings");
  const navigate = useNavigate();
  const say = useSay();
  const changed = useMailChange();
  const [encryption, setEncryption] = useState<keyof typeof ports>(
    saved?.config.encryption === "TLS" ? "TLS" : "STARTTLS",
  );
  const [port, setPort] = useState(String(saved?.config.port ?? ports[encryption]));
  const save = useMutation({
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
  return (
    <form
      autoComplete="off"
      className="flex flex-col gap-4"
      onInput={() => {
        if (save.isError) save.reset();
      }}
      onSubmit={(event) => {
        const values = fieldsOf(event);
        if (!save.isPending)
          save.mutate(values, {
            onSuccess: () => {
              say(t("mail.connected"));
              void navigate(path, { replace: true });
            },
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
          <Link to={cancel} className={buttonClass("quiet")}>
            {t("mail.cancel")}
          </Link>
        )}
      </div>
    </form>
  );
}

function Saved({ saved }: { saved: Connection }) {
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
  const remove = useMutation({
    mutationFn: () => call(api.DELETE("/api/v1/connections/{id}", { params })),
    onSuccess: () => {
      say(t("mail.disconnected"));
      void navigate(hub, { replace: true });
      return changed();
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
      <div className="flex flex-wrap gap-2">
        <Button kind="secondary" busy={test.isPending && t("mail.testing")} onClick={() => test.mutate()}>
          {t("mail.test")}
        </Button>
        <Link className={buttonClass("quiet")} to={path + "/edit"}>
          {t("mail.replace")}
        </Link>
        <Button
          ref={trigger}
          disabled={test.isPending}
          kind="quiet"
          className="text-danger hover:text-danger"
          onClick={() => setAsking(true)}
        >
          {t("mail.disconnect")}
        </Button>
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
          onConfirm={() => remove.mutate()}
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
