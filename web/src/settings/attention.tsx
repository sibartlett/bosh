import { problemsQuery } from "./tasks";
export { problemsQuery };
// What in the libraries needs an administrator (specs/scanning.md#needs-a-match,
// #errors; DESIGN.md#the-candidate-list): Settings → Libraries' tabs, the
// works Bosh couldn't match with confidence, each with what was read from
// its path and its best candidates, and the files it couldn't read, with
// the reason. Under the works waiting, the close calls: works matched
// without a clear lead, quiet, for a look.
import { useInfiniteQuery, useMutation, useQueryClient } from "@tanstack/react-query";
import { useId, useRef, useState, type FormEvent, type ReactNode } from "react";
import { Trans, useTranslation } from "react-i18next";
import { Link, NavLink } from "react-router";
import { api, call } from "../api";
import { useFocusNearby } from "../focusNearby";
import { count, when } from "../format";
import { t as translate } from "../i18n";
import type { components } from "../schema";
import { needsMatchKey } from "../waiting";
import {
  Badge,
  Button,
  buttonClass,
  cx,
  EmptyState,
  Field,
  Icon,
  LoadMore,
  Notice,
  pagesItems,
  Problem,
  Skeleton,
} from "../ui";
import { aboutFields, AreaHead, asError, Choose, fieldError, useSay } from "./common";
import { awaitedKey, pagedQuery } from "../queries";

type Waiting = components["schemas"]["WaitingInfo"];
type Candidate = components["schemas"]["CandidateInfo"];
type Reason = components["schemas"]["ReasonInfo"];
type ProblemFile = components["schemas"]["ProblemInfo"];
type CloseCall = components["schemas"]["CloseCallInfo"];

/** A page's `after`: none for the first (specs/api.md#listings). */
const after = (pageParam: string) => (pageParam ? { after: pageParam } : {});

/** The works waiting, newest first, a page at a time; the first page's `total` counts them all. */
export const needsMatchPagesQuery = pagedQuery([...needsMatchKey, "pages"], (from) =>
  call(api.GET("/api/v1/libraries/needs-match", { params: { query: after(from) } })),
);

/**
 * The close calls (specs/scanning.md#needs-a-match): works matched
 * without a clear lead, listed under Needs a match for an administrator to
 * check, a page at a time. They aren't waiting: they play as matched, and
 * the tab's count leaves them out.
 */
export const closeCallsQuery = pagedQuery(["settings", "close-calls"], (from) =>
  call(api.GET("/api/v1/libraries/close-calls", { params: { query: after(from) } })),
);

const back = () => ({ to: "/settings/libraries", label: translate("settings:libraries.back") });

/** How often Files with problems is asked for again while one is tried again, and how many times at most. */
const retryEvery = 3000;
const retriesAtMost = 60;

/** Settings → Libraries' three parts, with what waits in each. */
export function LibraryTabs() {
  const { t } = useTranslation("settings");
  const waiting = useInfiniteQuery(needsMatchPagesQuery);
  const problems = useInfiniteQuery(problemsQuery);
  const problemsTotal = problems.data?.pages[0]?.total;
  const tabs: { to: string; label: string; count?: number; said?: (n: string) => string }[] = [
    { to: "/settings/libraries", label: t("libraries.back") },
    {
      to: "/settings/libraries/match",
      label: t("attention.needsMatch"),
      count: waiting.data?.pages[0]?.total,
      said: (n) => t("attention.waitingCount", { shown: n }),
    },
    {
      to: "/settings/libraries/problems",
      label: t("attention.problems"),
      count: problemsTotal,
      said: (n) => t("libraries.files", { count: problemsTotal ?? 0, shown: n }),
    },
  ];
  return (
    <nav aria-label={t("attention.sections")} className="tabs flex flex-wrap gap-1 border-b border-line">
      {tabs.map((tab) => (
        <NavLink
          key={tab.to}
          to={tab.to}
          end
          className={({ isActive }) =>
            cx(
              "-mb-px inline-flex min-h-11 items-center gap-2 border-b-2 px-3 text-md no-underline",
              isActive
                ? "border-primary font-semibold text-primary-strong"
                : "border-transparent text-ink-soft hover:text-ink",
            )
          }
        >
          {tab.label}
          {tab.count ? (
            <Badge tone="count">
              <span aria-hidden="true">{count(tab.count)}</span>
              <span className="sr-only">
                {t("attention.countSaid", { said: tab.said?.(count(tab.count)) ?? count(tab.count) })}
              </span>
            </Badge>
          ) : null}
        </NavLink>
      ))}
    </nav>
  );
}

