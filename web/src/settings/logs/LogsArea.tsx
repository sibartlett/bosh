// Settings → Logs (specs/ops.md#logs, DESIGN.md#settings--logs,
// mockups/web/logs.js): the server's log and the transcoder's, read like a
// terminal (oldest first, opening on the newest line and following new
// ones), filtered by level, area, time and words; one request's lines from
// both logs; an area logging more for an hour; and copying what's shown
// for a support request, with placeholders for what's personal.
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type FocusEvent,
  type KeyboardEvent,
  type ReactNode,
} from "react";
import { flushSync } from "react-dom";
import { Trans, useTranslation } from "react-i18next";
import { Link, Navigate, NavLink, Route, Routes, useNavigate, useParams } from "react-router";
import { Failure, streamsEvents } from "../../api";
import { locale } from "../../i18n";
import { across, outward } from "../../navigation/direction";
import { useTvMode } from "../../shell/tv";
import {
  BareButton,
  Button,
  buttonClass,
  cx,
  Dialog,
  DialogCancel,
  Field,
  Icon,
  Notice,
  PHONE,
  Problem,
  Skeleton,
  Spinner,
  useMediaQuery,
} from "../../ui";
import { AreaHead, asError, useSay } from "../common";
import {
  AREAS,
  areaName,
  baseLevel,
  FIRST,
  followUrl,
  isRequestId,
  levelName,
  levelsQuery,
  live,
  lower,
  raise,
  readPage,
  requestQuery,
  requestText,
  supportLine,
  supportText,
  type Filters,
  type LevelChoice,
  type LogLine,
  type LogName,
  type LogPage,
  type Raise,
  type TimeChoice,
} from "./data";
import { dayKey, timeOfDay } from "../../format";
import "./logs.css";
import { placeName, PlacesCredit } from "../../places";

/** Lines kept while following, at most: the oldest go, and load again when scrolled to. */
const KEPT = 5000;
/** A line longer than this shows three lines of itself until it's opened. */
const LONG = 220;

const clock = () =>
  new Intl.DateTimeFormat(locale(), { hour: "2-digit", minute: "2-digit", second: "2-digit", hourCycle: "h23" });
const longDay = () => new Intl.DateTimeFormat(locale(), { month: "long", day: "numeric" });

function hms(iso: string): string {
  return clock().format(new Date(iso));
}

function millis(iso: string): string {
  return iso.slice(20, 23);
}

function useDayName() {
  const { t } = useTranslation("settings");
  /** A day's name; `inSentence`, "today" rather than "Today". */
  return (day: string, inSentence = false) => {
    const now = new Date();
    const today = dayKey(now);
    const yesterday = dayKey(new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1, 12));
    if (day === today) return inSentence ? t("logs.todayInSentence") : t("logs.today");
    if (day === yesterday) return inSentence ? t("logs.yesterdayInSentence") : t("logs.yesterday");
    return longDay().format(new Date(`${day}T12:00:00`));
  };
}

export function LogsArea() {
  // The filters stay as they were between the two logs, but for the area.
  const [filters, setFilters] = useState<Filters>(FIRST);
  return (
    <Routes>
      <Route index element={<LogView log="server" filters={filters} setFilters={setFilters} />} />
      <Route path="transcoder" element={<LogView log="transcoder" filters={filters} setFilters={setFilters} />} />
      <Route path="request/:id" element={<RequestRoute />} />
      <Route path="*" element={<Navigate to="/settings/logs" replace />} />
    </Routes>
  );
}

type Loaded = LogPage & { loadedAt: Date };

