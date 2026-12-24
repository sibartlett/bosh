// Settings → Network → Places for addresses (DESIGN.md#places-for-addresses,
// specs/ops.md#places-for-addresses): the switch, off by default; the list,
// DB-IP's downloaded each month or a file on this server; and the list's
// state: downloading, working, couldn't download, out of date, or a file
// Bosh can't read.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState, type FormEvent, type ReactElement } from "react";
import type { TFunction } from "i18next";
import { Trans, useTranslation } from "react-i18next";
import { api, call } from "../api";
import { date, timeOfDay } from "../format";
import type { components } from "../schema";
import { Badge, Button, Field, Notice, Problem, Spinner, Switch, Segmented, useErrorFocus } from "../ui";
import { asError, Section, useSay } from "./common";

type Places = components["schemas"]["PlacesView"];
type List = components["schemas"]["PlacesListView"];

export const placesQuery = {
  queryKey: ["settings", "network", "places"],
  queryFn: () => call(api.GET("/api/v1/network/places")),
};

/** How often the state is asked while a download may be under way. */
const WATCH_MS = 1_000;
/** How often a download that waits its turn is looked at. */
const WAITING_MS = 10_000;
/** After Try now, how long the state is watched for the download to start. */
const TRIED_FOR_MS = 20_000;

/** A month as `2026-12`, as a date in it, in UTC. */
function monthDate(month: string): Date | null {
  const [y, m] = month.split("-").map(Number);
  return y && m ? new Date(Date.UTC(y, m - 1, 15)) : null;
}

function monthName(month: string): string {
  const at = monthDate(month);
  return at ? date(at, { month: "long", timeZone: "UTC" }) : month;
}

function monthYear(month: string): string {
  const at = monthDate(month);
  return at ? date(at, { month: "long", year: "numeric", timeZone: "UTC" }) : month;
}

/** The month after `month`, by name: when DB-IP's next list comes. */
function nextMonthName(month: string): string {
  const at = monthDate(month);
  if (!at) return month;
  at.setUTCMonth(at.getUTCMonth() + 1);
  return date(at, { month: "long", timeZone: "UTC" });
}

const megabytes = (bytes: number) => (bytes / 1_000_000).toFixed(1);

export function PlacesSection() {
  const { t } = useTranslation("settings");
  const client = useQueryClient();
  const say = useSay();
  const [saved, setSaved] = useState(false);
  const [triedAt, setTriedAt] = useState(0);
  const places = useQuery({
    ...placesQuery,
    refetchInterval: (query) => {
      const data = query.state.data;
      // Each second while bytes come in or just after Try now; while a
      // download only waits its turn (or the month's list isn't out), slower.
      if (data?.download || Date.now() - triedAt < TRIED_FOR_MS) return WATCH_MS;
      return data?.state === "downloading" ? WAITING_MS : false;
    },
  });
  const data = places.data;
  // "The country list is in", once, as a download ends with the list.
  const was = useRef(data?.state);
  useEffect(() => {
    if (was.current === "downloading" && data?.state === "ready") say(t("network.places.in"));
    was.current = data?.state;
  }, [data?.state, say, t]);
  const change = useMutation({
    mutationFn: (body: components["schemas"]["PlacesChange"]) => call(api.PATCH("/api/v1/network/places", { body })),
    onMutate: () => setSaved(false),
    onSuccess: (answer, body) => {
      // A download may start now: watched closely, as after Try now.
      if (answer.state === "downloading") setTriedAt(Date.now());
      client.setQueryData(placesQuery.queryKey, answer);
      setSaved(answer.state !== "unreadable");
      if (body.on === false) say(data?.source === "file" ? t("network.places.offFile") : t("network.places.off"));
      else if (body.file !== undefined && answer.state === "ready") say(t("network.places.fileSaved"));
      else if (body.on) say(t("network.places.on"));
    },
  });
  const tryNow = useMutation({
    mutationFn: () => call(api.POST("/api/v1/network/places/update")),
    onSuccess: (answer) => {
      client.setQueryData(placesQuery.queryKey, answer);
      setTriedAt(Date.now());
    },
  });
  return (
    <Section id="places" title={t("network.places.title")} badge={data && <StateBadge data={data} />} saved={saved}>
      <p className="text-base text-ink-soft">{t("network.places.line")}</p>
      {places.error && !data && <Problem error={places.error} retry={() => void places.refetch()} />}
      {data && (
        <>
          <Switch
            label={t("network.places.show")}
            checked={data.on}
            disabled={data.file_from_config || change.isPending}
            hint={data.on ? undefined : t("network.places.offHint")}
            onChange={(on) => change.mutate({ on })}
          />
          {!data.on && (
            <div>
              <Button
                kind="quiet"
                disabled={change.isPending}
                onClick={() => change.mutate({ on: true, source: "file" })}
              >
                {t("network.places.useFile")}
              </Button>
            </div>
          )}
          {data.on && (
            <>
              {!data.file_from_config && (
                <Segmented
                  legend={t("network.places.source")}
                  value={data.source === "file" ? "file" : "dbip"}
                  choices={[
                    { value: "dbip", label: t("network.places.dbip") },
                    { value: "file", label: t("network.places.file") },
                  ]}
                  onChange={(source) => change.mutate({ source })}
                />
              )}
              {data.source === "file" ? (
                <FileState
                  data={data}
                  busy={change.isPending}
                  // The file just asked for, not one that couldn't be read before.
                  unread={change.variables?.file !== undefined && change.data?.state === "unreadable" && change.data}
                  onUse={(file) => change.mutate({ file })}
                />
              ) : (
                <DbIpState data={data} trying={tryNow.isPending} onTry={() => tryNow.mutate()} />
              )}
            </>
          )}
          {change.error != null && <Problem error={asError(change.error)} />}
          {tryNow.error != null && <Problem error={asError(tryNow.error)} />}
        </>
      )}
    </Section>
  );
}