/** Why a candidate scored as it did, in words; none for a reason this client doesn't know. */
export function reasonText(reason: Reason, year?: number | null): string | null {
  switch (reason.kind) {
    case "title_same":
      return translate("settings:attention.reasons.titleSame");
    case "title_partly":
      return translate("settings:attention.reasons.titlePartly");
    case "title_different":
      return translate("settings:attention.reasons.titleDifferent");
    case "year_same":
      return year != null
        ? translate("settings:attention.reasons.yearSameIs", { year })
        : translate("settings:attention.reasons.yearSame");
    case "year_one_off":
      return translate("settings:attention.reasons.yearOneOff");
    case "year_off":
      return reason.years_off != null
        ? translate("settings:attention.reasons.yearsOff", { years: count(reason.years_off) })
        : translate("settings:attention.reasons.yearOff");
    case "year_unknown":
      return translate("settings:attention.reasons.yearUnknown");
    case "entered":
      return translate("settings:attention.reasons.entered");
    default:
      return null;
  }
}

/** What parts a whole path: a backslash in one of Windows' (`D:\`, `\\nas` or `//nas`); elsewhere it's part of a name. */
const parter = (path: string) => (/^\/(?!\/)/.test(path) ? "/" : "\\");

/** The folder a whole path is in, and its file's name. */
function split(path: string): [string, string] {
  const at = path.lastIndexOf(parter(path)) + 1;
  return [path.slice(0, at), path.slice(at)];
}

/** A folder's last two parts, as a line names it. */
function folderName(path: string): string {
  const by = parter(path);
  const parts = split(path)[0].split(by).filter(Boolean);
  return parts.slice(-2).join(by) || by;
}

/** The icon of a movie or a show. */
const kindOf = (of: { kind: string }) => (of.kind === "show" ? "tv" : "movie");

/** The candidate list (DESIGN.md#the-candidate-list), best first. */
export function CandidateList(props: {
  candidates: Candidate[];
  busy?: string | null;
  onChoose: (candidate: Candidate) => void;
}) {
  const { t } = useTranslation("settings");
  if (props.candidates.length === 0) {
    return <p className="text-base text-ink-soft">{t("attention.noCandidates")}</p>;
  }
  return (
    <ol aria-label={t("attention.candidates")} className="flex flex-col gap-2">
      {props.candidates.map((candidate, n) => {
        const label = titled(candidate);
        const reasons = candidate.reasons.flatMap((reason) => {
          const text = reasonText(reason, candidate.year);
          return text ? [{ good: reason.good, text }] : [];
        });
        return (
          <li
            key={`${candidate.provider}-${candidate.id}`}
            className="flex flex-wrap items-start gap-4 rounded-md border border-line bg-raised p-3"
          >
            <span className="grid aspect-[2/3] w-16 shrink-0 place-items-center overflow-hidden rounded-sm bg-tint-soft text-primary-soft">
              {candidate.poster ? (
                <img src={candidate.poster} alt="" loading="lazy" className="size-full object-cover" />
              ) : (
                <Icon name={kindOf(candidate)} className="size-6" />
              )}
            </span>
            <div className="flex min-w-0 flex-1 flex-col gap-1.5">
              <h3 className="text-md font-semibold">
                <bdi>{candidate.title}</bdi>
                {candidate.year != null && <span className="ml-2 font-normal text-muted">{candidate.year}</span>}
              </h3>
              <p className="text-sm text-muted">{candidateLine(candidate)}</p>
              <p className="flex flex-wrap items-center gap-2 text-sm text-ink-soft">
                <span aria-hidden="true" className="block h-1.5 w-24 overflow-hidden rounded-full bg-well">
                  <span
                    className="block h-full rounded-full bg-primary-soft"
                    style={{ width: `${candidate.score}%` }}
                  />
                </span>
                <span>
                  {t("attention.score", { score: candidate.score })}
                  <span className="sr-only">{` ${t("attention.outOf")}`}</span>
                </span>
                {n === 0 && <Badge tone="state">{t("attention.best")}</Badge>}
              </p>
              {reasons.length > 0 && (
                <ul
                  aria-label={t("attention.why", { score: candidate.score })}
                  className="flex flex-col gap-0.5 text-sm"
                >
                  {reasons.map((reason) => (
                    <li
                      key={reason.text}
                      className={cx("flex items-center gap-1.5", reason.good ? "text-ink" : "text-muted")}
                    >
                      <Icon
                        name={reason.good ? "check" : "minus"}
                        className={cx("size-4", reason.good && "text-primary-strong")}
                      />
                      <span className="sr-only">{`${reason.good ? t("attention.for") : t("attention.against")} `}</span>
                      {reason.text}
                    </li>
                  ))}
                </ul>
              )}
            </div>
            <Button
              kind="secondary"
              className="self-center"
              aria-label={t("attention.chooseNamed", { name: label })}
              busy={props.busy === candidate.id && t("attention.choosing")}
              disabled={Boolean(props.busy) && props.busy !== candidate.id}
              onClick={() => props.onChoose(candidate)}
            >
              {t("attention.choose")}
            </Button>
          </li>
        );
      })}
    </ol>
  );
}

/** What a candidate is, and its id: "Movie · TMDB 949". */
function candidateLine(candidate: Candidate): string {
  return translate(
    candidate.kind === "show" ? "settings:attention.candidateLineShow" : "settings:attention.candidateLine",
    {
      provider: candidate.provider === "tmdb" ? translate("settings:attention.tmdb") : candidate.provider,
      id: candidate.id,
    },
  );
}

