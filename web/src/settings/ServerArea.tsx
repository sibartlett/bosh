// Settings → Server: what setup's "Your server" step lets you skip, the
// server's name, the language and country titles,
// summaries and ratings are fetched in, and its time zone. Changing the
// language or country says what's looked up again in the background.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useRef, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { api, call } from "../api";
import { andList, count as shownCount } from "../format";
import { t } from "../i18n";
import type { components } from "../schema";
import { librariesQuery } from "../shell";
import { Button, Field, Notice, Problem, Skeleton, Switch } from "../ui";
import { aboutFields, AreaHead, asError, Choose, fieldError, Section, useEdited, useSay } from "./common";
import { QuietHoursSection } from "./BackgroundWork";
import { HistoryKept } from "./HistoryKept";
import { countryChoices, languageChoices, timeZoneChoices, timeZoneName } from "./places";
import { countryName, languageName } from "../names";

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
      {settings.data && <ServerForm {...settings.data} name={settings.data.name ?? ""} />}
      <HistoryKept />
      <QuietHoursSection />
    </div>
  );
}

function ServerForm(props: {
  name: string;
  language: string;
  country: string;
  time_zone: string;
  time_zone_set: boolean;
  host_time_zone: string;
  unknown_time_zone?: string | null;
  sign_in_art: boolean;
}) {
  const client = useQueryClient();
  const { t } = useTranslation("settings");
  const say = useSay();
  const libraries = useQuery(librariesQuery);
  const [sending, setSending] = useState<string | undefined>(undefined);
  const [name, setName] = useEdited(props.name, sending);
  const [empty, setEmpty] = useState(false);
  const [saved, setSaved] = useState<{ name?: boolean; place?: boolean; zone?: boolean }>({});
  const [refetch, setRefetch] = useState<string[]>([]);

  // Keep each field's feedback separate, but serialize all server settings writes.
  const write = {
    scope: { id: "server-settings" },
    mutationFn: (change: Change) => call(api.PATCH("/api/v1/server/settings", { body: change })),
  };
  const saveArt = useMutation({
    ...write,
    onSuccess: (answer) => {
      client.setQueryData(serverSettingsQuery.queryKey, answer.settings);
      say(t("server.saidSaved"));
    },
  });
  const saveName = useMutation({
    ...write,
    onMutate: (change: Change) => {
      setSaved((s) => ({ ...s, name: false }));
      setSending(change.name ?? undefined);
    },
    onSettled: () => setSending(undefined),
    onSuccess: (answer: Saved) => {
      client.setQueryData(serverSettingsQuery.queryKey, answer.settings);
      setSaved((s) => ({ ...s, name: true }));
      say(t("server.saidSaved"));
    },
  });
  const savePlace = useMutation({
    ...write,
    onMutate: () => setSaved((s) => ({ ...s, place: false })),
    onSuccess: (answer: Saved) => {
      client.setQueryData(serverSettingsQuery.queryKey, answer.settings);
      setSaved((s) => ({ ...s, place: true }));
      // Who's signed in carries the server's country, where ratings start.
      void client.invalidateQueries({ queryKey: ["me"], exact: true });
      const lines = refetched(answer, libraryNames(libraries.data?.items));
      // The notice only for what's looked up again; the rest is just said.
      setRefetch(answer.refetch.length > 0 ? lines : []);
      say([t("server.saidSaved"), ...lines].join(" "));
    },
  });

  const zoneField = useRef<HTMLDivElement>(null);
  const saveZone = useMutation({
    ...write,
    onMutate: () => setSaved((s) => ({ ...s, zone: false })),
    onSuccess: (answer: Saved) => {
      client.setQueryData(serverSettingsQuery.queryKey, answer.settings);
      setSaved((s) => ({ ...s, zone: true }));
      say(t("server.saidSaved"));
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
  const nameError = empty ? t("server.nameEmpty") : fieldError(saveName.error, "name");

  return (
    <>
      <Section id="server-name" title={t("server.nameTitle")} saved={Boolean(saved.name) && !nameError}>
        <form onSubmit={submitName} noValidate className="flex flex-col gap-3">
          <Field
            label={t("server.name")}
            value={name}
            maxLength={64}
            autoComplete="off"
            error={nameError}
            hint={t("server.nameHint")}
            onChange={(event) => setName(event.target.value)}
            onBlur={() => submitName()}
          />
          {saveName.error && !aboutFields(saveName.error) && <Problem error={asError(saveName.error)} />}
        </form>
      </Section>
      <Section id="sign-in-art" title={t("server.signIn")} saved={saveArt.isSuccess}>
        <Switch
          label={t("server.art")}
          hint={t("server.artHint")}
          checked={props.sign_in_art}
          onChange={(enabled) => saveArt.mutate({ sign_in_art: enabled })}
          disabled={saveArt.isPending}
        />
        {saveArt.error && <Problem error={asError(saveArt.error)} />}
      </Section>
      <Section id="server-place" title={t("server.placeTitle")} saved={Boolean(saved.place)}>
        <p className="text-base text-ink-soft">{t("server.placeLine")}</p>
        <div className="flex flex-wrap gap-4">
          <Choose
            label={t("server.language")}
            value={props.language}
            choices={languageChoices(props.language)}
            error={fieldError(savePlace.error, "language")}
            onChange={(language) => savePlace.mutate({ language })}
          />
          <Choose
            label={t("server.country")}
            value={props.country}
            choices={countryChoices(props.country)}
            error={fieldError(savePlace.error, "country")}
            onChange={(country) => savePlace.mutate({ country })}
          />
        </div>
        {savePlace.error && !aboutFields(savePlace.error) && <Problem error={asError(savePlace.error)} />}
        {refetch.length > 0 && (
          <Notice tone="trouble" title={t("server.lookingUp")}>
            {refetch.map((line) => (
              <p key={line}>{line}</p>
            ))}
          </Notice>
        )}
      </Section>
      <Section id="server-zone" title={t("server.zoneTitle")} saved={Boolean(saved.zone)}>
        <p className="text-base text-ink-soft">{t("server.zoneLine")}</p>
        {props.unknown_time_zone && (
          <Notice
            tone="trouble"
            title={t("server.unknownZone", { zone: props.unknown_time_zone, host: props.host_time_zone })}
            action={
              <Button
                disabled={saveZone.isPending}
                onClick={() => {
                  // To what it sets, before the notice goes and takes focus with it.
                  zoneField.current?.querySelector("select")?.focus();
                  saveZone.mutate({ time_zone: null });
                }}
              >
                {t("server.useHostZone")}
              </Button>
            }
          />
        )}
        <div ref={zoneField}>
          <Choose
            label={t("server.zone")}
            value={props.time_zone_set ? props.time_zone : followsHost}
            choices={[
              { value: followsHost, label: t("server.zoneHost", { zone: timeZoneName(props.host_time_zone) }) },
              ...timeZoneChoices(props.time_zone),
            ]}
            error={fieldError(saveZone.error, "time_zone")}
            onChange={(zone) => saveZone.mutate({ time_zone: zone === followsHost ? null : zone })}
          />
        </div>
        {saveZone.error && !aboutFields(saveZone.error) && <Problem error={asError(saveZone.error)} />}
      </Section>
    </>
  );
}

/** The time zone choice that follows the host's, as against one set. */
const followsHost = "";

function libraryNames(items: { id: string; name: string }[] | undefined): Map<string, string> {
  return new Map((items ?? []).map((library) => [library.id, library.name]));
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
    const libraries = named ? andList(which) : t("settings:server.libraries", { count, shown: shownCount(count) });
    const what = refetch.what === "titles" ? languageName(language) : countryName(country);
    lines.push(t("settings:server.follows", { count, libraries, what }));
  }
  if (lines.length === 0) {
    lines.push(t("settings:server.newLibraries", { language: languageName(language), country: countryName(country) }));
  }
  return lines;
}
