// The Quality menu's words (specs/playback.md#quality): the server says
// which qualities a copy offers, at what bitrate and lines; these name them.
import { count } from "./format";
import { t } from "./i18n";
import type { components } from "./schema";

export type QualityName = components["schemas"]["QualityName"];
type Offered = components["schemas"]["OfferedQuality"];

/** The table's qualities: their bitrate and lines. */
const table: Partial<Record<QualityName, readonly [number, string]>> = {
  "30m": [30, "4K"],
  "15m": [15, "4K"],
  "20m": [20, "1080p"],
  "12m": [12, "1080p"],
  "8m": [8, "1080p"],
  "4m": [4, "720p"],
  "2m": [2, "480p"],
};

/** A quality as the table names it, for one the copy doesn't name otherwise; one a newer server names, by its id. */
export function qualityName(id: QualityName): string {
  if (id === "original") return t("quality.original");
  if (id === "auto") return t("quality.auto");
  const row = table[id];
  if (!row) return id;
  const [mbps, lines] = row;
  return t("quality.at", { mbps: t("quality.mbps", { mbps: count(mbps) }), lines });
}

/** A quality's name for a copy: "8 Mbps 720p" for a 720p copy's 8 Mbps; "8 Mbps" for a copy whose size isn't known. */
export function qualityLabel(id: QualityName, offered: Offered[]): string {
  const at = offered.find((o) => o.id === id);
  if (!at) return qualityName(id);
  const mbps = t("quality.mbps", { mbps: count(at.kbps / 1000) });
  if (at.lines == null) return mbps;
  return t("quality.at", { mbps, lines: at.lines >= 2160 ? "4K" : `${at.lines}p` });
}