/** The state as a pill beside the heading: none while off, or with no file given. */
function StateBadge({ data }: { data: Places }) {
  const { t } = useTranslation("settings");
  switch (data.state) {
    case "downloading":
      return (
        <Badge className="gap-1.5">
          <Spinner className="size-3" />
          {t("network.places.pill.downloading")}
        </Badge>
      );
    case "ready":
      return <Badge tone="ok">{t("network.places.pill.ready")}</Badge>;
    case "stale":
      return <Badge tone="caution">{t("network.places.pill.stale")}</Badge>;
    case "failed":
      return <Badge tone="bad">{t("network.places.pill.failed")}</Badge>;
    case "unreadable":
      return <Badge tone="bad">{t("network.places.pill.unreadable")}</Badge>;
    default:
      return null;
  }
}

type Words = TFunction<"settings">;

const WHY = ["unreachable", "answer", "notAList", "tooLarge", "notSaved"] as const;

/** Why the last download failed, in words. */
function whyWords(t: Words, failure: string | null | undefined): string {
  const why = WHY.find((w) => w === failure) ?? "other";
  return t(`network.places.why.${why}`);
}

function DbIpState({ data, trying, onTry }: { data: Places; trying: boolean; onTry: () => void }) {
  const { t } = useTranslation("settings");
  if (data.state === "downloading") {
    const d = data.download;
    return (
      <div role="status" className="flex flex-col gap-2">
        <p className="text-base">
          <strong className="font-semibold">
            {d ? t("network.places.downloading", { month: monthName(d.month) }) : t("network.places.downloadingSoon")}
          </strong>{" "}
          {d && d.got > 0 && (
            <span className="whitespace-nowrap text-muted tabular-nums">
              {d.of
                ? t("network.places.got", { got: megabytes(d.got), of: megabytes(d.of) })
                : t("network.places.gotSoFar", { got: megabytes(d.got) })}
            </span>
          )}
        </p>
        {/* In a block: the app's bar grows along a row (browse.css), and in this column would have no height. */}
        <div>
          <progress
            className="block w-full"
            max={d?.of ?? 1}
            value={d?.of ? d.got : undefined}
            aria-label={t("network.places.bar")}
          />
        </div>
        <p className="text-sm text-muted">{t("network.places.untilIn")}</p>
      </div>
    );
  }
  const tryButton = (
    <Button kind="secondary" className="min-h-9" busy={trying && t("network.places.trying")} onClick={onTry}>
      {t("network.places.tryNow")}
    </Button>
  );
  if (data.state === "failed") {
    const next = data.next_try ? new Date(data.next_try) : null;
    const today = next && next.toDateString() === new Date().toDateString();
    const why = whyWords(t, data.failure);
    return (
      <Notice tone="problem" title={t("network.places.failedTitle")} action={tryButton}>
        <p>
          {!next
            ? t("network.places.failedMoreSoon", { why })
            : today
              ? t("network.places.failedMore", { why, time: timeOfDay(next) })
              : t("network.places.failedMoreDay", {
                  why,
                  day: date(next, { weekday: "long", hour: "numeric", minute: "2-digit" }),
                })}
        </p>
      </Notice>
    );
  }
  if (data.state === "stale" && data.list) {
    const month = data.list.month ? monthName(data.list.month) : "";
    const since = data.failing_since ? date(new Date(data.failing_since), { month: "short", day: "numeric" }) : null;
    return (
      <>
        <Notice
          tone="trouble"
          icon="alert"
          title={since ? t("network.places.staleTitle", { date: since }) : t("network.places.staleTitleNoDate")}
          action={tryButton}
        >
          <p>
            {data.failure
              ? t("network.places.staleMore", { why: whyWords(t, data.failure), month })
              : t("network.places.staleMoreNoWhy", { month })}
          </p>
        </Notice>
        <Facts list={data.list} updated={data.updated} />
        <Credit list={data.list} />
      </>
    );
  }
  if (data.state === "ready" && data.list) {
    return (
      <>
        <Facts
          list={data.list}
          updated={data.updated}
          next={data.list.month ? t("network.places.nextMonth", { month: nextMonthName(data.list.month) }) : null}
        />
        <Credit list={data.list} />
      </>
    );
  }
  return null;
}