/** A candidate's name, with its year where it has one: "Heat (1995)". */
function titled(candidate: { title: string; year?: number | null }): string {
  return candidate.year != null
    ? translate("settings:attention.titled", { title: candidate.title, year: candidate.year })
    : candidate.title;
}

/** A choice made, said where the work was. */
type Done = { item: Waiting; at: number; text: ReactNode; words: string };

/** Needs a match: the works waiting, newest first. */
export function NeedsMatchPage() {
  const { t } = useTranslation("settings");
  const list = useInfiniteQuery(needsMatchPagesQuery);
  const [done, setDone] = useState<Record<string, Done>>({});
  // What was chosen stays where it was, said, after the list is read again.
  const items = pagesItems(list.data, (item) => item.id);
  for (const choice of Object.values(done).sort((a, b) => a.at - b.at)) {
    if (!items.some((item) => item.id === choice.item.id))
      items.splice(Math.min(choice.at, items.length), 0, choice.item);
  }
  return (
    <div className="flex flex-col gap-section" aria-busy={list.isPending || undefined}>
      <AreaHead
        area="libraries"
        guide="match"
        title={t("attention.needsMatch")}
        back={back()}
        line={t("attention.needsMatchLine")}
      />
      <LibraryTabs />
      {list.error && !list.isFetchNextPageError && <Problem error={list.error} retry={() => void list.refetch()} />}
      {list.isPending && <Skeleton className="h-64 w-full max-w-[52rem]" />}
      {list.data && items.length === 0 && (
        <EmptyState icon="check" title={t("attention.nothing")}>
          {t("attention.nothingMore")}
        </EmptyState>
      )}
      {items.length > 0 && (
        <ol aria-label={t("attention.waitingList")} className="flex max-w-[52rem] flex-col gap-stack">
          {items.map((item, n) => (
            <WaitingItem
              key={item.id}
              item={item}
              done={done[item.id]}
              onDone={(text, words) => setDone((was) => ({ ...was, [item.id]: { item, at: n, text, words } }))}
            />
          ))}
        </ol>
      )}
      <LoadMore list={list} className="max-w-[52rem] text-center" />
      <CloseCalls />
    </div>
  );
}

/** What settled a close call, in words: what the server says, drawn. Taken by its title alone, how far off its year is first. */
export function settledText(item: CloseCall): string {
  const how = settledHow(item);
  const off = item.chosen.years_off;
  if (off == null || off < 2) return how;
  const fileYear = item.parsed?.year;
  const gap =
    fileYear != null && item.chosen.year != null && Math.abs(fileYear - item.chosen.year) === off
      ? translate("settings:attention.close.yearGap", { file: String(fileYear), year: String(item.chosen.year) })
      : translate("settings:attention.close.yearsOff", { count: off, shown: count(off) });
  return `${gap} ${how}`;
}

function settledHow(item: CloseCall): string {
  const { chosen, runners_up: others } = item;
  // Taken by its title alone, every year two or more off scores the same: those as far off as it went on.
  // One the runtime ruled out never got as far as the votes.
  const alike = others.filter(
    (other) =>
      other.score === chosen.score && (other.years_off ?? 0) === (chosen.years_off ?? 0) && other.ruled_out !== true,
  );
  const shown = count(alike.length);
  switch (item.settled) {
    case "score":
      return translate("settings:attention.close.settled.score", { score: chosen.score, next: others[0]?.score ?? 0 });
    case "title":
      return translate("settings:attention.close.settled.title");
    case "year":
      return translate("settings:attention.close.settled.year");
    case "runtime":
      return chosen.runtime != null
        ? translate("settings:attention.close.settled.runtimeIs", { minutes: chosen.runtime })
        : translate("settings:attention.close.settled.runtime");
    case "votes": {
      const next = Math.max(0, ...alike.map((other) => other.votes ?? 0));
      return chosen.votes != null
        ? translate("settings:attention.close.settled.votesAre", {
            votes: count(chosen.votes),
            next: count(next),
            count: chosen.votes,
          })
        : translate("settings:attention.close.settled.votes");
    }
    case "popularity":
      return translate("settings:attention.close.settled.popularity", { count: alike.length, shown });
    case "order":
      return translate("settings:attention.close.settled.order", { count: alike.length, shown });
    default:
      return translate("settings:attention.close.settled.other");
  }
}

/** A candidate as a close call names it: its title, year and id, since namesakes share the rest. */
function namedWithId(candidate: Candidate): string {
  return translate("settings:attention.close.runnerUp", {
    name: titled(candidate),
    provider: candidate.provider === "tmdb" ? translate("settings:attention.tmdb") : candidate.provider,
    id: candidate.id,
  });
}

