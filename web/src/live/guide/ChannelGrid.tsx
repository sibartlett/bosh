// The channel grid (DESIGN.md#live-tv, "The channel grid"; specs/web.md#live-tv):
// the guide's sections as cards, for zapping. Each channel once, in its
// first section: a favorite isn't repeated under its group, nor under
// Recently watched. A card is what's on now (the work's picture, else the
// channel's plate), the star, the recording mark, offline or the device it
// plays on, then the channel, the program, its time left and progress, and
// what's next. In Your channels a dozen a section and "See all N in Sport";
// a section alone 60 at a time, "Showing 60 of 412" and Show 60 more.
import { keepPreviousData, useQueries } from "@tanstack/react-query";
import { useEffect, useMemo, useRef, useState, type RefObject } from "react";
import { useTranslation } from "react-i18next";
import { useNavigate } from "react-router";
import { api, call } from "../../api";
import { count, timeOfDay } from "../../format";
import { useRemote } from "../../remote/socket";
import { Icon, Unseen } from "../../ui";
import { useChannelCasts, watchGoesTo } from "../cast";
import { ChannelLogo } from "../parts";
import { RegionTag, spokenName, twinRegion } from "../region";
import { ProgramPicture } from "../picture";
import { minutesLeft, programLine, progressAt } from "../player/data";
import { airingKey, type Recording } from "../recordings/data";
import { RecordMark } from "../recordings/Mark";
import type { ChannelView, ProgramView } from "../watch";
import type { Filter, GuideRow, Section } from "./views";

/** A section in Your channels shows this many. */
export const CAPPED = 12;
/** A section alone shows this many at a time. */
export const PAGE = 60;
/** Favorites and Recently watched, read to keep their channels out of the sections after them: as many as the server sends at once. */
const AHEAD_AT_MOST = 100;
const MINUTE = 60_000;
/** The window asked for: from now, on the five minutes, far enough for what's next. */
const WINDOW_MS = 6 * 60 * MINUTE;
const STEP_MS = 5 * MINUTE;

function windowAt(now: number): { from: number; to: number } {
  const from = Math.floor(now / STEP_MS) * STEP_MS;
  return { from, to: from + WINDOW_MS };
}

function rowsQuery(filter: Filter, cursor: number, limit: number, window: { from: number; to: number }) {
  return {
    queryKey: ["live", "guide", "grid", filter, cursor, limit, window.from],
    staleTime: 60_000,
    // The window moving on (every five minutes): the cards stay, and focus with them, until the new answer.
    placeholderData: keepPreviousData,
    queryFn: () =>
      call(
        api.GET("/api/v1/live/guide", {
          params: {
            query: {
              ...filter,
              cursor: cursor > 0 ? String(cursor) : undefined,
              limit,
              from: window.from,
              to: window.to,
            },
          },
        }),
      ),
  };
}

/** What's on at `now`, and what's next. */
function onAndNext(programs: ProgramView[], now: number): { on?: ProgramView; next?: ProgramView } {
  const sorted = [...programs].sort((a, b) => a.start - b.start);
  const on = sorted.find((p) => p.start <= now && now < p.stop);
  const next = sorted.find((p) => p.start >= (on?.stop ?? now));
  return { on, next };
}

export function ChannelGrid(props: {
  sections: Section[];
  /** A section's line when it has none. */
  noneLine: (section: Section) => string;
  /** Your channels: a dozen a section, and See all. */
  capped: boolean;
  onSeeAll: (section: Section) => void;
  onStar: (channel: ChannelView, on: boolean) => void;
  stars: ReadonlyMap<string, boolean>;
  marks: ReadonlyMap<string, Recording>;
}) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const every = setInterval(() => setNow(Date.now()), 30_000);
    return () => clearInterval(every);
  }, []);
  const window = windowAt(now);
  // The channels of the sections that come first, kept out of those after: Favorites, then Recently watched.
  const ahead = props.sections.filter((s) => s.kind === "favorites" || s.kind === "recent");
  const aheadRows = useQueries({
    queries: ahead.map((s) => rowsQuery(s.filter, 0, AHEAD_AT_MOST, window)),
  });
  const stamp = aheadRows.map((r) => r.dataUpdatedAt).join();
  // For each section: the channels shown before it, and how many of its own those are.
  const before = useMemo(() => {
    const seen = new Set<string>();
    const byGroup = new Map<string, number>();
    const out = new Map<string, { ids: ReadonlySet<string>; count: number }>();
    for (const s of props.sections) {
      const i = ahead.indexOf(s);
      const rows = i >= 0 ? (aheadRows[i]?.data?.rows ?? []) : [];
      const count =
        s.kind === "group"
          ? (byGroup.get(s.filter.group ?? "") ?? 0)
          : s.kind === "recent"
            ? rows.filter((row) => seen.has(row.channel.id)).length
            : 0;
      out.set(s.key, { ids: new Set(seen), count });
      for (const row of rows) {
        if (seen.has(row.channel.id)) continue;
        seen.add(row.channel.id);
        const g = row.channel.group ?? "";
        byGroup.set(g, (byGroup.get(g) ?? 0) + 1);
      }
    }
    return out;
    // `aheadRows` is new each render: its answers' times say when it changed.
  }, [props.sections, stamp]);
  // Each section's channels to show, in pages of 60 when it's alone.
  const [pages, setPages] = useState<ReadonlyMap<string, number>>(new Map());
  const focusFrom = useRef<{ key: string; index: number } | null>(null);
  return (
    <>
      {props.sections.map((section) => {
        const kept = before.get(section.key) ?? { ids: new Set<string>(), count: 0 };
        return (
          <GridSection
            key={section.key}
            section={section}
            capped={props.capped}
            pages={pages.get(section.key) ?? 1}
            kept={kept.ids}
            keptCount={kept.count}
            window={window}
            now={now}
            onMore={(shown) => {
              focusFrom.current = { key: section.key, index: shown };
              setPages((was) => new Map(was).set(section.key, (was.get(section.key) ?? 1) + 1));
            }}
            focusFrom={focusFrom}
            onSeeAll={() => props.onSeeAll(section)}
            noneLine={props.noneLine}
            alone={props.sections.length === 1}
            onStar={props.onStar}
            stars={props.stars}
            marks={props.marks}
          />
        );
      })}
    </>
  );
}

