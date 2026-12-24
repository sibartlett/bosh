// Account → Profile, for every profile: its name and picture, its theme,
// fonts and text size (AppearancePart.tsx), the languages it watches in, its PIN, and its own order of the libraries
// with those it hides. Each saves as it changes and says "Saved"
// (DESIGN.md#saving-on-its-own). Nothing here is about limits: a child's
// profile never sees them.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { api, call, type Library, type Me } from "../api";
import { languageChoices, ownLanguageName, serversChoice } from "../settings/places";
import { shippedLanguages, shownLanguage, supportedLanguage } from "../i18n";
import { languageName } from "../names";
import { aboutFields, asError, Choose, fieldError, Section, useEdited, useSay } from "../settings/common";
import { librariesQuery } from "../shell";
import { Button, Field, Icon, IconButton, kindIcon, Problem, Skeleton, Switch, Segmented } from "../ui";
import { picksQuery, profileQuery, type Profile, type Subtitles } from "./data";
import { Face } from "../signin/Face";
import { AccountHead } from "./parts";
import { PinPart } from "./PinPart";
import { AppearancePart } from "./AppearancePart";
import { autoplayHint } from "../queue/Autoplay";
import type { Appearance } from "../shell/look";

/** The audio language that is each work's original (specs/playback.md#audio). */
const ORIGINAL = "original";

type Change = {
  name?: string;
  language?: string | null;
  interface_language?: string | null;
  audio_language?: string | null;
  subtitles?: Subtitles;
  subtitle_language?: string | null;
  /** Its parts that change, and the choice's place among the page's: the server keeps the last chosen. */
  appearance?: Partial<Appearance> & { order?: { page: string; n: number } };
  playing?: { autoplay?: boolean };
};

export function ProfileArea({ me }: { me: Me }) {
  const { t } = useTranslation("account");
  const profile = useQuery(profileQuery(me.profile.id));
  return (
    <div className="flex flex-col gap-6" aria-busy={profile.isPending || undefined}>
      <AccountHead title={t("areas.profile.name")} line={t("profile.line")} />
      {profile.error && !profile.data && <Problem error={profile.error} retry={() => void profile.refetch()} />}
      {profile.isPending && <Skeleton className="h-64 w-full max-w-[44rem]" />}
      {profile.data && (
        <>
          <WhoPart profile={profile.data} />
          {/* Its own for each profile: a choice still settling stays with the profile it was made for. */}
          <AppearancePart key={profile.data.id} profile={profile.data} />
          <LanguagesPart profile={profile.data} serverLanguage={me.server?.language} />
          <PlayingPart profile={profile.data} />
          <OwnPin me={me} profile={profile.data} />
          <LibrariesPart profile={profile.data} />
        </>
      )}
    </div>
  );
}

/** Saving a change to a profile: the answer kept, the account's list and who's signed in asked again. */
export function useProfileChange(id: string) {
  const client = useQueryClient();
  return useMutation({
    scope: { id: `profile-${id}` },
    mutationFn: ({ change }: { change: Change; said: string }) =>
      call(
        api.PATCH("/api/v1/profiles/{id}", {
          params: { path: { id } },
          body: change,
          // A look chosen is sent though the tab is hidden and discarded, or closed, meanwhile.
          ...(change.appearance ? { keepalive: true } : {}),
        }),
      ),
    onSuccess: (answer) => {
      client.setQueryData(profileQuery(id).queryKey, answer);
      // Another change answered meanwhile may be older than this one: asked again.
      void client.invalidateQueries({ queryKey: profileQuery(id).queryKey });
      void client.invalidateQueries({ queryKey: ["account"] });
      void client.invalidateQueries({ queryKey: ["me"] });
    },
  });
}

