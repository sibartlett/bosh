// Setup's "Your server" (specs/web.md#first-run-setup;
// mockups/web/signin.html, setupScreens.server): its name, and the
// language and country found from the browser, to confirm; a build
// without the project's TMDB key also asks for the owner's, which can be
// left empty. Settings → Server and → Connections hold the same later.
import { useQueries, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { api, call } from "../api";
import { inTurn } from "../askedAs";
import { Choose, fieldError, aboutFields, asError } from "../settings/common";
import { countryChoices, browserPlace, browserTimeZone, languageChoices, timeZoneChoices } from "../settings/places";
import { serverSettingsQuery } from "../settings/ServerArea";
import { connectionsQuery, integrationsQuery, notKept, TmdbCredit, tmdbOf, useSaveTmdbKey } from "../settings/tmdb";
import { Lede, Panel, Title } from "../signin/Door";
import { serverQuery } from "../signin/session";
import { Field, Icon, Problem, Skeleton, useErrorFocus } from "../ui";
import { SkipOnly, StepActions, type StepProps } from "./SetupPage";

export function ServerStep(props: StepProps) {
  const [settings, integrations, connections] = useQueries({
    queries: [serverSettingsQuery, integrationsQuery, connectionsQuery],
  });
  const { t } = useTranslation("setup");
  const error = settings.error ?? integrations.error ?? connections.error;
  return (
    <Panel>
      <Title>{t("server.title")}</Title>
      <Lede>{t("server.lede")}</Lede>
      {props.notice}
      {error && (
        <Problem
          className="mt-6"
          error={error}
          retry={() => {
            void settings.refetch();
            void integrations.refetch();
            void connections.refetch();
          }}
        />
      )}
      {settings.data && integrations.data && connections.data ? (
        <ServerForm {...props} saved={settings.data} tmdb={tmdbOf(integrations.data, connections.data)} />
      ) : error ? (
        // Nothing to confirm without the settings, but setup goes on.
        <SkipOnly skip={props.skip} />
      ) : (
        <Skeleton className="mt-8 h-72 w-full" />
      )}
      <TmdbCredit
        also={t("server.fanart")}
        className="mt-8 flex items-center gap-3 border-t border-line pt-4 text-xs [text-wrap:pretty] text-muted"
      />
    </Panel>
  );
}

function ServerForm(
  props: StepProps & {
    saved: { name?: string | null; language: string; country: string; time_zone: string; time_zone_set: boolean };
    tmdb: ReturnType<typeof tmdbOf>;
  },
) {
  const client = useQueryClient();
  const { t } = useTranslation("setup");
  // Not named yet: this step hasn't been confirmed, so the browser's
  // settings suggest the language and country.
  const confirmed = props.saved.name != null;
  const [guess] = useState(() => (confirmed ? props.saved : browserPlace(props.saved)));
  // Until it's typed in, the name suggested, in the language shown.
  const [typed, setName] = useState(props.saved.name ?? null);
  const name = typed ?? t("server.suggested", { name: props.me.profile.name });
  const [language, setLanguage] = useState(guess.language);
  const [country, setCountry] = useState(guess.country);
  // The server's time zone, the host's until one is set: confirmed here.
  // A host that says UTC (Docker without `TZ`) most likely knows no
  // better, so the browser's zone is suggested instead, as the language
  // and country are.
  const [browserZone] = useState(() => {
    const own = browserTimeZone();
    return !props.saved.time_zone_set &&
      props.saved.time_zone === "UTC" &&
      own &&
      own !== "UTC" &&
      !own.startsWith("Etc/")
      ? own
      : null;
  });
  const [zone, setZone] = useState(browserZone ?? props.saved.time_zone);
  const zoneFromHost = !props.saved.time_zone_set && zone === props.saved.time_zone;
  const zoneHint =
    browserZone != null && zone === browserZone
      ? t("server.zoneFromBrowser", { host: props.saved.time_zone })
      : zoneFromHost
        ? t("server.zoneFromHost")
        : t("server.zoneHint");
  const [fromBrowser, setFromBrowser] = useState(!confirmed);
  const [key, setKey] = useState("");
  const [nameMissing, setNameMissing] = useState(false);
  const [saving, setSaving] = useState(false);
  // The settings' own failure; the key's is its mutation's.
  const [failure, setFailure] = useState<unknown>(null);
  // Asked only when this copy has no key of its own and the owner hasn't given one.
  const asksKey = !props.tmdb.builtIn && !props.tmdb.connection?.secrets_set.includes("api_key");
  const saveKey = useSaveTmdbKey(props.tmdb.connection);
  const [form, toError] = useErrorFocus({
    error: failure ?? saveKey.error,
    isPending: saving,
    reset: () => {
      setFailure(null);
      saveKey.reset();
    },
  });

  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (saving) return;
    const trimmed = name.trim();
    setNameMissing(!trimmed);
    if (!trimmed) return toError();
    setSaving(true);
    setFailure(null);
    saveKey.reset();
    const settings = async () => {
      const answer = await call(
        api.PATCH("/api/v1/server/settings", {
          body: { name: trimmed, language, country, time_zone: zoneFromHost ? null : zone },
        }),
      ).catch((error: unknown) => {
        setFailure(error);
        throw error;
      });
      client.setQueryData(serverSettingsQuery.queryKey, answer.settings);
      void client.invalidateQueries({ queryKey: serverQuery.queryKey });
      // Who's signed in carries the server's country, where ratings start.
      void client.invalidateQueries({ queryKey: ["me"], exact: true });
    };
    const typedKey = asksKey && key.trim();
    try {
      await inTurn([settings, ...(typedKey ? [() => saveKey.mutateAsync(typedKey)] : [])]);
    } catch {
      // The key's failure is the mutation's, said at the key or under it.
      return setSaving(false);
    }
    setSaving(false);
    props.next();
  };
  const settingsFailed = failure;
  const { ofKey: keyError, other: keyFailure } = notKept(saveKey.error);
  return (
    <form
      ref={form}
      onSubmit={(event) => void submit(event)}
      noValidate
      aria-busy={saving || undefined}
      className="mt-8"
    >
      <Field
        label={t("server.name")}
        value={name}
        maxLength={64}
        autoComplete="off"
        readOnly={saving}
        error={nameMissing ? t("server.nameMissing") : fieldError(settingsFailed, "name")}
        hint={t("server.nameHint")}
        onChange={(event) => {
          setName(event.target.value);
          setNameMissing(false);
        }}
      />
      <div className="mt-5 grid gap-x-5 gap-y-5 wide:grid-cols-2 [&>*]:min-w-0 [&>*]:justify-end">
        <Choose
          label={t("server.language")}
          value={language}
          choices={languageChoices(language)}
          error={fieldError(settingsFailed, "language")}
          onChange={(chosen) => {
            setLanguage(chosen);
            setFromBrowser(false);
          }}
        />
        <Choose
          label={t("server.country")}
          value={country}
          choices={countryChoices(country)}
          error={fieldError(settingsFailed, "country")}
          onChange={(chosen) => {
            setCountry(chosen);
            setFromBrowser(false);
          }}
        />
      </div>
      {fromBrowser && (
        <p className="mt-2 flex items-start gap-1.5 text-sm text-muted">
          <Icon name="info" className="mt-0.5 size-4" />
          {t("server.fromBrowser")}
        </p>
      )}
      <div className="mt-5 [&>*]:min-w-0">
        <Choose
          label={t("server.zone")}
          value={zone}
          choices={timeZoneChoices(zone)}
          error={fieldError(settingsFailed, "time_zone")}
          hint={zoneHint}
          onChange={setZone}
        />
      </div>
      {settingsFailed != null && !aboutFields(settingsFailed) && (
        <Problem className="mt-5" error={asError(settingsFailed)} />
      )}
      {asksKey && (
        <section aria-labelledby="key-title" className="mt-8 rounded-lg bg-sunken p-6 max-wide:px-4 max-wide:py-5">
          <h2 id="key-title" className="font-sans text-md font-semibold tracking-normal">
            {t("server.key.title")}
          </h2>
          <p className="mt-2 text-base [text-wrap:pretty] text-ink-soft">{t("server.key.why")}</p>
          <p className="mt-2 text-base">
            <a
              className="inline-flex items-center gap-1 font-medium text-ink"
              href="https://www.themoviedb.org/settings/api"
              target="_blank"
              rel="noopener noreferrer"
            >
              {t("server.key.get")}
              <Icon name="external" className="size-4" />
              <span className="sr-only">{` ${t("server.key.newTab")}`}</span>
            </a>
          </p>
          <Field
            label={t("server.key.label")}
            type="password"
            required={false}
            value={key}
            autoComplete="off"
            autoCapitalize="none"
            autoCorrect="off"
            spellCheck={false}
            readOnly={saving}
            className="mt-5 [&_input]:font-mono"
            error={keyError}
            hint={t("server.key.hint")}
            onChange={(event) => {
              setKey(event.target.value);
              saveKey.reset();
            }}
          />
          {keyFailure && <Problem className="mt-4" error={keyFailure} />}
        </section>
      )}
      <StepActions main={t("server.continue")} busy={saving && t("server.saving")} skip={props.skip} />
    </form>
  );
}
