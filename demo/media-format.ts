import { cardWidths, resumeWidths, wideWidths } from "../web/src/pictures";

export const videoWidth = 1280;
export const videoHeight = 720;
/** The smaller encode the sample episode offers as a quality. */
export const smallHeight = 480;
export const liveFolder = "linear-720p";
export const mediaIndex = "index-720p.json";
export const previewsFolder = "previews-720p";
export const videoFile = (id: string, height = videoHeight, mono = false) =>
  `${id}-${height}p${mono ? "-mono" : ""}.mp4`;

/** A film's still, taken from its video: the backdrop it falls back to. */
export const stillFile = (id: string) => artworkFile({ id, kind: "backdrop" });

export function artworkFile({
  id,
  kind = "poster",
  extension = "jpg",
}: {
  id: string;
  kind?: string;
  extension?: string;
}) {
  return kind === "backdrop" ? `${id}.${extension}` : `${id}-${kind}.${extension}`;
}

/** Seek previews laid out as the server lays them out (crates/transcoder/src/trickplay.rs): 320 wide, 10 × 10 to a sheet. */
export const previewWidth = 320;
export const previewColumns = 10;
export const previewRows = 10;
/** Raised when the way sheets are made changes, so a new set replaces the old. */
const previewVersion = 1;
/** A thumbnail every 2–10 s, about 360 for a film, as the server's default. */
export const previewInterval = (duration: number) =>
  Math.floor(Math.min(10_000, Math.max(2_000, duration / 360)) / 1000) * 1000;
/** A set's folder, named by what made it, as the server names its sets. */
export const previewSet = (id: string, interval: number, width: number) =>
  `${previewsFolder}/${id}-${interval}-${width}-v${previewVersion}`;

/**
 * The widths the web client asks a picture for with `?width=`. The media
 * script makes a WebP copy of each poster and backdrop at each one narrower
 * than it, and site/worker.mjs serves those copies.
 */
export const pictureWidths = [...new Set([...cardWidths, ...resumeWidths, ...wideWidths])];

/** A picture's copy `width` wide, beside it: `sintel-poster.jpg` → `sintel-poster.w240.webp`. */
export const sizedFile = (file: string, width: number) => `${file.replace(/\.[^.]+$/, "")}.w${width}.webp`;

// The first episode has a second soundtrack and a smaller encode of each mix.
export const sampleEpisode = "llama-drama";