/** The list as Facts names it: "DB-IP's free country list, December 2026". */
function listWords(t: Words, list: List): string {
  const month = list.month ? monthYear(list.month) : null;
  const name = list.name ?? "";
  if (list.maker === "dbip")
    return month ? t("network.places.lists.dbip", { month }) : t("network.places.lists.dbipNoMonth");
  if (list.maker === "geolite2")
    return month ? t("network.places.lists.geolite2", { month }) : t("network.places.lists.geolite2NoMonth");
  return month ? t("network.places.lists.other", { month, name }) : t("network.places.lists.otherNoMonth", { name });
}

function Facts(props: { list: List; updated?: string | null; next?: string | null; read?: boolean }) {
  const { t } = useTranslation("settings");
  const rows: [string, string][] = [[t("network.places.facts.list"), listWords(t, props.list)]];
  if (props.updated)
    rows.push([
      props.read ? t("network.places.facts.read") : t("network.places.facts.updated"),
      date(new Date(props.updated), { month: "short", day: "numeric", year: "numeric" }),
    ]);
  if (props.next) rows.push([t("network.places.facts.next"), props.next]);
  return (
    <dl className="grid border-t border-line text-base">
      {rows.map(([term, value]) => (
        <div
          key={term}
          className="grid gap-x-3 gap-y-0.5 border-b border-line py-2 wide:grid-cols-[7.5rem_minmax(0,1fr)]"
        >
          <dt className="text-sm text-muted">{term}</dt>
          <dd className="m-0">{value}</dd>
        </div>
      ))}
    </dl>
  );
}

/** The list's credit, with its license named: what each page that shows a place links to. */
function Credit({ list }: { list: List }) {
  const { t } = useTranslation("settings");
  const by = list.places_by;
  const words: ReactElement = by.link ? (
    <a href={by.link} target="_blank" rel="noopener noreferrer" className="tap-line underline underline-offset-2">
      {by.text}
    </a>
  ) : (
    <span>{by.text}</span>
  );
  const key = list.maker === "dbip" ? "dbip" : list.maker === "geolite2" ? "geolite2" : "other";
  return (
    <p className="text-sm text-muted">
      <Trans t={t} i18nKey={`network.places.credits.${key}`} components={{ by: words }} />
    </p>
  );
}

function FileState(props: { data: Places; busy: boolean; unread: Places | false; onUse: (file: string) => void }) {
  const { t } = useTranslation("settings");
  const { data } = props;
  const [typed, setTyped] = useState(data.file ?? "");
  const [empty, setEmpty] = useState(false);
  // A path saved elsewhere (another tab, the config file) replaces what's typed.
  const saved = useRef(data.file);
  useEffect(() => {
    if (saved.current !== data.file) setTyped(data.file ?? "");
    saved.current = data.file;
  }, [data.file]);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const file = typed.trim();
    setEmpty(!file);
    if (!file) return toError();
    if (!props.busy) props.onUse(file);
  };
  const [form, toError] = useErrorFocus({ error: props.unread, isPending: props.busy });
  const problem = data.state === "unreadable" && data.file === typed.trim() ? data.file_problem : null;
  const error = empty
    ? t("network.places.pathEmpty")
    : problem
      ? t(`network.places.problems.${problem as "notAList"}`)
      : undefined;
  return (
    <>
      <form ref={form} onSubmit={submit} noValidate className="flex flex-col items-start gap-3">
        <Field
          label={t("network.places.path")}
          value={typed}
          readOnly={data.file_from_config}
          autoComplete="off"
          spellCheck={false}
          autoCapitalize="none"
          className="w-full max-w-[36rem] [&_input]:font-mono [&_input]:read-only:border-transparent [&_input]:read-only:bg-well"
          error={error}
          hint={
            data.file_from_config
              ? t("network.places.pathFromConfig")
              : error
                ? undefined
                : t("network.places.pathHint")
          }
          onChange={(event) => setTyped(event.target.value)}
        />
        {!data.file_from_config && (
          <Button type="submit" kind="secondary" busy={props.busy && t("network.places.reading")}>
            {t("network.places.useThisFile")}
          </Button>
        )}
      </form>
      {data.list && data.state !== "unreadable" && (
        <>
          <Facts list={data.list} updated={data.updated} read />
          <Credit list={data.list} />
        </>
      )}
    </>
  );
}
