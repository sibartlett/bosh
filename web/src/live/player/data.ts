// What the live player asks the server beside its session, and the words
// it shares with the guide: the channel's row (its logo and group, what's
// on and next), the channels either side for channel up and down, and
// times behind live in words.
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { api, call } from "../../api";
import { clock, dateFormat, timeOfDay } from "../../format";
import { t } from "../../i18n";
import { episodeCode } from "../../shows/episodes";
import type { CastChannel } from "../cast";
import type { ChannelView, ProgramView } from "../watch";

const HOUR = 3_600_000;

/**
 * The channel's guide row, asked for by its id, with its programs from a
 * few hours back to half a day on.
 */
export function channelQuery(channel: string) {
  return {
    queryKey: ["live", "guide", "channel", channel],
    staleTime: 60_000,
    queryFn: async (): Promise<{ channel: ChannelView; programs: ProgramView[] } | null> => {
      const at = Date.now();
      const page = await call(
        api.GET("/api/v1/live/guide", {
          params: { query: { channel, limit: 1, from: at - 6 * HOUR, to: at + 12 * HOUR } },
        }),
      );
      const row = page.rows.find((r) => r.channel.id === channel);
      return row ? { channel: row.channel, programs: row.programs } : null;
    },
  };
}

/**
 * Whether `session`, a channel's on a device, still plays: asked while the devices aren't listed, as their list says
 * it otherwise. Fails once it has ended.
 */
export function castSessionQuery(session: string) {
  return {
    queryKey: ["live", "cast-session", session],
    refetchInterval: 5000,
    queryFn: () => call(api.GET("/api/v1/live/sessions/{id}", { params: { path: { id: session } } })),
  };
}

/** The channels before and after this one in Every channel, for channel up and down. */
export function neighborsQuery(channel: string, number: string | null) {
  return {
    queryKey: ["live", "neighbors", channel, number],
    enabled: !!number,
    staleTime: 5 * 60_000,
    queryFn: async (): Promise<{ up: ChannelView | null; down: ChannelView | null }> => {
      const found = await call(api.GET("/api/v1/live/channels/place", { params: { query: { number: number ?? "" } } }));
      const place = found.place;
      if (place === null || place === undefined) return { up: null, down: null };
      const from = Math.max(0, place - 1);
      const page = await call(
        api.GET("/api/v1/live/channels", { params: { query: { cursor: String(from), limit: 3 } } }),
      );
      const mid = place - from;
      if (page.items[mid]?.id !== channel) return { up: null, down: null };
      // Up is the higher number, as on a remote.
      return { up: page.items[mid + 1] ?? null, down: mid > 0 ? (page.items[mid - 1] ?? null) : null };
    },
  };
}

type Way = "next" | "previous";

/**
 * Channel up and down on a device from `channel`: past the one the last
 * press the same way came to, which it didn't play and stayed on this one
 * (`refused`). `up` and `down`: where they go, once known. `from`: the
 * channel a press counts from, null for the one that plays.
 */
export function useSteps(channel: string, number: string | null) {
  const [last, setLast] = useState<{ way: Way; to: CastChannel; on: string } | null>(null);
  const past = last?.on === channel ? last : null;
  const beside = useQuery({ ...neighborsQuery(channel, number), retry: false }).data;
  const beyond = useQuery({
    ...neighborsQuery(past?.to.id ?? channel, past?.to.number ?? null),
    retry: false,
  }).data;
  return {
    up: (past?.way === "next" ? beyond : beside)?.up,
    down: (past?.way === "previous" ? beyond : beside)?.down,
    from: (way: Way) => (past?.way === way ? past.to.id : null),
    refused: (way: Way, to: CastChannel | null) => setLast(to && { way, to, on: channel }),
  };
}

/** What's on at `at`, and what's next. */
export function nowAndNext(
  programs: readonly ProgramView[],
  at: number,
): { now: ProgramView | null; next: ProgramView | null } {
  const now = programs.find((p) => p.start <= at && at < p.stop) ?? null;
  const after = now ? now.stop : at;
  const next = programs.find((p) => p.start >= after) ?? null;
  return { now, next };
}

/** A program's line: "S5 E4 · Missiles", "Missiles", or nothing. */
export function programLine(program: Pick<ProgramView, "season" | "episode" | "subtitle">): string | null {
  const code = program.season != null && program.episode != null ? episodeCode(program.season, program.episode) : null;
  return [code, program.subtitle].filter(Boolean).join(" · ") || null;
}

/** How far into a program `at` is, from 0 at its start to 1 at its end. */
export function progressAt(program: { start: number; stop: number }, at: number): number {
  const length = program.stop - program.start;
  return length > 0 ? Math.max(0, Math.min(1, (at - program.start) / length)) : 0;
}

/** The minutes left of a program at `at`: at least 1 while it's on, as the guide says them. */
export function minutesLeft(program: { stop: number }, at: number): number {
  return Math.max(1, Math.round((program.stop - at) / 60_000));
}

/** "8:00 – 9:00 PM", as the guide writes a program's time. */
export function timeSpan(start: number, stop: number): string {
  // Across midnight, a range would add both dates: the times alone, as the guide has them.
  if (new Date(start).toDateString() !== new Date(stop).toDateString())
    return `${timeOfDay(start)} – ${timeOfDay(stop)}`;
  try {
    return dateFormat({ hour: "numeric", minute: "2-digit" }).formatRange(start, stop);
  } catch {
    return `${timeOfDay(start)}–${timeOfDay(stop)}`;
  }
}

/** How far behind live, as a clock: "1:24". */
export function behindWords(ms: number): string {
  return clock(ms);
}

/** How far behind live, said aloud: "1 minute 24 seconds". */
export function spokenBehind(ms: number): string {
  const seconds = Math.round(ms / 1000);
  const minutes = Math.floor(seconds / 60);
  const rest = seconds % 60;
  if (minutes === 0) return t("live:watch.seconds", { count: rest });
  if (rest === 0) return t("live:watch.minutes", { count: minutes });
  return t("live:watch.minutesSeconds", {
    minutes: t("live:watch.minutes", { count: minutes }),
    seconds: t("live:watch.seconds", { count: rest }),
  });
}
