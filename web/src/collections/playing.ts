// Playing a collection or a playlist (DESIGN.md#collections-and-playlists):
// Play plays its titles in the page's order, and the queue names it ("Next
// in Late Night"); Shuffle plays one at random and puts the rest in Up next
// in a random order. A whole show plays on from the profile's next episode
// (catalog.md#collections-and-playlists), one of its episodes in turn with
// the list's other titles: one with none left is passed by. Played first, or
// by its card's menu, a show starts where its page's Play would.
// Play goes where the casting and remote control menu says
// (specs/web.md#casting-and-remote-control), carrying the list with it, so
// the queue there follows it as it would here; or, in an order that isn't
// the list's own, the titles that follow.
import { useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "react-router";
import type { WorkInfo } from "../api";
import { t } from "../i18n";
import type { Opened } from "../player/store";
import { away, currentRemote, playsOn, sendCommand, stoppedFirst } from "../remote/socket";
import { showQuery } from "../shows/progress";

export interface Source {
  kind: "collection" | "playlist" | "box_set";
  id: string;
}

/** The most titles that follow the one a Play starts with: the server takes no more. */
const THEN_AT_MOST = 100;

/** A random order of `items` (Fisher–Yates). */
export function shuffled<T>(items: readonly T[], random: () => number = Math.random): T[] {
  const out = [...items];
  for (let i = out.length - 1; i > 0; i--) {
    const j = Math.floor(random() * (i + 1));
    [out[i], out[j]] = [out[j] as T, out[i] as T];
  }
  return out;
}

/**
 * What Up next takes of a list: its films and episodes, and each whole show,
 * which the server puts in as the profile's next episode of it, in turn
 * (one with none left passed over). Its first THEN_AT_MOST.
 */
function queueable(works: WorkInfo[]): string[] {
  return works
    .filter((w) => w.kind === "show" || (w.available && (w.kind === "movie" || w.kind === "episode")))
    .map((w) => w.id)
    .slice(0, THEN_AT_MOST);
}

/** What a title plays, and from where: its place, where `start_ms` is left out. */
interface Step {
  id: string;
  title: string;
  start_ms?: number;
}

/** Plays a show, or a list from a place in it or shuffled; says false when there's nothing it can play. */
export function usePlayList() {
  const navigate = useNavigate();
  const client = useQueryClient();
  /** What a show's Play plays: its next episode, from its place or its beginning. */
  const nextOf = async (show: Pick<WorkInfo, "id" | "title">): Promise<Step | null> => {
    const { next } = await client.fetchQuery(showQuery(show.id));
    if (!next) return null;
    return { id: next.id, title: show.title, ...(next.resume ? {} : { start_ms: 0 }) };
  };
  /** What plays for a title: itself, or a show's next episode. */
  const step = async (work: WorkInfo): Promise<Step | null> => {
    if (work.kind !== "show") return work.available ? { id: work.id, title: work.title } : null;
    try {
      return await nextOf(work);
    } catch {
      return null;
    }
  };
  /**
   * Plays `id` on the player chosen in the cast menu, else here. Throws why,
   * when the player chosen isn't open (it waits for it, as Play does) or
   * didn't play it.
   */
  const start = async (id: string, title: string, opened: Pick<Opened, "start_ms" | "from" | "then">) => {
    const remote = currentRemote();
    const why = away(remote);
    if (why) throw new Error(why);
    const target = playsOn(remote);
    if (!target) {
      const state: Opened = { title, ...(opened.start_ms === undefined ? { resume: true } : {}), ...opened };
      void navigate(`/play/${id}`, { state });
      return;
    }
    try {
      await sendCommand(target.id, { type: "play", work: id, title, ...opened });
    } catch (failed) {
      // Stopped by them, it didn't fail.
      if (stoppedFirst(failed)) return;
      throw new Error(t("player:play.cantPlayOn", { name: target.name, why: (failed as Error).message }));
    }
  };
  return {
    /** Plays a show as its page's Play does; false when it has nothing to play. Throws why it can't. */
    async show(show: Pick<WorkInfo, "id" | "title">): Promise<boolean> {
      const plays = await nextOf(show);
      if (plays) await start(plays.id, plays.title, { start_ms: plays.start_ms });
      return !!plays;
    },
    /**
     * Plays from the title at `at`, the source's queue carrying on after it.
     * Throws why it can't, as `start` does.
     */
    async play(source: Source, works: WorkInfo[], at = 0, ownOrder = true): Promise<boolean> {
      for (let i = at; i < works.length; i++) {
        const work = works[i];
        if (!work) continue;
        const plays = await step(work);
        if (!plays) continue;
        // In its own order the server carries on through the source; in
        // another (a page sorted by title), the rest go in Up next as shown.
        const follows = ownOrder
          ? { from: { kind: source.kind, id: source.id, at: i } }
          : { then: queueable(works.slice(i + 1)) };
        await start(plays.id, plays.title, { start_ms: plays.start_ms, ...follows });
        return true;
      }
      return false;
    },
    /** Plays one at random, the rest in Up next in a random order. */
    async shuffle(works: WorkInfo[]): Promise<boolean> {
      const order = shuffled(works);
      for (let i = 0; i < order.length; i++) {
        const work = order[i];
        if (!work) continue;
        const plays = await step(work);
        if (!plays) continue;
        await start(plays.id, plays.title, { start_ms: 0, then: queueable(order.slice(i + 1)) });
        return true;
      }
      return false;
    },
  };
}
