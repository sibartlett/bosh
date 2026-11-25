// The Quality menu's words (specs/playback.md#quality): the server says
// which qualities a copy offers, at what bitrate and lines; these name them.
import type { components } from "./schema";

export type QualityName = components["schemas"]["QualityName"];
type Offered = components["schemas"]["OfferedQuality"];

/** A quality as the table names it, for one the copy doesn't name otherwise. */
const named: Record<QualityName, string> = {
  original: "Original",
  auto: "Automatic",
  "30m": "30 Mbps 4K",
  "15m": "15 Mbps 4K",
  "20m": "20 Mbps 1080p",
  "12m": "12 Mbps 1080p",
  "8m": "8 Mbps 1080p",
  "4m": "4 Mbps 720p",
  "2m": "2 Mbps 480p",
};

/** A quality's name for a copy: "8 Mbps 720p" for a 720p copy's 8 Mbps; "8 Mbps" for a copy whose size isn't known. */
export function qualityLabel(id: QualityName, offered: Offered[]): string {
  const at = offered.find((o) => o.id === id);
  if (!at) return named[id];
  const mbps = `${at.kbps / 1000} Mbps`;
  if (at.lines == null) return mbps;
  return `${mbps} ${at.lines >= 2160 ? "4K" : `${at.lines}p`}`;
}
