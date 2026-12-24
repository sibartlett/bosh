import { mkdir, mkdtemp, rename, rm } from "node:fs/promises";
import { join } from "node:path";
import type { Assets } from "./catalog";
import media from "./media.json";
import artwork from "./artwork.json";
import {
  artworkFile,
  liveFolder,
  mediaIndex,
  pictureWidths,
  previewColumns,
  previewInterval,
  previewRows,
  previewSet,
  previewWidth,
  sampleEpisode,
  smallHeight,
  sizedFile,
  stillFile,
  videoFile,
  videoHeight,
  videoWidth,
} from "./media-format";
import { upToDate } from "./media-made";
import { liveLineup } from "./schedule";

const output = join(import.meta.dir, "public", "media");
await mkdir(output, { recursive: true });
// A run stopped part way leaves its staging folder; clear them so none is published.
for (const left of new Bun.Glob(".{artwork,encode,segments,previews,sizes}-*").scanSync({
  cwd: output,
  dot: true,
  onlyFiles: false,
}))
  await rm(join(output, left), { recursive: true, force: true });
const frameSize = `${videoWidth}:${videoHeight}`;

async function run(command: string[]) {
  const process = Bun.spawn(command, { stdout: "pipe", stderr: "inherit" });
  const result = await new Response(process.stdout).text();
  if (await process.exited) throw new Error(`${command[0]} failed`);
  return result;
}

/** Runs `work` in a fresh staging folder under the output, removed afterwards. */
async function withStaging<T>(prefix: string, work: (staging: string) => Promise<T>) {
  const staging = await mkdtemp(join(output, prefix));
  try {
    return await work(staging);
  } finally {
    await rm(staging, { recursive: true, force: true });
  }
}

/** One frame of `source`, filling `size` (w:h), from `seek` seconds in. */
function extractFrame(source: string, size: string, image: string, seek?: number) {
  return run([
    "ffmpeg",
    "-v",
    "error",
    ...(seek === undefined ? [] : ["-ss", String(seek)]),
    "-i",
    source,
    "-vf",
    `scale=${size}:force_original_aspect_ratio=increase,crop=${size},setsar=1`,
    "-frames:v",
    "1",
    "-q:v",
    "3",
    image,
  ]);
}

function download(url: string, path: string) {
  return run([
    "curl",
    "--fail",
    "--location",
    "--retry",
    "2",
    "--silent",
    "--show-error",
    "--user-agent",
    "BoshDemo/1.0 (https://github.com/sibartlett/bosh)",
    "--output",
    path,
    url,
  ]);
}

async function prepareArtwork(picture: (typeof artwork)[number]) {
  const size = picture.kind === "portrait" ? "320:320" : "600:900";
  const destination = join(output, artworkFile(picture));
  // One without artwork of its own is cut from its film's still.
  if (await upToDate(destination, ...(picture.download ? [] : [join(output, stillFile(picture.id))]))) return;
  await withStaging(".artwork-", async (staging) => {
    const image = join(staging, artworkFile(picture));
    if (picture.original) {
      if (!picture.download) throw new Error(`Missing original artwork source for ${picture.id}`);
      await download(picture.download, image);
    } else {
      const source = picture.download ? join(staging, "source") : join(output, stillFile(picture.id));
      if (picture.download) await download(picture.download, source);
      await extractFrame(source, size, image);
    }
    await rename(image, destination);
  });
}

async function prepareFilm(film: (typeof media)[number], video: string, still: string) {
  if ((await Bun.file(video).exists()) && (film.original || (await Bun.file(still).exists()))) return;
  console.log(`Preparing ${film.title}`);
  await withStaging(".encode-", async (staging) => {
    const source = join(staging, "source");
    const encoded = join(staging, "video.mp4");
    const frame = join(staging, "still.jpg");
    await download(film.download, source);
    if (film.original) {
      await rename(source, video);
      return;
    }
    await run([
      "ffmpeg",
      "-v",
      "error",
      "-i",
      source,
      "-map",
      "0:v:0",
      "-map",
      "0:a:0",
      "-vf",
      `scale=${frameSize}:force_original_aspect_ratio=decrease:force_divisible_by=2,pad=${frameSize}:(ow-iw)/2:(oh-ih)/2,setsar=1`,
      "-c:v",
      "libx264",
      "-preset",
      "fast",
      "-pix_fmt",
      "yuv420p",
      "-crf",
      "23",
      "-maxrate",
      "2500k",
      "-bufsize",
      "5000k",
      "-c:a",
      "aac",
      "-ac",
      "2",
      "-movflags",
      "+faststart",
      encoded,
    ]);
    await extractFrame(source, frameSize, frame, film.stillAt);
    await rename(encoded, video);
    await rename(frame, still);
  });
}