function LogView(props: { log: LogName; filters: Filters; setFilters: (f: Filters) => void }) {
  const { log } = props;
  // An area of the other log isn't one of this one's.
  const filters = useMemo(
    () =>
      props.filters.area === "all" || AREAS[log].includes(props.filters.area)
        ? props.filters
        : { ...props.filters, area: "all" },
    [log, props.filters],
  );
  const setFilters = props.setFilters;
  const { t } = useTranslation("settings");
  const say = useSay();
  // Phones scroll the page; wider screens, the lines' own area.
  const phone = useMediaQuery(PHONE);
  const tv = useTvMode();
  const [page, setPage] = useState<Loaded | null>(null);
  const [error, setError] = useState<Error | null>(null);
  const [following, setFollowingState] = useState(true);
  const followingRef = useRef(true);
  const [waiting, setWaiting] = useState(0);
  const [open, setOpen] = useState<Set<string>>(new Set());
  const fresh = useRef(new Set<string>());
  const [loadingEarlier, setLoadingEarlier] = useState(false);
  const [copied, setCopied] = useState<string | null>(null);
  const [filtersOpen, setFiltersOpen] = useState(false);
  const [raising, setRaising] = useState(false);
  const [flash, setFlash] = useState("");
  const levels = useQuery(levelsQuery);
  // The page shown, by when it was read: what's asked for it is its own.
  const current = useRef<Date | null>(null);
  const scrollRef = useRef<HTMLDivElement>(null);
  const paneRef = useRef<HTMLDivElement>(null);
  const toolsRef = useRef<HTMLDivElement>(null);
  const ignoreScroll = useRef(false);
  const anchor = useRef<{ height: number; top: number; from?: number } | null>(null);
  // A page just read opens on its newest line, following or not.
  const opening = useRef(true);
  const key = JSON.stringify([log, filters]);

  const setFollowing = useCallback((on: boolean) => {
    followingRef.current = on;
    setFollowingState(on);
    if (on) setWaiting(0);
  }, []);

  // The first page, newest last, again whenever what's asked changes.
  useEffect(() => {
    let gone = false;
    const at = new Date();
    setPage(null);
    opening.current = true;
    setError(null);
    setOpen(new Set());
    setCopied(null);
    setFollowing(live(filters));
    current.current = at;
    setLoadingEarlier(false);
    readPage(log, filters, at)
      .then((loaded) => !gone && setPage({ ...loaded, loadedAt: at }))
      .catch((failed: unknown) => !gone && setError(asError(failed)));
    return () => {
      gone = true;
    };
    // `key` is `log` and `filters`.
  }, [key]);

  // New lines, as they're written, from where the page ended.
  const end = page?.end;
  useEffect(() => {
    if (!end || !live(filters) || !streamsEvents()) return;
    // The lines shown, by place: a stream opened again sends its last again.
    const seen = new Set(page?.lines.map((line) => line.at));
    let from = end;
    let source: EventSource | null = null;
    let again: ReturnType<typeof setTimeout> | undefined;
    let wait = 3000;
    let closed = false;
    const open = () => {
      if (closed) return;
      source = new EventSource(followUrl(log, filters, from));
      source.addEventListener("line", (event) => {
        const line = JSON.parse((event as MessageEvent<string>).data) as LogLine;
        from = line.at;
        if (seen.has(line.at)) return;
        seen.add(line.at);
        fresh.current.add(line.at);
        setPage((was) => {
          if (!was) return was;
          let lines = [...was.lines, line];
          let earlier = was.earlier;
          if (lines.length > KEPT && followingRef.current) {
            lines = lines.slice(-Math.floor(KEPT * 0.8));
            earlier = lines[0]?.at ?? earlier;
          }
          const counts = was.counts && {
            errors: was.counts.errors + (line.level === "error" ? 1 : 0),
            warnings: was.counts.warnings + (line.level === "warn" ? 1 : 0),
            all: was.counts.all + 1,
          };
          return { ...was, lines, earlier, counts };
        });
        if (!followingRef.current) setWaiting((n) => n + 1);
      });
      source.addEventListener("transcoder", (event) => {
        const { connected } = JSON.parse((event as MessageEvent<string>).data) as { connected: boolean };
        setPage((was) => was && { ...was, transcoder_connected: connected });
      });
      source.addEventListener("open", () => (wait = 3000));
      // Dropped (a restart, the network): opened again from the last line
      // had, rather than by the browser from the page's end, waiting
      // longer each time; not at all once it's refused (signed out, or no
      // longer an administrator).
      source.addEventListener("error", () => {
        source?.close();
        if (closed) return;
        clearTimeout(again);
        again = setTimeout(() => {
          levelsQuery
            .queryFn()
            .then(open)
            .catch((failed: unknown) => {
              if (closed) return;
              if (failed instanceof Failure && (failed.status === 401 || failed.status === 403)) {
                // Refused: said, rather than looking as if it follows still.
                setError(failed);
                setFollowing(false);
                return;
              }
              source?.dispatchEvent(new Event("error"));
            });
        }, wait);
        wait = Math.min(wait * 2, 60_000);
      });
    };
    open();
    return () => {
      closed = true;
      clearTimeout(again);
      source?.close();
    };
    // Opened once per page: `end` is the first page's.
  }, [end]);

  const scroller = useCallback(
    (): HTMLElement | null => (phone ? (document.scrollingElement as HTMLElement | null) : scrollRef.current),
    [phone],
  );
  const atBottom = useCallback(() => {
    const el = scroller();
    if (!el) return true;
    // Phones: the bottom bar covers the page's foot.
    return el.scrollHeight - el.scrollTop - el.clientHeight < (phone ? 120 : 24);
  }, [phone, scroller]);
  /** Scrolls the lines to `top` without its counting as the reader's own. */
  const scrollQuietly = useCallback((el: HTMLElement, top: number) => {
    ignoreScroll.current = true;
    el.scrollTop = top;
    requestAnimationFrame(() => (ignoreScroll.current = false));
  }, []);
  const toBottom = useCallback(() => {
    const el = scroller();
    if (el) scrollQuietly(el, el.scrollHeight);
  }, [scroller, scrollQuietly]);

  // Desktop and TV: the lines' area fills the window down to its foot.
  const reading = useRef(false);
  const size = useCallback(() => {
    const pane = paneRef.current;
    const el = scrollRef.current;
    if (!pane || !el) return;
    if (phone) {
      pane.style.removeProperty("height");
      el.style.removeProperty("padding-bottom");
      return;
    }
    // A TV's zoom: the box's place is measured zoomed, its height set unzoomed.
    const zoom = parseFloat(getComputedStyle(document.documentElement).zoom) || 1;
    // From the page's own top: a small TV scrolls it to the lines, and back for the filters.
    const top = pane.getBoundingClientRect().top + scrollY;
    const room = (innerHeight - top) / zoom - 24;
    // A small TV's lines reach below its foot. Until they're being read, room under the newest keeps it on the screen:
    // whole, or from its start, under its day. The area is never too short for that start (with the 1px rules under the line and the area).
    const newest = el.lastElementChild?.querySelector<HTMLElement>(".lg-list > :last-child");
    const day = newest?.closest(".lg-day")?.querySelector<HTMLElement>(".lg-day-h");
    const row = newest?.querySelector<HTMLElement>(".lg-row");
    const start = tv && row && room < 240 ? row.offsetHeight + (day?.offsetHeight ?? 0) + 2 : 0;
    pane.style.height = `${Math.max(240, room, start)}px`;
    const least = Math.max(room + 16, (newest?.offsetHeight ?? 0) + (day?.offsetHeight ?? 0));
    // Read with the arrows: a pointer's press on a line would move it from under the pointer.
    const here = document.activeElement;
    reading.current = el.contains(here) && (reading.current || !!here?.matches(":focus-visible, [data-pad-focus] *"));
    const under = tv && newest && room < 240 && !reading.current ? el.clientHeight - least : 0;
    const padding = under > 0 ? `${under}px` : "";
    // Not between measuring for earlier lines and drawing them, or they'd lose the reader's place.
    if (padding === el.style.paddingBottom || anchor.current) return;
    const atNewest = followingRef.current || atBottom();
    el.style.paddingBottom = padding;
    if (atNewest) toBottom();
  }, [atBottom, phone, toBottom, tv]);
  useLayoutEffect(() => {
    size();
    addEventListener("resize", size);
    return () => removeEventListener("resize", size);
  });

  // Following stays on the newest when the lines' area or its lines change
  // size: the window, a font arriving, a line opened at the foot.
  useEffect(() => {
    const el = scroller();
    const inner = scrollRef.current;
    if (!el || !inner || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => {
      size();
      if (followingRef.current) toBottom();
    });
    // Its border box: the room under the newest is in its padding.
    observer.observe(inner, { box: "border-box" });
    for (const child of inner.children) observer.observe(child);
    return () => observer.disconnect();
  }, [scroller, size, toBottom, page]);

  // A bar under the toolbar ("Can't reach the server") takes its height from
  // the lines' area, rather than push the area past the page's foot: the lines
  // stay where they are on the screen, the newest or those being read. One in
  // sight with focus, at the area's top or foot, which the bar would push out of it, stays in it.
  useEffect(() => {
    if (phone || typeof ResizeObserver === "undefined") return;
    const bars = [...document.querySelectorAll<HTMLElement>("[data-tv=bar]")];
    const height = () => bars.reduce((all, bar) => all + bar.offsetHeight, 0);
    let was = height();
    const observer = new ResizeObserver(() => {
      const grown = height() - was;
      if (!grown) return;
      was += grown;
      const el = scrollRef.current;
      // Before the area grows, which can scroll lines near the end on its own.
      const top = el?.scrollTop ?? 0;
      const here = document.activeElement;
      const area = el?.getBoundingClientRect();
      const line = el?.contains(here) && here?.getBoundingClientRect();
      // The day's heading, which stays at the top, hides one behind it.
      const heading = here?.closest(".lg-day")?.querySelector(".lg-day-h")?.getBoundingClientRect();
      const seen =
        !!area && !!line && line.bottom > Math.max(area.top, heading?.bottom ?? 0) + 1 && line.top < area.bottom - 1;
      size();
      if (followingRef.current) toBottom();
      else if (el) {
        scrollQuietly(el, top + grown);
        if (seen) here!.scrollIntoView({ block: "nearest" });
      }
    });
    for (const bar of bars) observer.observe(bar);
    return () => observer.disconnect();
  }, [phone, size, toBottom, scrollQuietly]);

  const leftLines = (event: FocusEvent<HTMLElement>) => {
    if (!event.currentTarget.contains(event.relatedTarget)) size();
  };

  // Pinned to the newest while following; earlier lines added above keep the place.
  const lineCount = page?.lines.length ?? 0;
  useLayoutEffect(() => {
    const el = scroller();
    if (!el) return;
    if (anchor.current) {
      const { height, top, from } = anchor.current;
      anchor.current = null;
      scrollQuietly(el, el.scrollHeight - height + top);
      // Load earlier lines goes, or goes out of sight above them: focus goes on up to the nearest it
      // brought, or with no lines at all, to what can be done about that.
      if (from !== undefined) {
        const area = scrollRef.current;
        const row = area?.querySelectorAll<HTMLElement>(".lg-row")[Math.max(from - 1, 0)];
        (row ?? area?.querySelector<HTMLElement>(".lg-none button") ?? area)?.focus();
        // As going up to it with the arrows: the lines stay where it is.
        if (followingRef.current) setFollowing(false);
      }
    } else if (followingRef.current || (opening.current && lineCount > 0)) {
      opening.current = false;
      toBottom();
    }
  }, [lineCount, page?.earlier, scroller, setFollowing, toBottom, scrollQuietly]);

  const loadEarlier = useCallback(() => {
    if (!page?.earlier || loadingEarlier) return;
    setLoadingEarlier(true);
    const asked = page.loadedAt;
    readPage(log, filters, page.loadedAt, page.earlier)
      .then((more) => {
        // Asked for a page since replaced (another log, other filters).
        if (asked !== current.current) return;
        const el = scroller();
        const held = document.activeElement?.matches(".lg-top-load") && (more.lines.length > 0 || !more.earlier);
        if (el)
          anchor.current = { height: el.scrollHeight, top: el.scrollTop, from: held ? more.lines.length : undefined };
        setPage((was) => was && { ...was, lines: [...more.lines, ...was.lines], earlier: more.earlier });
      })
      .catch((failed: unknown) => asked === current.current && setError(asError(failed)))
      .finally(() => asked === current.current && setLoadingEarlier(false));
  }, [filters, loadingEarlier, log, page, scroller]);

  const onScroll = useCallback(() => {
    const el = scroller();
    if (!el || !page) return;
    if (el.scrollTop < 60) loadEarlier();
    if (ignoreScroll.current || !live(filters)) return;
    const bottom = atBottom();
    if (bottom !== followingRef.current) setFollowing(bottom);
  }, [atBottom, filters, loadEarlier, page, scroller, setFollowing]);
  useEffect(() => {
    if (!phone) return;
    addEventListener("scroll", onScroll, { passive: true });
    return () => removeEventListener("scroll", onScroll);
  }, [onScroll, phone]);

  const jump = () => {
    setFollowing(true);
    toBottom();
    const rows = paneRef.current?.querySelectorAll<HTMLElement>(".lg-row");
    rows?.[rows.length - 1]?.focus({ preventScroll: true });
  };

  // A remote's arrows in the lines: Up and Down a line at a time (moving up
  // through them stops following); Right reaches Jump to newest; Up from the
  // first line, the bar and then the filters.
  const onLinesKey = (event: KeyboardEvent<HTMLElement>) => {
    if (!event.key.startsWith("Arrow") || outward(event.key)) return;
    if (across(event.key)) {
      const button = paneRef.current?.querySelector<HTMLElement>(".lg-jump");
      if (button) {
        event.preventDefault();
        button.focus();
      }
      return;
    }
    event.preventDefault();
    // Every stop in the lines, in order: the rows, an opened line's
    // buttons, Load earlier lines, the empty state's button.
    const stops = [...(scrollRef.current?.querySelectorAll<HTMLElement>("button, a[href]") ?? [])].filter(
      (el) => el.offsetParent !== null && !(el as HTMLButtonElement).disabled,
    );
    const target = event.target as HTMLElement;
    const at = stops.indexOf(target);
    if (at === -1) {
      // The area itself: in at its newest.
      (stops.at(-1) ?? null)?.focus();
      return;
    }
    const next = stops[at + (event.key === "ArrowDown" ? 1 : -1)];
    if (next) {
      const newest = stops.filter((el) => el.classList.contains("lg-row")).at(-1);
      // Up within the newest line, once opened, isn't reading earlier ones.
      if (event.key === "ArrowUp" && live(filters) && newest && stops.indexOf(newest) >= at) {
        // Drawn first: Jump to newest takes room from the lines, and could cut the one focus goes to.
        flushSync(() => setFollowing(false));
        // A line cut at the top scrolls by so little that it still counts as the bottom.
        ignoreScroll.current = true;
        requestAnimationFrame(() => (ignoreScroll.current = false));
      }
      next.focus();
      next.scrollIntoView({ block: "nearest" });
    } else if (event.key === "ArrowUp") {
      const reachable = [...(toolsRef.current?.querySelectorAll<HTMLElement>("button, select, input") ?? [])].filter(
        (el) => el.offsetParent !== null,
      );
      const last = reachable.at(-1);
      last?.focus();
      if (!tv) return;
      // The page at its top again, as far as shows it.
      window.scrollTo(0, 0);
      last?.scrollIntoView({ block: "nearest" });
    }
  };

  const copy = async (where: string, text: () => Promise<string>, count: number) => {
    try {
      await navigator.clipboard.writeText(await text());
      setCopied(where);
      say(t("logs.copied", { count }).replace(/<\/?mono>/g, ""));
    } catch {
      say(t("logs.copyFailed"));
    }
  };

  const raised = (levels.data?.raised ?? []).filter((r) => r.log === log);
  const configured = levels.data?.configured ?? "info";
  const queryClient = useQueryClient();
  const changeLevels = (done: Promise<unknown>) =>
    done
      .then(() => queryClient.invalidateQueries({ queryKey: levelsQuery.queryKey }))
      .catch((failed: unknown) => setError(asError(failed)));

  const lines = page?.lines ?? [];
  const connected = page?.transcoder_connected !== false;
  const gone = log === "transcoder" && page !== null && !connected;
  const behind = live(filters) && !following && !gone;

  const tabs = (
    <nav className="section-links lg-tabs" aria-label={t("logs.which")}>
      <NavLink to="/settings/logs" end aria-current={log === "server" ? "page" : undefined}>
        {t("logs.server")}
      </NavLink>
      <NavLink to="/settings/logs/transcoder" aria-current={log === "transcoder" ? "page" : undefined}>
        {t("logs.transcoder")}
        {gone && (
          <span className="lg-tab-note">
            <span className="lg-wide">{t("logs.notConnected")}</span>
          </span>
        )}
      </NavLink>
    </nav>
  );

  return (
    <div className="lg flex flex-col" data-nav-fits="">
      <AreaHead
        area="logs"
        line={tv ? false : undefined}
        action={
          // Wider screens: the tabs beside the title, the filters a row of their own.
          <span className="lg-head-acts">
            {!phone && tabs}
            <Button kind="secondary" icon="raise" onClick={() => setRaising(true)}>
              {t("logs.logMore")}
            </Button>
          </span>
        }
      />
      {flash && <Notice tone="good" title={flash} className="mt-4" />}
      {phone && <div className="mt-4">{tabs}</div>}
      {gone && (
        <Notice
          tone="trouble"
          icon="offline"
          className="mt-4"
          title={
            lines.length
              ? t("logs.gone", { time: timeOfDay(new Date(lines[lines.length - 1]!.time)) })
              : t("logs.goneNow")
          }
          action={
            <Link to="/settings/playback" className={buttonClass("secondary")}>
              {t("logs.goToPlayback")}
            </Link>
          }
        >
          {t("logs.goneLine")}
        </Notice>
      )}
      {raised.map((r) => (
        <RaisedStrip
          key={`${r.area ?? "every"}`}
          raise={r}
          log={log}
          base={baseLevel(configured, r.area ?? null)}
          onAnother={() => void changeLevels(raise(log, r.area ?? null, r.level as "debug" | "trace"))}
          onBack={() => {
            const area = r.area ? areaName(log, r.area) : t("logs.raised.everyArea");
            const level = baseLevel(configured, r.area ?? null);
            void changeLevels(lower(log, r.area ?? null)).then(() => {
              setFlash(t("logs.raised.backSaid", { area, level }));
            });
          }}
        />
      ))}
      <div ref={toolsRef} className={cx("lg-tools mt-4", filtersOpen && "is-open")}>
        {phone && (
          <FilterSummary log={log} filters={filters} open={filtersOpen} onToggle={() => setFiltersOpen(!filtersOpen)} />
        )}
        <div className="lg-toprow">
          <FilterFields log={log} filters={filters} setFilters={setFilters} />
        </div>
        <Bar
          log={log}
          filters={filters}
          page={page}
          following={following}
          gone={gone}
          tv={tv}
          copied={copied === "all"}
          onLevel={(level) => setFilters({ ...filters, level })}
          onCopy={() => {
            const first = lines[0];
            const last = lines[lines.length - 1];
            if (page && first && last)
              void copy("all", () => supportText(log, filters, page.loadedAt, first.at, last.at), lines.length);
          }}
        />
      </div>
      <p className="sr-only" role="status">
        {page ? t("logs.count", { count: lines.length }) : ""}
      </p>
      <div ref={paneRef} className={cx("lg-pane", behind && "is-behind")}>
        <div
          ref={scrollRef}
          className="lg-scroll"
          tabIndex={0}
          role="region"
          aria-label={t("logs.lines")}
          onScroll={phone ? undefined : onScroll}
          onKeyDown={onLinesKey}
          onFocus={tv ? size : undefined}
          onBlur={tv ? leftLines : undefined}
          data-tv-arrows=""
          data-nav-last={following ? ".lg-row" : undefined}
        >
          {error && !page ? (
            <Problem error={error} className="m-4" />
          ) : !page ? (
            <div className="flex flex-col gap-2 p-2" aria-hidden="true">
              {Array.from({ length: 8 }, (_, n) => (
                <Skeleton key={n} className="h-6 w-full" />
              ))}
            </div>
          ) : !lines.length && !page.earlier ? (
            <NothingMatches log={log} filters={filters} page={page} setFilters={setFilters} />
          ) : (
            <>
              {error && <Problem error={error} className="m-2" />}
              <Top page={page} filters={filters} loading={loadingEarlier} onLoad={loadEarlier} />
              <Days
                lines={lines}
                open={open}
                fresh={fresh.current}
                tv={tv}
                copied={copied}
                onToggle={(at) => {
                  const next = new Set(open);
                  if (next.has(at)) next.delete(at);
                  else next.add(at);
                  setOpen(next);
                }}
                onCopyOne={(line) => void copy(line.at, () => supportLine(line.log, line.at), 1)}
              />
            </>
          )}
        </div>
        {behind && (
          <button type="button" className="lg-jump" onClick={jump}>
            <Icon name="down" className="size-[18px]" />
            <span>
              {t("logs.jump")}
              {waiting > 0 && <span className="lg-jump-n">{t("logs.jumpNew", { count: waiting })}</span>}
            </span>
          </button>
        )}
      </div>
      <RaiseDialog
        open={raising}
        log={log}
        configured={configured}
        onClose={() => setRaising(false)}
        onRaise={(area, level) => {
          setRaising(false);
          void changeLevels(raise(log, area, level)).then(() => {
            const until = timeOfDay(new Date(Date.now() + 3600e3));
            say(t("logs.raised.said", { area: area ? areaName(log, area) : t("logs.raised.everyArea"), time: until }));
          });
        }}
      />
    </div>
  );
}

