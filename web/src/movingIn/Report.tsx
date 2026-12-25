// The report (specs/moving-in.md#progress-and-the-report, DESIGN.md#moving-in):
// what came over and what didn't, kept a week. People, each with their
// limits and what couldn't be kept; libraries, titles found and not (with
// why and what to do, and the list to copy); collections and playlists;
// matches and edits; recording rules; and how long each step took.
import { useQuery } from "@tanstack/react-query";
import { useEffect, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link, useLocation, useNavigate } from "react-router";
import { Failure } from "../api";
import { CareProblems, cameOtherwise } from "./Run";
import { andList, nameList, count, date, duration } from "../format";
import { useSay } from "../settings/common";
import { Dialog, buttonClass, EmptyState, Icon, Problem, Skeleton } from "../ui";
import {
  area,
  REPORT_KEPT_MS,
  reportQuery,
  type CollectionBrought,
  type NotFound,
  type PersonProgress,
  type PlaylistBrought,
  type Report,
} from "./data";

import { Avatar, SumItem } from "./Plan";
import { span } from "./Run";
import {
  filterNotKept,
  libraryProblem,
  matchLost,
  needsALook,
  notFoundWhy,
  notKeptLines,
  personNotKept,
  personWhy,
  pinOutcome,
  orderLine,
  ruleNotKept,
  ruleWhy,
  stepName,
} from "./words";

const sections = ["people", "libs", "cols", "edits", "rules", "time"] as const;

export function ReportDialog() {
  const { t } = useTranslation("movingIn");
  const navigate = useNavigate();
  return (
    <Dialog
      open
      addressed
      closeButton
      title={t("report.title")}
      onClose={() => void navigate(area, { replace: true })}
      className="!max-w-[56rem]"
    >
      <ReportDetails />
    </Dialog>
  );
}

function ReportDetails() {
  const { t } = useTranslation("movingIn");
  const report = useQuery(reportQuery);

  const location = useLocation();
  // Opened at a part ("…/report#mv-r-libs"): there, its heading focused.
  const run = new URLSearchParams(location.search).get("run");
  const replaced = !!(run && report.data && report.data.run !== run);
  const shown = Boolean(report.data) && !replaced;
  useEffect(() => {
    if (!shown || !location.hash) return;
    jumpTo(location.hash.slice(1));
  }, [shown, location.hash]);
  if (report.isPending) {
    return (
      <div className="flex flex-col gap-section" aria-busy="true">
        <Skeleton className="h-96 w-full max-w-[52rem]" />
      </div>
    );
  }
  if (replaced || (report.error instanceof Failure && report.error.status === 404)) {
    return (
      <div className="flex flex-col gap-section">
        <EmptyState
          icon="clock"
          title={t("report.goneTitle")}
          action={
            <Link className={buttonClass("secondary")} to={area}>
              {t("title")}
            </Link>
          }
        >
          {t("report.goneLine")}
        </EmptyState>
      </div>
    );
  }
  if (report.isError) return <Problem error={report.error} retry={() => void report.refetch()} />;
  const r = report.data;
  return (
    <div className="flex flex-col gap-section">
      <p>
        {t("report.lede", {
          name: r.server_name,
          span: span(r.started, r.ended),
          until: date(r.ended + REPORT_KEPT_MS, { month: "long", day: "numeric" }),
        })}
      </p>
      <nav aria-label={t("report.jump")} className="flex flex-wrap gap-x-5 gap-y-2 text-sm">
        {sections.map((id) => (
          <a
            key={id}
            href={`#mv-r-${id}`}
            className="font-semibold text-ink-soft hover:text-ink"
            onClick={(event) => {
              event.preventDefault();
              jumpTo(`mv-r-${id}`);
            }}
          >
            {t(`report.sections.${id}`)}
          </a>
        ))}
      </nav>
      <CareProblems care={r.care} people={r.people} />
      <People report={r} />
      <Libraries report={r} />
      <Collections report={r} />
      <Edits report={r} />
      <Rules report={r} />
      <Times report={r} />
    </div>
  );
}

