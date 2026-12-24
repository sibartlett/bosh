// A profile's limits (DESIGN.md#the-limits-editor), the same editor for
// administrators (Settings → Users) and an account's main profile
// (Account → Profiles), in two of its three tabs: Sees (Libraries, Age
// limit, Labels) and Can do (Playing, Downloads, Live TV). Every change
// saves on its own and says "Saved".
// Narrow, never widen: under a main profile with limits, the editor opens
// saying so, and choices past them are grayed out, not hidden.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { api, call, Failure, type Library } from "../api";
import { count, date } from "../format";
import { aboutFields, asError, Choose, Section, useSay } from "../settings/common";
import { librariesQuery } from "../shell/Shell";
import { requestsOffered, useRequestOptions } from "../requests/data";
import { cx, Notice, NumberStepper, Problem, Skeleton, Switch, Segmented } from "../ui";
import {
  AGE_AT_MOST,
  ageOf,
  birthdayFor,
  birthdayWords,
  awayQualities,
  BORN_SINCE,
  hasLabel,
  clampTo,
  countriesWithin,
  countryInWords,
  labelsQuery,
  limitsQuery,
  qualityRank,
  ratingChoice,
  ratedAt,
  ratingWithin,
  ratingsQuery,
  sameRating,
  startingCountry,
  STREAMS_AT_MOST,
  type Month,
  type AgeHow,
  type AgeLimit,
  type Limits,
  type LimitsInfo,
  type RatingPicked,
  type RatingSystem,
  useRatingChange,
  useServerCountry,
} from "./data";
import { Labels } from "./Labels";
import { LivePart } from "../live/LiveLimits";
import { DownloadsPart } from "./DownloadsPart";
import { Choice, FieldProblem } from "./parts";
import { useArrival, type LimitsTab } from "./tabs";

/** The tabs the editor draws; Profile is the page's. */
type EditorTab = Exclude<LimitsTab, "profile">;
import { countryName } from "../names";

/** The editor's parts, which What … sees leads to. */
export type Part = "libraries" | "age" | "labels" | "playing" | "downloads" | "live" | "requests";

/** The id of a part's heading, which What … sees leads to. */
export function partId(profile: string, part: Part): string {
  return `limits-${profile}-${part}`;
}

/** Which part a field the server refused belongs to. */
const partOf: Record<string, Part> = {
  libraries: "libraries",
  age: "age",
  unrated: "age",
  hidden: "labels",
  shown: "labels",
  show: "labels",
  streams: "playing",
  away: "playing",
  conversion: "playing",
  away_quality: "playing",
  subtitles: "playing",
  downloads: "downloads",
  download_devices: "downloads",
  send_downloads: "downloads",
  manage_downloads: "downloads",
  offline_days: "downloads",
  live_groups: "live",
  live_tv: "live",
  wanting: "requests",
};

/**
 * A change refused once its tab had gone (each tab is a page of its own),
 * for each profile, with when: told on the profile's next tab, if soon.
 */
const refusedAway = new Map<string, { part: Part | null; error: unknown; at: number }>();
const REFUSED_FOR = 60_000;
/** The editors shown, told of a refusal from a tab that had gone. */
const refusedHeard = new Set<(profile: string) => void>();
const seesParts: Part[] = ["libraries", "age", "labels"];

/** The editor's tab, given its profile's id and name; `admin` says who's setting them. */
export function LimitsEditor(props: { profile: string; name: string; admin: boolean; tab: EditorTab }) {
  const { t } = useTranslation(["limits", "common"]);
  const info = useQuery(limitsQuery(props.profile));
  const ratings = useQuery(ratingsQuery);
  const labels = useQuery(labelsQuery);
  const libraries = useQuery(librariesQuery);
  const pending = info.isPending || ratings.isPending || labels.isPending || libraries.isPending;
  const failed = info.error ?? ratings.error ?? labels.error ?? libraries.error;
  if (failed && !(info.data && ratings.data && labels.data && libraries.data)) {
    return (
      <Problem
        error={failed}
        retry={() => {
          void info.refetch();
          void ratings.refetch();
          void labels.refetch();
          void libraries.refetch();
        }}
      />
    );
  }
  if (pending || !info.data || !ratings.data || !labels.data || !libraries.data) {
    return <Skeleton className="h-96 w-full max-w-[44rem]" />;
  }
  if (info.data.role !== "member") {
    return (
      <Notice tone="trouble" icon="info" title={t("adminHasNone", { name: props.name })} className="max-w-[44rem]" />
    );
  }
  return (
    <Editor
      key={props.profile}
      {...props}
      info={info.data}
      systems={ratings.data.items}
      labels={labels.data.items}
      libraries={libraries.data.items}
      t={t}
    />
  );
}