function RaisedStrip(props: { raise: Raise; log: LogName; base: string; onAnother: () => void; onBack: () => void }) {
  const { t } = useTranslation("settings");
  const area = props.raise.area ? areaName(props.log, props.raise.area) : t("logs.raised.everyArea");
  const time = timeOfDay(new Date(props.raise.until));
  return (
    <div className="lg-raised mt-4" role="status">
      <Icon name="raise" className="size-[18px]" />
      <p>
        <Trans
          t={t}
          i18nKey={props.raise.level === "trace" ? "logs.raised.trace" : "logs.raised.debug"}
          values={{ area, time, level: props.base }}
          components={{ b: <strong /> }}
        />
      </p>
      <span className="lg-raised-acts">
        <Button kind="quiet" className="min-h-8" onClick={props.onAnother}>
          {t("logs.raised.another")}
        </Button>
        <Button kind="quiet" className="min-h-8" onClick={props.onBack}>
          {t("logs.raised.back", { level: props.base })}
        </Button>
      </span>
    </div>
  );
}

function FilterSummary(props: { log: LogName; filters: Filters; open: boolean; onToggle: () => void }) {
  const { t } = useTranslation("settings");
  const { filters } = props;
  const parts = [
    t(`logs.filters.levelShort.${filters.level}`),
    filters.area === "all" ? t("logs.filters.allAreas") : areaName(props.log, filters.area),
    t(`logs.filters.timeShort.${filters.time}`),
    filters.find.trim() ? `“${filters.find.trim()}”` : "",
  ].filter(Boolean);
  return (
    <button
      type="button"
      className="lg-sumline"
      aria-expanded={props.open}
      aria-controls="lg-filters"
      onClick={props.onToggle}
    >
      <Icon name="sliders" className="size-[18px]" />
      <span>{parts.join(" · ")}</span>
      <Icon name="down" className="chev size-[18px]" />
    </button>
  );
}

