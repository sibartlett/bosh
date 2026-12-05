// `/live` (specs/web.md#live-tv; DESIGN.md#live-tv): the guide, opening on
// Your channels (Favorites, Recently watched and the pinned groups, or the
// administrators' Start here groups until the profile pins one) for a
// lineup of many groups, else every channel. With no provider,
// administrators get "Set up Live TV" and others are told it isn't set up
// yet; a profile Live TV is off for is told so. Recordings is a tab
// beside the guide for a profile that records (`/live/recordings`, with
// `/recorded` and `/rules`).
import { keepPreviousData, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link, Navigate, useLocation, useNavigate } from "react-router";
import { api, call, Failure, type Me } from "../api";
import { meQuery } from "../signin/session";
import { count } from "../format";
import { locale } from "../i18n";
import { isAdmin } from "../shell";
import { buttonClass, EmptyState, Icon, Problem, Skeleton } from "../ui";
import { myGroupsQuery } from "./data";
import { ChannelGrid } from "./guide/ChannelGrid";
import { pinQueue, told, type Pin } from "./guide/pins";
import { Guide } from "./guide/Guide";
import { Picker } from "./guide/Picker";
import { ProgramDialog } from "./guide/ProgramDialog";
import { OPEN_CAST_MENU_EVENT } from "../shell/DeviceMenu";
import {
  dayWindow,
  DAYS,
  firstView,
  PINS_AT_MOST,
  isMany,
  JUMP_AFTER_MS,
  layout,
  pinsOf,
  placeIn,
  sameView,
  sectionsOf,
  startQuery,
  type Groups,
  type Names,
  type Section,
  type Start,
  type View,
} from "./guide/views";
import { ChannelLogo, RegionTag } from "./parts";
import { twinRegion } from "./region";
import { timeOfDay } from "./player/data";
import { NoProvider } from "./Providers";
import { marksOf, rulesQuery, scheduleQuery, useRecords } from "./recordings/data";
import { RecordingsPage, type RecordingsTab } from "./recordings/RecordingsPage";
import { RuleDialog, type RuleOpening } from "./recordings/RuleDialog";
import type { ChannelView, ProgramView } from "./watch";
import "../work.css";
import "./guide/guide.css";
import "./recordings/recordings.css";

type Tab = "guide" | "channels" | RecordingsTab;

/** Channels Watched most lists, at most. */
const POPULAR = 4;

/** `list` with `pin` made, at most 8. */
function pinned(list: string[], pin: Pin): string[] {
  return pin.on
    ? [...list.filter((id) => id !== pin.group), pin.group].slice(0, PINS_AT_MOST)
    : list.filter((id) => id !== pin.group);
}

function tabOf(pathname: string): Tab {
  if (pathname.startsWith("/live/recordings/rules")) return "rules";
  if (pathname.startsWith("/live/recordings/recorded")) return "recorded";
  if (pathname.startsWith("/live/recordings")) return "coming";
  if (pathname.startsWith("/live/channels")) return "channels";
  return "guide";
}

