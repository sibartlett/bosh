// What in the libraries needs an administrator (specs/scanning.md#needs-a-match,
// #errors; DESIGN.md#the-candidate-list): Settings → Libraries' tabs, the
// works Bosh couldn't match with confidence, each with what was read from
// its path and its best candidates, and the files it couldn't read, with
// the reason.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useId, useState, type FormEvent, type ReactNode } from "react";
import { NavLink } from "react-router";
import { api, call } from "../api";
import { count, when } from "../format";
import type { components } from "../schema";
import { librariesQuery } from "../shell";
import { Badge, Button, cx, EmptyState, Field, Icon, kindIcon, Notice, Problem, Skeleton } from "../ui";
import { aboutFields, AreaHead, asError, Choose, fieldError, useSay } from "./common";

type Waiting = components["schemas"]["WaitingInfo"];
type Candidate = components["schemas"]["CandidateInfo"];
type Reason = components["schemas"]["ReasonInfo"];
type ProblemFile = components["schemas"]["ProblemInfo"];

export const needsMatchQuery = {
  queryKey: ["settings", "needs-match"],
  queryFn: () => call(api.GET("/api/v1/libraries/needs-match")),
};

export const problemsQuery = {
  queryKey: ["settings", "problems"],
  queryFn: () => call(api.GET("/api/v1/libraries/problems")),
};

const back = { to: "/settings/libraries", label: "Libraries" };

/** How often Files with problems is asked for again while one is tried again, and how many times at most. */
const retryEvery = 3000;
const retriesAtMost = 60;

