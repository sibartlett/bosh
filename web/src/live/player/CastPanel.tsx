// The live player's cast panel (DESIGN.md#live-tv, "The live player's cast
// button"): the players' own (player/CastPanel), "Watch Seven on". Its hint
// says once what the device can't do.
import { useTranslation } from "react-i18next";
import { CastPanel } from "../../player/CastPanel";
import type { Target } from "../../remote/socket";
import { behindWords } from "./data";

export function ChannelCastPanel(props: {
  name: string;
  devices: Target[];
  /** The device it plays on, by its id; null for this browser. */
  on: string | null;
  /** That device's name: it may not be listed. */
  device?: string;
  /** How far behind live it plays here, for the hint. */
  behindMs: number;
  onChoose: (target: Target | null) => void;
  onClose: () => void;
}) {
  const { t } = useTranslation("live");
  const hint =
    props.on !== null
      ? t("cast.hintRemote", { device: props.device })
      : props.behindMs >= 2000
        ? t("cast.hintBehind", { behind: behindWords(props.behindMs) })
        : t("cast.hintHere");
  return (
    <CastPanel
      title={props.name ? t("cast.panelTitle", { name: props.name }) : t("cast.panelTitleUnnamed")}
      hint={hint}
      devices={props.devices}
      on={props.on === null ? undefined : { device: props.on, name: props.name, hereLine: t("cast.withPause") }}
      onChoose={props.onChoose}
      onClose={props.onClose}
    />
  );
}