function Editor(props: {
  profile: string;
  name: string;
  admin: boolean;
  tab: EditorTab;
  info: LimitsInfo;
  systems: RatingSystem[];
  labels: string[];
  libraries: Library[];
  t: ReturnType<typeof useTranslation<"limits">>["t"];
}) {
  const { t, info, systems, name } = props;
  const client = useQueryClient();
  const say = useSay();
  // What's shown: what was last changed here, ahead of the server's answer.
  const [draft, setDraft] = useState<Limits | null>(null);
  const [saved, setSaved] = useState<Part | null>(null);
  // A change refused after its tab had gone says so here: beside its part, or above them on the other tab.
  const [failedAt, setFailedAt] = useState<{ part: Part | null; error: unknown } | null>(() => {
    const away = refusedAway.get(props.profile);
    return away && Date.now() - away.at < REFUSED_FOR ? away : null;
  });
  const shown = useRef(true);
  useEffect(() => {
    shown.current = true;
    refusedAway.delete(props.profile);
    // One refused after this tab was drawn.
    const heard = (profile: string) => {
      const away = refusedAway.get(profile);
      if (profile !== props.profile || !away) return;
      refusedAway.delete(profile);
      setFailedAt(away);
    };
    refusedHeard.add(heard);
    return () => {
      shown.current = false;
      refusedHeard.delete(heard);
    };
  }, [props.profile]);
  // A part on the other tab: said above this one's.
  const onThisTab = (part: Part | null) => part !== null && seesParts.includes(part) === (props.tab === "sees");
  // Saves not yet answered: the draft stands until the last is.
  const waiting = useRef(0);
  const top = info.within?.limits ?? null;
  // Birthdays' ages go up in the server's month, not the browser's.
  const now = info.month;
  // A main profile saves within its own limits, which the server holds it to.
  const held = (l: Limits) => (top && !props.admin ? clampTo(l, top, systems, now) : l);
  const limits = held(draft ?? info.limits);
  const save = useMutation({
    // One at a time, in the order they were made.
    scope: { id: `limits-${props.profile}` },
    // Each sends only what it changed, onto what the server holds by then:
    // a refused change ahead of it in the queue isn't carried along.
    mutationFn: ({ patch }: { patch: Partial<Limits>; part: Part }) => {
      const base = client.getQueryData<LimitsInfo>(limitsQuery(props.profile).queryKey)?.limits ?? info.limits;
      return call(
        api.PUT("/api/v1/profiles/{id}/limits", {
          params: { path: { id: props.profile } },
          body: held({ ...base, ...patch }),
        }),
      );
    },
    onSuccess: (answer, { part }) => {
      client.setQueryData(limitsQuery(props.profile).queryKey, answer);
      void client.invalidateQueries({ queryKey: ["limits", props.profile, "sees"] });
      void client.invalidateQueries({ queryKey: ["limits", props.profile, "check"] });
      setSaved(part);
      say(t("saved"));
    },
    onError: (error, { part }) => {
      // Back to what the server holds, not the refused change; later changes build on that.
      setDraft(null);
      setSaved(null);
      const field = error instanceof Failure ? Object.keys(error.fields)[0] : undefined;
      const at = { part: (field && partOf[field]) || (aboutFields(error) ? part : null), error };
      if (shown.current) setFailedAt(at);
      else {
        refusedAway.set(props.profile, { ...at, at: Date.now() });
        refusedHeard.forEach((heard) => heard(props.profile));
      }
    },
    onSettled: () => {
      waiting.current -= 1;
      // Nothing left to answer: show what the server holds, its last answer.
      if (waiting.current === 0) setDraft(null);
    },
  });
  const change = (part: Part, next: Limits) => {
    setDraft(next);
    setSaved(null);
    setFailedAt(null);
    waiting.current += 1;
    const patch = Object.fromEntries(
      (Object.keys(next) as (keyof Limits)[])
        .filter((key) => JSON.stringify(next[key]) !== JSON.stringify(limits[key]))
        .map((key) => [key, next[key]]),
    ) as Partial<Limits>;
    save.mutate({ patch, part });
  };
  const errorIn = (part: Part): string | undefined => {
    if (failedAt?.part !== part || !onThisTab(part)) return undefined;
    return refusal(failedAt.error).message;
  };
  const main = info.within?.name ?? null;
  const topAge = top ? ageOf(top.age, systems, now) : null;
  const ownAge = ageOf(limits.age, systems, now);
  const ids = (part: Part) => partId(props.profile, part);
  // A line of What … sees that led here: its section.
  useArrival();
  return (
    <div className="flex flex-col gap-6">
      {top && main && (
        <Ceiling
          top={top}
          main={main}
          name={name}
          systems={systems}
          now={now}
          libraries={props.libraries}
          mainEditing={!props.admin}
        />
      )}
      {failedAt && !onThisTab(failedAt.part) && <Problem error={refusal(failedAt.error)} />}
      {props.tab === "sees" ? (
        <>
          <LibrariesPart
            id={ids("libraries")}
            limits={limits}
            top={top}
            main={main}
            name={name}
            libraries={props.libraries}
            saved={saved === "libraries"}
            error={errorIn("libraries")}
            onChange={(next) => change("libraries", next)}
            onRefuse={(words) => say(words)}
          />
          <AgePart
            id={ids("age")}
            limits={limits}
            top={top}
            topAge={topAge}
            main={main}
            name={name}
            systems={systems}
            now={now}
            saved={saved === "age"}
            error={errorIn("age")}
            onChange={(next, words) => {
              change("age", next);
              if (words) say(words);
            }}
          />
          <LabelsPart
            id={ids("labels")}
            profile={props.profile}
            limits={limits}
            top={top}
            main={main}
            name={name}
            admin={props.admin}
            hasAge={ownAge !== null}
            available={props.labels}
            saved={saved === "labels"}
            error={errorIn("labels")}
            onChange={(next) => change("labels", next)}
          />
        </>
      ) : (
        <>
          <PlayingPart
            id={ids("playing")}
            limits={limits}
            top={top}
            main={main}
            saved={saved === "playing"}
            error={errorIn("playing")}
            onChange={(next) => change("playing", next)}
          />
          <DownloadsPart
            id={ids("downloads")}
            info={info}
            limits={limits}
            top={top}
            main={main}
            name={name}
            admin={props.admin}
            hasAge={ownAge !== null || topAge !== null}
            saved={saved === "downloads"}
            error={errorIn("downloads")}
            onChange={(next) => change("downloads", next)}
          />
          <LivePart
            id={ids("live")}
            limits={limits}
            top={top}
            main={main}
            name={name}
            saved={saved === "live"}
            error={errorIn("live")}
            onChange={(next, words) => {
              change("live", next);
              if (words) say(words);
            }}
          />
          {props.admin && (
            <RequestsPart
              id={ids("requests")}
              limits={limits}
              name={name}
              saved={saved === "requests"}
              error={errorIn("requests")}
              onChange={(next) => change("requests", next)}
            />
          )}
        </>
      )}
    </div>
  );
}