/** Settings → Libraries' three parts, with what waits in each. */
export function LibraryTabs() {
  const waiting = useQuery(needsMatchQuery);
  const problems = useQuery(problemsQuery);
  const tabs: { to: string; label: string; count?: number; said?: (n: string) => string }[] = [
    { to: "/settings/libraries", label: "Libraries" },
    { to: "/settings/libraries/match", label: "Needs a match", count: waiting.data?.total, said: (n) => `${n} waiting` },
    {
      to: "/settings/libraries/problems",
      label: "Files with problems",
      count: problems.data?.total,
      said: (n) => `${n} ${problems.data?.total === 1 ? "file" : "files"}`,
    },
  ];
  return (
    <nav aria-label="Libraries sections" className="flex flex-wrap gap-1 border-b border-line">
      {tabs.map((tab) => (
        <NavLink
          key={tab.to}
          to={tab.to}
          end
          className={({ isActive }) =>
            cx(
              "-mb-px inline-flex min-h-11 items-center gap-2 border-b-2 px-3 text-md no-underline",
              isActive ? "border-primary font-semibold text-primary-strong" : "border-transparent text-ink-soft hover:text-ink",
            )
          }
        >
          {tab.label}
          {tab.count ? (
            <Badge tone="count">
              <span aria-hidden="true">{count(tab.count)}</span>
              <span className="sr-only">{`, ${tab.said?.(count(tab.count)) ?? count(tab.count)}`}</span>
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
      return "The title matches exactly";
    case "title_partly":
      return "Part of the title matches";
    case "title_different":
      return "The title is different";
    case "year_same":
      return year != null ? `The year matches: ${year}` : "The year matches";
    case "year_one_off":
      return "The year is one off";
    case "year_off":
      return reason.years_off != null ? `The year is ${reason.years_off} years off` : "The year is off";
    case "year_unknown":
      return "No year to compare";
    case "entered":
      return "Looked up by its id";
    default:
      return null;
  }
}

/** The folder a whole path is in, and its file's name. */
function split(path: string): [string, string] {
  const at = path.lastIndexOf("/") + 1;
  return [path.slice(0, at), path.slice(at)];
}

/** A folder's last two parts, as a line names it. */
function folderName(path: string): string {
  const parts = split(path)[0].split("/").filter(Boolean);
  return parts.slice(-2).join("/") || "/";
}

/** The candidate list (DESIGN.md#the-candidate-list), best first. */
export function CandidateList(props: {
  candidates: Candidate[];
  busy?: string | null;
  onChoose: (candidate: Candidate) => void;
}) {
  if (props.candidates.length === 0) {
    return <p className="text-base text-ink-soft">No candidates. Search with another title or year, enter an id, or mark it as your own.</p>;
  }
  return (
    <ol aria-label="Candidates, best first" className="flex flex-col gap-2">
      {props.candidates.map((candidate, n) => {
        const label = candidate.year != null ? `${candidate.title} (${candidate.year})` : candidate.title;
        const reasons = candidate.reasons.flatMap((reason) => {
          const text = reasonText(reason, candidate.year);
          return text ? [{ good: reason.good, text }] : [];
        });
        return (
          <li key={`${candidate.provider}-${candidate.id}`} className="flex flex-wrap items-start gap-4 rounded-md border border-line bg-raised p-3">
            <span className="grid aspect-[2/3] w-16 shrink-0 place-items-center overflow-hidden rounded-sm bg-tint-soft text-primary-soft">
              {candidate.poster ? (
                <img src={candidate.poster} alt="" loading="lazy" className="size-full object-cover" />
              ) : (
                <Icon name={candidate.kind === "show" ? "tv" : "movie"} className="size-6" />
              )}
            </span>
            <div className="flex min-w-0 flex-1 flex-col gap-1.5">
              <h3 className="text-md font-semibold">
                <bdi>{candidate.title}</bdi>
                {candidate.year != null && <span className="ml-2 font-normal text-muted">{candidate.year}</span>}
              </h3>
              <p className="text-sm text-muted">
                Movie · {candidate.provider === "tmdb" ? "TMDB" : candidate.provider} {candidate.id}
              </p>
              <p className="flex flex-wrap items-center gap-2 text-sm text-ink-soft">
                <span aria-hidden="true" className="block h-1.5 w-24 overflow-hidden rounded-full bg-well">
                  <span className="block h-full rounded-full bg-primary-soft" style={{ width: `${candidate.score}%` }} />
                </span>
                <span>
                  Score {candidate.score}
                  <span className="sr-only"> out of 100</span>
                </span>
                {n === 0 && <Badge tone="state">Best match</Badge>}
              </p>
              {reasons.length > 0 && (
                <ul aria-label={`Why it scored ${candidate.score}`} className="flex flex-col gap-0.5 text-sm">
                  {reasons.map((reason) => (
                    <li key={reason.text} className={cx("flex items-center gap-1.5", reason.good ? "text-ink" : "text-muted")}>
                      <Icon name={reason.good ? "check" : "minus"} className={cx("size-4", reason.good && "text-primary-strong")} />
                      <span className="sr-only">{reason.good ? "For: " : "Against: "}</span>
                      {reason.text}
                    </li>
                  ))}
                </ul>
              )}
            </div>
            <Button
              kind="secondary"
              className="self-center"
              aria-label={`Choose ${label}`}
              busy={props.busy === candidate.id && "Choosing…"}
              disabled={Boolean(props.busy) && props.busy !== candidate.id}
              onClick={() => props.onChoose(candidate)}
            >
              Choose
            </Button>
          </li>
        );
      })}
    </ol>
  );
}

/** A choice made, said where the work was. */
type Done = { item: Waiting; at: number; text: ReactNode; words: string };

/** Needs a match: the works waiting, newest first. */
export function NeedsMatchPage() {
  const list = useQuery(needsMatchQuery);
  const [done, setDone] = useState<Record<string, Done>>({});
  // What was chosen stays where it was, said, after the list is read again.
  const items = [...(list.data?.items ?? [])];
  for (const choice of Object.values(done).sort((a, b) => a.at - b.at)) {
    if (!items.some((item) => item.id === choice.item.id)) items.splice(Math.min(choice.at, items.length), 0, choice.item);
  }
  const more = list.data ? list.data.total - list.data.items.length : 0;
  return (
    <div className="flex flex-col gap-section" aria-busy={list.isPending || undefined}>
      <AreaHead
        area="libraries"
        title="Needs a match"
        back={back}
        line="Copies Bosh couldn't match with confidence, each with what it read from the path and its best candidates. A choice applies to other files in the folder named alike."
      />
      <LibraryTabs />
      {list.error && <Problem error={list.error} retry={() => void list.refetch()} />}
      {list.isPending && <Skeleton className="h-64 w-full max-w-[52rem]" />}
      {list.data && items.length === 0 && (
        <EmptyState icon="check" title="Nothing needs a match">
          Every copy Bosh has found is matched, or your own.
        </EmptyState>
      )}
      {items.length > 0 && (
        <ol aria-label="Works waiting for a match" className="flex max-w-[52rem] flex-col gap-stack">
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
      {more > 0 && <p className="text-sm text-muted">And {count(more)} more, shown once these are matched.</p>}
    </div>
  );
}

function WaitingItem(props: { item: Waiting; done?: Done; onDone: (text: ReactNode, words: string) => void }) {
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
    void client.invalidateQueries({ queryKey: needsMatchQuery.queryKey });
  };
  const choose = useMutation({
    mutationFn: (candidate: Candidate) =>
      call(
        api.POST("/api/v1/works/{id}/match", {
          params: { path: { id: item.id } },
          body: { provider: candidate.provider, id: candidate.id, alike: item.alike > 0 && alike },
        }),
      ),
    onSuccess: (answer, candidate) => {
      const name = candidate.year != null ? `${candidate.title} (${candidate.year})` : candidate.title;
      const others = answer.alike > 0 ? `, with the ${count(answer.alike)} other ${answer.alike === 1 ? "file" : "files"} named alike` : "";
      finish(
        <>
          Matched to <strong>{name}</strong>
          {others}. Bosh is fetching its details; it keeps playing meanwhile.
        </>,
        `Matched to ${name}${others}. Bosh is fetching its details; it keeps playing meanwhile.`,
      );
    },
  });
  const own = useMutation({
    mutationFn: () => call(api.POST("/api/v1/libraries/needs-match/{work}/own", { params: { path: work } })),
    onSuccess: () =>
      finish(
        <>
          <strong>{item.title}</strong> is now your own. It keeps the name from its path; fill in the rest on its page.
        </>,
        `${item.title} is now your own. It keeps the name from its path; fill in the rest on its page.`,
      ),
  });
  const found = (answer: { items: Candidate[] }) => {
    setCandidates(answer.items);
    say(answer.items.length === 0 ? "Nothing found." : `Found ${answer.items.length} ${answer.items.length === 1 ? "candidate" : "candidates"}.`);
  };

  // A show's waiting work gets the TV's icon: its library's kind says which it is.
  const libraryKind = useQuery(librariesQuery).data?.items.find((l) => l.id === item.library.id)?.kind;
  const parsed: [string, string][] = [
    ["Title", item.parsed.title],
    ...(item.parsed.year != null ? [["Year", String(item.parsed.year)] as [string, string]] : []),
    ...(item.parsed.edition ? [["Edition", item.parsed.edition] as [string, string]] : []),
    ...(item.parsed.part != null ? [["Part", String(item.parsed.part)] as [string, string]] : []),
    ...(item.parsed.tmdb_id != null ? [["TMDB id", String(item.parsed.tmdb_id)] as [string, string]] : []),
    ...(item.parsed.imdb_id ? [["IMDb id", item.parsed.imdb_id] as [string, string]] : []),
  ];

  return (
    <li aria-labelledby={heading} className="flex flex-col gap-4 rounded-lg border border-line bg-raised p-4">
      <div className="flex flex-col gap-1.5">
        <h2 id={heading} className="flex flex-wrap items-center gap-2 font-display text-subheading">
          <Icon name={kindIcon(libraryKind ?? "movies")} className="size-5 text-muted" />
          <bdi>{item.title}</bdi>
          {item.year != null && <span className="font-sans text-md text-muted">{item.year}</span>}
        </h2>
        <p className="font-mono text-sm break-all">
          <span className="text-muted">{folder}</span>
          {file}
        </p>
        <p aria-label="Parsed from the path" className="flex flex-wrap gap-x-4 gap-y-1 text-sm">
          {parsed.map(([key, value]) => (
            <span key={key}>
              <span className="text-muted">{key}</span> {value}
            </span>
          ))}
        </p>
        <p className="text-sm text-ink-soft">
          {item.library.name} · {count(item.files)} {item.files === 1 ? "file" : "files"} · Looked up {when(item.tried)}. Meanwhile
          it's in the library as “{item.title}”, marked as waiting, and plays like any other.
        </p>
      </div>
      {done ? (
        <Notice tone="good" title={done.text} live={false} />
      ) : (
        <>
          {item.alike > 0 && (
            <label className="flex min-h-11 items-center gap-2 text-base">
              <input type="checkbox" className="size-5 accent-primary" checked={alike} onChange={(event) => setAlike(event.target.checked)} />
              Also match the {count(item.alike)} other {item.alike === 1 ? "file" : "files"} named alike in {folderName(item.path)}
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
  const { item } = props;
  const id = useId();
  const library = item.library.id;
  const [title, setTitle] = useState(item.parsed.title);
  const [year, setYear] = useState(item.parsed.year != null ? String(item.parsed.year) : "");
  const [provider, setProvider] = useState("tmdb");
  const [entered, setEntered] = useState("");
  const [yearWrong, setYearWrong] = useState(false);
  const [titleEmpty, setTitleEmpty] = useState(false);
  // The same search and look-up as a work page's Fix the match.
  const search = useMutation({
    mutationFn: (query: { title: string; year?: number }) =>
      call(api.GET("/api/v1/metadata/candidates", { params: { query: { ...query, library } } })),
    onSuccess: props.onFound,
  });
  const lookUp = useMutation({
    mutationFn: (query: { provider: string; id: string }) =>
      call(api.GET("/api/v1/metadata/candidates", { params: { query: { ...query, library } } })),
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
        Not these? Search again, enter an id, or mark it as your own
      </summary>
      <div className="flex flex-col gap-5 px-3 pt-2 pb-4">
        <form onSubmit={searchAgain} noValidate aria-labelledby={`${id}-search`} className="flex flex-col gap-2">
          <h4 id={`${id}-search`} className="text-md font-semibold">
            Search again
          </h4>
          <div className="flex flex-wrap items-end gap-3">
            <Field
              label="Title"
              className="min-w-[12rem] flex-1"
              value={title}
              maxLength={500}
              autoComplete="off"
              error={titleEmpty ? "Enter a title to search for." : fieldError(search.error, "title")}
              onChange={(event) => setTitle(event.target.value)}
            />
            <Field
              label="Year (optional)"
              className="w-28"
              value={year}
              required={false}
              inputMode="numeric"
              autoComplete="off"
              error={yearWrong ? "Enter a year, like 1995." : fieldError(search.error, "year")}
              onChange={(event) => setYear(event.target.value)}
            />
            <Button type="submit" kind="secondary" icon="search" busy={search.isPending && "Searching…"}>
              Search
            </Button>
          </div>
          {search.error && !aboutFields(search.error) && <Problem error={asError(search.error)} />}
        </form>
        <form onSubmit={look} noValidate aria-labelledby={`${id}-lookup`} className="flex flex-col gap-2">
          <h4 id={`${id}-lookup`} className="text-md font-semibold">
            Enter an id
          </h4>
          <div className="flex flex-wrap items-end gap-3">
            <Choose
              label="Provider"
              value={provider}
              choices={[
                { value: "tmdb", label: "TMDB" },
                { value: "imdb", label: "IMDb" },
              ]}
              onChange={setProvider}
            />
            <Field
              label="Id"
              className="min-w-[10rem] flex-1"
              value={entered}
              autoComplete="off"
              spellCheck={false}
              hint="From the work's address on the provider's site, like 577922 on TMDB or tt6723592 on IMDb."
              error={fieldError(lookUp.error, "id")}
              onChange={(event) => setEntered(event.target.value)}
            />
            <Button type="submit" kind="secondary" busy={lookUp.isPending && "Looking up…"}>
              Look up
            </Button>
          </div>
          {lookUp.error && !aboutFields(lookUp.error) && <Problem error={asError(lookUp.error)} />}
        </form>
        <div className="flex flex-col items-start gap-2">
          <h4 className="text-md font-semibold">Not on any provider?</h4>
          <p className="max-w-[40rem] text-base text-ink-soft">
            Home videos, concerts and anything else no provider has can be your own. It takes its name from the path, and you
            fill in the rest on its page.
          </p>
          <Button kind="secondary" icon="home" busy={props.own.isPending && "Marking…"} onClick={() => props.own.mutate()}>
            Mark as your own
          </Button>
          {props.own.error != null && <Problem error={asError(props.own.error)} />}
        </div>
      </div>
    </details>
  );
}

/** Files with problems: the files the probe couldn't read, with the reason. */
export function ProblemsPage() {
  // Asked for again every few seconds while one is being tried again: it
  // leaves the list when the probe reads it, or says it failed again.
  const list = useQuery({
    ...problemsQuery,
    // For a few minutes at most: a file the probe passes by (changed
    // since) stays marked until a scan.
    refetchInterval: (query) =>
      query.state.dataUpdateCount < retriesAtMost && query.state.data?.items.some((file) => file.retrying) ? retryEvery : false,
  });
  const items = list.data?.items ?? [];
  const more = list.data ? list.data.total - items.length : 0;
  return (
    <div className="flex flex-col gap-section" aria-busy={list.isPending || undefined}>
      <AreaHead
        area="libraries"
        title="Files with problems"
        back={back}
        line="Files Bosh couldn't read or probe, with the reason. They never stop the rest of a scan, and each is tried again on the next scan you ask for."
      />
      <LibraryTabs />
      {list.error && <Problem error={list.error} retry={() => void list.refetch()} />}
      {list.isPending && <Skeleton className="h-40 w-full max-w-[52rem]" />}
      {list.data && items.length === 0 && (
        <EmptyState icon="check" title="No files with problems">
          Every file Bosh has found could be read.
        </EmptyState>
      )}
      {items.length > 0 && (
        <ul aria-label="Files with problems" className="flex max-w-[52rem] flex-col gap-2">
          {items.map((file) => (
            <ProblemRow key={file.id} file={file} />
          ))}
        </ul>
      )}
      {more > 0 && <p className="text-sm text-muted">And {count(more)} more.</p>}
    </div>
  );
}

/** What went wrong with a file, and what to do about it. */
function problemWords(file: ProblemFile): { reason: string; todo: string } {
  if (file.kind === "rejected") {
    return {
      reason: file.reason ? `FFprobe couldn't read it: ${file.reason}` : "FFprobe found no video or sound it can play.",
      todo: "It may be damaged or only partly copied. Replace the file, then try it again.",
    };
  }
  return {
    reason:
      file.tries > 1
        ? `It couldn't be opened, ${count(file.tries)} times in a row.`
        : "It couldn't be opened just now.",
    todo: "Check that its disk or share is awake and that Bosh may read it.",
  };
}

function ProblemRow({ file }: { file: ProblemFile }) {
  const client = useQueryClient();
  const say = useSay();
  const words = problemWords(file);
  const retry = useMutation({
    mutationFn: () => call(api.POST("/api/v1/libraries/problems/{file}/retry", { params: { path: { file: file.id } } })),
    onSuccess: async () => {
      say("Trying it again. It leaves the list once it reads.");
      await client.invalidateQueries({ queryKey: problemsQuery.queryKey });
    },
  });
  const trying = file.retrying || retry.isPending;
  const later = file.retry_at ? `Tried again by itself ${when(file.retry_at)}` : "Tried again on the next scan you ask for";
  return (
    <li className="flex flex-wrap items-start gap-3 rounded-md border border-line bg-raised p-3">
      <Icon name="alert" className="mt-0.5 size-5 text-danger" />
      <div className="flex min-w-0 flex-1 flex-col gap-1">
        <p className="font-mono text-sm break-all">{file.path}</p>
        <p className="text-base">{words.reason}</p>
        <p className="text-sm text-ink-soft">{words.todo}</p>
        <p className="text-sm text-muted">
          {file.library.name} · {trying ? "Trying it again…" : later}
        </p>
        {retry.error && <Problem error={asError(retry.error)} />}
      </div>
      <Button
        kind="secondary"
        icon="refresh"
        className="self-center"
        busy={retry.isPending && "Asking…"}
        aria-label={`Try ${split(file.path)[1]} again now`}
        onClick={() => retry.mutate()}
      >
        Try again now
      </Button>
    </li>
  );
}