function FilterFields(props: { log: LogName; filters: Filters; setFilters: (f: Filters) => void }) {
  const { t } = useTranslation("settings");
  const navigate = useNavigate();
  const { filters, setFilters } = props;
  // Find's words are asked for once typing pauses.
  const [words, setWords] = useState(filters.find);
  useEffect(() => setWords(filters.find), [filters.find]);
  useEffect(() => {
    if (words === filters.find) return;
    const timer = setTimeout(() => setFilters({ ...filters, find: words }), 300);
    return () => clearTimeout(timer);
  }, [filters, setFilters, words]);
  const select = (label: string, value: string, choices: [string, string][], change: (value: string) => void) => (
    <Field label={label} className="lg-field">
      {(control) => (
        <span className="relative block">
          <select
            {...control}
            className={cx(control.className, "h-10 appearance-none pr-9")}
            value={value}
            onChange={(e) => change(e.target.value)}
          >
            {choices.map(([v, name]) => (
              <option key={v} value={v}>
                {name}
              </option>
            ))}
          </select>
          <Icon
            name="down"
            className="pointer-events-none absolute top-1/2 right-3 size-[18px] -translate-y-1/2 text-ink-soft"
          />
        </span>
      )}
    </Field>
  );
  const levels: LevelChoice[] = ["all", "info", "warn", "error"];
  const times: TimeChoice[] = ["15m", "hour", "today", "day", "week", "between"];
  return (
    <form
      id="lg-filters"
      className="lg-filters"
      role="search"
      aria-label={t("logs.filters.label")}
      onSubmit={(e) => e.preventDefault()}
    >
      {select(
        t("logs.filters.level"),
        filters.level,
        levels.map((l) => [l, t(`logs.filters.levelChoices.${l}`)]),
        (level) => setFilters({ ...filters, level: level as LevelChoice }),
      )}
      {select(
        t("logs.filters.area"),
        filters.area,
        [
          ["all", t("logs.filters.allAreas")],
          ...AREAS[props.log].map((a): [string, string] => [a, areaName(props.log, a)]),
        ],
        (area) => setFilters({ ...filters, area }),
      )}
      {select(
        t("logs.filters.time"),
        filters.time,
        times.map((time) => [time, t(`logs.filters.timeChoices.${time}`)]),
        (time) => {
          const now = new Date();
          const local = (d: Date) => new Date(d.getTime() - d.getTimezoneOffset() * 60e3).toISOString().slice(0, 16);
          const between =
            time === "between" && !filters.from
              ? { from: local(new Date(now.getTime() - 3600e3)), to: local(now) }
              : {};
          setFilters({ ...filters, time: time as TimeChoice, ...between });
        },
      )}
      <Field
        label={t("logs.filters.find")}
        className="lg-field lg-find"
        type="search"
        required={false}
        value={words}
        spellCheck={false}
        autoComplete="off"
        describedBy="lg-find-hint"
        onChange={(e) => {
          const value = e.target.value;
          // A request id opens that request's lines.
          if (isRequestId(value)) {
            setWords("");
            void navigate(`/settings/logs/request/${value.trim().toLowerCase()}`);
            return;
          }
          setWords(value);
        }}
      />
      <p className="sr-only" id="lg-find-hint">
        {t("logs.filters.findHint")}
      </p>
      {filters.time === "between" && (
        <div className="lg-between">
          <Field
            label={t("logs.filters.from")}
            className="lg-field"
            type="datetime-local"
            value={filters.from}
            onChange={(e) => setFilters({ ...filters, from: e.target.value })}
          />
          <Field
            label={t("logs.filters.to")}
            className="lg-field"
            type="datetime-local"
            value={filters.to}
            onChange={(e) => setFilters({ ...filters, to: e.target.value })}
          />
        </div>
      )}
    </form>
  );
}