/**
 * Whether the profile may request titles (the Wanting limit): only an
 * administrator sets it, and only once a library takes requests, or while
 * it's on.
 */
function RequestsPart(props: {
  id: string;
  limits: Limits;
  name: string;
  saved: boolean;
  error?: string;
  onChange: (next: Limits) => void;
}) {
  const { t } = useTranslation("limits");
  const options = useRequestOptions();
  if (!requestsOffered(options, props.limits.wanting)) return null;
  return (
    <Section id={props.id} title={t("requests.title")} saved={props.saved}>
      <Switch
        label={t("requests.may")}
        checked={props.limits.wanting}
        hint={props.limits.wanting ? t("requests.on", { name: props.name }) : t("requests.off", { name: props.name })}
        onChange={(on) => props.onChange({ ...props.limits, wanting: on })}
      />
      <FieldProblem error={props.error} />
    </Section>
  );
}

/** A refusal, with its field's own words where it has them. */
function refusal(error: unknown): Error {
  const said = error instanceof Failure ? Object.values(error.fields)[0] : undefined;
  return said ? new Error(said) : asError(error);
}

/** "Priya's own limits are as far as Mila can go." */
function Ceiling(props: {
  top: Limits;
  main: string;
  name: string;
  systems: RatingSystem[];
  now: Month;
  libraries: Library[];
  mainEditing: boolean;
}) {
  const { t } = useTranslation(["limits", "common"]);
  const age = ageOf(props.top.age, props.systems, props.now);
  const parts = [
    props.top.libraries === null
      ? t("ceiling.everyLibrary")
      : t("ceiling.libraries", {
          libraries: props.libraries
            .filter((l) => props.top.libraries?.includes(l.id))
            .map((l) => l.name)
            .join(t("common:list.separator")),
        }),
  ];
  if (age !== null)
    parts.push(
      props.top.age?.how === "rating"
        ? t("ceiling.rating", { rating: props.top.age.rating })
        : t("ceiling.age", { age }),
    );
  return (
    <Notice
      tone="trouble"
      icon="lock"
      live={false}
      title={t("ceiling.title", { main: props.main, name: props.name })}
      className="max-w-[44rem]"
    >
      <p>
        {t("ceiling.theirs", { main: props.main, limits: parts.join(t("common:list.separator")) })}{" "}
        {t("ceiling.grayed")}
      </p>
      {/* A main profile's save narrows whatever an administrator set wider, not only what it touched. */}
      {props.mainEditing && <p className="text-sm text-muted">{t("ceiling.saving", { name: props.name })}</p>}
    </Notice>
  );
}