/** The close calls: matched, and worth a look. Quiet, and not counted in the tab. */
function CloseCalls() {
  const { t } = useTranslation("settings");
  const list = useInfiniteQuery(closeCallsQuery);
  const heading = useId();
  // Settled here, it stays where it was, said, after the list is read again.
  const [settled, setSettled] = useState<Record<string, { item: CloseCall; at: number; settled: Settled }>>({});
  const items = pagesItems(list.data, (item) => item.call);
  for (const kept of Object.values(settled).sort((a, b) => a.at - b.at)) {
    if (!items.some((item) => item.call === kept.item.call))
      items.splice(Math.min(kept.at, items.length), 0, kept.item);
  }
  if (list.isPending) return null;
  if (list.error && !list.isFetchNextPageError) return <Problem error={list.error} retry={() => void list.refetch()} />;
  if (items.length === 0) return null;
  const total = list.data?.pages[0]?.total ?? items.length;
  return (
    <section aria-labelledby={heading} className="flex max-w-[52rem] flex-col gap-stack">
      <div className="flex flex-col gap-1">
        <h2 id={heading} className="flex flex-wrap items-baseline gap-2 font-display text-subheading">
          {t("attention.close.title")}
          <span className="font-sans text-md text-muted">{count(total)}</span>
        </h2>
        <p className="max-w-[40rem] text-base text-pretty text-ink-soft">{t("attention.close.line")}</p>
      </div>
      <ul aria-labelledby={heading} className="flex flex-col divide-y divide-line rounded-lg border border-line">
        {items.map((item, n) => (
          <CloseCallRow
            key={item.call}
            item={item}
            settled={settled[item.call]?.settled}
            onSettled={(how) => setSettled((was) => ({ ...was, [item.call]: { item, at: n, settled: how } }))}
          />
        ))}
      </ul>
      <LoadMore list={list} className="text-center" />
    </section>
  );
}

/** What tells a runner-up apart, by what settled the close call: its votes or runtime. */
function runnerUpFact(item: CloseCall, candidate: Candidate): string | null {
  // Its runtime set it apart, whatever settled the rest.
  if ((item.settled === "runtime" || candidate.ruled_out === true) && candidate.runtime != null) {
    return translate("settings:attention.close.runtime", { minutes: candidate.runtime });
  }
  if (
    (item.settled === "votes" || item.settled === "popularity" || item.settled === "order") &&
    candidate.votes != null
  ) {
    return translate("settings:attention.close.votes", { count: candidate.votes, shown: count(candidate.votes) });
  }
  return null;
}

/** How a close call ended on this page: kept, or matched to another candidate. */
type Settled = { kind: "kept" } | { kind: "chosen"; name: string };