function Bar(props: {
  log: LogName;
  filters: Filters;
  page: Loaded | null;
  following: boolean;
  gone: boolean;
  tv: boolean;
  copied: boolean;
  onLevel: (level: LevelChoice) => void;
  onCopy: () => void;
}) {
  const { t } = useTranslation("settings");
  const { filters, page } = props;
  const shown = page?.lines.length ?? 0;
  const counts = filters.level === "all" ? page?.counts : undefined;
  let state: ReactNode;
  if (props.gone) {
    state = (
      <p className="lg-state">
        <Icon name="clock" className="size-4" />
        <span>{t("logs.waiting")}</span>
      </p>
    );
  } else if (!live(filters)) {
    const at = (value: string) => (value ? timeOfDay(new Date(value)) : "…");
    state = (
      <p className="lg-state">
        <Icon name="clock" className="size-4" />
        <span>{t("logs.between", { count: shown, from: at(filters.from), to: at(filters.to) })}</span>
      </p>
    );
  } else {
    state = (
      <p className={cx("lg-state", props.following && "is-live")} aria-live="polite">
        <span className={cx("lg-dot", !props.following && "is-still")} aria-hidden="true" />
        <span>{props.following ? t("logs.following") : t("logs.reading")}</span>
      </p>
    );
  }
  return (
    <div className="lg-bar">
      {state}
      {counts && (counts.errors > 0 || counts.warnings > 0) && (
        <span className="lg-sums">
          {counts.errors > 0 && (
            <button type="button" className="lg-sum lv-error tap-room" onClick={() => props.onLevel("error")}>
              <Icon name="alert" className="size-3.5" />
              {t("logs.errors", { count: counts.errors })}
            </button>
          )}
          {counts.warnings > 0 && (
            <button type="button" className="lg-sum lv-warn tap-room" onClick={() => props.onLevel("warn")}>
              {t("logs.warnings", { count: counts.warnings })}
            </button>
          )}
        </span>
      )}
      <span className="lg-bar-end">
        {props.tv || !shown ? null : props.copied ? (
          <Copied count={shown} />
        ) : (
          <Button
            kind="quiet"
            className="lg-copy min-h-8"
            icon="copy"
            onClick={props.onCopy}
            aria-label={t("logs.copyLines", { count: shown })}
          >
            <span className="lg-wide">{t("logs.copyLines", { count: shown })}</span>
          </Button>
        )}
      </span>
    </div>
  );
}

