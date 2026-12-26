// How a stream failed (specs/web.md#the-player, "A failing decoder"): what
// the browser says of it, and where it says nothing, whether what failed
// answers when it's asked for again.

/** How a stream failed: whether a decoder refused what it was sent, and whose track, when the browser says. */
export interface Failed {
  decode: boolean;
  track: "audio" | "video" | null;
  /** How far the stream had been read, in ms, where that's known: what was refused may be ahead of what played. */
  read?: number;
  /** The code that plays it didn't come (notLoaded.ts): why, in words. */
  notLoaded?: string;
}

/**
 * A browser's error as a failure: a decode error is a decoder refusing what
 * it was sent; so is a source it can't play whose message names a decoder
 * or codec (Chromium's DEMUXER_ERROR_NO_SUPPORTED_STREAMS, or "Unsupported
 * audio object type" for MP3 in fMP4), but not another (a 404, a corrupt file, or Safari's, which says nothing either
 * way). The message (Chromium's "…audio…") says whose, when it does.
 */
export function decodeFailure(error: MediaError | null): Failed {
  const message = error?.message ?? "";
  const decode =
    error?.code === 3 ||
    (error?.code === 4 && /decod|codec|supported_streams|unsupported (audio|video)/i.test(message));
  const track = /audio/i.test(message) ? "audio" : /video/i.test(message) ? "video" : null;
  return { decode, track: decode ? track : null };
}

/**
 * Safari's "can't play this source" (code 4) says nothing, the same for a
 * codec it won't decode as for a source that didn't load. What failed,
 * asked for again, tells them apart: what answers loaded, so its decoder
 * is what refused it.
 */
export function saysNothing(error: MediaError | null): boolean {
  return error?.code === 4 && !error.message;
}

/** How long what failed is waited for, asked again: the player says nothing meanwhile. */
const ANSWERS_WITHIN_MS = 5_000;

/**
 * Whether what failed answers, within 5 s, unless `closed` is aborted
 * first (the player letting it go). A file played as it is is asked with a
 * HEAD request, which neither plays nor starts anything; a stream, by what
 * Safari loaded of its first rendition ([`segmentsOf`]). All of it has to:
 * a segment too slow to come may be what failed. Asked the way the player
 * loaded it, over the network.
 */
export async function answers(src: string, loaded: Loaded | null, closed: AbortSignal): Promise<boolean> {
  const stop = new AbortController();
  const giveUp = () => stop.abort();
  const timer = setTimeout(giveUp, ANSWERS_WITHIN_MS);
  closed.addEventListener("abort", giveUp);
  try {
    if (closed.aborted) return false;
    const files = loaded ? await segmentsOf(src, loaded, stop.signal) : [src];
    // The first that fails settles it.
    await Promise.all(
      files.map(async (file) => {
        const request = new Request(file, { method: "HEAD", credentials: "same-origin", signal: stop.signal });
        const response = await fetch(request);
        if (!response.ok) throw new Error(`it answered ${response.status}`);
      }),
    );
    return files.length > 0;
  } catch {
    return false;
  } finally {
    clearTimeout(timer);
    stop.abort();
    closed.removeEventListener("abort", giveUp);
  }
}

/** A playlist's lines. */
async function playlistLines(url: string, signal: AbortSignal): Promise<string[]> {
  const response = await fetch(new Request(url, { credentials: "same-origin", signal }));
  if (!response.ok) throw new Error(`the playlist answered ${response.status}`);
  return (await response.text()).split(/\r?\n/).map((line) => line.trim());
}

/** What a player had loaded of an HLS stream: from where it starts to how far, in ms, and whether it was reading on. */
export interface Loaded {
  from: number;
  to: number;
  ahead: boolean;
}

/** How far a segment's start may be from where the player had loaded to and still be the next: lengths in a playlist are rounded. */
const BOUNDARY_MS = 100;

/**
 * The files `loaded` takes in of the HLS stream at `master`: its first
 * rendition's, which carries what's copied: the first segment (read for the
 * stream's length), those loaded, and the one after where it was reading
 * on, each after its init section (fMP4; parts joined have one each). None
 * where it starts past the end.
 */
export async function segmentsOf(master: string, loaded: Loaded, signal: AbortSignal): Promise<string[]> {
  let url = master;
  let lines = await playlistLines(url, signal);
  const variant = lines.findIndex((line) => line.startsWith("#EXT-X-STREAM-INF:"));
  if (variant >= 0) {
    const uri = lines.slice(variant + 1).find((line) => line && !line.startsWith("#"));
    if (!uri) return [];
    url = new URL(uri, url).href;
    lines = await playlistLines(url, signal);
  }
  let init: string | null = null;
  const segments: { init: string | null; file: string; start: number; end: number }[] = [];
  let duration = 0;
  for (const line of lines) {
    if (line.startsWith("#EXT-X-MAP:")) {
      const uri = /URI="([^"]+)"/.exec(line)?.[1];
      init = uri ? new URL(uri, url).href : null;
    } else if (line.startsWith("#EXTINF:")) {
      duration = (Number.parseFloat(line.slice("#EXTINF:".length)) || 0) * 1000;
    } else if (line && !line.startsWith("#")) {
      const start = segments.at(-1)?.end ?? 0;
      segments.push({ init, file: new URL(line, url).href, start, end: start + duration });
    }
  }
  const first = segments.findIndex((s) => loaded.from < s.end);
  if (first < 0) return [];
  // Past what it loaded: the one it was reading, which counts too.
  const reached = loaded.ahead ? loaded.to - BOUNDARY_MS : loaded.to;
  const past = segments.findIndex((s, i) => i > first && s.start > reached);
  const read = segments.slice(first, past < 0 ? undefined : past + (loaded.ahead ? 1 : 0));
  if (first > 0) read.unshift(segments[0]!);
  return [...new Set(read.flatMap((s) => (s.init ? [s.init, s.file] : [s.file])))];
}