function CloseCallRow(props: { item: CloseCall; settled?: Settled; onSettled: (settled: Settled) => void }) {
  const { t } = useTranslation("settings");
  const { item } = props;
  const client = useQueryClient();
  const say = useSay();
  const name = titled(item);
  const done = () => void client.invalidateQueries({ queryKey: closeCallsQuery.queryKey });
  const ok = useMutation({
    mutationKey: awaitedKey(),
    mutationFn: () =>
      call(api.POST("/api/v1/libraries/close-calls/{call}/right", { params: { path: { call: item.call } } })),
    onSuccess: () => {
      props.onSettled({ kind: "kept" });
      say(t("attention.close.keptSaid", { name }));
      done();
    },
  });
  // A match chosen by hand for the copy the close call matched alone: it settles the close call too.
  const choose = useMutation({
    mutationKey: awaitedKey(),
    mutationFn: (candidate: Candidate) =>
      call(
        api.POST("/api/v1/libraries/close-calls/{call}/match", {
          params: { path: { call: item.call } },
          body: { provider: candidate.provider, id: candidate.id },
        }),
      ),
    onSuccess: (_, candidate) => {
      const chosen = namedWithId(candidate);
      props.onSettled({ kind: "chosen", name: chosen });
      say(t("attention.close.chosenSaid", { name: chosen }));
      done();
    },
  });
  const busy = ok.isPending || choose.isPending;
  const [folder, file] = item.path ? split(item.path) : ["", ""];
  const chosenFact = runnerUpFact(item, item.chosen);
  return (
    <li aria-label={name} className="flex flex-wrap items-start gap-x-4 gap-y-3 p-3">
      <span className="grid aspect-[2/3] w-10 shrink-0 place-items-center overflow-hidden rounded-sm bg-tint-soft text-primary-soft">
        {item.chosen.poster ? (
          <img src={item.chosen.poster} alt="" loading="lazy" className="size-full object-cover" />
        ) : (
          <Icon name={kindOf(item.chosen)} className="size-5" />
        )}
      </span>
      <div className="flex min-w-0 flex-1 basis-64 flex-col gap-1">
        <h3 className="text-md font-semibold">
          <bdi>{item.title}</bdi>
          {item.year != null && <span className="ml-2 font-normal text-muted">{item.year}</span>}
          <span className="ml-2 text-sm font-normal text-muted">{candidateLine(item.chosen)}</span>
        </h3>
        <p className="text-sm text-pretty text-ink">{settledText(item)}</p>
        {item.path && (
          <p className="font-mono text-xs break-all text-muted">
            {folder}
            <span className="text-ink-soft">{file}</span>
          </p>
        )}
        {props.settled ? (
          <p className="mt-1 flex items-center gap-1.5 text-sm text-ink-soft">
            <Icon name="check" className="size-4 text-primary-strong" />
            {props.settled.kind === "kept"
              ? t("attention.close.kept")
              : t("attention.close.chosen", { name: props.settled.name })}
          </p>
        ) : (
          item.runners_up.length > 0 && (
            <ul
              aria-label={t("attention.close.others", { name })}
              className="mt-1 flex flex-col gap-0.5 text-sm text-ink-soft"
            >
              {item.runners_up.map((other) => {
                const fact = runnerUpFact(item, other);
                const otherName = namedWithId(other);
                return (
                  <li key={`${other.provider}-${other.id}`} className="flex flex-wrap items-center gap-x-2">
                    <span className="text-muted">{t("attention.close.over")}</span>
                    <bdi>{otherName}</bdi>
                    {fact && <span className="text-muted">{`· ${fact}`}</span>}
                    <Button
                      kind="quiet"
                      className="min-h-9 text-primary-strong"
                      aria-label={t("attention.close.chooseNamed", { name: otherName })}
                      busy={choose.isPending && choose.variables?.id === other.id && t("attention.choosing")}
                      disabled={busy}
                      onClick={() => choose.mutate(other)}
                    >
                      {t("attention.close.choose")}
                    </Button>
                  </li>
                );
              })}
              {chosenFact && <li className="sr-only">{t("attention.close.chosenFact", { fact: chosenFact })}</li>}
            </ul>
          )
        )}
        {ok.error && <Problem error={asError(ok.error)} />}
        {choose.error && <Problem error={asError(choose.error)} />}
      </div>
      {!props.settled && (
        <div className="flex shrink-0 items-center gap-1 self-center">
          <Link
            to={`/works/${item.id}`}
            className={buttonClass("secondary")}
            aria-label={t("attention.close.openNamed", { name })}
          >
            <Icon name="right" className="size-5" />
            {t("attention.close.open")}
          </Link>
          <Button
            kind="quiet"
            icon="check"
            aria-label={t("attention.close.rightNamed", { name })}
            busy={ok.isPending && t("attention.close.keeping")}
            disabled={choose.isPending}
            onClick={() => ok.mutate()}
          >
            {t("attention.close.right")}
          </Button>
        </div>
      )}
    </li>
  );
}

/** What a work waiting says of its look-up: when it was, or what the next one waits for. */
function waitingLine(item: Waiting) {
  if (new Date(item.tried).getTime() > 0) return "attention.itemLine";
  return item.waiting_for === "provider" ? "attention.itemLineProvider" : "attention.itemLineAgain";
}