function Copied({ count }: { count: number }) {
  const { t } = useTranslation("settings");
  return (
    <p className="lg-copied">
      <Icon name="check" className="size-4" />
      <span>
        <Trans t={t} i18nKey="logs.copied" values={{ count }} components={{ mono: <span className="font-mono" /> }} />
      </span>
    </p>
  );
}

function Top(props: { page: Loaded; filters: Filters; loading: boolean; onLoad: () => void }) {
  const { t } = useTranslation("settings");
  const dayName = useDayName();
  if (props.page.earlier) {
    return (
      <p className="lg-top is-more">
        {props.loading ? <Spinner className="size-4" /> : null}
        <BareButton className="lg-top-load tap-room" onClick={props.onLoad} disabled={props.loading}>
          {props.loading ? t("logs.loadingEarlier") : t("logs.loadEarlier")}
        </BareButton>
      </p>
    );
  }
  const reaches = props.page.reaches;
  const day = reaches ? dayName(dayKey(reaches), true) : "";
  const first = props.page.lines[0];
  // The window reaches past the log's oldest line: it starts here.
  const startsHere = reaches && first && first.time === reaches;
  return (
    <p className="lg-top">
      {!reaches
        ? t("logs.noFile")
        : startsHere
          ? t("logs.logStarts", { day })
          : t("logs.nothingEarlier", { when: t(`logs.when.${props.filters.time}`), day })}
    </p>
  );
}

function Days(props: {
  lines: LogLine[];
  open: Set<string>;
  fresh: Set<string>;
  tv: boolean;
  copied: string | null;
  source?: boolean;
  onToggle: (at: string) => void;
  onCopyOne: (line: LogLine) => void;
}) {
  const dayName = useDayName();
  const days: [string, LogLine[]][] = [];
  for (const line of props.lines) {
    const day = dayKey(line.time);
    const last = days[days.length - 1];
    if (last && last[0] === day) last[1].push(line);
    else days.push([day, [line]]);
  }
  const today = dayKey(new Date());
  const headed = days.length > 1 || days[0]?.[0] !== today;
  return (
    <>
      {days.map(([day, lines]) => (
        <section key={day} className="lg-day" aria-labelledby={`lgd-${day}`}>
          <h2 id={`lgd-${day}`} className={headed ? "lg-day-h" : "sr-only"}>
            {dayName(day)}
          </h2>
          <ol className={cx("lg-list", props.source && "lg-story")}>
            {lines.map((line) => (
              <Line
                key={`${line.log}-${line.at}`}
                line={line}
                open={props.open.has(line.at)}
                fresh={props.fresh.has(line.at)}
                tv={props.tv}
                source={props.source}
                copied={props.copied === line.at}
                onToggle={() => props.onToggle(line.at)}
                onCopy={() => props.onCopyOne(line)}
              />
            ))}
          </ol>
        </section>
      ))}
    </>
  );
}

