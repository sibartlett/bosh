// What this browser plays, as a device profile (specs/playback.md#device-profiles):
// asked of the browser itself, never guessed from its name. The list of what
// browsers claim and then fail to play comes with the real client.
import type { components } from "./schema";

export type DeviceProfile = components["schemas"]["ProfileBody"];
type Decoder = components["schemas"]["VideoDecoderBody"];

/** A decoder with no limits but those given. */
function decoder(codec: string, given: Partial<Decoder> = {}): Decoder {
  return {
    codec,
    profiles: [],
    max_width: null,
    max_height: null,
    max_fps: null,
    max_bit_depth: null,
    max_level: null,
    max_bitrate: null,
    ...given,
  };
}

/** What the browser says of a media type: from `<video>`, or Media Source Extensions for HLS through hls.js. */
type Says = (type: string) => boolean;

function asks(video: HTMLVideoElement): { plays: Says; streams: Says } {
  const plays: Says = (type) => video.canPlayType(type) !== "";
  const mse = globalThis.MediaSource;
  const streams: Says = (type) => typeof mse?.isTypeSupported === "function" && mse.isTypeSupported(type);
  return { plays, streams };
}

/** The browser's device profile. */
export function deviceProfile(video: HTMLVideoElement = document.createElement("video")): DeviceProfile {
  const { plays, streams } = asks(video);
  const either: Says = (type) => plays(type) || streams(type);
  const containers = [
    either('video/mp4; codecs="avc1.42E01E"') && "mp4",
    either('video/mp4; codecs="avc1.42E01E"') && "m4v",
    either('video/webm; codecs="vp9"') && "webm",
  ].filter((c): c is string => !!c);

  const decoders: Decoder[] = [];
  if (either('video/mp4; codecs="avc1.640033"')) {
    decoders.push(decoder("h264", { profiles: ["Constrained Baseline", "Baseline", "Main", "High"], max_bit_depth: 8 }));
  }
  const hevc = [either('video/mp4; codecs="hvc1.1.6.L153.B0"') && "Main", either('video/mp4; codecs="hvc1.2.4.L153.B0"') && "Main 10"];
  const hevcProfiles = hevc.filter((p): p is string => !!p);
  if (hevcProfiles.length) decoders.push(decoder("hevc", { profiles: hevcProfiles }));
  if (either('video/webm; codecs="vp09.00.51.08"')) decoders.push(decoder("vp9"));
  if (either('video/mp4; codecs="av01.0.15M.08"')) decoders.push(decoder("av1"));

  const audio = [
    either('audio/mp4; codecs="mp4a.40.2"') && "aac",
    either("audio/mpeg") && "mp3",
    either('audio/webm; codecs="opus"') && "opus",
    either('audio/webm; codecs="vorbis"') && "vorbis",
    either('audio/mp4; codecs="flac"') && "flac",
    either('audio/mp4; codecs="ac-3"') && "ac3",
    either('audio/mp4; codecs="ec-3"') && "eac3",
  ].filter((c): c is string => !!c);

  // Safari plays HLS itself; elsewhere hls.js does, on Media Source Extensions.
  const hls = plays("application/vnd.apple.mpegurl") || streams('video/mp4; codecs="avc1.42E01E,mp4a.40.2"');
  const scale = globalThis.devicePixelRatio || 1;
  const screen = globalThis.screen?.width
    ? { width: Math.round(globalThis.screen.width * scale), height: Math.round(globalThis.screen.height * scale) }
    : null;
  return {
    containers,
    video: decoders,
    hdr: [],
    audio_decode: audio,
    audio_passthrough: [],
    audio_channels: 2,
    // Text comes beside the stream as WebVTT, which `<track>` shows; pictures are drawn into the video.
    subtitles: ["webvtt"],
    audio_track_switching: false,
    // It plays the next stream beside this one, and moves over on the last picture.
    seamless_switch: hls,
    hls: hls ? { segments: ["ts", "fmp4"], variants: true } : null,
    screen,
    // A copy of several parts plays as it is, file after file (Player.tsx).
    part_lists: true,
  };
}

/** A device for this page alone, where storage is refused (a private window). */
let unkept: string | undefined;

/** The id this browser plays as, kept so each visit is the same device. */
export function deviceId(): string {
  const key = "bosh.device";
  try {
    const kept = localStorage.getItem(key);
    if (kept) return kept;
    const made = crypto.randomUUID();
    localStorage.setItem(key, made);
    return made;
  } catch {
    unkept ??= crypto.randomUUID();
    return unkept;
  }
}
