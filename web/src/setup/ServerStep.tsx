// Setup's "Your server" (specs/web.md#first-run-setup;
// mockups/web/signin.html, setupScreens.server): its name, and the
// language and country found from the browser, to confirm; a build
// without the project's TMDB key also asks for the owner's, which can be
// left empty. Settings → Server and → Connections hold the same later.
import { useQueries, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { api, call } from "../api";
import { Choose, fieldError, aboutFields, asError } from "../settings/common";
import { countryChoices, browserPlace, languageChoices } from "../settings/places";
import { serverSettingsQuery } from "../settings/ServerArea";
import { connectionsQuery, integrationsQuery, refusedBecause, TmdbCredit, tmdbOf, useSaveTmdbKey } from "../settings/tmdb";
import { Lede, Panel, Title } from "../signin/Door";
import { serverQuery } from "../signin/session";
import { Field, Icon, Problem, Skeleton } from "../ui";
import { focusFirst } from "./FirstAccount";
import { SkipOnly, StepActions, type StepProps } from "./SetupPage";

export function ServerStep(props: StepProps) {
  const [settings, integrations, connections] = useQueries({ queries: [serverSettingsQuery, integrationsQuery, connectionsQuery] });
  const error = settings.error ?? integrations.error ?? connections.error;
  return (
    <Panel>
      <Title>Your server</Title>
      <Lede>Name it, and choose the language and country Bosh uses for titles, summaries, age ratings and streaming services.</Lede>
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
        <ServerForm
          {...props}
          saved={settings.data}
          tmdb={tmdbOf(integrations.data, connections.data)}
        />
      ) : error ? (
        // Nothing to confirm without the settings, but setup goes on.
        <SkipOnly skip={props.skip} />
      ) : (
        <Skeleton className="mt-8 h-72 w-full" />
      )}
      <TmdbCredit
        also="Artwork also comes from fanart.tv."
        className="mt-8 flex items-center gap-3 border-t border-line pt-4 text-xs text-muted [text-wrap:pretty]"
      />
    </Panel>
  );
}

function ServerForm(
  props: StepProps & {
    saved: { name?: string | null; language: string; country: string };
    tmdb: ReturnType<typeof tmdbOf>;
  },
) {
  const client = useQueryClient();
  // Not named yet: this step hasn't been confirmed, so the browser's
  // settings suggest the language and country.
  const confirmed = props.saved.name != null;
  const [guess] = useState(() => (confirmed ? props.saved : browserPlace(props.saved)));
  const [name, setName] = useState(props.saved.name ?? `${props.me.profile.name}'s server`);
  const [language, setLanguage] = useState(guess.language);
  const [country, setCountry] = useState(guess.country);
  const [fromBrowser, setFromBrowser] = useState(!confirmed);
  const [key, setKey] = useState("");
  const [nameMissing, setNameMissing] = useState(false);
  const [saving, setSaving] = useState(false);
  // The settings' own failure; the key's is its mutation's.
  const [failure, setFailure] = useState<unknown>(null);
  // Asked only when this copy has no key of its own and the owner hasn't given one.
  const asksKey = !props.tmdb.builtIn && !props.tmdb.connection?.secrets_set.includes("api_key");
  const saveKey = useSaveTmdbKey(props.tmdb.connection);

  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const form = event.currentTarget;
    if (saving) return;
    const trimmed = name.trim();
    setNameMissing(!trimmed);
    if (!trimmed) return requestAnimationFrame(() => focusFirst(form));
    setSaving(true);
    setFailure(null);
    saveKey.reset();
    try {
      const answer = await call(api.PATCH("/api/v1/server/settings", { body: { name: trimmed, language, country } }));
      client.setQueryData(serverSettingsQuery.queryKey, answer.settings);
      void client.invalidateQueries({ queryKey: serverQuery.queryKey });
    } catch (error) {
      setFailure(error);
      setSaving(false);
      return requestAnimationFrame(() => focusFirst(form));
    }
    try {
      // The key's failure is the mutation's, said beside the key.
      if (asksKey && key.trim()) await saveKey.mutateAsync(key.trim());
    } catch {
      setSaving(false);
      return requestAnimationFrame(() => focusFirst(form));
    }
    setSaving(false);
    props.next();
  };
  const settingsFailed = failure;
  const keyError = saveKey.isError ? (refusedBecause(saveKey.error) ?? undefined) : undefined;
  return (
    <form onSubmit={(event) => void submit(event)} noValidate aria-busy={saving || undefined} className="mt-8">
      <Field
        label="Name"
        value={name}
        maxLength={64}
        autoComplete="off"
        readOnly={saving}
        error={nameMissing ? "Name your server, or skip this step to name it later." : fieldError(settingsFailed, "name")}
        hint="People see it when they sign in, and in their apps."
        onChange={(event) => {
          setName(event.target.value);
          setNameMissing(false);
        }}
      />
      <div className="mt-5 grid gap-x-5 gap-y-5 wide:grid-cols-2 [&>*]:min-w-0 [&>*]:justify-end">
        <Choose
          label="Language for titles and summaries"
          value={language}
          choices={languageChoices(language)}
          error={fieldError(settingsFailed, "language")}
          onChange={(chosen) => {
            setLanguage(chosen);
            setFromBrowser(false);
          }}
        />
        <Choose
          label="Country"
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
          Found from this browser's settings.
        </p>
      )}
      {settingsFailed != null && !aboutFields(settingsFailed) && <Problem className="mt-5" error={asError(settingsFailed)} />}
      {asksKey && (
        <section aria-labelledby="key-title" className="mt-8 rounded-lg bg-sunken p-6 max-wide:px-4 max-wide:py-5">
          <h2 id="key-title" className="font-sans text-md font-semibold tracking-normal">
            Details for movies and shows
          </h2>
          <p className="mt-2 text-base text-ink-soft [text-wrap:pretty]">
            This copy of Bosh was built without a key for TMDB, the free movie and TV database that gives Bosh titles,
            summaries and artwork. Add your own key, free from TMDB.
          </p>
          <p className="mt-2 text-base">
            <a
              className="inline-flex items-center gap-1 font-medium text-ink"
              href="https://www.themoviedb.org/settings/api"
              target="_blank"
              rel="noopener noreferrer"
            >
              Get a key at themoviedb.org
              <Icon name="external" className="size-4" />
              <span className="sr-only"> (opens in a new tab)</span>
            </a>
          </p>
          <Field
            label="TMDB API key (optional)"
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
            hint="Without one, shows match by name from TVmaze, and movies wait in Needs a match until you add a key in Settings → Connections."
            onChange={(event) => {
              setKey(event.target.value);
              saveKey.reset();
            }}
          />
          {saveKey.isError && !keyError && <Problem className="mt-4" error={asError(saveKey.error)} />}
        </section>
      )}
      <StepActions main="Continue" busy={saving && "Saving…"} skip={props.skip} />
    </form>
  );
}