function WhoPart({ profile }: { profile: Profile }) {
  const { t } = useTranslation("account");
  const say = useSay();
  const client = useQueryClient();
  const change = useProfileChange(profile.id);
  const [name, setName] = useEdited(profile.name, change.isPending ? change.variables?.change.name : undefined);
  const [saved, setSaved] = useState(false);
  const file = useRef<HTMLInputElement>(null);
  const [tooBig, setTooBig] = useState(false);
  const picture = useMutation({
    mutationFn: async (chosen: File | null) =>
      chosen
        ? call(
            api.PUT("/api/v1/profiles/{id}/picture", {
              params: { path: { id: profile.id } },
              body: chosen as unknown as number[],
              bodySerializer: (body: unknown) => body as BodyInit,
              headers: { "Content-Type": chosen.type || "application/octet-stream" },
            }),
          )
        : call(api.DELETE("/api/v1/profiles/{id}/picture", { params: { path: { id: profile.id } } })).then(() => null),
    onMutate: () => setSaved(false),
    onSuccess: (answer, chosen) => {
      // Removed: only the picture changes, over whatever else changed meanwhile.
      client.setQueryData<Profile>(
        profileQuery(profile.id).queryKey,
        (was) => answer ?? (was && { ...was, picture: null }),
      );
      void client.invalidateQueries({ queryKey: profileQuery(profile.id).queryKey });
      void client.invalidateQueries({ queryKey: ["account"] });
      // The user menu draws who's watching from it: the new face at once, then asked afresh.
      client.setQueryData<Me>(["me"], (was) =>
        was && was.profile.id === profile.id
          ? { ...was, profile: { ...was.profile, picture: answer?.picture ?? null } }
          : was,
      );
      void client.invalidateQueries({ queryKey: ["me"] });
      setSaved(true);
      say(chosen ? t("profile.pictureSaid") : t("profile.pictureRemovedSaid"));
    },
  });
  const saveName = () => {
    const next = name.trim();
    // Against what's being saved, while it's sent; else what's saved.
    // And not again once it's been refused, until it's changed.
    if (next === (change.isPending ? (change.variables?.change.name ?? profile.name) : profile.name)) return;
    if (change.isError && next === change.variables?.change.name) return;
    if (!next) {
      setName(profile.name);
      say(t("profile.nameNeeded"));
      return;
    }
    setSaved(false);
    change.mutate(
      { change: { name: next }, said: t("profile.nameSaid") },
      {
        onSuccess: () => {
          setSaved(true);
          say(t("profile.nameSaid"));
        },
      },
    );
  };
  return (
    <Section id="account-who" title={t("profile.who")} saved={saved && !change.isPending && !picture.isPending}>
      <div className="flex flex-col gap-6 sm:flex-row sm:items-start">
        <Face id={profile.id} name={profile.name} picture={profile.picture} className="size-24 text-[40px] shadow-sm" />
        <div className="flex max-w-[26rem] flex-1 flex-col gap-4">
          <Field
            label={t("profile.name")}
            value={name}
            autoComplete="nickname"
            maxLength={64}
            error={fieldError(change.error, "name")}
            onChange={(event) => setName(event.target.value)}
            onBlur={saveName}
            onKeyDown={(event) => {
              if (event.key === "Enter") saveName();
            }}
          />
          <div className="flex flex-col items-start gap-1.5">
            <div className="flex flex-wrap gap-3">
              <Button
                icon="image"
                busy={picture.isPending && t("profile.pictureSending")}
                onClick={() => file.current?.click()}
              >
                {profile.picture ? t("profile.changePicture") : t("profile.choosePicture")}
              </Button>
              {profile.picture && !picture.isPending && (
                <Button kind="quiet" onClick={() => picture.mutate(null)}>
                  {t("profile.removePicture")}
                </Button>
              )}
            </div>
            <input
              ref={file}
              type="file"
              accept="image/png,image/jpeg,image/webp"
              className="sr-only"
              tabIndex={-1}
              aria-hidden="true"
              onChange={(event) => {
                const chosen = event.target.files?.[0];
                event.target.value = "";
                if (!chosen) return;
                // Over the server's 1 MiB: said before it's sent.
                if (chosen.size > 1024 * 1024) setTooBig(true);
                else {
                  setTooBig(false);
                  picture.mutate(chosen);
                }
              }}
            />
            <span className="text-sm text-muted">{t("profile.pictureHint")}</span>
          </div>
          {tooBig && <Problem error={new Error(t("profile.pictureTooBig"))} />}
          {picture.error && !tooBig && <Problem error={asError(picture.error)} />}
          {change.error && !aboutFields(change.error) && <Problem error={asError(change.error)} />}
        </div>
      </div>
    </Section>
  );
}