export default function LivePage({ me }: { me: Me }) {
  const { t } = useTranslation("live");
  const admin = isAdmin(me);
  const groups = useQuery({ ...myGroupsQuery, retry: false });
  const status = groups.error instanceof Failure ? groups.error.status : null;
  const tab = tabOf(useLocation().pathname);
  const records = useRecords(groups.isSuccess);
  // The same question as `records`: when it failed, what went wrong, with Try again.
  const rules = useQuery({ ...rulesQuery, enabled: groups.isSuccess });
  if (groups.isPending) return <Skeleton className="h-64 w-full max-w-[44rem]" />;
  if (status === 403) {
    return (
      <EmptyState
        level={1}
        icon="antenna"
        title={t("page.offTitle", { name: me.profile.name })}
        action={
          <Link className={buttonClass("secondary")} to="/">
            {t("page.home")}
          </Link>
        }
      >
        {t("page.offLine")}
      </EmptyState>
    );
  }
  if (groups.error && status !== 503) return <Problem error={groups.error} retry={() => void groups.refetch()} />;
  if (status === 503 || !groups.data) {
    if (admin) return <NoProvider level={1} />;
    return (
      <EmptyState level={1} icon="antenna" title={t("page.notYetTitle")}>
        {t("page.notYetLine")}
      </EmptyState>
    );
  }
  if (groups.data.items.length === 0) {
    // A provider whose groups are yet to be chosen, or whose every group is
    // hidden: an administrator goes to Settings, which knows what's missing.
    if (admin) return <Navigate to="/settings/live-tv" replace />;
    return (
      <EmptyState level={1} icon="antenna" title={t("page.notYetTitle")}>
        {t("page.notYetLine")}
      </EmptyState>
    );
  }
  const watching = tab === "guide" || tab === "channels";
  if (!watching && records === false) return <Navigate to="/live" replace />;
  return (
    <div className="lv-page">
      <div className="library-head lv-head">
        <div className="library-name">
          <Icon name="antenna" />
          <h1>{t("area")}</h1>
        </div>
        <nav className="section-links" aria-label={t("area")}>
          <Link to="/live" aria-current={tab === "guide" ? "page" : undefined}>
            {t("liveTabs.guide")}
          </Link>
          <Link to="/live/channels" aria-current={tab === "channels" ? "page" : undefined}>
            {t("liveTabs.channels")}
          </Link>
          {records && (
            <Link to="/live/recordings" aria-current={!watching ? "page" : undefined}>
              {t("liveTabs.recordings")}
            </Link>
          )}
        </nav>
      </div>
      {watching ? (
        // Its own for each profile: what one profile asked (a pin still to send) is never sent as the next.
        <GuidePage
          key={me.profile.id}
          grid={tab === "channels"}
          groups={groups.data}
          admin={admin}
          profile={me.profile.id}
          records={records === true}
        />
      ) : records ? (
        <RecordingsPage tab={tab} profile={me.profile.id} admin={admin} />
      ) : rules.error ? (
        <Problem error={rules.error} retry={() => void rules.refetch()} />
      ) : (
        <Skeleton className="h-64 w-full max-w-[44rem]" />
      )}
    </div>
  );
}