function LibrariesPart(props: {
  id: string;
  limits: Limits;
  top: Limits | null;
  main: string | null;
  name: string;
  libraries: Library[];
  saved: boolean;
  error?: string;
  onChange: (next: Limits) => void;
  onRefuse: (words: string) => void;
}) {
  const { t } = useTranslation(["limits", "common"]);
  const { limits, top } = props;
  const radio = useId();
  const allowed = (id: string) => !top?.libraries || top.libraries.includes(id);
  const every = limits.libraries === null;
  const choose = (all: boolean) => {
    if (all === every) return;
    props.onChange({
      ...limits,
      libraries: all ? null : props.libraries.filter((l) => allowed(l.id)).map((l) => l.id),
    });
  };
  const toggle = (id: string, on: boolean) => {
    // Only libraries the server still has: a deleted one's id keeps nothing.
    const known = props.libraries.map((l) => l.id);
    const now = new Set((limits.libraries ?? known).filter((l) => known.includes(l)));
    if (on) now.add(id);
    else now.delete(id);
    if (![...now].some(allowed)) {
      props.onRefuse(t("libraries.keepOne"));
      return;
    }
    props.onChange({ ...limits, libraries: [...now] });
  };
  return (
    <Section id={props.id} title={t("libraries.title")} saved={props.saved}>
      <fieldset className="flex flex-col gap-1">
        <legend className="sr-only">{t("libraries.legend", { name: props.name })}</legend>
        <Choice
          name={radio}
          checked={every}
          disabled={Boolean(top?.libraries)}
          label={t("libraries.every")}
          line={t("libraries.everyLine")}
          onChange={() => choose(true)}
        />
        <Choice name={radio} checked={!every} label={t("libraries.some")} onChange={() => choose(false)} />
        <ul className="ml-7 flex flex-col">
          {props.libraries.map((library) => {
            const ok = allowed(library.id);
            const on = every || (limits.libraries?.includes(library.id) ?? false);
            return (
              <li key={library.id}>
                <label
                  className={cx(
                    "flex min-h-11 items-start gap-3 py-1.5",
                    ok && !every ? "cursor-pointer" : "cursor-default",
                  )}
                >
                  <input
                    type="checkbox"
                    checked={on && ok}
                    disabled={!ok || every}
                    onChange={(event) => toggle(library.id, event.target.checked)}
                    className="mt-1 size-4 accent-primary"
                  />
                  <span className={cx("flex flex-col", !ok && "opacity-60")}>
                    <span className="text-md text-ink">{library.name}</span>
                    {library.works != null && (
                      <small className="text-sm text-muted">{worksIn(t, library.kind, library.works)}</small>
                    )}
                    {!ok && (
                      <small className="text-sm text-muted">{t("libraries.notMain", { main: props.main })}</small>
                    )}
                  </span>
                </label>
              </li>
            );
          })}
        </ul>
      </fieldset>
      <FieldProblem error={props.error} />
    </Section>
  );
}