/**
 * Its languages: its own (titles and summaries', and audio's and
 * subtitles' unless they're chosen), the interface's where Bosh isn't in
 * its own, audio's and subtitles'. `serverLanguage`: the one its own is
 * when it chose none.
 */
function LanguagesPart({ profile, serverLanguage }: { profile: Profile; serverLanguage: string | null | undefined }) {
  const { t } = useTranslation("account");
  const say = useSay();
  const change = useProfileChange(profile.id);
  const [saved, setSaved] = useState(false);
  const save = (what: Change) => {
    // Chosen again as it was: nothing to save.
    if (Object.entries(what).every(([key, value]) => shown[key as keyof Change] === value)) return;
    setSaved(false);
    change.mutate(
      { change: what, said: t("profile.said") },
      {
        onSuccess: () => {
          setSaved(true);
          say(t("profile.said"));
        },
      },
    );
  };
  // What's being sent shows at once; the answer replaces it.
  const sending = change.isPending ? change.variables?.change : undefined;
  const shown = { ...profile, ...sending };
  const languages = (current: string | null | undefined) => languageChoices(current ?? "en");
  const original = shown.audio_language === ORIGINAL;
  // Its own language, as it is now: the server's where it chose none.
  const own = shown.language ?? serverLanguage;
  const ownNamed = own ? ownLanguageName(own) : undefined;
  const yours = ownNamed ? t("profile.yoursNamed", { named: ownNamed }) : t("profile.yours");
  // Bosh isn't in its own: which of those it ships it's shown in instead.
  const shipped = shippedLanguages();
  const elsewhere = own && !supportedLanguage(own) ? languageName(own) : undefined;
  // The server names a refused language "language", whichever it was: beside the one sent.
  const refused = (field: keyof Change) =>
    change.variables && field in change.variables.change
      ? (fieldError(change.error, field) ?? fieldError(change.error, "language"))
      : undefined;
  return (
    <Section id="account-languages" title={t("profile.languages")} saved={saved && !change.isPending}>
      {/* Two to a row where two fit: a narrow window, beside the areas' list, has room for one. */}
      <div className="grid max-w-[40rem] gap-4 sm:grid-cols-[repeat(auto-fill,minmax(14rem,1fr))]">
        <Choose
          label={t("profile.own")}
          hint={t("profile.ownHint")}
          value={shown.language ?? ""}
          leading={[serversChoice(serverLanguage ? ownLanguageName(serverLanguage) : undefined)]}
          choices={languages(shown.language)}
          error={refused("language")}
          onChange={(value) => save({ language: value || null })}
        />
        {elsewhere && shipped.length === 1 && <OnlyLanguage missing={elsewhere} only={shipped[0]!} />}
        {elsewhere && shipped.length > 1 && (
          <Choose
            label={t("profile.interface")}
            hint={t("profile.interfaceHint", { language: elsewhere })}
            value={supportedLanguage(shown.interface_language) ?? ""}
            leading={[
              { value: "", label: t("profile.browsers", { named: ownLanguageName(shownLanguage(null, null)) }) },
            ]}
            choices={shipped.map((language) => ({ value: language, label: ownLanguageName(language) }))}
            error={refused("interface_language")}
            onChange={(value) => save({ interface_language: value || null })}
          />
        )}
        <Choose
          label={t("profile.audio")}
          hint={t(original ? "profile.audioOriginalHint" : "profile.audioHint")}
          value={shown.audio_language ?? ""}
          leading={[
            { value: "", label: yours },
            { value: ORIGINAL, label: t("profile.original") },
          ]}
          choices={languages(original ? null : shown.audio_language)}
          error={refused("audio_language")}
          onChange={(value) => save({ audio_language: value || null })}
        />
      </div>
      <Segmented<Subtitles>
        legend={t("profile.subtitles")}
        value={shown.subtitles}
        choices={[
          { value: "off", label: t("profile.subtitlesOff") },
          { value: "foreign", label: t("profile.subtitlesForeign") },
          { value: "always", label: t("profile.subtitlesAlways") },
        ]}
        onChange={(subtitles) => save({ subtitles })}
      />
      {shown.subtitles !== "off" && (
        <div className="max-w-[19rem]">
          <Choose
            label={t("profile.subtitleLanguage")}
            value={shown.subtitle_language ?? ""}
            leading={[{ value: "", label: yours }]}
            choices={languages(shown.subtitle_language)}
            error={refused("subtitle_language")}
            onChange={(value) => save({ subtitle_language: value || null })}
          />
        </div>
      )}
      <p className="text-sm text-muted">{t("profile.filmRemembers")}</p>
      {/* What no field beside it says (a refused subtitles choice among them), said here. */}
      {change.error &&
        !(["language", "interface_language", "audio_language", "subtitle_language"] as const).some((f) =>
          refused(f),
        ) && <Problem error={asError(change.error)} />}
    </Section>
  );
}

