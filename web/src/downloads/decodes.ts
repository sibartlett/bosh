// What this browser plays from a downloaded file beyond H.264, said to the
// server with the rest of what the device is (specs/api.md#downloads), so
// Original is offered for a copy in HEVC only where it plays. Asked of the
// file a download is, an MP4 tagged `hvc1` played by its address, not of
// streaming, which a browser can answer otherwise.
import type { components } from "../schema";

export type Decoded = components["schemas"]["DecodedVideo"];

/** Each kind as its file names it: Main and Main 10, to level 5.1, as high as the server copies. */
const TYPES: [Decoded, string][] = [
  ["hevc", 'video/mp4; codecs="hvc1.1.6.L153.B0"'],
  ["hevc10", 'video/mp4; codecs="hvc1.2.4.L153.B0"'],
];

/** How long the browser has to answer: past it, it's taken as playing neither, and is asked again as Bosh next opens. */
const ANSWERS_WITHIN = 3000;

/** Whether files of a type play smoothly at 4K, 60 frames a second: the largest picture the server copies. */
async function plays(contentType: string): Promise<boolean> {
  try {
    const info = await navigator.mediaCapabilities.decodingInfo({
      type: "file",
      video: { contentType, width: 3840, height: 2160, bitrate: 25_000_000, framerate: 60 },
    });
    return info.supported && info.smooth;
  } catch {
    // It can't say how well: only one that's sure it plays it at all.
    return document.createElement("video").canPlayType(contentType) === "probably";
  }
}

/** What's played, with no more waiting than `ANSWERS_WITHIN`. */
async function ask(): Promise<Decoded[]> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<boolean[]>((done) => {
    timer = setTimeout(() => done([]), ANSWERS_WITHIN);
  });
  const said = await Promise.race([Promise.all(TYPES.map(([, type]) => plays(type))), late]);
  clearTimeout(timer);
  return TYPES.flatMap(([name], i) => (said[i] ? [name] : []));
}

let asked: Promise<Decoded[]> | null = null;

/** The kinds of HEVC this browser plays from a file, asked once a page. */
export const decodesHere = (): Promise<Decoded[]> => (asked ??= ask());

/** For tests: asked again. */
export function forgetDecodes() {
  asked = null;
}