function AgePart(props: {
  id: string;
  limits: Limits;
  top: Limits | null;
  topAge: number | null;
  main: string | null;
  name: string;
  systems: RatingSystem[];
  now: Month;
  saved: boolean;
  error?: string;
  onChange: (next: Limits, words?: string) => void;
}) {
  const { t } = useTranslation(["limits", "common"]);
  const { limits, systems, topAge, name, now } = props;
  const server = useServerCountry();
  const age = ageOf(limits.age, systems, now);
  // The country of a rating not picked yet, where none is within the age in force: that stays, and nothing is saved, until one is.
  const [unpicked, setUnpicked] = useState<string | null>(null);
  const picked: RatingPicked | null =
    unpicked !== null ? { country: unpicked, rating: "" } : limits.age?.how === "rating" ? limits.age : null;
  const how: AgeHow = picked ? "rating" : (limits.age?.how ?? "none");
  const most = topAge ?? AGE_AT_MOST;
  const set = (next: AgeLimit | null, words?: string) => props.onChange({ ...limits, age: next }, words);
  const rate = (next: RatingPicked) => {
    setUnpicked(next.rating ? null : next.country);
    // Back to the one saved, from a country with none picked: nothing to save.
    const back =
      limits.age?.how === "rating" && limits.age.country === next.country && limits.age.rating === next.rating;
    if (next.rating && !back) set({ how: "rating", ...next });
  };
  const choose = (next: AgeHow) => {
    if (next === how) return;
    setUnpicked(null);
    // Back from a rating never picked.
    if (next === limits.age?.how) return;
    const base = Math.min(age ?? topAge ?? 12, most);
    if (next === "none") return set(null);
    if (next === "age") return set({ how: "age", age: base });
    if (next === "rating") {
      const country = startingCountry(
        countriesWithin(systems, topAge),
        limits.age?.how === "rating" ? limits.age.country : null,
        server,
      );
      return rate(ratedAt(systems, country, base));
    }
    return set({ how: "birthday", ...birthdayFor(base, now) });
  };
  const above = props.main ? (n: number) => topAge !== null && n > topAge : () => false;
  return (
    <Section id={props.id} title={t("age.title")} saved={props.saved && unpicked === null}>
      <Segmented<AgeHow>
        legend={t("age.setBy")}
        value={how}
        onChange={choose}
        choices={[
          { value: "none", label: t("age.none"), disabled: topAge !== null },
          { value: "rating", label: t("age.rating") },
          { value: "age", label: t("age.age") },
          { value: "birthday", label: t("age.birthday") },
        ]}
      />
      {topAge !== null && !limits.age && (
        <p className="text-sm text-muted">{t("age.noneCapped", { main: props.main })}</p>
      )}
      {picked && (
        <RatingPick
          value={picked}
          age={age ?? most}
          systems={systems}
          most={topAge}
          main={props.main}
          onChange={rate}
        />
      )}
      {how === "age" && limits.age?.how === "age" && (
        <NumberStepper
          label={t("age.ageLabel")}
          value={limits.age.age}
          min={0}
          max={most}
          hint={props.main && topAge !== null ? t("age.atMostMain", { age: topAge, main: props.main }) : undefined}
          onChange={(n) => set({ how: "age", age: n })}
        />
      )}
      {how === "birthday" && limits.age?.how === "birthday" && (
        <BirthdayPick
          value={limits.age}
          name={name}
          above={above}
          main={props.main}
          now={now}
          onChange={(value, words) => set(value, words)}
        />
      )}
      {limits.age && (
        // None picked: the age alone, not the rating of the country left.
        <Held
          age={age}
          limit={unpicked !== null && age !== null ? { how: "age", age } : limits.age}
          name={name}
          systems={systems}
          now={now}
        />
      )}
      {limits.age && (
        <Switch
          label={t("age.unrated")}
          checked={limits.unrated && !(topAge !== null && props.top && !props.top.unrated)}
          disabled={Boolean(topAge !== null && props.top && !props.top.unrated)}
          hint={
            topAge !== null && props.top && !props.top.unrated
              ? t("lockedOff", { main: props.main })
              : limits.unrated
                ? t("age.unratedOn")
                : t("age.unratedOff")
          }
          onChange={(on) => props.onChange({ ...limits, unrated: on })}
        />
      )}
      <FieldProblem error={props.error} />
    </Section>
  );
}