/** A film's segments for Live TV, made again when its video is newer. */
async function prepareSegments(id: string, video: string, duration: number) {
  const folder = join(output, liveFolder, id);
  const manifest = join(folder, "segments.m3u8");
  if (!(await upToDate(manifest, video))) {
    await mkdir(join(output, liveFolder), { recursive: true });
    await withStaging(".segments-", async (staging) => {
      await run([
        "ffmpeg",
        "-v",
        "error",
        "-i",
        video,
        "-vf",
        "tpad=stop_mode=clone:stop_duration=2",
        "-af",
        "apad",
        "-t",
        String(2 * Math.ceil(duration / 2000)),
        "-r",
        "30",
        "-c:v",
        "libx264",
        "-preset",
        "fast",
        "-g",
        "60",
        "-sc_threshold",
        "0",
        "-maxrate",
        "2500k",
        "-bufsize",
        "5000k",
        "-c:a",
        "aac",
        "-ac",
        "2",
        "-ar",
        "48000",
        "-f",
        "hls",
        "-hls_time",
        "2",
        "-hls_playlist_type",
        "vod",
        "-hls_segment_filename",
        join(staging, "%d.ts"),
        join(staging, "segments.m3u8"),
      ]);
      await rm(folder, { recursive: true, force: true });
      await rename(staging, folder);
    });
  }
  const segments = Array.from((await Bun.file(manifest).text()).matchAll(/^#EXTINF:([\d.]+)/gm), (match) =>
    Math.round(Number(match[1]) * 1000),
  );
  if (segments.length === 0) throw new Error(`No segments created for ${id}`);
  return segments;
}

/**
 * A film's seek previews: a thumbnail every `interval` ms, tiled into
 * numbered JPEG sheets as the server tiles them. Every frame is decoded,
 * not only keyframes as the server does, so each thumbnail is the moment
 * it names. Made again when the video is newer. Returns how many thumbnails
 * and sheets.
 */
async function preparePreviews(id: string, video: string, width: number, height: number, interval: number) {
  const folder = join(output, previewSet(id, interval, width));
  const made = join(folder, "made.json");
  if (!(await upToDate(made, video))) {
    await mkdir(join(folder, ".."), { recursive: true });
    await withStaging(".previews-", async (staging) => {
      const thumbnails = join(staging, "thumbnails");
      await mkdir(thumbnails);
      await run([
        "ffmpeg",
        "-v",
        "error",
        "-i",
        video,
        "-map",
        "0:v:0",
        "-vf",
        `fps=1000/${interval},scale=${width}:${height}:flags=bilinear`,
        "-q:v",
        "2",
        join(thumbnails, "%05d.jpg"),
      ]);
      const count = Array.from(new Bun.Glob("*.jpg").scanSync(thumbnails)).length;
      if (count === 0) throw new Error(`No seek previews made for ${id}`);
      await run([
        "ffmpeg",
        "-v",
        "error",
        "-framerate",
        "1",
        "-i",
        join(thumbnails, "%05d.jpg"),
        "-vf",
        `tile=${previewColumns}x${previewRows}`,
        "-q:v",
        "7",
        "-start_number",
        "0",
        join(staging, "%d.jpg"),
      ]);
      await rm(thumbnails, { recursive: true });
      const sheets = Array.from(new Bun.Glob("*.jpg").scanSync(staging)).length;
      await Bun.write(join(staging, "made.json"), JSON.stringify({ count, sheets }));
      await rm(folder, { recursive: true, force: true });
      await rename(staging, folder);
    });
  }
  return (await Bun.file(made).json()) as { count: number; sheets: number };
}

/**
 * WebP copies of a poster or backdrop at each of the client's widths
 * narrower than it, never wider: what `?width=` gets in place of the whole
 * picture. Made again when the picture is newer than its copies.
 */
async function prepareSizes(file: string) {
  const source = join(output, file);
  const [width] = (
    await run(["ffprobe", "-v", "error", "-show_entries", "stream=width", "-of", "csv=p=0", source])
  ).split(/\s/);
  if (!(Number(width) > 0)) throw new Error(`No width found for ${file}`);
  for (const size of pictureWidths.filter((size) => size < Number(width))) {
    const destination = join(output, sizedFile(file, size));
    if (await upToDate(destination, source)) continue;
    await withStaging(".sizes-", async (staging) => {
      const image = join(staging, "sized.webp");
      await run([
        "cwebp",
        "-quiet",
        "-q",
        "80",
        "-m",
        "6",
        "-sharp_yuv",
        "-resize",
        String(size),
        "0",
        source,
        "-o",
        image,
      ]);
      await rename(image, destination);
    });
  }
}

const assets: Assets = {};
for (const film of media) {
  const video = join(output, videoFile(film.id));
  const still = join(output, stillFile(film.id));
  await prepareFilm(film, video, still);
  if (film.id === sampleEpisode) await preparePlayback(video);
  const probe = JSON.parse(
    await run([
      "ffprobe",
      "-v",
      "error",
      "-select_streams",
      "v:0",
      "-show_entries",
      "stream=width,height:format=duration",
      "-of",
      "json",
      video,
    ]),
  );
  const duration = Math.round(Number(probe.format.duration) * 1000);
  const { width, height } = probe.streams[0] ?? {};
  if (!(width > 0 && height > 0)) throw new Error(`No video stream found in ${film.id}'s video`);
  const interval = previewInterval(duration);
  const previewHeight = Math.max(2, Math.round((previewWidth * height) / width / 2) * 2);
  assets[film.id] = {
    duration,
    width,
    height,
    previews: {
      interval,
      width: previewWidth,
      height: previewHeight,
      ...(await preparePreviews(film.id, video, previewWidth, previewHeight, interval)),
    },
    ...(liveLineup.includes(film.id) ? { segments: await prepareSegments(film.id, video, duration) } : {}),
  };
}
for (const picture of artwork) await prepareArtwork(picture);
const pictures = new Set([
  ...media.filter((film) => !film.original).map((film) => stillFile(film.id)),
  ...artwork.filter(({ kind }) => kind !== "portrait" && kind !== "logo").map((picture) => artworkFile(picture)),
]);
for (const file of pictures) await prepareSizes(file);
await Bun.write(join(output, mediaIndex), JSON.stringify(assets));

/** The sample episode's other files, each made again when a file it comes from is newer. */
async function preparePlayback(video: string) {
  async function variant(file: string, sources: string[], args: string[]) {
    const dest = join(output, file);
    if (!(await upToDate(dest, ...sources))) {
      await withStaging(".encode-", async (staging) => {
        const staged = join(staging, file);
        const inputs = sources.flatMap((source) => ["-i", source]);
        await run(["ffmpeg", "-v", "error", ...inputs, ...args, "-movflags", "+faststart", staged]);
        await rename(staged, dest);
      });
    }
    return dest;
  }
  const scaled = ["-vf", `scale=854:${smallHeight},setsar=1`];
  const x264 = ["-c:v", "libx264", "-crf", "23", "-maxrate", "2M", "-bufsize", "4M"];
  const small = await variant(videoFile(sampleEpisode, smallHeight), [video], [...scaled, ...x264, "-c:a", "copy"]);
  const oneChannel = ["-c:v", "copy", "-ac", "1", "-c:a", "aac", "-b:a", "96k"];
  const mono = await variant(videoFile(sampleEpisode, videoHeight, true), [video], oneChannel);
  // The two paired, without encoding either again.
  const paired = ["-map", "0:v:0", "-map", "1:a:0", "-c", "copy"];
  await variant(videoFile(sampleEpisode, smallHeight, true), [small, mono], paired);
}