function GridSection(props: {
  section: Section;
  capped: boolean;
  pages: number;
  /** Channels shown in a section before this one. */
  kept: ReadonlySet<string>;
  /** How many of this section's channels those are. */
  keptCount: number;
  window: { from: number; to: number };
  now: number;
  onMore: (shown: number) => void;
  focusFrom: RefObject<{ key: string; index: number } | null>;
  onSeeAll: () => void;
  noneLine: (section: Section) => string;
  /** The only section shown. */
  alone: boolean;
  onStar: (channel: ChannelView, on: boolean) => void;
  stars: ReadonlyMap<string, boolean>;
  marks: ReadonlyMap<string, Recording>;
}) {
  const { t } = useTranslation("live");
  const { section } = props;
  // Asked for: a dozen and those kept out of it, or each page of 60.
  const capped = props.capped;
  const pageQueries = capped
    ? [rowsQuery(section.filter, 0, Math.min(AHEAD_AT_MOST, CAPPED + props.keptCount), props.window)]
    : Array.from({ length: props.pages }, (_, i) => rowsQuery(section.filter, i * PAGE, PAGE, props.window));
  const results = useQueries({ queries: pageQueries });
  const total = Math.max(0, (results[0]?.data?.total ?? section.total ?? 0) - props.keptCount);
  const rows: GuideRow[] = [];
  for (const r of results) for (const row of r.data?.rows ?? []) if (!props.kept.has(row.channel.id)) rows.push(row);
  const shown = capped ? rows.slice(0, CAPPED) : rows;
  const loading = results.some((r) => r.isPending);
  const list = useRef<HTMLUListElement>(null);
  // Show 60 more: focus goes to the first new card.
  useEffect(() => {
    const at = props.focusFrom.current;
    if (!at || at.key !== section.key || loading) return;
    const card = list.current?.querySelectorAll<HTMLElement>(".lv-card-main")[at.index];
    if (card) {
      card.focus();
      props.focusFrom.current = null;
    }
  }, [loading, shown.length, section.key, props.focusFrom]);
  // Emptied by the sections before it, it isn't shown; alone, it says why it's empty.
  if (!loading && shown.length === 0 && !props.alone) return null;
  const id = `lvg-${section.key.replace(/\W/g, "")}`;
  const rest = total - shown.length;
  return (
    <section className="lv-chgroup" aria-labelledby={id} aria-busy={loading || undefined}>
      <h2 id={id}>
        {section.kind === "favorites" && <Icon name="star" className="lv-icon fill-current" />}
        <RegionTag region={section.region} className="lv-region" />
        {section.title}
        {total > CAPPED && <small>{count(total)}</small>}
      </h2>
      {!loading && shown.length === 0 && <p className="lv-chgroup-none">{props.noneLine(section)}</p>}
      <ul className="lv-cards" ref={list}>
        {shown.map((row) => (
          <Card
            key={row.channel.id}
            row={row}
            under={section.region ?? null}
            now={props.now}
            star={props.stars.get(row.channel.id) ?? row.channel.favorite}
            onStar={props.onStar}
            marks={props.marks}
          />
        ))}
        {loading &&
          shown.length === 0 &&
          Array.from({ length: 4 }, (_, i) => (
            <li key={`skel-${i}`} className="lv-card" aria-hidden="true">
              <span className="lv-card-art lv-skel" />
            </li>
          ))}
      </ul>
      {rest > 0 &&
        !loading &&
        (capped ? (
          <button type="button" className="lv-btn secondary lv-seeall" onClick={props.onSeeAll}>
            {t("grid.seeAll", { shown: count(total), group: section.title })}
          </button>
        ) : (
          <div className="lv-more">
            <p>{t("grid.showing", { shown: count(shown.length), total: count(total) })}</p>
            <button type="button" className="lv-btn secondary" onClick={() => props.onMore(shown.length)}>
              {t("grid.more", { shown: count(Math.min(PAGE, rest)) })}
            </button>
          </div>
        ))}
    </section>
  );
}

