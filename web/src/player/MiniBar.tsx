// The small player's bar (DESIGN.md#the-player): what plays, its buttons and
// how far it has got.
import { useTranslation } from "react-i18next";
import type { CSSProperties } from "react";
import { worded, type Sentence } from "../i18n";
import { namesInTitle, NamesLine } from "../ui/NamesIn";
import { PIcon } from "./icons";

export function MiniBar(props: {
  title: string | null;
  /** What's said under the title, as while it moves to a device. */
  line: Sentence | null;
  paused: boolean;
  /** Nothing to play or pause yet: its button says so, and does nothing. */
  waits: boolean;
  /** How much of it has played, in percent. */
  share: number;
  onExpand: () => void;
  onToggle: () => void;
  onClose: () => void;
}) {
  const { t } = useTranslation(["common", "player"]);
  const { title, paused } = props;
  return (
    <div className="p-mini-bar">
      <button type="button" className="p-mini-open" onClick={props.onExpand}>
        <span className="sr-only">{t("player:ui.openThe")} </span>
        <strong>
          <NamesLine text={title ?? t("player:ui.playing")} names={namesInTitle(title)} />
        </strong>
        {props.line && <small className="p-mini-said">{worded(props.line)}</small>}
      </button>
      <button
        type="button"
        className="p-button"
        aria-label={paused ? t("player:ui.play") : t("player:ui.pause")}
        aria-disabled={props.waits || undefined}
        onClick={props.onToggle}
      >
        <PIcon name={paused ? "play" : "pause"} />
      </button>
      <button
        type="button"
        className="p-button p-mini-expand"
        aria-label={t("player:ui.open")}
        title={t("player:ui.open")}
        onClick={props.onExpand}
      >
        <PIcon name="expand" />
      </button>
      <button
        type="button"
        className="p-button"
        aria-label={t("player:ui.stopClose")}
        title={t("player:ui.stopCloseShort")}
        onClick={props.onClose}
      >
        <PIcon name="close" />
      </button>
      <span className="p-mini-progress" aria-hidden="true">
        <span style={{ width: `${props.share}%` } as CSSProperties} />
      </span>
    </div>
  );
}
