import type { components } from "../web/src/schema";
import { badRequest, json } from "./respond";

type Schema = components["schemas"];
export type DemoQueue = Schema["QueueAnswer"];

export const queuePath = /^\/api\/v1\/playback\/([^/]+)\/queue(?:\/([^/]+)(\/move)?)?$/;

/** Moves the item at `at` to just after the one at `after` (-1: to the front). */
export function moveAfter<T>(items: T[], at: number, after: number) {
  const [moved] = items.splice(at, 1);
  items.splice(after + Number(after < at), 0, moved!);
}

export function queueView(queue: DemoQueue, autoplay: boolean): DemoQueue {
  const source = queue.source && { ...queue.source, next: queue.source.next.slice(0, 3) };
  return { ...queue, autoplay, source };
}

/** A queue as a device's target carries it: how many are in Up next, and the first of them. */
export function queueInfo({ session, version, next }: DemoQueue): Schema["QueueInfo"] {
  return { session, version, count: next.length, first: next[0] ?? null };
}

/**
 * Puts the rest of a list last in Up next, in place of the list played from and of what the list before put in, and
 * leaves out what can't be queued.
 */
export function follow(queue: DemoQueue, works: string[], makeEntry: (work: string) => Schema["EntryAnswer"] | null) {
  const added = works.flatMap((work) => makeEntry(work) ?? []).map((entry) => ({ ...entry, from_list: true }));
  queue.next = [...queue.next.filter((entry) => !entry.from_list), ...added];
  queue.source = null;
}

export function changeQueue(
  queue: DemoQueue,
  match: RegExpExecArray,
  method: string,
  body: Record<string, unknown>,
  autoplay: boolean,
  makeEntry: (work: string) => Schema["EntryAnswer"] | null,
): Response | undefined {
  const [, , id, move] = match;
  const bad = () => badRequest("Choose a title or position in the queue.");
  if (method === "POST" && !id) {
    if (!Array.isArray(body.works) || body.works.length > 100 || !body.works.every((work) => typeof work === "string"))
      return bad();
    if (body.at === "then") follow(queue, body.works, makeEntry);
    else {
      // Put back by Undo, a list's are the list's again.
      const lists = Array.isArray(body.from_list) ? body.from_list : [];
      const added = body.works.flatMap((work, place) => {
        const entry = makeEntry(work);
        return entry ? { ...entry, ...(lists.includes(place) && { from_list: true }) } : [];
      });
      queue.next.splice(body.at === "next" ? 0 : queue.next.length, 0, ...added);
    }
  } else if (method === "DELETE" && !id) {
    queue.next = [];
  } else if (method === "POST" && id === "shuffle") {
    for (let i = queue.next.length - 1; i > 0; i--) {
      const j = Math.floor(Math.random() * (i + 1));
      [queue.next[i], queue.next[j]] = [queue.next[j]!, queue.next[i]!];
    }
  } else {
    if (!(method === "DELETE" && !move) && !(method === "POST" && move)) return;
    const at = queue.next.findIndex((entry) => entry.id === id);
    if (at < 0) return bad();
    if (move) {
      if (body.after === id) return json(queueView(queue, autoplay));
      const after = queue.next.findIndex((entry) => entry.id === body.after);
      if (after < 0 && body.after !== null) return bad();
      moveAfter(queue.next, at, after);
    } else queue.next.splice(at, 1);
  }
  queue.version++;
  return json(queueView(queue, autoplay));
}