function Line(props: {
  line: LogLine;
  open: boolean;
  fresh: boolean;
  tv: boolean;
  source?: boolean;
  copied: boolean;
  onToggle: () => void;
  onCopy: () => void;
}) {
  const { t } = useTranslation("settings");
  const dayName = useDayName();
  const { line, open } = props;
  const long = line.message.length > LONG;
  const id = `lg-${line.log}-${line.at}`;
  const fields = Object.entries(line.fields ?? {});
  return (
    <li
      className={cx(
        "lg-line",
        `lv-${line.level}`,
        `area-${line.area}`,
        open && "is-open",
        long && "is-long",
        props.fresh && "is-fresh",
      )}
    >
      <button
        type="button"
        className="lg-row ring-inside"
        aria-expanded={open}
        aria-controls={`${id}-more`}
        onClick={props.onToggle}
      >
        <time dateTime={line.time}>
          {hms(line.time)}
          {props.source && <small>.{millis(line.time)}</small>}
        </time>
        <span className="lg-lv">
          {line.level === "error" && <Icon name="alert" className="lg-lv-icon" />}
          {levelName(line.level)}
        </span>
        <span className="lg-area">
          {props.source && (
            <span className="lg-src">{line.log === "server" ? t("logs.server") : t("logs.transcoder")}</span>
          )}
          {areaName(line.log, line.area)}
        </span>
        <span className="lg-msg">
          <span className="lg-text">{line.message}</span>
          {fields.length > 0 && (
            <>
              {"  "}
              <span className="lg-fields">
                {fields.map(([k, v]) => (
                  <span key={k} className="lg-f">
                    <span className="k">{k}</span>
                    {typeof v === "string" ? v : JSON.stringify(v)}
                  </span>
                ))}
              </span>
            </>
          )}
          {long && !open && <span className="lg-cut">{t("logs.showWhole")}</span>}
        </span>
      </button>
      <div className="lg-more" id={`${id}-more`} hidden={!open}>
        <dl className="lg-facts">
          <div>
            <dt>{t("logs.facts.written")}</dt>
            <dd>
              {dayName(dayKey(line.time))}, {hms(line.time)}.{millis(line.time)}
            </dd>
          </div>
          <div>
            <dt>{t("logs.facts.file")}</dt>
            <dd>
              <span className="font-mono">
                {line.log === "server" ? t("logs.files.server") : t("logs.files.transcoder")}
              </span>
            </dd>
          </div>
          {line.place && (
            <div>
              <dt>{t("logs.facts.place")}</dt>
              <dd>{placeName(line.place)}</dd>
            </div>
          )}
          {line.request && (
            <div>
              <dt>{t("logs.facts.request")}</dt>
              <dd>
                <span className="lg-req font-mono">{line.request}</span>
              </dd>
            </div>
          )}
        </dl>
        {open && <PlacesCredit places={[line.place]} className="mt-2" />}
        <div className="lg-acts">
          {line.request && !props.source && (
            <Link
              to={`/settings/logs/request/${encodeURIComponent(line.request)}`}
              className={buttonClass("secondary", "min-h-8")}
            >
              <Icon name="link" className="size-4" />
              {t("logs.allOfRequest")}
            </Link>
          )}
          {!props.tv &&
            (props.copied ? (
              <Copied count={1} />
            ) : (
              <Button kind="quiet" icon="copy" className="min-h-8" onClick={props.onCopy}>
                {t("logs.copyOne")}
              </Button>
            ))}
        </div>
      </div>
    </li>
  );
}

function NothingMatches(props: { log: LogName; filters: Filters; page: Loaded; setFilters: (f: Filters) => void }) {
  const { t } = useTranslation("settings");
  const { filters } = props;
  const what = [
    t(`logs.none.${filters.level}`),
    filters.area === "all" ? "" : t("logs.none.from", { area: areaName(props.log, filters.area) }),
    filters.find.trim() ? t("logs.none.with", { words: filters.find.trim() }) : "",
    t(`logs.when.${filters.time}`),
  ]
    .filter(Boolean)
    .join(" ");
  const wider = props.page.counts?.all ?? 0;
  if (!props.page.reaches)
    return (
      <div className="lg-none">
        <Icon name="clock" className="size-5" />
        <p>
          <strong>{t("logs.noFile")}</strong>
        </p>
      </div>
    );
  return (
    <div className="lg-none">
      <Icon name="check" className="size-5" />
      <div>
        <p>
          <strong>{t("logs.none.sentence", { what })}</strong>
        </p>
        {filters.level !== "all" && wider > 0 ? (
          <Button kind="secondary" className="min-h-8" onClick={() => props.setFilters({ ...filters, level: "all" })}>
            {t("logs.none.showAll", { count: wider })}
          </Button>
        ) : (
          <Button kind="secondary" className="min-h-8" onClick={() => props.setFilters(FIRST)}>
            {t("logs.none.clear")}
          </Button>
        )}
      </div>
    </div>
  );
}

function RaiseDialog(props: {
  open: boolean;
  log: LogName;
  configured: string;
  onClose: () => void;
  onRaise: (area: string | null, level: "debug" | "trace") => void;
}) {
  const { t } = useTranslation("settings");
  const [area, setArea] = useState("all");
  const [level, setLevel] = useState<"debug" | "trace">("debug");
  useEffect(() => {
    if (props.open) {
      setArea(props.log === "server" ? "scan" : "streams");
      setLevel("debug");
    }
  }, [props.open, props.log]);
  const until = timeOfDay(new Date(Date.now() + 3600e3));
  return (
    <Dialog
      open={props.open}
      onClose={props.onClose}
      editor={{}}
      title={t("logs.raise.title")}
      description={t("logs.raise.lede", { level: baseLevel(props.configured, area === "all" ? null : area) })}
      actions={
        <>
          <DialogCancel kind="quiet">{t("cancel")}</DialogCancel>
          <Button kind="primary" type="submit" form="lg-raise-form">
            {t("logs.raise.submit", { time: until })}
          </Button>
        </>
      }
    >
      <form
        id="lg-raise-form"
        className="flex flex-col gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          props.onRaise(area === "all" ? null : area, level);
        }}
      >
        <Field label={t(props.log === "server" ? "logs.raise.areaOf_server" : "logs.raise.areaOf_transcoder")}>
          {(control) => (
            <span className="relative block">
              <select
                {...control}
                className={cx(control.className, "appearance-none pr-9")}
                value={area}
                onChange={(e) => setArea(e.target.value)}
              >
                {AREAS[props.log].map((a) => (
                  <option key={a} value={a}>
                    {areaName(props.log, a)}
                  </option>
                ))}
                <option value="all">{t("logs.raised.everyArea")}</option>
              </select>
              <Icon
                name="down"
                className="pointer-events-none absolute top-1/2 right-3 size-[18px] -translate-y-1/2 text-ink-soft"
              />
            </span>
          )}
        </Field>
        <fieldset className="flex flex-col gap-2">
          <legend className="mb-1.5 text-sm font-semibold text-ink-soft">{t("logs.raise.how")}</legend>
          <div className="lg-seg" role="radiogroup" aria-label={t("logs.raise.how")}>
            {(["debug", "trace"] as const).map((choice) => (
              <label key={choice} className={cx("lg-seg-option", level === choice && "is-on")}>
                <input
                  type="radio"
                  name="lg-raise-level"
                  value={choice}
                  checked={level === choice}
                  onChange={() => setLevel(choice)}
                />
                <span>{t(`logs.raise.${choice}`)}</span>
              </label>
            ))}
          </div>
          {level === "trace" && <p className="text-sm text-ink-soft">{t("logs.raise.traceHint")}</p>}
        </fieldset>
      </form>
    </Dialog>
  );
}

