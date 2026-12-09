import type { components } from "../web/src/schema";

type Birthday = Extract<components["schemas"]["AgeLimit"], { how: "birthday" }>;

export const demoStorageKey = "bosh:demo:v1";
// index.html reads it too: a browser with one saw the demo before it started dark.
const birthdayKey = `${demoStorageKey}:birthday`;
const startKey = `${demoStorageKey}:started-at`;
let memoryClock: DemoClock | undefined;

export interface DemoClock {
  startedAt: number;
  birthday: Birthday;
}

export function createDemoClock(now = new Date()): DemoClock {
  return {
    startedAt: now.getTime(),
    birthday: { how: "birthday", month: now.getMonth() + 1, year: now.getFullYear() - 8 },
  };
}

function savedBirthday(initial: Birthday): Birthday {
  try {
    const saved = JSON.parse(localStorage.getItem(birthdayKey) ?? "null") as Birthday | null;
    if (
      saved?.how === "birthday" &&
      Number.isInteger(saved.month) &&
      saved.month >= 1 &&
      saved.month <= 12 &&
      Number.isInteger(saved.year)
    ) {
      return saved;
    }
    localStorage.setItem(birthdayKey, JSON.stringify(initial));
  } catch {
    // The birthday can still be used for this page.
  }
  return initial;
}

function savedStart(initial: number) {
  try {
    const stored = sessionStorage.getItem(startKey);
    const start = stored ? Number(stored) : NaN;
    if (Number.isFinite(start)) return start;
    sessionStorage.setItem(startKey, String(initial));
  } catch {
    // The sample timestamps stay stable for this page.
  }
  return initial;
}

export function loadDemoClock(): DemoClock {
  if (!memoryClock) {
    const initial = createDemoClock();
    memoryClock = { startedAt: savedStart(initial.startedAt), birthday: savedBirthday(initial.birthday) };
  }
  return memoryClock;
}

export function clearDemoClock() {
  memoryClock = undefined;
  try {
    sessionStorage.removeItem(startKey);
  } catch {
    // There is no saved start when the browser disallows storage.
  }
}

export const hour = 3_600_000;
export const day = 24 * hour;
export const noItems = { items: [] };

export const relativeTime = (origin: number) => (offset: number) => new Date(origin + offset).toISOString();
