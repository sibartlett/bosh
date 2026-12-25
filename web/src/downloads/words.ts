// A download's state in words and an icon (DESIGN.md#downloads, the
// control's states): the control's label, and the sentence its menu opens
// with. Never a plain check for one that's here: that's Watched's.
import { t } from "../i18n";
import { aboutLeft, size } from "../format";
import type { IconName } from "../ui";
import {
  goesLater,
  longName,
  plainName,
  shortName,
  sizeWords,
  whyFailed,
  type AccountDevice,
  type Download,
  type Seen,
} from "./data";
import { keptBytes } from "./kept";

export interface Words {
  /** The icon, where it isn't a ring. */
  icon: IconName | null;
  /** A ring for how far it is, with the arrow while it comes to a device. */
  ring: { pct: number; arrow: boolean } | null;
  /** The control's words: "Queued", "Downloaded", "On iPad". */
  label: string;
  /** How far, where it moves. */
  pct: number | null;
  /** The menu's sentence. */
  line: string;
}

/** A step under way, with about how long it has left once that's known: "Converting 42% · about 12 min". */
const withLeft = (line: string, d: Download) => [line, aboutLeft(d.left_ms)].filter(Boolean).join(" · ");

export function wordsOf(
  s: Seen,
  devices: AccountDevice[] | undefined,
  freeHere: number | null,
  offline = false,
): Words {
  const d = s.download;
  const long = longName(d.device, devices);
  // The control's words are few: the device's name alone, its twins told apart in the menu.
  const short = plainName(d.device, devices);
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
        line: withLeft(t("downloads:line.converting", { pct: s.pct ?? 0 }), d),
      };
    case "ready":
      // Coming to this device one at a time: the rest wait their turn.
      return s.mine
        ? {
            icon: "clock",
            ring: null,
            label: t("downloads:state.waiting"),
            pct: null,
            line: t("downloads:line.behind"),
          }
        : {
            icon: "device",
            ring: null,
            label: t("downloads:state.waitingFor", { device: short }),
            pct: null,
            line: t("downloads:line.waitingFor", { device: long }),
          };
    case "waiting":
      // Its file was cleared before its device came for it: made again when the device opens Bosh.
      if (s.mine)
        return offline
          ? {
              icon: "clock",
              ring: null,
              label: t("downloads:state.cleared"),
              pct: null,
              line: t("downloads:line.clearedOffline"),
            }
          : {
              icon: "clock",
              ring: null,
              label: t("downloads:state.queued"),
              pct: null,
              line: t("downloads:line.cleared"),
            };
      return {
        icon: "clock",
        ring: null,
        label: t("downloads:state.waitingFor", { device: short }),
        pct: null,
        line: t("downloads:line.clearedFor", { device: long }),
      };
    case "collecting": {
      const got = s.kept ? keptBytes(s.kept) : sized !== null ? Math.round(((s.pct ?? 0) / 100) * sized) : 0;
      return {
        icon: null,
        ring: { pct: s.pct ?? 0, arrow: true },
        label: s.mine ? t("downloads:state.collecting") : t("downloads:state.collectingOn", { device: short }),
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
            line: t("downloads:line.here", { quality: sizeWords(d.size), size: size(s.kept?.bytes ?? sized ?? 0) }),
          }
        : {
            icon: "downloaded",
            ring: null,
            label: t("downloads:state.on", { device: short }),
            pct: null,
            line: t("downloads:line.on", { device: long, quality: sizeWords(d.size) }),
          };
    case "removing":
      return {
        icon: "device",
        ring: null,
        label: t("downloads:state.removedFrom", { device: short }),
        pct: null,
        line: t("downloads:other.removedThere"),
      };
    case "failed":
      return {
        icon: "alert",
        ring: null,
        label: t("downloads:state.failed"),
        pct: null,
        line: whyFailed(d),
      };
  }
}

/** A row's words on Other devices, where its device has its own heading: "Downloading 35%", "Ready · it comes when Bosh opens there". */
export function elsewhereWords(s: Seen): string {
  const d = s.download;
  switch (s.shown) {
    case "queued":
      return t("downloads:there.queued");
    case "converting":
      return withLeft(t("downloads:there.converting", { pct: s.pct ?? 0 }), d);
    case "ready":
      return t("downloads:there.ready");
    case "collecting":
      return t("downloads:there.collecting", { pct: s.pct ?? 0 });
    case "room":
      return t("downloads:state.room");
    case "waiting":
      return t("downloads:there.cleared");
    case "on_device":
      return t("downloads:there.here", { quality: sizeWords(d.size), size: size(d.bytes ?? 0) });
    case "removing":
      return t("downloads:other.removedThere");
    case "failed":
      return whyFailed(d);
  }
}

/**
 * What's said once `failed`, all for one device, are cleared: that they are,
 * or, with some that device is still to remove, when they go from it.
 */
export function clearedWords(title: string, failed: Download[], devices: AccountDevice[] | undefined): string {
  const going = failed.find(goesLater);
  return going
    ? t("downloads:said.removedFrom", { title, device: shortName(going.device, devices) })
    : t("downloads:said.cleared", { title });
}
