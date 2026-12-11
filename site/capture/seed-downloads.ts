import { noteLastHere } from "../../web/src/downloads/device";
import { ART, SHOW_ART, chunkName, keep, writeFile, type Kept } from "../../web/src/downloads/kept";

type Episode = Pick<Kept, "id" | "work" | "copy" | "title" | "show" | "size">;

async function readMedia(url: string) {
  const reply = await fetch(url);
  if (!reply.ok) throw new Error(`Could not seed ${url}: ${reply.status}`);
  return reply.blob();
}

/** Store the same sample season shown in Other devices through the client's storage APIs. */
export async function seedDownloads(episodes: Episode[], artwork: { lastTrain: string; lastTrainPoster: string }) {
  const account = "sample-account";
  const profile = "sample-profile";
  noteLastHere({ account, profile, owner: null });
  const [still, poster] = await Promise.all([readMedia(artwork.lastTrain), readMedia(artwork.lastTrainPoster)]);
  for (const episode of episodes) {
    const media = await readMedia(`/capture-media/${episode.work}.mp4`);
    const digest = await crypto.subtle.digest("SHA-256", await media.arrayBuffer());
    const sha = Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, "0")).join("");
    await writeFile(episode.id, chunkName(0), media);
    await writeFile(episode.id, ART, still);
    await writeFile(episode.id, SHOW_ART, poster);
    await keep({
      ...episode,
      account,
      profile,
      bytes: media.size,
      chunkBytes: media.size,
      chunks: [sha],
      have: 1,
      state: "on_device",
      asked: Date.now() - 2 * 60 * 60_000,
      keepUntil: Number.MAX_SAFE_INTEGER,
      subtitles: [],
      audio: null,
      durationMs: null,
      resumeMs: null,
      art: true,
      showArt: true,
    });
  }
}
