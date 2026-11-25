// Settings → Server: of it, phase 1a has what setup's "Your server" step
// lets you skip: the server's name, and the language and country titles,
// summaries and ratings are fetched in. Changing the language or country
// says what's looked up again in the background.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { api, call } from "../api";
import type { components } from "../schema";
import { librariesQuery } from "../shell";
import { Field, Notice, Problem, Skeleton } from "../ui";
import { aboutFields, AreaHead, asError, Choose, fieldError, LaterNote, Section, useEdited, useSay } from "./common";
import { countryChoices, countryName, languageChoices, languageNameInEnglish } from "./places";

type Saved = components["schemas"]["ServerSettingsSaved"];
type Change = components["schemas"]["ServerSettingsChange"];

export const serverSettingsQuery = {
  queryKey: ["settings", "server"],
  queryFn: () => call(api.GET("/api/v1/server/settings")),
};

export function ServerArea() {
  const settings = useQuery(serverSettingsQuery);
  return (
    <div className="flex flex-col gap-section" aria-busy={settings.isPending || undefined}>
      <AreaHead area="server" />
      {settings.error && <Problem error={settings.error} retry={() => void settings.refetch()} />}
      {settings.isPending && <Skeleton className="h-40 w-full max-w-[44rem]" />}
      {settings.data && (
        <ServerForm name={settings.data.name ?? ""} language={settings.data.language} country={settings.data.country} />
      )}
      <LaterNote>Identity, updates, storage and restarting come here in a later version.</LaterNote>
    </div>
  );
}

function ServerForm(props: { name: string; language: string; country: string }) {
  const client = useQueryClient();
  const say = useSay();
  const libraries = useQuery(librariesQuery);
  const [sending, setSending] = useState<string | undefined>(undefined);
  const [name, setName] = useEdited(props.name, sending);
  const [empty, setEmpty] = useState(false);
  const [saved, setSaved] = useState<{ name?: boolean; place?: boolean }>({});
  const [refetch, setRefetch] = useState<string[]>([]);

  // The name, and the language and country, each with its own error and
  // "Saved"; one change at a time, in order, so each answer is the newest.
  const saveName = useMutation({
    scope: { id: "server-settings" },
    mutationFn: (change: Change) => call(api.PATCH("/api/v1/server/settings", { body: change })),
    onMutate: (change: Change) => {
      setSaved((s) => ({ ...s, name: false }));
      setSending(change.name ?? undefined);
    },
    onSettled: () => setSending(undefined),
    onSuccess: (answer: Saved) => {
      client.setQueryData(serverSettingsQuery.queryKey, answer.settings);
      setSaved((s) => ({ ...s, name: true }));
      say("Saved.");
    },
  });
  const savePlace = useMutation({
    scope: { id: "server-settings" },
    mutationFn: (change: Change) => call(api.PATCH("/api/v1/server/settings", { body: change })),
    onMutate: () => setSaved((s) => ({ ...s, place: false })),
    onSuccess: (answer: Saved) => {
      client.setQueryData(serverSettingsQuery.queryKey, answer.settings);
      setSaved((s) => ({ ...s, place: true }));
      const lines = refetched(answer, libraryNames(libraries.data?.items));
      // The notice only for what's looked up again; the rest is just said.
      setRefetch(answer.refetch.length > 0 ? lines : []);
      say(`Saved. ${lines.join(" ")}`);
    },
  });

  const submitName = (event?: FormEvent) => {
    event?.preventDefault();
    const trimmed = name.trim();
    // Left as it will be (a server not named yet, passed through; the name
    // being sent, after Enter): nothing to say or send again.
    if (trimmed === (saveName.isPending ? saveName.variables?.name : props.name)) {
      setEmpty(false);
      return;
    }
    setEmpty(!trimmed);
    if (trimmed) saveName.mutate({ name: trimmed });
  };
  const nameError = empty ? "Enter a name. People see it when they sign in." : fieldError(saveName.error, "name");

  return (
    <>
      <Section id="server-name" title="Name" saved={Boolean(saved.name) && !nameError}>
        <form onSubmit={submitName} noValidate className="flex flex-col gap-3">
          <Field
            label="Server name"
            value={name}
            maxLength={64}
            autoComplete="off"
            error={nameError}
            hint="People see it when they sign in, and in their apps."
            onChange={(event) => setName(event.target.value)}
            onBlur={() => submitName()}
          />
          {saveName.error && !aboutFields(saveName.error) && <Problem error={asError(saveName.error)} />}
        </form>
      </Section>
      <Section id="server-place" title="Language and country" saved={Boolean(saved.place)}>
        <p className="text-base text-ink-soft">
          The language Bosh fetches titles and summaries in, and the country for age ratings and streaming services.
          Libraries left on the server's follow them. Bosh's own screens stay in English.
        </p>
        <div className="flex flex-wrap gap-4">
          <Choose
            label="Language for titles and summaries"
            value={props.language}
            choices={languageChoices(props.language)}
            error={fieldError(savePlace.error, "language")}
            onChange={(language) => savePlace.mutate({ language })}
          />
          <Choose
            label="Country"
            value={props.country}
            choices={countryChoices(props.country)}
            error={fieldError(savePlace.error, "country")}
            onChange={(country) => savePlace.mutate({ country })}
          />
        </div>
        {savePlace.error && !aboutFields(savePlace.error) && <Problem error={asError(savePlace.error)} />}
        {refetch.length > 0 && (
          <Notice tone="trouble" title="Looking up again in the background">
            {refetch.map((line) => (
              <p key={line}>{line}</p>
            ))}
          </Notice>
        )}
      </Section>
    </>
  );
}

function libraryNames(items: { id: string; name: string }[] | undefined): Map<string, string> {
  return new Map((items ?? []).map((library) => [library.id, library.name]));
}

/** "Movies and Shows" */
function listed(names: string[]): string {
  if (names.length <= 1) return names.join("");
  return `${names.slice(0, -1).join(", ")} and ${names.at(-1)}`;
}

/**
 * What a change set going, a sentence for each kind: only what's done.
 * Works waiting for a match are looked up again; those matched keep what
 * they have until they're next fetched.
 */
export function refetched(answer: Saved, names: Map<string, string>): string[] {
  const { language, country } = answer.settings;
  const lines: string[] = [];
  for (const refetch of answer.refetch) {
    const which = refetch.libraries.map((id) => names.get(id)).filter((name): name is string => Boolean(name));
    const count = refetch.libraries.length;
    const named = which.length === count && count > 0;
    const libraries = named ? listed(which) : `${count} ${count === 1 ? "library" : "libraries"}`;
    const verb = count === 1 ? "follows" : "follow";
    const what = refetch.what === "titles" ? languageNameInEnglish(language) : countryName(country);
    lines.push(
      `${libraries} now ${verb} ${what}: works waiting for a match are looked up again, and each work already matched keeps what it has until it's fetched again.`,
    );
  }
  if (lines.length === 0) {
    lines.push(`New libraries fetch in ${languageNameInEnglish(language)}, for ${countryName(country)}.`);
  }
  return lines;
}
