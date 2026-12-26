// What … sees (DESIGN.md#the-limits-editor): the editor's proof, beside
// it on the desk and on a TV (sticky, on every tab), and over it on a
// phone, on Sees only, closed to its count with More. The count of works
// the profile reaches and a bar of it against the whole server; the limits
// in two groups, matching the tabs, what it sees and what it can do, each
// line leading to where it's changed; and Check a title, which says whether
// one work would be shown and why.
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { useEffect, useId, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { count } from "../format";
import { cx, Icon, NamesIn, Problem, Skeleton, type IconName } from "../ui";
import { useLiveSeesLine } from "../live/LiveLimits";
import { useDownloadsSeesLine } from "./DownloadsPart";
import { requestsOffered, useRequestOptions } from "../requests/data";
import { checkQuery, limitsQuery, seesQuery, type CheckedWork, type Limits } from "./data";
import { partId, type Part } from "./LimitsEditor";
import { goOnArrival, tabHref, toSection, useStacked, type LimitsTab } from "./tabs";

/** A line of the panel: what it's about, and its words. */
type PanelLine = { kind: string; text: string };

const lineIcons: Record<string, IconName> = {
  libraries: "libraries",
  age: "clock",
  unrated: "minus",
  hidden: "hidden",
  shown: "check",
  playing: "play",
  downloads: "download",
  live: "antenna",
  requests: "requests",
};

/** Where each line is changed: its section, and so its tab. */
const lineHome: Record<string, Part> = {
  libraries: "libraries",
  age: "age",
  unrated: "age",
  hidden: "labels",
  shown: "labels",
  playing: "playing",
  downloads: "downloads",
  live: "live",
  requests: "requests",
};
const canDoParts: Part[] = ["playing", "downloads", "live", "requests"];
const tabOfPart = (part: Part): LimitsTab => (canDoParts.includes(part) ? "can-do" : "sees");

/**
 * The editor and its panel: two columns on the desk and a TV, the panel
 * sticky beside every tab; on a phone, the panel over the editor on Sees
 * only, as its count isn't about the other tabs.
 */
export function LimitsLayout({ tab, main, panel }: { tab: LimitsTab; main: ReactNode; panel: ReactNode }) {
  const stacked = useStacked();
  // One tree either way, so crossing the width keeps what's being edited.
  return (
    <div
      data-nav-rows="off"
      className={cx(
        "items-start",
        stacked ? "flex flex-col gap-6" : "grid grid-cols-[minmax(0,1fr)_minmax(17.5rem,21.25rem)] gap-section",
      )}
    >
      <div className={cx("flex min-w-0 flex-col gap-6", stacked && "order-2 w-full")}>{main}</div>
      <div className={stacked ? "order-1 w-full" : "sticky top-24"} hidden={stacked && tab !== "sees"}>
        {panel}
      </div>
    </div>
  );
}

// Open or closed on a phone, for the visit.
let openOnPhone = false;

/** Forgets the panel was opened, for tests. */
export function forgetSeesOpened() {
  openOnPhone = false;
}

export function SeesPanel(props: { profile: string; name: string; base: string; tab: LimitsTab; admin?: boolean }) {
  const { profile, name } = props;
  const { t } = useTranslation("limits");
  const sees = useQuery({ ...seesQuery(profile), placeholderData: keepPreviousData });
  const own = useQuery(limitsQuery(profile));
  const stacked = useStacked();
  const [open, setOpen] = useState(openOnPhone);
  const shut = !open && stacked;
  const toggle = (next: boolean) => {
    openOnPhone = next;
    setOpen(next);
  };
  const id = useId();
  const info = own.data?.role === "member" ? own.data : undefined;
  // The labels the server's lines and reasons can name: this profile's and its main profile's, and
  // those since taken off, which a line still names until it's asked for again.
  const [labels, setLabels] = useState<string[]>([]);
  const added = [info?.limits, info?.within?.limits]
    .flatMap((l) => [...(l?.hidden ?? []), ...(l?.shown ?? [])])
    .filter((label) => !labels.includes(label));
  if (added.length) setLabels([...labels, ...added]);
  const downloads = useDownloadsSeesLine(info);
  const live = useLiveSeesLine(info?.limits, info?.within?.limits);
  const requests = useRequestsSeesLine(props.admin ? info?.limits : undefined);
  const lines = sees.data?.lines ?? [];
  const canDo = (line: PanelLine) => canDoParts.includes(lineHome[line.kind] ?? "libraries");
  const ours = lines.filter((line) => !canDo(line));
  const does: PanelLine[] = [
    ...lines.filter(canDo),
    ...(downloads ? [{ kind: "downloads", text: downloads }] : []),
    ...(live ? [{ kind: "live", text: live }] : []),
    ...(requests ? [{ kind: "requests", text: requests }] : []),
  ];
  const within = sees.data?.within;
  const where = (part: Part): Where => ({
    to: tabHref(props.base, tabOfPart(part)),
    section: partId(profile, part),
    here: tabOfPart(part) === props.tab,
  });
  // Closed on a phone on its way, so the section lands in view.
  const going = () => {
    if (stacked) toggle(false);
  };
  return (
    <aside
      aria-label={t("sees.label", { name })}
      className={cx("flex flex-col rounded-lg border border-line bg-sunken", stacked ? "gap-3 p-4" : "gap-4 p-5")}
    >
      <div className="flex items-center justify-between gap-3">
        <h2 className="font-display text-subheading">{t("sees.title", { name })}</h2>
        {stacked && (
          <button
            type="button"
            aria-expanded={open}
            aria-controls={`${id}-more`}
            onClick={() => toggle(!open)}
            className="inline-flex min-h-11 cursor-pointer items-center gap-1 rounded-md px-2 text-sm font-semibold text-ink-soft hover:bg-well"
          >
            {open ? t("sees.less") : t("sees.more")}
            <Icon
              name="down"
              className={cx("size-4 transition-transform motion-reduce:transition-none", open && "rotate-180")}
            />
          </button>
        )}
      </div>
      {sees.error && !sees.data && <Problem error={sees.error} retry={() => void sees.refetch()} />}
      {sees.isPending && <Skeleton className="h-32 w-full" />}
      {sees.data && (
        <div className="flex flex-col gap-2">
          <p className="text-base text-ink-soft">
            <strong className="font-display text-heading text-ink tabular-nums">{count(sees.data.works)}</strong>{" "}
            {t("sees.of", { of: count(sees.data.of), count: sees.data.of })}
          </p>
          <span aria-hidden="true" className="block h-1.5 overflow-hidden rounded-full bg-well">
            <span
              className="block h-full rounded-full bg-primary transition-[width] duration-400 ease-out motion-reduce:transition-none"
              style={{
                width: `${Math.max(2, sees.data.of ? (sees.data.works / sees.data.of) * 100 : 0).toFixed(1)}%`,
              }}
            />
          </span>
        </div>
      )}
      <div id={`${id}-more`} hidden={shut} className="flex flex-col gap-4">
        {sees.data && (
          <>
            <Lines lines={ours} labels={labels} where={where} onGo={going} />
            {within && (
              <Within main={within.name} lines={within.lines.filter((line) => !canDo(line))} labels={labels} />
            )}
            {(does.length > 0 || within?.lines.some(canDo)) && (
              <div role="group" aria-labelledby={`${id}-can`} className="flex flex-col gap-2 border-t border-line pt-4">
                <h3 id={`${id}-can`} className="text-sm font-semibold text-ink">
                  {t("sees.canDo", { name })}
                </h3>
                {does.length > 0 && <Lines lines={does} labels={labels} where={where} onGo={going} />}
                {within && <Within main={within.name} lines={within.lines.filter(canDo)} labels={labels} />}
              </div>
            )}
          </>
        )}
        <Check profile={profile} name={name} labels={labels} />
      </div>
    </aside>
  );
}

/**
 * Whether the profile may request, for an administrator: shown where
 * Requests is in the editor, once a library takes requests or while it's on.
 */
function useRequestsSeesLine(limits: Limits | undefined): string | null {
  const { t } = useTranslation("limits");
  const options = useRequestOptions();
  if (!limits || !requestsOffered(options, limits.wanting)) return null;
  return limits.wanting ? t("requests.line.on") : t("requests.line.off");
}

/** The main profile's lines in one of the groups, which come first; not changed here. */
function Within({ main, lines, labels }: { main: string; lines: PanelLine[]; labels: readonly string[] }) {
  const { t } = useTranslation("limits");
  if (lines.length === 0) return null;
  return (
    <div className="flex flex-col gap-2 border-t border-line pt-3">
      <p className="text-sm font-semibold text-ink-soft">{t("sees.within", { main })}</p>
      <Lines lines={lines} labels={labels} />
    </div>
  );
}

/** Where a line leads: its tab's address, its section, and whether that's the tab shown. */
type Where = { to: string; section: string; here: boolean };

/** Lines, each leading to where it's changed: its tab, then its section. */
function Lines({
  lines,
  labels,
  where,
  onGo,
}: {
  lines: PanelLine[];
  /** The labels the lines can name. */
  labels: readonly string[];
  /** Where each line leads; without it, lines are plain (the main profile's, not changed here). */
  where?: (part: Part) => Where;
  onGo?: () => void;
}) {
  const { t } = useTranslation("limits");
  return (
    <ul className="flex flex-col gap-1">
      {lines.map((line, n) => {
        const part = lineHome[line.kind];
        const icon = <Icon name={lineIcons[line.kind] ?? "info"} className="mt-0.5 size-4 shrink-0 text-ink-soft" />;
        if (!part || !where) {
          return (
            <li key={`${line.kind}-${n}`} className="flex items-start gap-2.5 px-2 py-1 text-sm text-ink">
              {icon}
              <span className="min-w-0 [overflow-wrap:anywhere]">
                <NamesIn text={line.text} names={labels} />
              </span>
            </li>
          );
        }
        const { to, section, here } = where(part);
        return (
          <li key={`${line.kind}-${n}`}>
            <Link
              to={to}
              onClick={(event) => {
                if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
                onGo?.();
                if (here) {
                  event.preventDefault();
                  // Once a phone's panel has closed above it, so the section stays in view.
                  requestAnimationFrame(() => toSection(section));
                } else goOnArrival(to, section);
              }}
              className="group -mx-2 flex items-start gap-2.5 rounded-sm px-2 py-1 text-sm text-ink no-underline hover:bg-well"
            >
              {icon}
              <span className="min-w-0 flex-1 [overflow-wrap:anywhere]">
                <NamesIn text={line.text} names={labels} />
                <span className="sr-only">{t("sees.changeIn", { section: t(`sees.sections.${part}`) })}</span>
              </span>
              <Icon
                name="right"
                className="mt-0.5 size-4 shrink-0 text-primary-strong opacity-0 transition-opacity group-hover:opacity-100 group-focus-visible:opacity-100 motion-reduce:transition-none pointer-coarse:opacity-100 [@media(hover:none)]:opacity-100"
              />
            </Link>
          </li>
        );
      })}
    </ul>
  );
}

/** Check a title: the works a title finds, and whether the profile sees each, with why. */
function Check({ profile, name, labels }: { profile: string; name: string; labels: readonly string[] }) {
  const { t } = useTranslation("limits");
  const id = useId();
  const [typed, setTyped] = useState("");
  const [asked, setAsked] = useState("");
  const [picked, setPicked] = useState<string | null>(null);
  // Enter picks the first work found for what's typed, once it's found.
  const [pickFirst, setPickFirst] = useState(false);
  // Asked once typing pauses.
  useEffect(() => {
    const wait = setTimeout(() => setAsked(typed.trim()), 300);
    return () => clearTimeout(wait);
  }, [typed]);
  const found = useQuery({
    ...checkQuery(profile, asked),
    enabled: asked.length > 0,
    placeholderData: keepPreviousData,
  });
  const items = asked ? (found.data?.items ?? []) : [];
  const chosen = items.find((w) => w.id === picked) ?? null;
  const first = asked && found.data && !found.isPlaceholderData ? (items[0]?.id ?? null) : undefined;
  useEffect(() => {
    if (!pickFirst || first === undefined) return;
    setPickFirst(false);
    if (first) setPicked(first);
  }, [pickFirst, first]);
  return (
    <form
      role="search"
      noValidate
      aria-labelledby={`${id}-label`}
      className="flex flex-col gap-1.5 border-t border-line pt-3"
      onSubmit={(event) => {
        event.preventDefault();
        setAsked(typed.trim());
        setPickFirst(true);
      }}
    >
      <label id={`${id}-label`} htmlFor={id} className="text-sm font-semibold text-ink-soft">
        {t("check.title")}
      </label>
      <span className="relative block">
        <input
          id={id}
          type="search"
          autoComplete="off"
          placeholder={t("check.placeholder")}
          value={typed}
          aria-describedby={`${id}-hint`}
          aria-controls={`${id}-results`}
          onChange={(event) => {
            setTyped(event.target.value);
            setPicked(null);
            setPickFirst(false);
          }}
          className="block h-12 w-full rounded-sm border border-line-control bg-raised pr-10 pl-3 text-md text-ink"
        />
        <Icon
          name="search"
          className="pointer-events-none absolute top-1/2 right-3 size-5 -translate-y-1/2 text-muted"
        />
      </span>
      <p id={`${id}-hint`} className="text-sm text-muted">
        {t("check.hint", { name })}
      </p>
      <ul id={`${id}-results`} aria-label={t("check.results")} className="flex flex-col">
        {asked && found.data && items.length === 0 && <li className="py-2 text-sm text-muted">{t("check.none")}</li>}
        {items.slice(0, 8).map((work) => (
          <li key={work.id}>
            <button
              type="button"
              aria-pressed={picked === work.id}
              onClick={() => {
                setPicked(work.id);
                setPickFirst(false);
              }}
              className={cx(
                "flex min-h-11 w-full cursor-pointer items-center gap-2 rounded-sm px-2 text-left text-md hover:bg-well",
                picked === work.id && "bg-well font-semibold",
              )}
            >
              <span className="min-w-0 flex-1 truncate text-left" dir="auto">
                {work.title}
              </span>
              {work.year != null && <span className="text-sm text-media-meta">{work.year}</span>}
            </button>
          </li>
        ))}
      </ul>
      {found.error && asked && <Problem error={found.error} />}
      <div aria-live="polite">{chosen && <Verdict work={chosen} name={name} labels={labels} />}</div>
    </form>
  );
}

function Verdict({ work, name, labels }: { work: CheckedWork; name: string; labels: readonly string[] }) {
  const { t } = useTranslation("limits");
  return (
    <div className="flex flex-col gap-2 rounded-md bg-raised p-3">
      <p className={cx("flex items-center gap-2 text-md", work.sees ? "text-primary-strong" : "text-danger")}>
        <Icon name={work.sees ? "check" : "close"} className="size-5" />
        <strong className="font-semibold">
          {work.sees ? t("check.sees", { name, title: work.title }) : t("check.hidden", { name })}
        </strong>
      </p>
      <ul className="flex flex-col gap-1.5">
        {work.reasons.map((reason, n) => (
          <li key={n} className="flex items-start gap-2 text-sm text-ink-soft">
            <Icon name={reason.against ? "minus" : "check"} className="mt-0.5 size-4" />
            <span className="min-w-0 [overflow-wrap:anywhere]">
              <NamesIn text={reason.text} names={labels} />
            </span>
          </li>
        ))}
      </ul>
    </div>
  );
}
