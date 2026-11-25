// Settings → Server: of it, phase 1a has what setup's "Your server" step
// lets you skip: the server's name, and the language and country titles,
// summaries and ratings are fetched in. Changing the language or country
// says what's looked up again in the background.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState, type FormEvent } from "react";
import { api, call } from "../api";
import type { components } from "../schema";
import { librariesQuery } from "../shell";
import { Field, Notice, Problem, Skeleton } from "../ui";
import { aboutFields, AreaHead, asError, Choose, fieldError, LaterNote, Section, useSay } from "./common";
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
  const [name, setName] = useState(props.name);
  const [empty, setEmpty] = useState(false);
  const [saved, setSaved] = useState<{ name?: boolean; place?: boolean }>({});
  const [refetch, setRefetch] = useState<string[]>([]);
  useEffect(() => setName(props.name), [props.name]);

  const save = useMutation({
    mutationFn: (change: Change) => call(api.PATCH("/api/v1/server/settings", { body: change })),
    onSuccess: (answer: Saved, change) => {
      client.setQueryData(serverSettingsQuery.queryKey, answer.settings);
      if (change.name !== undefined) {
        setSaved((s) => ({ ...s, name: true }));
        say("Saved.");
        return;
      }
      setSaved((s) => ({ ...s, place: true }));
      const lines = refetched(answer, libraryNames(libraries.data?.items));
      setRefetch(lines);
      say(`Saved. ${lines.join(" ")}`);
    },
  });

  const saveName = (event?: FormEvent) => {
    event?.preventDefault();
    const trimmed = name.trim();
    // Left as it was (a server not named yet, passed through): nothing to say.
    if (trimmed === props.name) {
      setEmpty(false);
      return;
    }
    setEmpty(!trimmed);
    if (trimmed) save.mutate({ name: trimmed });
  };
  const nameError = empty ? "Enter a name. People see it when they sign in." : fieldError(save.error, "name");
  const placeError = fieldError(save.error, "language") ?? fieldError(save.error, "country");

  return (
    <>
      <Section id="server-name" title="Name" saved={Boolean(saved.name) && !nameError}>
        <form onSubmit={saveName} noValidate>
          <Field
            label="Server name"
            value={name}
            maxLength={64}
            autoComplete="off"
            error={nameError}
            hint="People see it when they sign in, and in their apps."
            onChange={(event) => setName(event.target.value)}
            onBlur={() => saveName()}
          />
        </form>
      </Section>
      <Section id="server-place" title="Language and country" saved={Boolean(saved.place) && !placeError}>
        <p className="text-base text-ink-soft">
          The language Bosh fetches titles and summaries in, and the country for age ratings and streaming services.
          Libraries set the same follow them. Bosh's own screens stay in English.
        </p>
        <div className="flex flex-wrap gap-4">
          <Choose
            label="Language for titles and summaries"
            value={props.language}
            choices={languageChoices(props.language)}
            error={fieldError(save.error, "language")}
            onChange={(language) => save.mutate({ language })}
          />
          <Choose
            label="Country"
            value={props.country}
            choices={countryChoices(props.country)}
            error={fieldError(save.error, "country")}
            onChange={(country) => save.mutate({ country })}
          />
        </div>
        {refetch.length > 0 && (
          <Notice tone="trouble" title="Looking up again in the background">
            {refetch.map((line) => (
              <p key={line}>{line}</p>
            ))}
          </Notice>
        )}
      </Section>
      {save.error && !aboutFields(save.error) && <Problem error={asError(save.error)} />}
    </>
  );
}

function libraryNames(items: { id: string; name: string }[] | undefined): Map<string, string> {
  return new Map((items ?? []).map((library) => [library.id, library.name]));
}

function cap(text: string): string {
  return text.charAt(0).toUpperCase() + text.slice(1);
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
      `${cap(libraries)} now ${verb} ${what}: works waiting for a match are looked up again, and each work already matched keeps what it has until it's fetched again.`,
    );
  }
  if (lines.length === 0) {
    lines.push(`New libraries fetch in ${languageNameInEnglish(language)}, for ${countryName(country)}.`);
  }
  return lines;
}
