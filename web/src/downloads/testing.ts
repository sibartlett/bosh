// What the downloads' tests share: a download kept here, and the browser's
// download storage (IndexedDB and the private files, kept.ts) in memory, so
// what reads it draws. A test file stands it in with
//
//   vi.mock("./kept", async (actual) => (await import("./testing")).keptInMemory(await actual()));
//
// and fills `stored` as it needs; `forgetStored` empties it.
import type { Kept, Played } from "./kept";

const DAY = 86_400_000;

/** A film kept here in full, for profile `p` of account `a`, until a month from now. */
export function keptDownload(over: Partial<Kept> = {}): Kept {
  return {
    id: "d1",
    account: "a",
    profile: "p",
    work: "w1",
    copy: "c1",
    size: "720p",
    bytes: 1000,
    chunkBytes: 1000,
    chunks: ["00"],
    have: 1,
    state: "on_device",
    asked: 1,
    keepUntil: Date.now() + 30 * DAY,
    subtitles: [],
    audio: null,
    title: "Heat",
    show: null,
    durationMs: 60_000,
    resumeMs: null,
    art: false,
    showArt: false,
    ...over,
  };
}

/** What this device keeps, in memory: the records, the plays and the files. */
export const stored = {
  kept: new Map<string, Kept>(),
  played: new Map<string, Played>(),
  files: new Map<string, ArrayBuffer | Blob>(),
};

/** Keeps `kept` here, as a collected download would be. */
export function storeKept(...kept: Kept[]) {
  for (const k of kept) stored.kept.set(k.id, structuredClone(k));
}

/** Notes `played` here, as plays offline would be. */
export function storePlayed(...played: Played[]) {
  for (const p of played) stored.played.set(`${p.profile}/${p.work}`, p);
}

export function forgetStored() {
  stored.kept.clear();
  stored.played.clear();
  stored.files.clear();
}

const dropFiles = (id: string) => {
  for (const name of [...stored.files.keys()]) if (name.startsWith(`${id}/`)) stored.files.delete(name);
};

/** kept.ts, its storage in `stored`. */
export function keptInMemory<T extends Pick<typeof import("./kept"), "leftToSend">>(real: T) {
  return {
    ...real,
    keptOf: async (profile: string) =>
      [...stored.kept.values()].filter((k) => k.profile === profile).sort((a, b) => b.asked - a.asked),
    keptOfAccount: async (account: string) => [...stored.kept.values()].filter((k) => k.account === account),
    keptOfOthers: async (account: string) => [...stored.kept.values()].filter((k) => k.account !== account),
    keptById: async (id: string) => stored.kept.get(id),
    keep: async (k: Kept) => void stored.kept.set(k.id, structuredClone(k)),
    keepIfHere: async (k: Kept) => {
      const now = stored.kept.get(k.id);
      if (now && now.state !== "removed")
        return now.attempt === k.attempt && !!stored.kept.set(k.id, structuredClone(k));
      dropFiles(k.id);
      return false;
    },
    forget: async (id: string) => {
      stored.kept.delete(id);
      dropFiles(id);
    },
    removeFiles: async (id: string) => dropFiles(id),
    writeFile: async (id: string, name: string, data: ArrayBuffer | Blob) =>
      void stored.files.set(`${id}/${name}`, data),
    readFile: async (id: string, name: string) => {
      const data = stored.files.get(`${id}/${name}`);
      return data instanceof ArrayBuffer ? { size: data.byteLength, arrayBuffer: async () => data } : (data ?? null);
    },
    wholeFile: async () => new Blob(["x"]),
    playedOf: async (profile: string) => [...stored.played.values()].filter((p) => p.profile === profile),
    notePlayed: async (p: Played) => storePlayed(p),
    tellPlayedCopy: async (profile: string, work: string, copy: string) => {
      const play = stored.played.get(`${profile}/${work}`);
      if (play && !play.copy) storePlayed({ ...play, copy });
    },
    sentPlayed: async (sent: Played[], counted?: Set<string>) => {
      for (const p of sent) {
        const now = stored.played.get(`${p.profile}/${p.work}`);
        const left = now && real.leftToSend(now, p, !!counted?.has(p.work));
        if (left) storePlayed(left);
        else stored.played.delete(`${p.profile}/${p.work}`);
      }
    },
  };
}