function RatingPick(props: {
  value: RatingPicked;
  /** The age in force, whichever rating is chosen. */
  age: number;
  systems: RatingSystem[];
  most: number | null;
  main: string | null;
  onChange: (value: RatingPicked) => void;
}) {
  const { t } = useTranslation(["limits", "common"]);
  const within = countriesWithin(props.systems, props.most);
  // One a limit is already in stays, so the choice can say it.
  const offered = props.systems.filter((s) => within.includes(s) || s.country === props.value.country);
  const countries = offered.sort((a, b) => countryName(a.country).localeCompare(countryName(b.country)));
  const system = props.systems.find((s) => s.country === props.value.country);
  const change = useRatingChange(props.systems, props.value, props.age, props.most ?? AGE_AT_MOST);
  return (
    <>
      <p className="text-sm text-muted">{t("age.ratingMeans")}</p>
      <div className="flex flex-wrap gap-4">
        <Choose
          label={t("age.country")}
          value={props.value.country}
          choices={countries.map((s) => ({ value: s.country, label: countryName(s.country) }))}
          onChange={(country) => props.onChange(change.toCountry(country))}
        />
        <div className="flex min-w-[14rem] flex-1 flex-col gap-1.5">
          <RatingSelect
            system={system}
            value={props.value.rating}
            most={props.most}
            main={props.main}
            onChange={(rating) => props.onChange(change.toRating(rating))}
          />
        </div>
      </div>
    </>
  );
}

function RatingSelect(props: {
  system: RatingSystem | undefined;
  value: string;
  most: number | null;
  main: string | null;
  onChange: (rating: string) => void;
}) {
  const { t } = useTranslation(["limits", "common"]);
  const id = useId();
  const ratings = props.system?.ratings ?? [];
  // The table's own spelling of it, as the server matches them.
  const current = ratings.find((r) => sameRating(r.rating, props.value))?.rating;
  const known = current !== undefined;
  return (
    <>
      <label htmlFor={id} className="text-sm font-semibold text-ink-soft">
        {t("age.upTo")}
      </label>
      <select
        id={id}
        value={current ?? props.value}
        onChange={(event) => props.onChange(event.target.value)}
        className="block h-12 w-full rounded-sm border border-line-control bg-raised px-3 text-md text-ink"
      >
        {!known && <option value={props.value}>{props.value || t("age.choose")}</option>}
        {ratings.map((r) => {
          const past = props.most !== null && r.age > props.most;
          return (
            <option key={r.rating} value={r.rating} disabled={past}>
              {[ratingChoice(r), past && props.main ? t("age.aboveMain", { main: props.main }) : ""]
                .filter(Boolean)
                .join(" ")}
            </option>
          );
        })}
      </select>
    </>
  );
}

