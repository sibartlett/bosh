// What this browser plays from a downloaded file beyond H.264, said to the
// server with the rest of what the device is (specs/api.md#downloads), so
// Original is offered for a copy in HEVC only where it plays. Asked of the
// file a download is, an MP4 tagged `hvc1` played by its address, not of
// streaming, which a browser can answer otherwise.
import { within } from "../offline/keep";
import { HEVC, HEVC_10 } from "../profile";
import type { components } from "../schema";
import { smooth } from "./smooth";

export type Decoded = components["schemas"]["DecodedVideo"];

/** Each kind as its file names it. */
const TYPES: [Decoded, string][] = [
  ["hevc", HEVC],
  ["hevc10", HEVC_10],
];

/** How long the browser has to answer: past it, it's taken as playing neither, and is asked again as Bosh next opens. */
const ANSWERS_WITHIN = 3000;

/** Whether files of a type play smoothly at 4K, 60 frames a second: the largest picture the server copies. */
async function plays(contentType: string): Promise<boolean> {
  const said = await smooth({ contentType, width: 3840, height: 2160, bitrate: 25_000_000, framerate: 60 });
  // It can't say how well: only one that's sure it plays it at all.
  return said ?? document.createElement("video").canPlayType(contentType) === "probably";
}

/** What's played, with no more waiting than `ANSWERS_WITHIN`. */
async function ask(): Promise<Decoded[]> {
  const said = await within(Promise.all(TYPES.map(([, type]) => plays(type))), ANSWERS_WITHIN);
  return TYPES.flatMap(([name], i) => (said?.[i] ? [name] : []));
}

let asked: Promise<Decoded[]> | null = null;

/** The kinds of HEVC this browser plays from a file, asked once a page. */
export const decodesHere = (): Promise<Decoded[]> => (asked ??= ask());

/** For tests: asked again. */
export function forgetDecodes() {
  asked = null;
}