function Card(props: {
  row: GuideRow;
  /** The region of the group the card is under, which its region chip doesn't repeat. */
  under: string | null;
  now: number;
  star: boolean;
  onStar: (channel: ChannelView, on: boolean) => void;
  marks: ReadonlyMap<string, Recording>;
}) {
  const { t } = useTranslation("live");
  const navigate = useNavigate();
  const { channel } = props.row;
  const casting = useChannelCasts();
  const watchTo = watchGoesTo(useRemote())?.name ?? null;
  const castOn = casting.get(channel.id)?.name ?? null;
  const { on, next } = onAndNext(props.row.programs, props.now);
  const spoken = spokenName(channel, props.under);
  const label = channel.number ? `${channel.number} ${spoken}` : spoken;
  const region = twinRegion(channel, props.under);
  const left = on ? minutesLeft(on, props.now) : 0;
  const pct = on ? Math.round(progressAt(on, props.now) * 100) : 0;
  const line = on ? programLine(on) : null;
  const mark = on ? props.marks.get(airingKey(channel.id, on.start)) : undefined;
  const watch = castOn
    ? t("cast.playingOnLabel", { name: label, device: castOn })
    : channel.offline
      ? t("guide.watchOffline", { name: label })
      : watchTo
        ? t("cast.watchLabelOn", { name: label, device: watchTo })
        : t("guide.watch", { name: label });
  const plate = (kind: "is-plate" | "is-badge") => (
    <ChannelLogo
      id={channel.id}
      name={channel.name}
      logo={channel.logo}
      plate={channel.logo_plate}
      offline={channel.offline}
      className={`lv-logo ${kind}`}
    />
  );
  return (
    <li className={channel.offline ? "lv-card is-offline" : "lv-card"}>
      <a
        className="lv-card-main"
        href={`/live/watch/${channel.id}`}
        onClick={(event) => {
          event.preventDefault();
          navigate(`/live/watch/${channel.id}`, {
            state: { name: channel.name, number: channel.number, logo: channel.logo, group: channel.group },
          });
        }}
      >
        <Unseen first>{watch}</Unseen>
        <Unseen first>{castOn && channel.offline && t("guide.offline")}</Unseen>
        <span className="lv-card-art">
          <ProgramPicture
            work={on?.work}
            movie={on?.movie ?? false}
            width={360}
            className="lv-card-pic"
            fallback={plate("is-plate")}
            beside={plate("is-badge")}
          />
          {mark?.state === "recording" && (
            <span className="lv-card-rec">
              <RecordMark now>{t("grid.recording")}</RecordMark>
            </span>
          )}
          {channel.offline ? (
            <span className="lv-card-off" aria-hidden="true">
              <Icon name="offline" className="lv-icon" />
              {t("guide.offline")}
            </span>
          ) : (
            castOn && (
              <span className="lv-card-cast" aria-hidden="true">
                <Icon name="cast" className="lv-icon" />
                {t("grid.onDevice", { device: castOn })}
              </span>
            )
          )}
        </span>
        <span className="lv-card-text">
          <small className="lv-card-ch" aria-hidden="true">
            {channel.number && `${channel.number} `}
            <RegionTag region={region} className="lv-region" />
            {channel.name}
          </small>
          <strong>{on ? on.title : props.row.programs.length === 0 ? t("guide.noGuide") : t("grid.nothing")}</strong>{" "}
          <small>{on ? `${line ? `${line} · ` : ""}${t("guide.left", { count: left })}` : " "}</small>
        </span>{" "}
        {on && (
          <span className="lv-card-progress" aria-hidden="true">
            <span style={{ width: `${pct}%` }} />
          </span>
        )}
        <span className="lv-card-next">
          {next ? (
            <>
              <b>{timeOfDay(next.start)}</b> {next.title}
            </>
          ) : (
            " "
          )}
        </span>
      </a>
      <button
        type="button"
        className="lv-star on-art"
        aria-pressed={props.star}
        aria-label={props.star ? t("guide.unstar", { name: spoken }) : t("guide.star", { name: spoken })}
        title={props.star ? t("guide.unstarShort") : t("guide.starShort")}
        onClick={() => props.onStar(channel, !props.star)}
      >
        <Icon name="star" className={props.star ? "lv-icon fill-current" : "lv-icon"} />
      </button>
    </li>
  );
}