function WaitingItem(props: { item: Waiting; done?: Done; onDone: (text: ReactNode, words: string) => void }) {
  const { t } = useTranslation("settings");
  const { item, done } = props;
  const client = useQueryClient();
  const say = useSay();
  const [alike, setAlike] = useState(true);
  const [candidates, setCandidates] = useState<Candidate[] | null>(null);
  const shown = candidates ?? item.candidates;
  const heading = useId();
  const [folder, file] = split(item.path);
  const work = { work: item.id };
  const finish = (text: ReactNode, words: string) => {
    props.onDone(text, words);
    say(words);
    // The works named alike went with it; the tabs' counts change too.
    void client.invalidateQueries({ queryKey: needsMatchKey });
  };
  const choose = useMutation({
    mutationKey: awaitedKey(),
    mutationFn: (candidate: Candidate) =>
      call(
        api.POST("/api/v1/works/{id}/match", {
          params: { path: { id: item.id } },
          body: { provider: candidate.provider, id: candidate.id, alike: item.alike > 0 && alike },
        }),
      ),
    onSuccess: (answer, candidate) => {
      const name = titled(candidate);
      const alike = { count: answer.alike, shown: count(answer.alike) };
      finish(
        <Trans
          t={t}
          i18nKey={answer.alike > 0 ? "attention.matchedAlike" : "attention.matched"}
          count={answer.alike}
          values={alike}
          components={{ name: <strong>{name}</strong> }}
        />,
        answer.alike > 0 ? t("attention.matchedAlikeSaid", { ...alike, name }) : t("attention.matchedSaid", { name }),
      );
    },
  });
  const own = useMutation({
    mutationKey: awaitedKey(),
    mutationFn: () => call(api.POST("/api/v1/libraries/needs-match/{work}/own", { params: { path: work } })),
    onSuccess: () =>
      finish(
        <Trans t={t} i18nKey="attention.own" components={{ name: <strong>{item.title}</strong> }} />,
        t("attention.ownSaid", { name: item.title }),
      ),
  });
  const found = (answer: { items: Candidate[] }) => {
    setCandidates(answer.items);
    say(
      answer.items.length === 0
        ? t("attention.nothingFound")
        : t("attention.found", { count: answer.items.length, shown: count(answer.items.length) }),
    );
  };
  const parsed: [string, string][] = [
    [t("attention.parsed.title"), item.parsed.title],
    ...(item.parsed.year != null ? [[t("attention.parsed.year"), String(item.parsed.year)] as [string, string]] : []),
    ...(item.parsed.edition ? [[t("attention.parsed.edition"), item.parsed.edition] as [string, string]] : []),
    ...(item.parsed.part != null ? [[t("attention.parsed.part"), String(item.parsed.part)] as [string, string]] : []),
    ...(item.parsed.tmdb_id != null
      ? [[t("attention.parsed.tmdb"), String(item.parsed.tmdb_id)] as [string, string]]
      : []),
    ...(item.parsed.imdb_id ? [[t("attention.parsed.imdb"), item.parsed.imdb_id] as [string, string]] : []),
    ...(item.parsed.tvdb_id != null
      ? [[t("attention.parsed.tvdb"), String(item.parsed.tvdb_id)] as [string, string]]
      : []),
  ];

  return (
    <li aria-labelledby={heading} className="flex flex-col gap-4 rounded-lg border border-line bg-raised p-4">
      <div className="flex flex-col gap-1.5">
        <h2 id={heading} className="flex flex-wrap items-center gap-2 font-display text-subheading">
          <Icon name={kindOf(item)} className="size-5 text-muted" />
          <bdi>{item.title}</bdi>
          {item.year != null && <span className="font-sans text-md text-muted">{item.year}</span>}
        </h2>
        <p className="font-mono text-sm break-all">
          <span className="text-muted">{folder}</span>
          {file}
        </p>
        <p aria-label={t("attention.parsed.label")} className="flex flex-wrap gap-x-4 gap-y-1 text-sm">
          {parsed.map(([key, value]) => (
            <span key={key}>
              <span className="text-muted">{key}</span> {value}
            </span>
          ))}
        </p>
        <p className="text-sm text-ink-soft">
          {t(waitingLine(item), {
            library: item.library.name,
            files: t("libraries.files", { count: item.files, shown: count(item.files) }),
            when: when(item.tried),
            title: item.title,
          })}
        </p>
      </div>
      {done ? (
        <Notice tone="good" title={done.text} live={false} />
      ) : (
        <>
          {item.alike > 0 && (
            <label className="flex min-h-11 items-center gap-2 text-base">
              <input
                type="checkbox"
                className="size-5 accent-primary"
                checked={alike}
                onChange={(event) => setAlike(event.target.checked)}
              />
              {t("attention.alsoMatch", { count: item.alike, shown: count(item.alike), folder: folderName(item.path) })}
            </label>
          )}
          <CandidateList
            candidates={shown}
            busy={choose.isPending ? (choose.variables?.id ?? null) : null}
            onChoose={(candidate) => choose.mutate(candidate)}
          />
          {choose.error && <Problem error={asError(choose.error)} />}
          <OtherWays item={item} onFound={found} own={own} />
        </>
      )}
    </li>
  );
}

