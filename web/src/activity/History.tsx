// Activity → History (specs/web.md#activity, DESIGN.md#activity): plays
// across the server the viewer may see, newest first, by day; filtered by
// profile, library and device (the address keeps them); earlier plays
// load as the list is scrolled, or with Show earlier plays; and at the foot how long plays are kept, with a link to change
// it. A row: the time, a 16:9 still, the title (a link to the work) with
// its year or episode and library, who, the device with how it played, and how long with
// Finished or where it stopped.
import { useInfiniteQuery } from "@tanstack/react-query";
import { useRef } from "react";
import { useTranslation } from "react-i18next";
import { Link, useSearchParams } from "react-router";
import { date, dayKey, duration, timeOfDay } from "../format";
import { episodeCode, episodePath } from "../shows/episodes";
import { Face } from "../signin/Face";
import { sized } from "../pictures";
import { Button, controlClass, EmptyState, Field, LoadMore, NamesLine, Problem, Skeleton } from "../ui";
import { VirtualList } from "../ui/VirtualList";
import { historyQuery, type HistoryFilter, type HistoryPage, type Play } from "./data";
import { isKeep } from "./kept";
import { percent } from "./Dashboard";

const FILTERS = ["profile", "library", "device"] as const;

/** A day's plays' height before it's measured. */
const DAY_HEIGHT = 300;

/** The plays in days, in the order they came. */
function byDay(plays: Play[]): { day: string; plays: Play[] }[] {
  const days: { day: string; plays: Play[] }[] = [];
  for (const play of plays) {
    const day = dayKey(play.started);
    const last = days[days.length - 1];
    if (last?.day === day) last.plays.push(play);
    else days.push({ day, plays: [play] });
  }
  return days;
}

export function History() {
  const { t } = useTranslation("activity");
  const [params, setParams] = useSearchParams();
  const filter: HistoryFilter = Object.fromEntries(
    FILTERS.flatMap((name) => (params.get(name) ? [[name, params.get(name) ?? ""]] : [])),
  );
  const filtering = Object.keys(filter).length > 0;
  const history = useInfiniteQuery(historyQuery(filter));
  const first = useRef<HTMLSelectElement>(null);
  const pages: HistoryPage[] = history.data?.pages ?? [];
  const plays = pages.flatMap((page) => page.items);
  const choices = pages[0]?.choices;
  const kept = pages[0]?.kept;

  const choose = (name: (typeof FILTERS)[number], value: string) => {
    const next = new URLSearchParams(params);
    if (value) next.set(name, value);
    else next.delete(name);
    setParams(next, { replace: true });
  };
  const clear = () => {
    setParams({}, { replace: true });
    first.current?.focus();
  };

  if (history.error && !history.data) return <Problem error={history.error} retry={() => void history.refetch()} />;
  if (history.isPending && !history.data) return <Skeleton className="h-96 w-full rounded-lg" />;
  // While another filter's plays come, the last filter's stay, the form
  // with them: no empty state from plays that aren't the answer.
  const waiting = history.isPlaceholderData;
  if (!filtering && plays.length === 0 && !waiting)
    return (
      <>
        <EmptyState icon="history" title={t("history.noneTitle")}>
          {t("history.none")}
        </EmptyState>
        <Kept kept={kept} />
      </>
    );

  const options = {
    profile: (choices?.profiles ?? []).map((p) => ({ value: p.id, label: p.name })),
    library: (choices?.libraries ?? []).map((l) => ({ value: l.id, label: l.name })),
    device: (choices?.devices ?? []).map((d) => ({ value: d, label: d })),
  };

  return (
    <div className="flex flex-col" aria-busy={history.isPlaceholderData || undefined}>
      <form
        className="hist-filters"
        role="search"
        aria-label={t("history.filters")}
        onSubmit={(event) => event.preventDefault()}
      >
        {FILTERS.map((name) => (
          <Field key={name} label={t(`history.${name}`)} required={false} className="hist-filter">
            {(control) => (
              <select
                {...control}
                ref={name === "profile" ? first : undefined}
                className={controlClass}
                value={filter[name] ?? ""}
                onChange={(event) => choose(name, event.target.value)}
              >
                <option value="">{t("history.all")}</option>
                {/* A filter from an old address that's no longer a choice still shows as chosen. */}
                {filter[name] && !options[name].some((o) => o.value === filter[name]) && (
                  <option value={filter[name]}>{filter[name]}</option>
                )}
                {options[name].map((option) => (
                  <option key={option.value} value={option.value}>
                    {option.label}
                  </option>
                ))}
              </select>
            )}
          </Field>
        ))}
        {filtering && (
          <Button kind="quiet" onClick={clear}>
            {t("history.clear")}
          </Button>
        )}
      </form>
      <p className="sr-only" role="status">
        {waiting ? "" : t("history.plays", { count: plays.length })}
      </p>
      {history.error && !history.isFetchNextPageError && (
        <Problem error={history.error} retry={() => void history.refetch()} />
      )}
      {plays.length === 0 && !waiting ? (
        <EmptyState
          icon="search"
          title={t("history.noMatchTitle")}
          action={
            <Button kind="secondary" onClick={clear}>
              {t("history.clear")}
            </Button>
          }
        >
          {t("history.noMatch")}
        </EmptyState>
      ) : (
        <VirtualList
          as="div"
          items={byDay(plays)}
          itemKey={({ day }) => day}
          estimate={DAY_HEIGHT}
          place={`history:${params}`}
        >
          {({ day, plays }) => <Day day={day} plays={plays} />}
        </VirtualList>
      )}
      {!waiting && <LoadMore list={history} className="hist-more" label={t("history.more")} />}
      <Kept kept={kept} />
    </div>
  );
}