/**
 * The one language Bosh ships, where it isn't in the profile's own
 * (`missing`, named): said, as there's nothing to choose.
 */
function OnlyLanguage({ missing, only }: { missing: string; only: string }) {
  const { t } = useTranslation("account");
  const id = useId();
  return (
    <div role="group" aria-labelledby={`${id}-label`} aria-describedby={`${id}-hint`} className="flex flex-col gap-1.5">
      <span id={`${id}-label`} className="text-sm font-semibold text-ink-soft">
        {t("profile.shownIn")}
      </span>
      <span className="flex h-12 items-center text-md text-ink">{ownLanguageName(only)}</span>
      <span id={`${id}-hint`} className="text-sm text-muted">
        {t("profile.interfaceHint", { language: missing })}
      </span>
    </div>
  );
}

/**
 * How it plays, wherever it watches (specs/playback.md#the-queue):
 * Autoplay, the next title in the queue after a 10-second count. The
 * player's queue sets the same switch.
 */
function PlayingPart({ profile }: { profile: Profile }) {
  const { t } = useTranslation(["account", "queue"]);
  const say = useSay();
  const change = useProfileChange(profile.id);
  const client = useQueryClient();
  const [saved, setSaved] = useState(false);
  const sending = change.isPending ? change.variables?.change.playing?.autoplay : undefined;
  const on = sending ?? profile.playing?.autoplay ?? true;
  return (
    <Section id="account-playing" title={t("profile.playing")} saved={saved && !change.isPending}>
      <Switch
        label={t("queue:autoplay")}
        hint={autoplayHint(on)}
        checked={on}
        className="max-w-[40rem]"
        onChange={(autoplay) => {
          setSaved(false);
          change.mutate(
            {
              change: { playing: { autoplay } },
              said: autoplay ? t("queue:autoplaySaidOn") : t("queue:autoplaySaidOff"),
            },
            {
              onSuccess: () => {
                setSaved(true);
                say(autoplay ? t("queue:autoplaySaidOn") : t("queue:autoplaySaidOff"));
                // The queues carry it.
                void client.invalidateQueries({ queryKey: ["queue"] });
              },
            },
          );
        }}
      />
      {change.error && <Problem error={asError(change.error)} />}
    </Section>
  );
}

/** The profile's own PIN; for one that isn't the main one, who else can change it. */
function OwnPin({ me, profile }: { me: Me; profile: Profile }) {
  const { t } = useTranslation("account");
  const picks = useQuery({ ...picksQuery, enabled: !profile.main });
  const main = picks.data?.find((p) => p.main);
  const line = profile.has_pin
    ? t("profile.pinWith", { name: profile.name })
    : t("profile.pinWithout", { name: profile.name });
  return (
    <PinPart
      profile={profile}
      own={profile.id === me.profile.id}
      line={!profile.main && main ? `${line} ${t("profile.pinMainNeverAsked", { main: main.name })}` : line}
    />
  );
}