/** Scrolls to a part of the report and focuses its heading. */
function jumpTo(id: string) {
  const part = document.getElementById(id);
  const heading = part?.querySelector("h2");
  part?.scrollIntoView?.();
  if (heading) {
    heading.setAttribute("tabindex", "-1");
    heading.focus({ preventScroll: true });
  }
}

function Part({ id, title, children }: { id: (typeof sections)[number]; title: string; children: ReactNode }) {
  return (
    <section
      id={`mv-r-${id}`}
      aria-labelledby={`mv-r-${id}-h`}
      className="flex max-w-[52rem] scroll-mt-6 flex-col gap-4 border-t border-line pt-6"
    >
      <h2 id={`mv-r-${id}-h`} className="font-display text-subheading">
        {title}
      </h2>
      {children}
    </section>
  );
}

function People({ report }: { report: Report }) {
  const { t } = useTranslation("movingIn");
  const people = report.people;
  return (
    <Part id="people" title={t("report.sections.people")}>
      {people.length === 0 ? (
        <p className="text-base text-muted">{t("report.people.none")}</p>
      ) : (
        <ul className="grid gap-3 wide:grid-cols-2">
          {people.map((person) => (
            <PersonCard key={person.plex_user} person={person} history={report.bring.watch_history} />
          ))}
        </ul>
      )}
    </Part>
  );
}

/** A person's part: what they became, what of theirs came (their plays in a line of their own, where history came), and notes. */
function PersonCard({ person, history }: { person: PersonProgress; history: boolean }) {
  const { t } = useTranslation("movingIn");
  const played: number | undefined = person.plays;
  const notFound: number | undefined = person.plays_not_found;
  const out = person.state === "left_out";
  const notes: { icon: "alert" | "lock" | "key" | "folder"; text: ReactNode; caution?: boolean }[] = [];
  if (person.why) notes.push({ icon: "alert", text: personWhy(person.why, person.name), caution: true });
  for (const code of notKeptLines(person.not_kept))
    notes.push({
      icon: code.includes("librar") ? "folder" : "alert",
      text: personNotKept(code, person.name),
      caution: needsALook(code),
    });
  if (person.pin)
    notes.push({ icon: "lock", text: pinOutcome(person.pin, person.name), caution: person.pin === "not_typed" });
  if (person.password_needed) notes.push({ icon: "key", text: t("report.people.password", { name: person.name }) });
  const becomes =
    person.becomes === "account"
      ? t("report.people.account")
      : person.becomes === "join"
        ? t("report.people.joined")
        : out
          ? t("report.people.leftOut")
          : t("report.people.profile");
  return (
    <li className="flex items-start gap-3 rounded-lg border border-line bg-raised p-4">
      <Avatar name={person.name} />
      <div className="flex min-w-0 flex-1 flex-col gap-1.5">
        <h3 className="font-sans text-md font-semibold">
          {person.name} <small className="text-sm font-normal text-muted">{becomes}</small>
        </h3>
        {!out && (
          <p className="text-sm text-ink-soft">
            {t("done.facts", {
              watched: count(person.watched),
              resume: count(person.resume_points),
              ratings: count(person.ratings),
              playlists: count(person.playlists),
              count: person.playlists,
            })}
          </p>
        )}
        {!out && history && played != null && person.profile && (
          <p className="text-sm text-ink-soft">
            {t("report.people.plays", { plays: count(played), count: played })}
            {notFound ? ` ${t("report.people.playsNotFound", { n: count(notFound), count: notFound })}` : null}
          </p>
        )}
        {notes.map((note, n) => (
          <p key={n} className="flex items-start gap-1.5 text-sm">
            <Icon
              name={note.icon}
              className={note.caution ? "mt-px size-4 shrink-0 text-caution" : "mt-px size-4 shrink-0 text-muted"}
            />
            <span>{note.text}</span>
          </p>
        ))}
      </div>
    </li>
  );
}

