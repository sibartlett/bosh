// A download's state in words and an icon (DESIGN.md#downloads, the
// control's states): the control's label, and the sentence its menu opens
// with. Never a plain check for one that's here: that's Watched's.
import { t } from "../i18n";
import { size } from "../format";
import type { IconName } from "../ui";
import { whyFailed, type DownloadDevice, type Seen, nameOf } from "./data";
import { shortName } from "./device";
import { keptBytes } from "./kept";

export interface Words {
  /** The icon, where it isn't a ring. */
  icon: IconName | null;
  /** A ring for how far it is, with the arrow while it comes here. */
  ring: { pct: number; arrow: boolean } | null;
  /** The control's words: "Queued", "Downloaded", "On iPad". */
  label: string;
  /** How far, where it moves. */
  pct: number | null;
  /** The menu's sentence. */
  line: string;
}

export function wordsOf(s: Seen, devices: DownloadDevice[] | undefined, freeHere: number | null): Words {
  const d = s.download;
  const name = nameOf(d.device ?? d.collector ?? null, devices);
  const short = d.device === null && !d.collector ? t("downloads:aDevice") : shortName(name);
  const sized = d.bytes ?? null;
  switch (s.shown) {
    case "queued":
      return {
        icon: "clock",
        ring: null,
        label: s.mine ? t("downloads:state.queued") : t("downloads:state.queuedFor", { device: short }),
        pct: null,
        line: t("downloads:line.queued"),
      };
    case "converting":
      return {
        icon: null,
        ring: { pct: s.pct ?? 0, arrow: false },
        label: s.mine ? t("downloads:state.converting") : t("downloads:state.convertingFor", { device: short }),
        pct: s.pct,
        line: t("downloads:line.converting", { pct: s.pct ?? 0 }),
      };
    case "waiting":
      return {
        icon: "device",
        ring: null,
        label: d.device === null ? t("downloads:state.waitingAny") : t("downloads:state.waitingFor", { device: short }),
        pct: null,
        line: d.device === null ? t("downloads:line.waitingAny") : t("downloads:line.waitingFor", { device: name }),
      };
    case "collecting": {
      const got = s.kept ? keptBytes(s.kept) : 0;
      return {
        icon: null,
        ring: { pct: s.pct ?? 0, arrow: true },
        label: t("downloads:state.collecting"),
        pct: s.pct,
        line:
          sized === null
            ? t("downloads:state.collecting")
            : t("downloads:line.collecting", { got: size(got), of: size(sized) }),
      };
    }
    case "room":
      return {
        icon: "room",
        ring: null,
        label: t("downloads:state.room"),
        pct: null,
        line: t("downloads:line.room", {
          needs: size(s.needs ?? sized ?? 0),
          free: size(freeHere ?? 0),
        }),
      };
    case "on_device":
      return s.mine
        ? {
            icon: "downloaded",
            ring: null,
            label: t("downloads:state.here"),
            pct: null,
            line: t("downloads:line.here", { quality: d.size, size: size(s.kept?.bytes ?? sized ?? 0) }),
          }
        : {
            icon: "downloaded",
            ring: null,
            label: t("downloads:state.on", { device: short }),
            pct: null,
            line: t("downloads:line.on", { device: name, quality: d.size }),
          };
    case "expired":
      return {
        icon: "again",
        ring: null,
        label: t("downloads:state.expired"),
        pct: null,
        line: t("downloads:line.expired"),
      };
    case "failed":
      return {
        icon: "alert",
        ring: null,
        label: t("downloads:state.failed"),
        pct: null,
        line: whyFailed(d.error),
      };
  }
}