/** A day's heading: "Today", "Yesterday", "Monday, November 17" (with its year when it's not this one's). */
export function useDayName(): (day: string) => string {
  const { t } = useTranslation("activity");
  return (day) => {
    const now = new Date();
    const today = dayKey(now);
    const yesterday = dayKey(new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1, 12));
    const [y, m, d] = day.split("-").map(Number);
    const noon = new Date(y ?? 1970, (m ?? 1) - 1, d ?? 1, 12);
    return day === today
      ? t("history.today")
      : day === yesterday
        ? t("history.yesterday")
        : date(
            noon,
            noon.getFullYear() === now.getFullYear()
              ? { weekday: "long", month: "long", day: "numeric" }
              : { weekday: "long", month: "long", day: "numeric", year: "numeric" },
          );
  };
}

function Day({ day, plays }: { day: string; plays: Play[] }) {
  const name = useDayName()(day);
  return (
    <section className="hist-day" aria-labelledby={`hd-${day}`}>
      <h2 id={`hd-${day}`}>{name}</h2>
      <ul className="hist-list">
        {plays.map((play) => (
          <Row key={play.id} play={play} />
        ))}
      </ul>
    </section>
  );
}

function Row({ play }: { play: Play }) {
  const { t } = useTranslation("activity");
  const work = play.work;
  const episode = work.show != null && work.season != null && work.episode != null;
  // An episode's row on its show's page, by the show's own order; its show, for one that has no place there.
  const place = work.place;
  const to = !work.show
    ? `/works/${work.id}`
    : place
      ? episodePath(work.show.id, place.season ?? 1, place.number)
      : `/works/${work.show.id}`;
  // The numbers it had then; the others in its file are known for those it has now.
  const also = place?.season === work.season && place?.number === work.episode ? place?.also_numbers : null;
  const title = episode ? (work.show?.name ?? work.title) : work.title;
  const about = [
    episode
      ? t("history.episode", { code: episodeCode(work.season!, work.episode, also), title: work.title })
      : work.year != null
        ? String(work.year)
        : null,
    play.library?.name ?? null,
  ]
    .filter(Boolean)
    .join(" · ");
  // Short of the end, unless it finished: "Stopped at 100%" would say both.
  const share =
    play.position_ms != null && play.duration_ms
      ? Math.min(99, Math.max(0, (play.position_ms / play.duration_ms) * 100))
      : null;
  const end =
    play.ended == null
      ? t("history.watchingNow")
      : play.finished
        ? t("history.finished")
        : share != null
          ? t("history.stoppedAt", { share: percent(share) })
          : null;
  const method = (["direct", "remux", "audio", "transcode"] as const).find((m) => m === play.method) ?? "direct";
  return (
    <li className="hist">
      <time dateTime={play.started}>{timeOfDay(new Date(play.started))}</time>
      {work.picture ? (
        <img
          className="hist-thumb"
          src={work.picture.address}
          {...sized(work.picture, "auto, 52px")}
          alt=""
          loading="lazy"
        />
      ) : (
        <span className="hist-thumb" aria-hidden="true" />
      )}
      <span className="hist-what">
        <strong>
          <Link className="hist-title" to={to} dir="auto">
            {title}
          </Link>
        </strong>
        {about && (
          <small>
            <NamesLine text={about} names={[work.title, play.library?.name]} />
          </small>
        )}
      </span>
      <span className="hist-who">
        <Face id={play.profile.id} name={play.profile.name} picture={play.profile.picture} className="size-6 text-xs" />
        <span dir="auto">{play.profile.name}</span>
      </span>
      <span className="hist-dev">
        <bdi>{play.device.name}</bdi>
        {/* A play brought from Plex: how Plex played it isn't known. */}
        <small>{play.device.kind === "plex" ? t("history.playedOnPlex") : t(`methods.${method}`)}</small>
      </span>
      <span className="hist-len">
        {/* A play brought from Plex of a copy whose length wasn't known says none. */}
        {play.device.kind === "plex" && play.played_ms === 0 ? null : duration(play.played_ms)}
        {end && <small>{end}</small>}
      </span>
    </li>
  );
}

/** How long plays are kept, and where that's changed. */
function Kept({ kept }: { kept?: string }) {
  const { t } = useTranslation("activity");
  if (!kept || !isKeep(kept)) return null;
  return (
    <p className="hist-kept">
      {t(`history.kept.${kept}`)}{" "}
      <Link to="/settings/server#server-history" className="tap-line underline underline-offset-2 hover:text-ink">
        {t("history.change")}
      </Link>
    </p>
  );
}
