// What … sees (DESIGN.md#the-limits-editor): the editor's proof, beside
// it on the desk (sticky) and first on a phone. The count of works the
// profile reaches and a bar of it against the whole server, the limits
// as the server words them, and Check a title, which says whether one
// work would be shown and why. On a phone, a jump list to the editor's
// parts.
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { useEffect, useId, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { count, date } from "../format";
import { cx, Icon, Problem, Skeleton, type IconName } from "../ui";
import { LiveSeesLine } from "../live/LiveLimits";
import { checkQuery, limitsQuery, seesQuery, type CheckedWork, type SeesLine } from "./data";
import { partId, type Part } from "./LimitsEditor";

const lineIcons: Record<string, IconName> = {
  libraries: "libraries",
  age: "clock",
  unrated: "minus",
  hidden: "hidden",
  shown: "check",
  playing: "tv",
};

/** The editor and its panel: two columns on the desk, the panel first on a phone. */
export function LimitsLayout({ main, panel }: { main: ReactNode; panel: ReactNode }) {
  return (
    <div className="grid items-start gap-section wide:grid-cols-[minmax(0,1fr)_minmax(17.5rem,21.25rem)]">
      <div className="flex min-w-0 flex-col gap-6 max-wide:order-2">{main}</div>
      <div className="wide:sticky wide:top-24 max-wide:order-1">{panel}</div>
    </div>
  );
}

export function SeesPanel({ profile, name }: { profile: string; name: string }) {
  const { t } = useTranslation("limits");
  const sees = useQuery({ ...seesQuery(profile), placeholderData: keepPreviousData });
  const own = useQuery(limitsQuery(profile));
  const heading = useId();
  return (
    <aside aria-labelledby={heading} className="flex flex-col gap-4 rounded-lg border border-line bg-sunken p-5">
      <h2 id={heading} className="font-display text-subheading">
        {t("sees.title", { name })}
      </h2>
      {sees.error && !sees.data && <Problem error={sees.error} retry={() => void sees.refetch()} />}
      {sees.isPending && <Skeleton className="h-32 w-full" />}
      {sees.data && (
        <>
          <div className="flex flex-col gap-2">
            <p className="text-base text-ink-soft">
              <strong className="font-display text-heading text-ink tabular-nums">{count(sees.data.works)}</strong>{" "}
              {t("sees.of", { of: count(sees.data.of), count: sees.data.of })}
            </p>
            <span aria-hidden="true" className="block h-1.5 overflow-hidden rounded-full bg-well">
              <span
                className="block h-full rounded-full bg-primary transition-[width] duration-400 ease-out motion-reduce:transition-none"
                style={{ width: `${Math.max(2, sees.data.of ? (sees.data.works / sees.data.of) * 100 : 0).toFixed(1)}%` }}
              />
            </span>
          </div>
          <Lines lines={sees.data.lines} extra={own.data?.role === "member" && <LiveSeesLine limits={own.data.limits} top={own.data.within?.limits} />} />
          {sees.data.within && (
            <div className="flex flex-col gap-2 border-t border-line pt-3">
              <p className="text-sm font-semibold text-ink-soft">{t("sees.within", { main: sees.data.within.name })}</p>
              <Lines lines={sees.data.within.lines} />
            </div>
          )}
        </>
      )}
      <Jump profile={profile} />
      <Check profile={profile} name={name} />
    </aside>
  );
}

function Lines({ lines, extra }: { lines: SeesLine[]; extra?: ReactNode }) {
  return (
    <ul className="flex flex-col gap-2">
      {lines.map((line, n) => (
        <li key={`${line.kind}-${n}`} className="flex items-start gap-2.5 text-sm text-ink">
          <Icon name={lineIcons[line.kind] ?? "info"} className="mt-0.5 size-4 text-ink-soft" />
          <span>{line.kind === "age" ? withDates(line.text) : line.text}</span>
        </li>
      ))}
      {extra}
    </ul>
  );
}

/**
 * An age line's dates as the editor writes them ("April 1, 2027", in the
 * language shown) where the server wrote them as `2027-04-01`. Only an
 * age line's: a label's name is left as it was given.
 */
export function withDates(text: string): string {
  return text.replace(/\b(\d{4})-(\d{2})-(\d{2})\b/g, (written, year: string, month: string, day: string) => {
    const at = Date.UTC(Number(year), Number(month) - 1, Number(day));
    const then = new Date(at);
    if (then.getUTCFullYear() !== Number(year) || then.getUTCMonth() !== Number(month) - 1 || then.getUTCDate() !== Number(day)) return written;
    return date(at, { month: "long", day: "numeric", year: "numeric", timeZone: "UTC" });
  });
}

/** On a phone, a line of links to the editor's parts. */
function Jump({ profile }: { profile: string }) {
  const { t } = useTranslation("limits");
  const parts: Part[] = ["libraries", "age", "labels", "playing", "live"];
  const go = (part: Part) => {
    const heading = document.getElementById(partId(profile, part));
    if (!heading) return;
    heading.tabIndex = -1;
    heading.scrollIntoView?.({ block: "start" });
    heading.focus({ preventScroll: true });
  };
  return (
    <nav aria-label={t("sees.jump")} className="flex flex-wrap items-center gap-x-1.5 border-t border-line pt-3 text-sm text-muted wide:hidden">
      {parts.map((part, n) => (
        <span key={part} className="inline-flex items-center gap-1.5">
          {n > 0 && <span aria-hidden="true">·</span>}
          <button type="button" onClick={() => go(part)} className="min-h-11 cursor-pointer px-1 font-semibold text-primary-strong underline">
            {t(`sees.parts.${part}`)}
          </button>
        </span>
      ))}
    </nav>
  );
}

/** Check a title: the works a title finds, and whether the profile sees each, with why. */
function Check({ profile, name }: { profile: string; name: string }) {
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
  const found = useQuery({ ...checkQuery(profile, asked), enabled: asked.length > 0, placeholderData: keepPreviousData });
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
        <Icon name="search" className="pointer-events-none absolute top-1/2 right-3 size-5 -translate-y-1/2 text-muted" />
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
              <span className="min-w-0 flex-1 truncate">{work.title}</span>
              {work.year != null && <span className="text-sm text-media-meta">{work.year}</span>}
            </button>
          </li>
        ))}
      </ul>
      {found.error && asked && <Problem error={found.error} />}
      <div aria-live="polite">{chosen && <Verdict work={chosen} name={name} />}</div>
    </form>
  );
}

function Verdict({ work, name }: { work: CheckedWork; name: string }) {
  const { t } = useTranslation("limits");
  return (
    <div className="flex flex-col gap-2 rounded-md bg-raised p-3">
      <p className={cx("flex items-center gap-2 text-md", work.sees ? "text-primary-strong" : "text-danger")}>
        <Icon name={work.sees ? "check" : "close"} className="size-5" />
        <strong className="font-semibold">{work.sees ? t("check.sees", { name, title: work.title }) : t("check.hidden", { name })}</strong>
      </p>
      <ul className="flex flex-col gap-1.5">
        {work.reasons.map((reason, n) => (
          <li key={n} className="flex items-start gap-2 text-sm text-ink-soft">
            <Icon name={reason.against ? "minus" : "check"} className="mt-0.5 size-4" />
            <span>{reason.text}</span>
          </li>
        ))}
      </ul>
    </div>
  );
}