/** A title not found, as people know it: "The Bear, season 3, episode 2", "Arrival (2016)". */
function titleOf(n: NotFound): string {
  if (n.show && n.season != null && n.episode != null)
    return `${n.show}, ${n.title} (S${String(n.season).padStart(2, "0")}E${String(n.episode).padStart(2, "0")})`;
  return n.year ? `${n.title} (${n.year})` : n.title;
}

function Libraries({ report }: { report: Report }) {
  const { t } = useTranslation("movingIn");
  const say = useSay();
  const [copied, setCopied] = useState(false);
  const missing = report.libraries.flatMap((l) => l.titles_not_found.map((n) => ({ ...n, library: l.title })));
  const notFound = report.libraries.reduce((sum, l) => sum + l.not_found, 0);
  const copy = async () => {
    const text = missing.map((n) => `${n.library}\t${titleOf(n)}\t${notFoundWhy(n.why).why}`).join("\n");
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
      say(t("report.libs.copiedSaid", { count: missing.length, n: count(missing.length) }));
    } catch {
      say(t("report.libs.copyFailed"));
    }
  };
  return (
    <Part id="libs" title={t("report.sections.libs")}>
      {report.libraries.length === 0 ? (
        <p className="text-base text-muted">{t("report.libs.none")}</p>
      ) : (
        <div className="overflow-x-auto">
          <table className="w-full border-collapse text-base">
            <thead>
              <tr className="border-b border-line text-left text-sm text-muted">
                <th scope="col" className="py-2 pr-4 font-medium">
                  {t("report.libs.fromPlex")}
                </th>
                <th scope="col" className="py-2 pr-4 text-right font-medium">
                  {t("report.libs.found")}
                </th>
                <th scope="col" className="py-2 text-right font-medium">
                  {t("report.libs.notFound")}
                </th>
              </tr>
            </thead>
            <tbody>
              {report.libraries.map((l) => (
                <tr key={l.section} className="border-b border-line">
                  <th scope="row" className="py-2.5 pr-4 text-left font-medium">
                    {l.title}
                    {l.made && <small className="ml-2 text-sm font-normal text-muted">{t("report.libs.made")}</small>}
                    {l.problem && (
                      <span className="block text-sm font-normal text-ink-soft">
                        {libraryProblem(l.problem, l.title)}
                      </span>
                    )}
                  </th>
                  <td className="py-2.5 pr-4 text-right tabular-nums">
                    {t("report.libs.foundOf", { found: count(l.found), all: count(l.titles) })}
                  </td>
                  <td className="py-2.5 text-right tabular-nums">
                    {l.not_found ? (
                      count(l.not_found)
                    ) : (
                      <span className="text-muted">{t("report.libs.noneMissing")}</span>
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {notFound > 0 && (
        <details className="group rounded-lg bg-sunken px-4 py-3">
          <summary className="flex cursor-pointer list-none items-center gap-2 text-base font-semibold">
            <Icon name="alert" className="size-5 text-caution" />
            <span className="flex-1">{t("report.libs.foldTitle", { count: notFound, n: count(notFound) })}</span>
            <Icon name="down" className="size-5 transition-transform group-open:rotate-180" />
          </summary>
          <p className="mt-3 text-sm text-ink-soft">{t("report.libs.foldLine")}</p>
          <ul className="mt-3 flex flex-col gap-3">
            {missing.map((n, i) => {
              const words = notFoundWhy(n.why);
              return (
                <li key={i} className="flex flex-col gap-0.5 border-t border-line pt-3 text-sm">
                  <span>
                    <strong className="font-semibold text-ink">{titleOf(n)}</strong>{" "}
                    <small className="text-muted">{n.library}</small>
                  </span>
                  <span className="text-ink-soft">{words.why}</span>
                  <span className="flex items-start gap-1 text-ink">
                    <Icon name="right" className="mt-px size-4 shrink-0 text-primary" />
                    {words.todo}
                  </span>
                </li>
              );
            })}
          </ul>
          {notFound > missing.length && (
            <p className="mt-3 text-sm text-ink-soft">
              {t("report.libs.more", { count: notFound - missing.length, n: count(notFound - missing.length) })}
            </p>
          )}
          {missing.length > 0 && (
            <p className="mt-3">
              <button
                type="button"
                className="tap-line cursor-pointer text-sm font-semibold text-ink-soft underline hover:text-ink"
                onClick={() => void copy()}
              >
                {copied ? t("report.libs.copied") : t("report.libs.copy")}
              </button>
            </p>
          )}
        </details>
      )}
    </Part>
  );
}

function Collections({ report }: { report: Report }) {
  const { t } = useTranslation("movingIn");
  const care = report.care;
  const cols = care.collections;
  const lists = care.playlists;
  const of = (items: readonly (CollectionBrought | PlaylistBrought)[], how: string) =>
    items.filter((c) => c.how === how);
  const manual = of(cols, "manual").length;
  const smart = of(cols, "smart");
  const again = of(cols, "found_again").length;
  const boxSets = of(cols, "box_set");
  const byTool = cols.filter((c) => c.by_a_tool);
  const madeSmart = smart.filter((c) => (c as CollectionBrought).made_smart);
  const reordered = [...smart, ...of(lists, "smart")].flatMap((c) => {
    const order = c.not_kept?.find((k) => k.why === "order");
    return order ? [{ ...c, order: order.part }] : [];
  });
  const differs = smart.filter(
    (c) => "differs" in c && c.differs && (c.differs.only_here > 0 || c.differs.only_on_plex > 0),
  );
  const looks = [...cols, ...lists].filter((c) => cameOtherwise(c) || c.how === "removed_here");
  const playlistsMade = lists.filter((c) => c.how === "manual" || c.how === "smart" || c.how === "found_again").length;
  if (!report.bring.collections_and_playlists) {
    return (
      <Part id="cols" title={t("report.sections.cols")}>
        <p className="text-base text-muted">{t("report.notChosen")}</p>
      </Part>
    );
  }
  return (
    <Part id="cols" title={t("report.sections.cols")}>
      <ul className="flex flex-col gap-2.5">
        <SumItem icon="stack">{t("report.cols.manual", { count: manual, n: count(manual) })}</SumItem>
        {smart.length > 0 && (
          <SumItem icon="check">{t("report.cols.smart", { count: smart.length, n: count(smart.length) })}</SumItem>
        )}
        {again > 0 && <SumItem icon="refresh">{t("report.cols.again", { count: again, n: count(again) })}</SumItem>}
        {boxSets.length > 0 && (
          <SumItem icon="stack">
            {t("report.cols.boxSets", { count: boxSets.length, list: nameList(boxSets.map((c) => c.title)) })}
          </SumItem>
        )}
        {differs.map((c) => {
          const d = (c as CollectionBrought).differs!;
          return (
            <SumItem key={`${c.plex_key}-d`} icon="info">
              {t("report.cols.differs", { title: c.title, here: count(d.only_here), plex: count(d.only_on_plex) })}
            </SumItem>
          );
        })}
        {madeSmart.length > 0 && (
          <SumItem icon="check">
            {t("report.cols.madeSmart", { count: madeSmart.length, list: nameList(madeSmart.map((c) => c.title)) })}
          </SumItem>
        )}
        {reordered.map((c) => (
          <SumItem key={`${c.plex_key}-o`} icon="info">
            {orderLine(c.title, c.order)}
          </SumItem>
        ))}
        {byTool.length > 0 && (
          <SumItem icon="info">
            {t("report.cols.byTool", { count: byTool.length, list: nameList(byTool.map((c) => c.title)) })}
          </SumItem>
        )}
        <SumItem icon="playlist">
          {t("report.cols.playlists", { count: playlistsMade, n: count(playlistsMade) })}
        </SumItem>
        {looks.map((c) => (
          <SumItem key={`${c.plex_key}-${c.how}`} icon="alert" caution>
            <strong className="font-semibold">{c.title}</strong>{" "}
            {c.how === "as_listed"
              ? t("report.cols.asListed", {
                  count: c.works,
                  n: count(c.works),
                  parts: andList(c.not_kept?.map((k) => filterNotKept(k.why, k.part)) ?? []),
                })
              : c.how === "removed_here"
                ? t("report.cols.removedHere")
                : t("report.cols.notMade")}
          </SumItem>
        ))}
      </ul>
    </Part>
  );
}

/** What became of Plex's matches. A report made before they came over has none. */
function Matches({ matches }: { matches: Report["care"]["matches"] | undefined }) {
  const { t } = useTranslation("movingIn");
  if (!matches) return null;
  const { matched, changed, kept_here: keptHere, not_kept: notKept = [] } = matches;
  return (
    <>
      <SumItem icon="match">
        {t("report.edits.matched", { count: matched, n: count(matched) })}
        {changed > 0 && ` ${t("report.edits.rematched", { count: changed, n: count(changed) })}`}
      </SumItem>
      {keptHere > 0 && (
        <SumItem icon="check">{t("report.edits.matchesKeptHere", { count: keptHere, n: count(keptHere) })}</SumItem>
      )}
      {notKept.map((lost) => (
        <SumItem key={lost.why} icon="alert" caution>
          {matchLost(lost)}
        </SumItem>
      ))}
    </>
  );
}

function Edits({ report }: { report: Report }) {
  const { t } = useTranslation("movingIn");
  const e = report.care.edits;
  const a = report.care.artwork;
  const m = report.care.markers;
  const dates = report.care.dates_added ?? 0;
  // Labels always come, and collections' pictures with the collections: said whatever was chosen.
  const { labels: labelsLost = 0, ...fieldsLost } = e.not_kept ?? {};
  const notKept = Object.entries(fieldsLost);
  return (
    <Part id="edits" title={t("report.sections.edits")}>
      <ul className="flex flex-col gap-2.5">
        {report.bring.matches_and_edits ? (
          <>
            <Matches matches={report.care.matches} />
            <SumItem icon="pencil">
              {t("report.edits.fields", { count: e.fields, n: count(e.fields), works: count(e.works) })}
            </SumItem>
            {e.kept_here > 0 && (
              <SumItem icon="check">
                {t("report.edits.keptHere", { count: e.kept_here, n: count(e.kept_here) })}
              </SumItem>
            )}
            {notKept.map(([field, n]) => (
              <SumItem key={field} icon="minus" quiet>
                {t(
                  field === "studio"
                    ? "report.edits.studio"
                    : field === "year"
                      ? "report.edits.year"
                      : "report.edits.otherField",
                  { count: n, n: count(n), field },
                )}
              </SumItem>
            ))}
            <SumItem icon="image">{t("report.edits.pictures", { count: a.pictures, n: count(a.pictures) })}</SumItem>
            {a.overlays_left > 0 && (
              <SumItem icon="info">
                {t("report.edits.overlays", { count: a.overlays_left, n: count(a.overlays_left) })}
              </SumItem>
            )}
            {a.kept_here > 0 && (
              <SumItem icon="check">
                {t("report.edits.picturesKept", { count: a.kept_here, n: count(a.kept_here) })}
              </SumItem>
            )}
          </>
        ) : (
          <SumItem icon="minus" quiet>
            {t("report.notChosen")}
          </SumItem>
        )}
        {a.unreadable > 0 && (
          <SumItem icon="alert" caution>
            {t("report.edits.unreadable", { count: a.unreadable, n: count(a.unreadable) })}
          </SumItem>
        )}
        <SumItem icon="tag">{t("report.edits.labels", { count: e.labeled, n: count(e.labeled) })}</SumItem>
        {labelsLost > 0 && (
          <SumItem icon="alert" caution>
            {t("report.edits.labelsLost", { count: labelsLost, n: count(labelsLost) })}
          </SumItem>
        )}
        <SumItem icon="skip">{t("report.edits.markers", { count: m.copies, n: count(m.copies) })}</SumItem>
        {m.had_own > 0 && (
          <SumItem icon="check">{t("report.edits.markersOwn", { count: m.had_own, n: count(m.had_own) })}</SumItem>
        )}
        {m.parts > 0 && (
          <SumItem icon="minus" quiet>
            {t("report.edits.markersParts", { count: m.parts, n: count(m.parts) })}
          </SumItem>
        )}
        {dates > 0 && <SumItem icon="clock">{t("report.edits.dates", { count: dates, n: count(dates) })}</SumItem>}
      </ul>
    </Part>
  );
}

function Rules({ report }: { report: Report }) {
  const { t } = useTranslation("movingIn");
  const rules = report.care.recording_rules;
  const made = rules.filter((r) => r.made);
  const notMade = rules.filter((r) => !r.made);
  const unread = report.care.problems?.includes("recording_rules_unread");
  return (
    <Part id="rules" title={t("report.sections.rules")}>
      {!report.bring.recording_rules ? (
        <p className="text-base text-muted">{t("report.notChosen")}</p>
      ) : (
        <ul className="flex flex-col gap-2.5">
          {unread ? (
            <SumItem icon="alert" caution>
              {t("report.rules.unread")}
            </SumItem>
          ) : (
            rules.length === 0 && (
              <SumItem icon="minus" quiet>
                {t("report.rules.none")}
              </SumItem>
            )
          )}
          {made.length > 0 && (
            <SumItem icon="record">
              {t("report.rules.made", { count: made.length, n: count(made.length) })}{" "}
              <Link to="/live/recordings/rules" className="font-semibold">
                {t("report.rules.see")}
              </Link>
            </SumItem>
          )}
          {made
            .filter((r) => (r.not_kept ?? []).length > 0)
            .map((r) => (
              <SumItem key={`${r.plex_key}-k`} icon="minus" quiet>
                {t("report.rules.notKept", { title: r.title, what: ruleNotKept(r.not_kept ?? []) })}
              </SumItem>
            ))}
          {notMade.map((r) => (
            <SumItem key={r.plex_key} icon="alert" caution={r.why !== "removed_here"} quiet={r.why === "removed_here"}>
              <strong className="font-semibold">{r.title}</strong> {ruleWhy(r.why ?? "", r.channel)}
            </SumItem>
          ))}
        </ul>
      )}
    </Part>
  );
}

function Times({ report }: { report: Report }) {
  const { t } = useTranslation("movingIn");
  const steps = report.steps.filter((s) => s.started != null && s.ended != null);
  return (
    <Part id="time" title={t("report.sections.time")}>
      <dl className="flex flex-col border-t border-line">
        {steps.map((s) => (
          <div key={s.step} className="flex justify-between gap-4 border-b border-line py-2 text-base">
            <dt>{stepName(s.step)}</dt>
            <dd className="text-ink-soft tabular-nums">{duration((s.ended ?? 0) - (s.started ?? 0))}</dd>
          </div>
        ))}
        <div className="flex justify-between gap-4 border-b border-line py-2 text-base font-semibold">
          <dt>{t("report.inAll")}</dt>
          <dd className="tabular-nums">{duration(report.ended - report.started)}</dd>
        </div>
      </dl>
    </Part>
  );
}