/** A birthday's month and year; `means` says what it does, where something must (a new invitation). */
export function BirthdayPick(props: {
  value: Extract<AgeLimit, { how: "birthday" }>;
  name: string;
  means?: string;
  above: (age: number) => boolean;
  main: string | null;
  now: Month;
  onChange: (value: AgeLimit, words?: string) => void;
}) {
  const { t } = useTranslation(["limits", "common"]);
  const { now } = props;
  const { month, year } = props.value;
  const ageAt = (m: number, y: number) => Math.max(0, now.year - y - (now.month < m ? 1 : 0));
  // This year back to the year a limit ends, and the one set if it's older.
  const years: number[] = [];
  for (let y = now.year; y >= now.year - AGE_AT_MOST; y--) years.push(y);
  if (year < now.year - AGE_AT_MOST && year >= BORN_SINCE) years.push(year);
  const months = Array.from({ length: 12 }, (_, i) => ({
    value: String(i + 1),
    label: date(Date.UTC(2000, i, 1), { month: "long", timeZone: "UTC" }),
  }));
  return (
    <>
      {props.means && <p className="text-sm text-muted">{props.means}</p>}
      <div className="flex flex-wrap gap-4">
        <Choose
          label={t("age.month")}
          value={String(month)}
          choices={months}
          onChange={(value) => {
            const m = Number(value);
            // A month that takes it past the main profile's: a year later keeps it within.
            let y = year;
            while (props.above(ageAt(m, y)) && y < now.year) y += 1;
            const held = y !== year && props.main !== null;
            // Not born yet: a month still to come this year means last year.
            if (m > now.month && y === now.year) y = now.year - 1;
            const words =
              y === year
                ? undefined
                : held && y > year
                  ? t("age.yearMoved", { year: y, main: props.main })
                  : t("age.yearMovedFuture", { year: y, month: months[m - 1]?.label ?? "" });
            props.onChange({ how: "birthday", month: m, year: y }, words);
          }}
        />
        <YearSelect
          years={years}
          value={year}
          disabledYear={(y) => props.above(ageAt(month, y)) || (y === now.year && month > now.month)}
          main={props.main}
          onChange={(y) => props.onChange({ how: "birthday", month, year: y })}
        />
      </div>
    </>
  );
}

function YearSelect(props: {
  years: number[];
  value: number;
  disabledYear: (y: number) => boolean;
  main: string | null;
  onChange: (y: number) => void;
}) {
  const { t } = useTranslation(["limits", "common"]);
  const id = useId();
  return (
    <div className="flex min-w-[10rem] flex-col gap-1.5">
      <label htmlFor={id} className="text-sm font-semibold text-ink-soft">
        {t("age.year")}
      </label>
      <select
        id={id}
        value={String(props.value)}
        onChange={(event) => props.onChange(Number(event.target.value))}
        className="block h-12 w-full rounded-sm border border-line-control bg-raised px-3 text-md text-ink"
      >
        {props.years.map((y) => {
          const off = props.disabledYear(y);
          return (
            <option key={y} value={y} disabled={off && y !== props.value}>
              {off && props.main ? t("age.yearAbove", { year: y, main: props.main }) : String(y)}
            </option>
          );
        })}
      </select>
    </div>
  );
}

/** The readout: "Kids is held to age 9. 10 on March 1, 2027, and the limit ends at 21." */
function Held(props: { age: number | null; limit: AgeLimit; name: string; systems: RatingSystem[]; now: Month }) {
  const { t } = useTranslation(["limits", "common"]);
  const { age, limit, name } = props;
  const server = useServerCountry();
  let more = "";
  if (limit.how === "birthday") {
    more = birthdayWords(limit.month, limit.year, props.now);
  } else if (limit.how === "rating") {
    more = t("age.heldRating", { rating: limit.rating });
  } else if (age !== null) {
    const country = startingCountry(props.systems, null, server);
    // None where the country's youngest is past it: the age says it alone, as What … sees does.
    const rating = ratingWithin(
      props.systems.find((s) => s.country === country),
      age,
    );
    if (rating) more = t("age.heldAbout", { rating, country: countryInWords(country) });
  }
  if (age === null) {
    return (
      <p className="flex items-center gap-3.5 rounded-md bg-tint-soft px-4 py-3 text-base">
        <span>{t("age.ended", { name, most: AGE_AT_MOST })}</span>
      </p>
    );
  }
  return (
    <p className="flex items-center gap-3.5 rounded-md bg-tint-soft px-4 py-3 text-base">
      <span
        aria-hidden="true"
        className="grid size-12 shrink-0 place-items-center rounded-full bg-raised font-display text-[26px] text-primary-strong tabular-nums shadow-xs"
      >
        {age}
      </span>
      <span>
        <strong className="font-semibold">{t("age.held", { name, age })}</strong> {more}
      </span>
    </p>
  );
}

