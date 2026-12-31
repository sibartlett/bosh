import { takingUp } from "../askedAs";

type Sample = { at: number; wall: number; value: number };

// Keep a single tab's recent timing through ticket and title changes.
// A new profile or device starts cold, even if an old play is winding down.
let cache: { profile: number; device: string; timing: ReturnType<typeof historyForPlayer> } | undefined;

export function timingFor(device: string) {
  const profile = takingUp();
  if (cache?.profile !== profile || cache.device !== device) cache = { profile, device, timing: historyForPlayer() };
  return cache.timing;
}

function historyForPlayer() {
  return {
    startup: new Delay(),
    resume: new Delay(),
    seek: new Delay(),
    enter: new Delay(),
    exit: new Delay(),
    network: new Delay(),
  };
}

export class Delay {
  private samples: Sample[] = [];

  record(value: number) {
    if (!Number.isFinite(value)) return;
    if (this.samples.length === 5) this.samples.shift();
    this.samples.push({ at: performance.now(), wall: Date.now(), value: Math.round(value) });
  }

  private recent() {
    const now = performance.now();
    // Some monotonic clocks stop while the device sleeps.
    const wallNow = Date.now();
    const fresh = (age: number) => age >= 0 && age < 30 * 60_000;
    this.samples = this.samples.filter(({ at, wall }) => fresh(now - at) && fresh(wallNow - wall));
    return this.samples.map(({ value }) => value);
  }

  slowest() {
    return Math.max(0, ...this.recent());
  }

  estimate() {
    const recent = this.recent();
    if (!recent.length || Math.max(...recent) - Math.min(...recent) >= 40) return;
    return recent.sort((a, b) => a - b)[Math.floor(recent.length / 2)];
  }
}
