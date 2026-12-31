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

/** HLS, played by the browser itself. */
const HLS = "application/vnd.apple.mpegurl";
/** What every stream of Bosh's can be made of, asked of Media Source Extensions. */
const STREAMED = 'video/mp4; codecs="avc1.42E01E,mp4a.40.2"';

/** HEVC as an MP4 names it (`hvc1`), Main and Main 10, to level 5.1. */
export const HEVC = 'video/mp4; codecs="hvc1.1.6.L153.B0"';
export const HEVC_10 = 'video/mp4; codecs="hvc1.2.4.L153.B0"';

export const supportsLiveSync = () =>
  typeof globalThis.MediaSource?.isTypeSupported === "function" && MediaSource.isTypeSupported(STREAMED);

/**
 * Why a browser plays none of Bosh's streams, on demand or live: it has no
 * Media Source Extensions (`mse`; one that has them turned off looks the
 * same to a page as one without them), or they take none of the formats
 * streamed (`formats`). Null where it plays them.
 */
export type NoStreams = "mse" | "formats";
export function whyNoStreams(video: HTMLVideoElement = document.createElement("video")): NoStreams | null {
  const { plays, streams } = asks(video);
  if (plays(HLS) || streams(STREAMED)) return null;
  return globalThis.MediaSource ? "formats" : "mse";
}

/** The browser's device profile. */
export function deviceProfile(video: HTMLVideoElement = document.createElement("video")): DeviceProfile {
  const { plays, streams } = asks(video);
  const either: Says = (type) => plays(type) || streams(type);
  const containers = [
    either('video/mp4; codecs="avc1.42E01E"') && "mp4",
    either('video/mp4; codecs="avc1.42E01E"') && "m4v",
    either('video/webm; codecs="vp9"') && "webm",
    // QuickTime, which Safari plays as it does MP4; asked of the element alone, as Media Source takes none.
    plays("video/quicktime") && "mov",
  ].filter((c): c is string => !!c);

  const decoders: Decoder[] = [];
  if (either('video/mp4; codecs="avc1.640033"')) {
    decoders.push(
      // eslint-disable-next-line bosh/no-literal-words -- codec profiles' names, sent to the server
      decoder("h264", { profiles: ["Constrained Baseline", "Baseline", "Main", "High"], max_bit_depth: 8 }),
    );
  }
  // Codec profiles' names, sent to the server.
  /* eslint-disable bosh/no-literal-words */
  const hevc = [either(HEVC) && "Main", either(HEVC_10) && "Main 10"];
  /* eslint-enable bosh/no-literal-words */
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
  const native = plays(HLS);
  const hls = whyNoStreams(video) === null;
  // The sound its streams take, asked of whichever plays them, surround's first choice first. Opus comes in MP4
  // there, which Safari plays only from version 17: one that plays it in WebM alone gets it converted. hls.js takes
  // no E-AC-3 in MPEG-TS, where copied H.264 comes, whatever Media Source says.
  const inStreams = native ? plays : streams;
  const streamed = [
    native && plays('audio/mp4; codecs="ec-3"') && "eac3",
    inStreams('audio/mp4; codecs="ac-3"') && "ac3",
    // Firefox takes it in MP4 alone.
    (inStreams("audio/mpeg") || inStreams('audio/mp4; codecs="mp3"')) && "mp3",
    inStreams('audio/mp4; codecs="flac"') && "flac",
    inStreams('audio/mp4; codecs="opus"') && "opus",
    "aac",
  ].filter((c): c is string => !!c);
  // MP3 comes in MPEG-TS too, where H.264 is copied. In fMP4 no browser asked so far takes it, whatever it says of
  // the names above: asked by the one the server's playlist gives it there, each says so.
  const inFmp4 = streamed.filter((codec) => codec !== "mp3" || inStreams('audio/mp4; codecs="mp4a.40.34"'));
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
    // A browser says nothing of a codec's channels: each decodes at the output's.
    audio_decode_channels: {},
    // Safari, which plays HLS itself and has AirPlay, mixes 5.1 down to the speakers it has, so a 5.1 track plays
    // as it is there. Elsewhere two channels, as a conversion for Media Source keeps to: other browsers that play
    // HLS themselves (Chrome's, lately) aren't known to mix down as well.
    audio_channels: native && "webkitShowPlaybackTargetPicker" in video ? 6 : 2,
    // Text comes beside the stream as WebVTT, which `<track>` shows; pictures are drawn into the video.
    subtitles: ["webvtt"],
    audio_track_switching: false,
    // It plays the next stream beside this one, and moves over on the last picture.
    seamless_switch: hls,
    hls: hls ? { segments: ["ts", "fmp4"], variants: true, audio: streamed, fmp4_audio: inFmp4 } : null,
    screen,
    // A copy of several parts plays as it is, file after file (player/Playing.tsx).
    part_lists: true,
  };
}

/**
 * A random UUID (v4). `crypto.randomUUID` is only in secure contexts, and a
 * server on the local network is often reached over plain HTTP.
 */
export function newUuid(): string {
  if (typeof crypto.randomUUID === "function") return crypto.randomUUID();
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  bytes[6] = (bytes[6]! & 0x0f) | 0x40;
  bytes[8] = (bytes[8]! & 0x3f) | 0x80;
  const hex = [...bytes].map((b) => b.toString(16).padStart(2, "0")).join("");
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}

/** A device for this page alone, where storage is refused (a private window). */
let unkept: string | undefined;

/** The id this browser plays as, kept so each visit is the same device. */
export function deviceId(): string {
  const key = "bosh.device";
  try {
    const kept = localStorage.getItem(key);
    if (kept) return kept;
    const made = newUuid();
    localStorage.setItem(key, made);
    return made;
  } catch {
    unkept ??= newUuid();
    return unkept;
  }
}
