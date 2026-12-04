// The pins a profile asked for, sent in turn (specs/web.md#live-tv): kept
// apart from the guide, so pins still being sent when it goes are sent
// still, and a guide opened again joins them.

/** Pins being sent, in turn, from the last list the server took. */
export interface PinQueue {
  chain: Promise<void>;
  queued: number;
  taken: string[] | null;
}

const queues = new Map<string, PinQueue>();

/** `profile`'s pins being sent. */
export function pinQueue(profile: string): PinQueue {
  let queue = queues.get(profile);
  if (!queue) {
    queue = { chain: Promise.resolve(), queued: 0, taken: null };
    queues.set(profile, queue);
  }
  return queue;
}

/** For tests: a page just loaded, nothing being sent. */
export function forgetPins() {
  queues.clear();
}