/** Searching again, entering an id, and marking it as the owner's own. */
function OtherWays(props: {
  item: Waiting;
  onFound: (answer: { items: Candidate[] }) => void;
  own: { mutate: () => void; isPending: boolean; error: unknown };
}) {
  const { t } = useTranslation("settings");
  const { item } = props;
  const id = useId();
  // A show's candidates are shows, and TVDB knows them by id too.
  const show = item.kind === "show";
  const where = { library: item.library.id, ...(show ? { kind: "show" } : {}) };
  const [title, setTitle] = useState(item.parsed.title);
  const [year, setYear] = useState(item.parsed.year != null ? String(item.parsed.year) : "");
  const [provider, setProvider] = useState("tmdb");
  const [entered, setEntered] = useState("");
  const [yearWrong, setYearWrong] = useState(false);
  const [titleEmpty, setTitleEmpty] = useState(false);
  // The same search and look-up as a work page's Fix the match.
  const search = useMutation({
    mutationFn: (query: { title: string; year?: number }) =>
      call(api.GET("/api/v1/metadata/candidates", { params: { query: { ...query, ...where } } })),
    onSuccess: props.onFound,
  });
  const lookUp = useMutation({
    mutationFn: (query: { provider: string; id: string }) =>
      call(api.GET("/api/v1/metadata/candidates", { params: { query: { ...query, ...where } } })),
    onSuccess: props.onFound,
  });
  const searchAgain = (event: FormEvent) => {
    event.preventDefault();
    const typed = year.trim();
    const number = typed ? Number(typed) : undefined;
    const wrong = number !== undefined && !Number.isInteger(number);
    setYearWrong(wrong);
    setTitleEmpty(!title.trim());
    if (!title.trim() || wrong || search.isPending) return;
    search.mutate({ title: title.trim(), ...(number !== undefined ? { year: number } : {}) });
  };
  const look = (event: FormEvent) => {
    event.preventDefault();
    if (!entered.trim() || lookUp.isPending) return;
    lookUp.mutate({ provider, id: entered.trim() });
  };
  return (
    <details open={item.candidates.length === 0 || undefined} className="group rounded-md bg-sunken">
      <summary className="flex min-h-11 cursor-pointer list-none items-center gap-2 px-3 text-base font-semibold text-ink-soft hover:text-ink">
        <Icon name="down" className="size-5 transition-transform group-open:rotate-180" />
        {t("attention.other.summary")}
      </summary>
      <div className="flex flex-col gap-5 px-3 pt-2 pb-4">
        <form onSubmit={searchAgain} noValidate aria-labelledby={`${id}-search`} className="flex flex-col gap-2">
          <h4 id={`${id}-search`} className="text-md font-semibold">
            {t("attention.other.searchAgain")}
          </h4>
          <div className="flex flex-wrap items-end gap-3">
            <Field
              label={t("attention.other.title")}
              className="min-w-[12rem] flex-1"
              value={title}
              maxLength={500}
              autoComplete="off"
              error={titleEmpty ? t("attention.other.titleEmpty") : fieldError(search.error, "title")}
              onChange={(event) => setTitle(event.target.value)}
            />
            <Field
              label={t("attention.other.year")}
              className="w-28"
              value={year}
              required={false}
              inputMode="numeric"
              autoComplete="off"
              error={yearWrong ? t("attention.other.yearWrong") : fieldError(search.error, "year")}
              onChange={(event) => setYear(event.target.value)}
            />
            <Button
              type="submit"
              kind="secondary"
              icon="search"
              busy={search.isPending && t("attention.other.searching")}
            >
              {t("attention.other.search")}
            </Button>
          </div>
          {search.error && !aboutFields(search.error) && <Problem error={asError(search.error)} />}
        </form>
        <form onSubmit={look} noValidate aria-labelledby={`${id}-lookup`} className="flex flex-col gap-2">
          <h4 id={`${id}-lookup`} className="text-md font-semibold">
            {t("attention.other.enterId")}
          </h4>
          <div className="flex flex-wrap items-end gap-3">
            <Choose
              label={t("attention.other.provider")}
              value={provider}
              choices={[
                { value: "tmdb", label: t("attention.tmdb") },
                { value: "imdb", label: t("attention.imdb") },
                ...(show ? [{ value: "tvdb", label: t("attention.tvdb") }] : []),
              ]}
              onChange={setProvider}
            />
            <Field
              label={t("attention.other.id")}
              className="min-w-[10rem] flex-1"
              value={entered}
              autoComplete="off"
              spellCheck={false}
              hint={t(show ? "attention.other.idHintShow" : "attention.other.idHint")}
              error={fieldError(lookUp.error, "id")}
              onChange={(event) => setEntered(event.target.value)}
            />
            <Button type="submit" kind="secondary" busy={lookUp.isPending && t("attention.other.lookingUp")}>
              {t("attention.other.lookUp")}
            </Button>
          </div>
          {lookUp.error && !aboutFields(lookUp.error) && <Problem error={asError(lookUp.error)} />}
        </form>
        <div className="flex flex-col items-start gap-2">
          <h4 className="text-md font-semibold">{t("attention.other.noProvider")}</h4>
          <p className="max-w-[40rem] text-base text-ink-soft">{t("attention.other.noProviderLine")}</p>
          <Button
            kind="secondary"
            icon="home"
            busy={props.own.isPending && t("attention.other.marking")}
            onClick={() => props.own.mutate()}
          >
            {t("attention.other.mark")}
          </Button>
          {props.own.error != null && <Problem error={asError(props.own.error)} />}
        </div>
      </div>
    </details>
  );
}

/** Files with problems: the files the probe couldn't read, with the reason. */
export function ProblemsPage() {
  const { t } = useTranslation("settings");
  // How many times the list had been read at the last Try again: the few
  // minutes below count from there.
  const triedAt = useRef(0);
  const client = useQueryClient();
  // Asked for again every few seconds while one is being tried again: it
  // leaves the list when the probe reads it, or says it failed again.
  const list = useInfiniteQuery({
    ...problemsQuery,
    // For a few minutes at most: a file the probe passes by (changed
    // since) stays marked until a scan. Every page shown is read again:
    // the one tried may be on any.
    refetchInterval: (query) =>
      query.state.dataUpdateCount - triedAt.current < retriesAtMost &&
      query.state.data?.pages.some((page) => page.items.some((file) => file.retrying))
        ? retryEvery
        : false,
  });
  const items = pagesItems(list.data, (file) => file.id);
  return (
    <div className="flex flex-col gap-section" aria-busy={list.isPending || undefined}>
      <AreaHead
        area="libraries"
        guide="problems"
        title={t("attention.problems")}
        back={back()}
        line={t("attention.problemsLine")}
      />
      <LibraryTabs />
      {list.error && !list.isFetchNextPageError && <Problem error={list.error} retry={() => void list.refetch()} />}
      {list.isPending && <Skeleton className="h-40 w-full max-w-[52rem]" />}
      {list.data && items.length === 0 && (
        <EmptyState icon="check" title={t("attention.noProblems")}>
          {t("attention.noProblemsMore")}
        </EmptyState>
      )}
      {items.length > 0 && (
        <ul aria-label={t("attention.problems")} className="flex max-w-[52rem] flex-col gap-2">
          {items.map((file) => (
            <ProblemRow
              key={file.id}
              file={file}
              updatedAt={list.dataUpdatedAt}
              onTried={() => {
                triedAt.current = client.getQueryState(problemsQuery.queryKey)?.dataUpdateCount ?? 0;
              }}
            />
          ))}
        </ul>
      )}
      <LoadMore list={list} className="max-w-[52rem] text-center" />
    </div>
  );
}