function GuidePage({
  grid,
  groups,
  admin,
  profile,
  records,
}: {
  /** The channel grid, in place of the guide. */
  grid: boolean;
  groups: Groups;
  admin: boolean;
  profile: string;
  records: boolean;
}) {
  const { t } = useTranslation("live");
  const client = useQueryClient();
  const navigate = useNavigate();
  const start = useQuery({ ...startQuery, retry: false });
  const many = isMany(groups);
  const [view, setView] = useState<View>(() => firstView(groups));
  const [day, setDay] = useState(0);
  const [findText, setFindText] = useState("");
  const [find, setFind] = useState("");
  useEffect(() => {
    const wait = setTimeout(() => setFind(findText), 300);
    return () => clearTimeout(wait);
  }, [findText]);
  const [picker, setPicker] = useState(false);
  const [program, setProgram] = useState<{ channel: ChannelView; program: ProgramView } | null>(null);
  const [rule, setRule] = useState<RuleOpening | null>(null);
  // The profile's own recordings, marked in the guide.
  const schedule = useQuery({ ...scheduleQuery, enabled: records });
  const marks = useMemo(() => marksOf(schedule.data?.items, profile), [schedule.data, profile]);
  const [goTo, setGoTo] = useState<{ row: number; n: number } | null>(null);
  // Stars changed here, until the guide is read again.
  const [stars, setStars] = useState<ReadonlyMap<string, boolean>>(new Map());
  const window = useMemo(() => dayWindow(day), [day]);
  const names: Names = {
    favorites: t("guide.favorites"),
    recent: t("guide.recent"),
    every: t("guide.every"),
    found: t("guide.found"),
    noGroup: t("channels.noGroup"),
  };
  const total = groups.items.reduce((sum, g) => sum + g.channels, 0);
  const byId = new Map(groups.items.map((g) => [g.id, g]));

  // ---- A star ----
  const star = async (channel: ChannelView, on: boolean) => {
    setStars((was) => new Map(was).set(channel.id, on));
    const request = on
      ? api.PUT("/api/v1/live/channels/{id}/favorite", { params: { path: { id: channel.id } } })
      : api.DELETE("/api/v1/live/channels/{id}/favorite", { params: { path: { id: channel.id } } });
    try {
      await call(request);
      setSaid(on ? t("guide.starred", { name: channel.name }) : t("guide.unstarred", { name: channel.name }));
      await client.invalidateQueries({ queryKey: ["live", "groups"] });
      await client.invalidateQueries({ queryKey: ["live", "guide"] });
      setStars((was) => {
        const next = new Map(was);
        next.delete(channel.id);
        return next;
      });
    } catch (failed) {
      setStars((was) => new Map(was).set(channel.id, !on));
      setSaid(failed instanceof Error ? failed.message : String(failed));
    }
  };
  const [said, setSaid] = useState("");

  // ---- A pin ----
  // Each pin is drawn at once and sent in turn, the whole list each time,
  // made from the last list the server took: one refused isn't sent again
  // by the next. What's drawn is the server's answer with the pins still
  // to send on it, so a refetch meanwhile (the window refocused) undoes
  // none. They go on when the guide does (a channel opened), and a guide
  // opened again joins them; after a switch of profile, none is sent as the
  // next profile's.
  const pinning = pinQueue(profile);
  const switched = () => {
    const now = client.getQueryData<Me>(meQuery.queryKey)?.profile.id;
    return now !== undefined && now !== profile;
  };
  // The pins still being sent, drawn by every guide of this profile's, one opened again too.
  const [pending, setPending] = useState<readonly Pin[]>(() => [...pinning.asked]);
  useEffect(() => {
    const listener = () => setPending([...pinning.asked]);
    pinning.listeners.add(listener);
    listener();
    return () => {
      pinning.listeners.delete(listener);
    };
  }, [pinning]);
  const pin = (group: string, on: boolean) => {
    const q = pinning;
    const asked: Pin = { group, on };
    q.asked.push(asked);
    told(q);
    const name = byId.get(group)?.name ?? "";
    // Answered or not sent: off the list, and once the last is, the server's list read again.
    const done = async (sent: boolean) => {
      q.asked = q.asked.filter((p) => p !== asked);
      const last = q.asked.length === 0;
      const taken = last ? q.taken : null;
      if (last) q.taken = null;
      if (!sent) return told(q);
      // The last sent: what the server took is drawn until it's read again.
      if (taken && taken.length > 0)
        client.setQueryData<Start>(startQuery.queryKey, (was) => (was ? { ...was, groups: taken, pinned: true } : was));
      told(q);
      if (!last) return;
      await Promise.all([
        client.invalidateQueries({ queryKey: ["live", "start"] }),
        client.invalidateQueries({ queryKey: ["live", "groups"] }),
      ]);
    };
    q.chain = q.chain.then(async () => {
      if (switched()) return done(false);
      const next = pinned(q.taken ?? pinsOf(client.getQueryData<Start>(startQuery.queryKey)), asked);
      try {
        await call(api.PUT("/api/v1/live/pins", { body: { groups: next } }));
        q.taken = next;
        setSaid(on ? t("picker.pinned", { name }) : t("picker.unpinned", { name }));
      } catch (failed) {
        setSaid(failed instanceof Error ? failed.message : String(failed));
      }
      await done(!switched());
    });
  };
  const startShown = useMemo((): Start | undefined => {
    if (!start.data || pending.length === 0) return start.data;
    const base = pinning.taken ?? pinsOf(start.data);
    const groups = pending.reduce(pinned, base);
    // None left: the administrators' Start here comes back, as the server says.
    return groups.length > 0 ? { ...start.data, groups, pinned: true } : start.data;
  }, [start.data, pending]);
  const sections = useMemo(() => sectionsOf(view, groups, startShown, find, names), [view, groups, startShown, find]);

  // ---- A number typed: "Channel 104", then to it ----
  const [typed, setTyped] = useState<{ text: string; missing: boolean } | null>(null);
  const buffer = useRef("");
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const jump = async (number: string) => {
    const tryIn = async (list: Section[]) => {
      const l = layout(list, 1, 0, 0);
      for (let i = 0; i < list.length; i++) {
        const section = list[i]!;
        if ((section.total ?? 0) === 0 || section.kind === "found") continue;
        const place = await placeIn(section.filter, number);
        if (place !== null) return l.rowStart[i]! + place;
      }
      return null;
    };
    try {
      const here = await tryIn(sections);
      if (here !== null) {
        setTyped(null);
        setGoTo((g) => ({ row: here, n: (g?.n ?? 0) + 1 }));
        return;
      }
      // Else in every channel.
      const all: View = { kind: "all" };
      const everywhere = sectionsOf(all, groups, startShown, "", names);
      const there = await tryIn(everywhere);
      if (there !== null) {
        setFindText("");
        setFind("");
        setView(all);
        setTyped(null);
        setGoTo((g) => ({ row: there, n: (g?.n ?? 0) + 1 }));
        return;
      }
    } catch {
      // Said as not found.
    }
    setTyped({ text: number, missing: true });
    timer.current = setTimeout(() => setTyped(null), 1600);
  };
  const jumpRef = useRef(jump);
  jumpRef.current = jump;
  useEffect(() => {
    // The grid has no rows to go to: a number is typed on the guide.
    if (grid) return;
    const listener = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.ctrlKey || event.metaKey || event.altKey) return;
      const target = event.target instanceof Element ? event.target : null;
      if (target?.closest("input, select, textarea, dialog, .player:not(.mini)")) return;
      if (document.querySelector("dialog[open], .player:not(.mini)")) return;
      if (/^[0-9]$/.test(event.key) || (event.key === "." && buffer.current)) {
        event.preventDefault();
        clearTimeout(timer.current);
        buffer.current = (buffer.current + event.key).slice(0, 8);
        setTyped({ text: buffer.current, missing: false });
        timer.current = setTimeout(() => {
          const number = buffer.current;
          buffer.current = "";
          void jumpRef.current(number);
        }, JUMP_AFTER_MS);
      } else if (event.key === "Enter" && buffer.current) {
        event.preventDefault();
        clearTimeout(timer.current);
        const number = buffer.current;
        buffer.current = "";
        void jumpRef.current(number);
      } else if (event.key === "Escape" && buffer.current) {
        clearTimeout(timer.current);
        buffer.current = "";
        setTyped(null);
      }
    };
    document.addEventListener("keydown", listener);
    return () => {
      document.removeEventListener("keydown", listener);
      clearTimeout(timer.current);
    };
  }, [grid]);

  // ---- The pills ----
  const choose = (next: View) => {
    setView(next);
    setFindText("");
    setFind("");
  };
  const pill = (key: string, next: View, label: ReactNode) => (
    <button
      key={key}
      type="button"
      className="lv-pill"
      aria-pressed={sameView(view, next) && !find}
      onClick={() => choose(next)}
    >
      {label}
    </button>
  );
  const groupLabel = (id: string) => {
    const g = byId.get(id);
    return (
      <>
        <RegionTag region={g?.region} className="lv-region" />
        {g?.name || t("channels.noGroup")}
      </>
    );
  };
  let pills: ReactNode = null;
  if (many) {
    const quick = startShown?.groups ?? [];
    const chosen = view.kind === "group" && !quick.includes(view.id) ? view.id : null;
    pills = (
      <div className="lv-groups lv-groups-many" role="group" aria-label={t("guide.show")}>
        <button type="button" className="lv-pill lv-pill-groups" aria-haspopup="dialog" onClick={() => setPicker(true)}>
          <Icon name="guide" className="lv-icon" />
          {t("guide.groups")}
          <small>{count(groups.items.length)}</small>
        </button>
        {pill("start", { kind: "start" }, t("guide.yours"))}
        {view.kind === "all" && pill("all", { kind: "all" }, t("guide.every"))}
        {chosen && pill(`g:${chosen}`, { kind: "group", id: chosen }, groupLabel(chosen))}
        {pill(
          "favorites",
          { kind: "favorites" },
          <>
            <Icon name="star" className="lv-icon fill-current" />
            {t("guide.favorites")}
          </>,
        )}
        {pill("recent", { kind: "recent" }, t("guide.recent"))}
        {quick.filter((id) => byId.has(id)).map((id) => pill(`g:${id}`, { kind: "group", id }, groupLabel(id)))}
      </div>
    );
  } else if (groups.items.length > 1) {
    pills = (
      <div className="lv-groups" role="group" aria-label={t("guide.show")}>
        {pill("all", { kind: "all" }, t("guide.all"))}
        {pill(
          "favorites",
          { kind: "favorites" },
          <>
            <Icon name="star" className="lv-icon fill-current" />
            {t("guide.favorites")}
          </>,
        )}
        {pill("recent", { kind: "recent" }, t("guide.recent"))}
        {groups.items.map((g) => pill(`g:${g.id}`, { kind: "group", id: g.id }, groupLabel(g.id)))}
      </div>
    );
  }

  // A first look: nothing starred, watched or pinned.
  const first =
    many &&
    view.kind === "start" &&
    !find &&
    !!startShown &&
    groups.favorites === 0 &&
    groups.recent === 0 &&
    !startShown.pinned;
  // Watched most in the home this week, beside the first look.
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const every = setInterval(() => setNow(Date.now()), 30_000);
    return () => clearInterval(every);
  }, []);
  const hour = Math.floor(now / 3_600_000) * 3_600_000;
  const watchedMost = useQuery({
    queryKey: ["live", "guide", "watched-most", hour],
    enabled: first,
    staleTime: 60_000,
    placeholderData: keepPreviousData,
    retry: false,
    queryFn: () =>
      call(
        api.GET("/api/v1/live/guide", {
          params: { query: { watched_most: true, limit: POPULAR, from: hour, to: hour + 2 * 3_600_000 } },
        }),
      ),
  });
  const popular = first ? (watchedMost.data?.rows ?? []) : [];
  const found = sections[0]?.kind === "found";
  const dayDate = new Date(window.day);
  const dayName =
    day === 0
      ? t("guide.today")
      : day === 1
        ? t("guide.tomorrow")
        : dayDate.toLocaleDateString(locale(), { weekday: "long" });
  const dayLine = dayDate.toLocaleDateString(locale(), { month: "long", day: "numeric" });
  const noneLine = (section: Section) =>
    section.kind === "favorites"
      ? t("guide.noneFavorites")
      : section.kind === "recent"
        ? t("guide.noneRecent")
        : section.kind === "found"
          ? t("guide.noneFound")
          : t("guide.noneYet");

  return (
    <>
      <div className="lv-controls">
        <div className="lv-bar">
          {grid ? (
            <p className="lv-bar-note">{t("grid.onNowAt", { time: timeOfDay(now) })}</p>
          ) : (
            <>
              <div className="lv-day" role="group" aria-label={t("guide.day")}>
                <button
                  type="button"
                  className="lv-icon-btn"
                  aria-label={t("guide.earlier")}
                  aria-disabled={day === 0 || undefined}
                  onClick={() => day > 0 && setDay(day - 1)}
                >
                  <Icon name="left" className="lv-icon" />
                </button>
                <span className="lv-day-name" aria-live="polite">
                  <strong>{dayName}</strong>
                  <small>{dayLine}</small>
                </span>
                <button
                  type="button"
                  className="lv-icon-btn"
                  aria-label={t("guide.later")}
                  aria-disabled={day === DAYS - 1 || undefined}
                  onClick={() => day < DAYS - 1 && setDay(day + 1)}
                >
                  <Icon name="right" className="lv-icon" />
                </button>
              </div>
              <button
                type="button"
                className="lv-btn secondary small lv-now"
                onClick={() => {
                  setDay(0);
                  setGoTo((g) => ({ row: 0, n: (g?.n ?? 0) + 1 }));
                }}
              >
                <Icon name="clock" className="lv-icon" />
                {t("guide.now")}
              </button>
            </>
          )}
          <label className="lv-find">
            <Icon name="search" className="lv-icon" />
            <input
              type="search"
              placeholder={t("guide.find")}
              aria-label={t("guide.findLabel")}
              value={findText}
              onChange={(event) => setFindText(event.target.value)}
            />
          </label>
        </div>
        {pills}
      </div>
      {first && (
        <section className={popular.length > 0 ? "lv-start has-pop" : "lv-start"} aria-labelledby="lv-start-h">
          <div className="lv-start-text">
            <h2 id="lv-start-h">{t("first.title", { count: total, shown: count(total) })}</h2>
            <p>
              {startShown.groups.length > 0 ? t("first.line") : t("first.lineNoPicks")}
              {/* A number is typed on the guide; on the grid, once it's built there. */}
              {!grid && ` ${t("first.typeNumber")}`}
            </p>
            <div className="lv-start-ways">
              <button type="button" className="lv-btn secondary" onClick={() => setPicker(true)}>
                <Icon name="guide" className="lv-icon" />
                {t("first.browse", { count: groups.items.length, shown: count(groups.items.length) })}
              </button>
            </div>
          </div>
          {popular.length > 0 && (
            <div className="lv-start-pop">
              <h3>{t("first.watchedMost")}</h3>
              <ul>
                {popular.map((row) => {
                  const c = row.channel;
                  const region = twinRegion(c);
                  const on = row.programs.find((p) => p.start <= now && now < p.stop);
                  return (
                    <li key={c.id}>
                      <Link
                        to={`/live/watch/${c.id}`}
                        state={{ name: c.name, number: c.number, logo: c.logo, group: c.group }}
                      >
                        <ChannelLogo id={c.id} name={c.name} logo={c.logo} offline={c.offline} className="lv-logo" />
                        <span>
                          <b>
                            {c.number && `${c.number} `}
                            <RegionTag region={region} className="lv-region" />
                            {c.name}
                          </b>
                          <small>
                            {on ? on.title : row.programs.length === 0 ? t("guide.noGuide") : t("grid.nothing")}
                          </small>
                        </span>
                      </Link>
                    </li>
                  );
                })}
              </ul>
            </div>
          )}
        </section>
      )}
      {found && sections[0]?.total === 0 ? (
        <EmptyState
          level={2}
          icon="search"
          title={t("guide.noneCalled", { find })}
          action={
            <button type="button" className={buttonClass("secondary")} onClick={() => setFindText("")}>
              {t("guide.showEvery")}
            </button>
          }
        >
          {t("guide.noneCalledLine")}
        </EmptyState>
      ) : sections.length === 0 ? (
        <p className="lv-sect-none">{t("guide.noneYet")}</p>
      ) : grid ? (
        <ChannelGrid
          sections={sections}
          capped={sections.length > 1}
          noneLine={noneLine}
          onSeeAll={(section) =>
            choose(
              section.kind === "favorites"
                ? { kind: "favorites" }
                : section.kind === "recent"
                  ? { kind: "recent" }
                  : section.filter.group
                    ? { kind: "group", id: section.filter.group }
                    : { kind: "all" },
            )
          }
          onStar={(channel, on) => void star(channel, on)}
          stars={stars}
          marks={marks}
        />
      ) : (
        <div className="lv-guide-wrap">
          <Guide
            sections={sections}
            window={window}
            today={day === 0}
            onProgram={(channel, p) => setProgram({ channel, program: p })}
            onStar={(channel, on) => void star(channel, on)}
            stars={stars}
            goTo={goTo}
            noneLine={noneLine}
            label={t("guide.label", { day: `${dayName}, ${dayLine}` })}
            admin={admin}
            marks={marks}
          />
          {typed && (
            <p className="lv-jump" role="status">
              {typed.missing ? t("jump.missing", { number: typed.text }) : t("jump.channel", { number: typed.text })}
            </p>
          )}
        </div>
      )}
      {!grid && (
        <p className="lv-guide-foot">
          {t("guide.foot", {
            count: total,
            shown: count(total),
            reach: new Date(dayWindow(DAYS - 1).day).toLocaleDateString(locale(), { weekday: "long" }),
          })}
        </p>
      )}
      <p className="sr-only" role="status">
        {said}
      </p>
      {picker && (
        <Picker
          groups={groups}
          start={startShown}
          view={view}
          onChoose={(next) => {
            setPicker(false);
            choose(next);
          }}
          onPin={pin}
          onClose={() => setPicker(false)}
        />
      )}
      {program && (
        <ProgramDialog
          channel={program.channel}
          program={program.program}
          profile={profile}
          records={records}
          onWatch={(where) => {
            const c = program.channel;
            setProgram(null);
            const query = !where ? "" : "here" in where ? "?here" : `?on=${where.on}`;
            navigate(`/live/watch/${c.id}${query}`, {
              state: { name: c.name, number: c.number, logo: c.logo, group: c.group },
            });
          }}
          onChangeWhere={() => {
            setProgram(null);
            // After the dialog closes: a modal leaves the rest of the page inert.
            setTimeout(() => globalThis.dispatchEvent(new Event(OPEN_CAST_MENU_EVENT)), 0);
          }}
          onRule={(rule, kind) => {
            const { channel, program: p } = program;
            setProgram(null);
            setRule(rule ? { kind: "edit", rule, channel } : { kind: "new", channel, program: p, record: kind });
          }}
          onClose={() => setProgram(null)}
        />
      )}
      {rule && (
        <RuleDialog
          opening={rule}
          me={{ profile, admin }}
          onClose={() => setRule(null)}
          onDone={(words) => {
            setRule(null);
            setSaid(words);
          }}
        />
      )}
    </>
  );
}
