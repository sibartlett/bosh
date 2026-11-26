// What the person sets in the player and keeps from one playing to the
// next in this browser: the subtitles' look and the volume. A convenience,
// so a browser that keeps nothing (a private window) just starts from the
// defaults.
import { count, decimal } from "../format";
import { t } from "../i18n";

export const SPEEDS = [0.5, 0.75, 1, 1.25, 1.5, 1.75, 2] as const;
// Kept as they are in browsers (their names are `player:subtitleStyle`).
// eslint-disable-next-line bosh/no-literal-words -- kept values, named by the catalog
export const SUB_SIZES = ["Small", "Medium", "Large", "Extra large"] as const;
export const SUB_COLORS = ["White", "Yellow", "Spring"] as const;
export const SUB_BACKS = ["None", "Shadow", "Box"] as const;

export type SubSize = (typeof SUB_SIZES)[number];
export type SubColor = (typeof SUB_COLORS)[number];
export type SubBack = (typeof SUB_BACKS)[number];

export interface SubtitleStyle {
  size: SubSize;
  color: SubColor;
  back: SubBack;
}

export const DEFAULT_STYLE: SubtitleStyle = { size: "Medium", color: "White", back: "Shadow" };

const STYLE_KEY = "bosh.player.subtitles";
const VOLUME_KEY = "bosh.player.volume";

function read(key: string): unknown {
  try {
    const text = globalThis.localStorage?.getItem(key);
    return text ? JSON.parse(text) : null;
  } catch {
    return null;
  }
}

function write(key: string, value: unknown) {
  try {
    globalThis.localStorage?.setItem(key, JSON.stringify(value));
  } catch {
    // Kept for this playing only.
  }
}

/** The subtitles' look as kept, each part checked against what it may be. */
export function loadStyle(): SubtitleStyle {
  const kept = read(STYLE_KEY) as Partial<SubtitleStyle> | null;
  const pick = <T extends string>(list: readonly T[], value: unknown, fallback: T): T =>
    list.includes(value as T) ? (value as T) : fallback;
  return {
    size: pick(SUB_SIZES, kept?.size, DEFAULT_STYLE.size),
    color: pick(SUB_COLORS, kept?.color, DEFAULT_STYLE.color),
    back: pick(SUB_BACKS, kept?.back, DEFAULT_STYLE.back),
  };
}

export function saveStyle(style: SubtitleStyle) {
  write(STYLE_KEY, style);
}

/** The volume, 0 to 100, and whether it's muted. */
export interface Volume {
  level: number;
  muted: boolean;
}

export function loadVolume(): Volume {
  const kept = read(VOLUME_KEY) as Partial<Volume> | null;
  const level = typeof kept?.level === "number" && kept.level >= 0 && kept.level <= 100 ? Math.round(kept.level) : 100;
  return { level, muted: kept?.muted === true };
}

export function saveVolume(volume: Volume) {
  write(VOLUME_KEY, volume);
}

export function speedLabel(rate: number): string {
  return rate === 1 ? t("player:speed.normal") : t("player:speed.rate", { rate: count(rate) });
}

/** A subtitle timing offset in seconds, as the menu says it: "+0.5 s", "−1.0 s", "As in the file". */
export function offsetLabel(seconds: number, zero = t("player:offset.asInFile")): string {
  if (seconds === 0) return zero;
  return t("player:offset.seconds", { n: `${seconds > 0 ? "+" : "−"}${decimal(Math.abs(seconds), 1)}` });
}

/** A subtitle size's share of the picture-in-picture window's height. */
const PIP_SHARE: Record<SubSize, number> = { Small: 0.045, Medium: 0.055, Large: 0.065, "Extra large": 0.08 };
/** The least subtitles are drawn at there, in pixels, to stay readable in a small window. */
export const PIP_LEAST = 12;

/** Subtitles' size in a picture-in-picture window `height` pixels tall: the person's size as a share of it. */
export function pipCueSize(size: SubSize, height: number): number {
  return Math.max(PIP_LEAST, Math.round(height * PIP_SHARE[size]));
}