/** What went wrong with a file, and what to do about it. */
function problemWords(file: ProblemFile): { reason: string; todo: string } {
  if (file.kind === "rejected") {
    // Bosh's own reasons by their code; FFprobe's in its own words.
    if (file.cause === "probe_too_long") {
      return {
        reason: translate("settings:attention.problem.probeTooLong"),
        todo: translate("settings:attention.problem.probeTooLongTodo"),
      };
    }
    if (file.cause === "answer_unreadable") {
      return {
        reason: translate("settings:attention.problem.answerUnreadable"),
        todo: translate("settings:attention.problem.answerUnreadableTodo"),
      };
    }
    if (file.cause === "transcoder_refused") {
      return {
        reason: translate("settings:attention.problem.transcoderRefused"),
        todo: translate("settings:attention.problem.transcoderRefusedTodo"),
      };
    }
    // A cause this client doesn't know yet isn't FFprobe's to blame.
    if (file.cause && file.cause !== "ffprobe") {
      return {
        reason: translate("settings:attention.problem.couldntRead"),
        todo: translate("settings:attention.problem.rejectedTodo"),
      };
    }
    return {
      reason: file.reason
        ? translate("settings:attention.problem.rejectedWhy", { reason: file.reason })
        : translate("settings:attention.problem.rejected"),
      todo: translate("settings:attention.problem.rejectedTodo"),
    };
  }
  return {
    reason:
      file.tries > 1
        ? translate("settings:attention.problem.unopenedTimes", { times: count(file.tries) })
        : translate("settings:attention.problem.unopened"),
    todo: translate("settings:attention.problem.unopenedTodo"),
  };
}

/** A file with a problem; `updatedAt` is when the list was last read, and `onTried` is told of each Try again. */
function ProblemRow({ file, updatedAt, onTried }: { file: ProblemFile; updatedAt: number; onTried: () => void }) {
  const { t } = useTranslation("settings");
  const client = useQueryClient();
  const say = useSay();
  const words = problemWords(file);
  // Tried again, it's trying until the list read since says otherwise:
  // reading it again may fail.
  const [askedAt, setAskedAt] = useState<number | null>(null);
  const retry = useMutation({
    mutationFn: () =>
      call(api.POST("/api/v1/libraries/problems/{file}/retry", { params: { path: { file: file.id } } })),
    onSuccess: async () => {
      setAskedAt(Date.now());
      onTried();
      await client.invalidateQueries({ queryKey: problemsQuery.queryKey });
      const listed = pagesItems<ProblemFile>(client.getQueryData(problemsQuery.queryKey), (f) => f.id);
      const now = listed.find((f) => f.id === file.id);
      say(t(now?.needs_transcoder ? "attention.problem.needsTranscoder" : "attention.problem.tryingSaid"));
    },
  });
  // The file leaves the list once it reads, its button with it.
  useFocusNearby(retry.isPending);
  const trying = file.retrying || retry.isPending || (askedAt !== null && updatedAt < askedAt);
  const later = file.needs_transcoder
    ? t("attention.problem.needsTranscoder")
    : file.retry_at
      ? t("attention.problem.retryAt", { when: when(file.retry_at) })
      : t("attention.problem.nextScan");
  return (
    <li className="flex flex-wrap items-start gap-3 rounded-md border border-line bg-raised p-3">
      <Icon name="alert" className="mt-0.5 size-5 text-danger" />
      <div className="flex min-w-0 flex-1 flex-col gap-1">
        <p className="font-mono text-sm break-all">{file.path}</p>
        <p className="text-base">{words.reason}</p>
        <p className="text-sm text-ink-soft">{words.todo}</p>
        <p className="text-sm text-muted">
          {t("attention.problem.line", {
            library: file.library.name,
            state: trying ? t("attention.problem.trying") : later,
          })}
        </p>
        {retry.error && <Problem error={asError(retry.error)} />}
      </div>
      <Button
        kind="secondary"
        icon="refresh"
        className="self-center"
        busy={retry.isPending && t("attention.problem.asking")}
        aria-label={t("attention.problem.tryNamed", { name: split(file.path)[1] })}
        onClick={() => retry.mutate()}
      >
        {t("attention.problem.tryNow")}
      </Button>
    </li>
  );
}