function LabelsPart(props: {
  id: string;
  profile: string;
  limits: Limits;
  top: Limits | null;
  main: string | null;
  name: string;
  admin: boolean;
  hasAge: boolean;
  available: string[];
  saved: boolean;
  error?: string;
  onChange: (next: Limits) => void;
}) {
  const { limits } = props;
  return (
    <Labels
      headingId={props.id}
      scope={`limits:${props.profile}`}
      value={{ hidden: limits.hidden, shown: limits.shown, show: limits.show }}
      hasAge={props.hasAge}
      // An administrator may still take the profile's own copy of one off.
      locked={(props.top?.hidden ?? []).filter((label) => !props.admin || !hasLabel(limits.hidden, label))}
      lockedBy={props.main ?? undefined}
      subject={props.name}
      admin={props.admin}
      available={props.available}
      saved={props.saved}
      error={props.error}
      onChange={(next) => props.onChange({ ...limits, ...next })}
    />
  );
}

function PlayingPart(props: {
  id: string;
  limits: Limits;
  top: Limits | null;
  main: string | null;
  saved: boolean;
  error?: string;
  onChange: (next: Limits) => void;
}) {
  const { t } = useTranslation(["limits", "common"]);
  const { limits, top } = props;
  // An administrator may have set more than the main profile's: shown as it is.
  const most = Math.max(Math.min(STREAMS_AT_MOST, top?.streams ?? STREAMS_AT_MOST), limits.streams);
  const locked = (key: "away" | "conversion" | "subtitles") => Boolean(top && !top[key]);
  const flag = (key: "away" | "conversion" | "subtitles", label: string, line?: string) => (
    <Switch
      label={label}
      checked={limits[key] && !locked(key)}
      disabled={locked(key)}
      hint={locked(key) ? t("lockedOff", { main: props.main }) : line}
      onChange={(on) => props.onChange({ ...limits, [key]: on })}
    />
  );
  return (
    <Section id={props.id} title={t("playing.title")} saved={props.saved}>
      <NumberStepper
        label={t("playing.streams")}
        value={limits.streams}
        min={1}
        max={most}
        hint={top && props.main ? t("playing.streamsMain", { count: top.streams, main: props.main }) : undefined}
        onChange={(n) => props.onChange({ ...limits, streams: n })}
      />
      {flag("away", t("playing.away"))}
      {flag("conversion", t("playing.conversion"))}
      {limits.away && limits.conversion && !locked("away") && !locked("conversion") && (
        <div className="max-w-[22rem]">
          <Choose
            label={t("playing.quality")}
            value={limits.away_quality}
            choices={awayQualities
              .filter((q) => !top || q === limits.away_quality || qualityRank(q) <= qualityRank(top.away_quality))
              .map((q) => ({ value: q, label: t(`playing.qualities.${q}`) }))}
            onChange={(value) => props.onChange({ ...limits, away_quality: value as Limits["away_quality"] })}
          />
        </div>
      )}
      {flag("subtitles", t("playing.subtitles"), t("playing.subtitlesLine"))}
      <FieldProblem error={props.error} />
    </Section>
  );
}

/** "214 movies", "12 shows", "40 artists": a library's works, as its kind counts them. */
function worksIn(t: ReturnType<typeof useTranslation<"limits">>["t"], kind: string, n: number): string {
  const known = ["movies", "shows", "music", "audiobooks", "podcasts", "videos"].includes(kind);
  return t(known ? `libraries.works.${kind as "movies"}` : "libraries.works.other", { count: n, shown: count(n) });
}
