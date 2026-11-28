// Playing a collection or a playlist (DESIGN.md#collections-and-playlists):
// Play plays its titles in the page's order, and the queue names it ("Next
// in Late Night"); Shuffle plays one at random and puts the rest in Up next
// in a random order. A whole show plays on from the profile's next episode
// (catalog.md#collections-and-playlists): one with none left is passed by.
import { useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "react-router";
import type { WorkInfo } from "../api";
import type { Opened } from "../player/store";
import { showQuery } from "../shows/progress";

export interface Source {
  kind: "collection" | "playlist";
  id: string;
}

/** A random order of `items` (Fisher–Yates). */
export function shuffled<T>(items: readonly T[], random: () => number = Math.random): T[] {
  const out = [...items];
  for (let i = out.length - 1; i > 0; i--) {
    const j = Math.floor(random() * (i + 1));
    [out[i], out[j]] = [out[j] as T, out[i] as T];
  }
  return out;
}

/** Plays a list from a place in it, or shuffled; says false when there's nothing it can play. */
export function usePlayList() {
  const navigate = useNavigate();
  const client = useQueryClient();
  /** What plays for a title: itself, or a show's next episode. */
  const step = async (work: WorkInfo): Promise<{ id: string; title: string } | null> => {
    if (work.kind !== "show") return work.available ? { id: work.id, title: work.title } : null;
    try {
      const show = await client.fetchQuery(showQuery(work.id));
      return show.next ? { id: show.next.id, title: work.title } : null;
    } catch {
      return null;
    }
  };
  const open = (id: string, state: Opened) => void navigate(`/play/${id}`, { state });
  return {
    /** Plays from the title at `at`, the source's queue carrying on after it. */
    async play(source: Source, works: WorkInfo[], at = 0): Promise<boolean> {
      for (let i = at; i < works.length; i++) {
        const work = works[i];
        if (!work) continue;
        const plays = await step(work);
        if (!plays) continue;
        open(plays.id, { title: plays.title, resume: true, from: { kind: source.kind, id: source.id, at: i } });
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
        // Up next takes films and episodes (a whole show waits for Play, which plays it on).
        const then = order.slice(i + 1).filter((w) => w.available && (w.kind === "movie" || w.kind === "episode")).map((w) => w.id);
        open(plays.id, { title: plays.title, start_ms: 0, then });
        return true;
      }
      return false;
    },
  };
}

/** Whether this is a TV's browser (shell/tv.ts): Play takes focus first, and nothing is edited there. */
export function onTv(): boolean {
  return typeof document !== "undefined" && document.documentElement.classList.contains("tv");
}
