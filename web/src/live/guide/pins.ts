// The pins a profile asked for, sent in turn (specs/web.md#live-tv): kept
// apart from the guide, so pins still being sent when it goes are sent
// still, and a guide opened again joins them.

/** A pin asked for: a group pinned (last) or let go. */
export interface Pin {
  group: string;
  on: boolean;
}

/** Pins being sent, in turn, from the last list the server took. */
export interface PinQueue {
  chain: Promise<void>;
  /** Asked and not answered yet, in order: drawn on the server's list. */
  asked: Pin[];
  taken: string[] | null;
  /** The guides drawing them, told as one is answered. */
  listeners: Set<() => void>;
}

const queues = new Map<string, PinQueue>();

/** `profile`'s pins being sent. */
export function pinQueue(profile: string): PinQueue {
  let queue = queues.get(profile);
  if (!queue) {
    queue = { chain: Promise.resolve(), asked: [], taken: null, listeners: new Set() };
    queues.set(profile, queue);
  }
  return queue;
}

/** Tells the guides drawing `queue` it changed. */
export function told(queue: PinQueue) {
  for (const listener of queue.listeners) listener();
}

/** For tests: a page just loaded, nothing being sent. */
export function forgetPins() {
  queues.clear();
}