/** The libraries this profile sees, in its own order, each shown or hidden. */
function LibrariesPart({ profile }: { profile: Profile }) {
  const { t } = useTranslation("account");
  const client = useQueryClient();
  const say = useSay();
  const libraries = useQuery(librariesQuery);
  const [saved, setSaved] = useState(false);
  // Focus follows a library as it moves, onto the button that can move it on.
  const list = useRef<HTMLOListElement>(null);
  const save = useMutation({
    scope: { id: `profile-libraries-${profile.id}` },
    mutationKey: ["profile-libraries", profile.id],
    mutationFn: ({ items }: { items: Library[]; said: string }) =>
      call(
        api.PUT("/api/v1/profiles/{id}/libraries", {
          params: { path: { id: profile.id } },
          body: { order: items.map((l) => l.id), hidden: items.filter((l) => l.hidden).map((l) => l.id) },
        }),
      ),
    onMutate: async ({ items }) => {
      setSaved(false);
      // An answer to an earlier ask mustn't put the old order back over this one.
      await client.cancelQueries({ queryKey: librariesQuery.queryKey });
      client.setQueryData(librariesQuery.queryKey, { items });
    },
    // A change that failed: the order as the server has it, whatever else was queued.
    onError: () => void client.invalidateQueries({ queryKey: librariesQuery.queryKey }),
    onSuccess: (_answer, { said }) => {
      setSaved(true);
      say(said);
    },
    // Asked again once the last queued change is in.
    onSettled: () => {
      if (client.isMutating({ mutationKey: ["profile-libraries", profile.id] }) <= 1)
        void client.invalidateQueries({ queryKey: librariesQuery.queryKey });
    },
  });
  const items = libraries.data?.items ?? [];
  const move = (index: number, by: -1 | 1) => {
    const next = [...items];
    const [moving] = next.splice(index, 1);
    if (!moving) return;
    next.splice(index + by, 0, moving);
    save.mutate({
      items: next,
      said: t("profile.movedSaid", { name: moving.name, place: index + by + 1, count: next.length }),
    });
    requestAnimationFrame(() => {
      const row = list.current?.querySelector<HTMLElement>(`[data-library="${moving.id}"]`);
      const buttons = row?.querySelectorAll<HTMLButtonElement>("button[data-move]");
      const same = row?.querySelector<HTMLButtonElement>(`button[data-move="${by}"]:not(:disabled)`);
      (same ?? buttons?.[by === -1 ? 1 : 0])?.focus();
    });
  };
  const toggle = (library: Library, shown: boolean) => {
    const next = items.map((l) => (l.id === library.id ? { ...l, hidden: !shown } : l));
    save.mutate({
      items: next,
      said: shown ? t("profile.shownSaid", { name: library.name }) : t("profile.hiddenSaid", { name: library.name }),
    });
  };
  return (
    <Section id="account-libraries" title={t("profile.libraries")} saved={saved && !save.isPending}>
      <p className="text-base text-ink-soft">{t("profile.librariesLine")}</p>
      {libraries.isPending && <Skeleton className="h-32 w-full max-w-[40rem]" />}
      {libraries.error && !libraries.data && <Problem error={libraries.error} retry={() => void libraries.refetch()} />}
      {libraries.data && items.length === 0 && <p className="text-base text-muted">{t("profile.noLibraries")}</p>}
      {items.length > 0 && (
        <ol ref={list} className="flex max-w-[40rem] flex-col border-t border-line">
          {items.map((library, index) => (
            <li
              key={library.id}
              data-library={library.id}
              className="flex flex-wrap items-center gap-x-3 gap-y-1 border-b border-line py-2"
            >
              <span className={libraryName(library)}>
                <Icon name={kindIcon(library.kind)} className="size-5 shrink-0 text-ink-soft" />
                <span className="truncate">{library.name}</span>
              </span>
              <span className="flex">
                <IconButton
                  icon="up"
                  data-move={-1}
                  label={t("profile.moveUp", { name: library.name })}
                  disabled={index === 0}
                  onClick={() => move(index, -1)}
                />
                <IconButton
                  icon="down"
                  data-move={1}
                  label={t("profile.moveDown", { name: library.name })}
                  disabled={index === items.length - 1}
                  onClick={() => move(index, 1)}
                />
              </span>
              <Switch
                label={t("profile.show")}
                name={t("profile.showNamed", { name: library.name })}
                checked={!library.hidden}
                onChange={(shown) => toggle(library, shown)}
                labelClass="text-sm text-ink-soft"
              />
            </li>
          ))}
        </ol>
      )}
      {save.error && <Problem error={asError(save.error)} />}
    </Section>
  );
}

function libraryName(library: Library): string {
  return `flex min-w-0 flex-1 basis-40 items-center gap-2.5 text-md font-medium ${library.hidden ? "text-muted" : "text-ink"}`;
}