/* ---------- One request ---------- */

function RequestRoute() {
  const { id = "" } = useParams();
  return <RequestView key={id} id={id} />;
}

function RequestView({ id }: { id: string }) {
  const { t } = useTranslation("settings");
  const dayName = useDayName();
  const say = useSay();
  const tv = useTvMode();
  const found = useQuery(requestQuery(id));
  const [open, setOpen] = useState<Set<string>>(new Set());
  const [copied, setCopied] = useState<string | null>(null);
  const head = (
    <AreaHead
      area="logs"
      title={t("logs.request.title")}
      back={{ to: "/settings/logs", label: t("logs.request.back") }}
    />
  );
  if (found.error) {
    return (
      <div className="flex flex-col gap-section">
        {head}
        <Problem error={found.error} retry={() => void found.refetch()} />
      </div>
    );
  }
  if (!found.data) {
    return (
      <div className="flex flex-col gap-section">
        {head}
        <Skeleton className="h-48 w-full" />
      </div>
    );
  }
  const lines = found.data.lines;
  const copy = async (where: string, text: () => Promise<string>, count: number) => {
    try {
      await navigator.clipboard.writeText(await text());
      setCopied(where);
      say(t("logs.copied", { count }).replace(/<\/?mono>/g, ""));
    } catch {
      say(t("logs.copyFailed"));
    }
  };
  if (!lines.length) {
    const reaches = [found.data.server_reaches, found.data.transcoder_reaches].filter(Boolean).sort()[0];
    return (
      <div className="flex flex-col gap-section">
        {head}
        <div className="lg-none">
          <Icon name="search" className="size-5" />
          <div>
            <p>
              <strong>
                <Trans
                  t={t}
                  i18nKey="logs.request.notFound"
                  values={{ id }}
                  components={{ mono: <span className="font-mono break-all" /> }}
                />
              </strong>{" "}
              {reaches
                ? t("logs.request.notFoundLine", { day: dayName(dayKey(reaches), true) })
                : t("logs.request.notFoundNoLog")}
            </p>
            <Link to="/settings/logs" className={buttonClass("secondary", "min-h-8")}>
              {t("logs.request.whole")}
            </Link>
          </div>
        </div>
      </div>
    );
  }
  const first = lines[0]!;
  const last = lines[lines.length - 1]!;
  const inServer = lines.filter((l) => l.log === "server").length;
  const inTranscoder = lines.length - inServer;
  const worst = lines.some((l) => l.level === "error") ? "error" : lines.some((l) => l.level === "warn") ? "warn" : "";
  const route = lines.find((l) => l.route)?.route;
  return (
    <div className="lg flex flex-col">
      {head}
      <div className="lg-req-head mt-4">
        <p className="lg-req-what">
          <strong>{route ?? t("logs.request.some")}</strong>
        </p>
        <dl className="lg-facts lg-req-facts">
          <div>
            <dt>{t("logs.request.id")}</dt>
            <dd>
              <span className="lg-req font-mono">{id}</span>
            </dd>
          </div>
          <div>
            <dt>{t("logs.request.when")}</dt>
            <dd>
              {t("logs.request.whenRange", {
                day: dayName(dayKey(first.time)),
                from: hms(first.time),
                to: hms(last.time),
              })}
            </dd>
          </div>
          <div>
            <dt>{t("logs.request.lines")}</dt>
            <dd>
              {t("logs.request.inServer", { count: inServer })}
              {inTranscoder > 0 && t("logs.request.inTranscoder", { count: inTranscoder })}
            </dd>
          </div>
          <div>
            <dt>{t("logs.request.outcome")}</dt>
            <dd>
              {worst ? (
                <span className={cx("lg-worst", `lv-${worst}`)}>
                  {worst === "error" && <Icon name="alert" className="size-4" />}
                  {worst === "error" ? t("logs.request.error") : t("logs.request.warn")}
                </span>
              ) : (
                t("logs.request.fine")
              )}
            </dd>
          </div>
        </dl>
      </div>
      <div className="lg-bar">
        <p className="lg-state">
          <Icon name="list" className="size-4" />
          <span>{t("logs.request.story")}</span>
        </p>
        <span className="lg-bar-end">
          {tv ? null : copied === "all" ? (
            <Copied count={lines.length} />
          ) : (
            <Button
              kind="quiet"
              icon="copy"
              className="min-h-8"
              onClick={() => void copy("all", () => requestText(id), lines.length)}
            >
              {t("logs.copyLines", { count: lines.length })}
            </Button>
          )}
        </span>
      </div>
      <Days
        lines={lines}
        open={open}
        fresh={new Set()}
        tv={tv}
        copied={copied}
        source
        onToggle={(at) => {
          const next = new Set(open);
          if (next.has(at)) next.delete(at);
          else next.add(at);
          setOpen(next);
        }}
        onCopyOne={(line) => void copy(line.at, () => supportLine(line.log, line.at), 1)}
      />
    </div>
  );
}
