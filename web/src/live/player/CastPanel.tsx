// The live player's cast panel (DESIGN.md#live-tv, "The live player's cast
// button"): "Watch Seven on", This browser first, then each device as a
// toggle with its kind and what plays there, the one it plays on checked.
// Its hint says once what the device can't do. A sheet on phones.
import { useEffect, useRef, type Ref } from "react";
import { useTranslation } from "react-i18next";
import { PIcon } from "../../player/icons";
import type { Target } from "../../remote/socket";
import { playingLine } from "../../shell/DeviceMenu";
import { markOpened } from "../../ui/modal";
import { kindName } from "../cast";
import { behindWords } from "./data";

/** The cast button: Watch on another device; on the remote, the device it plays on. */
export function CastButton(props: {
  device: string | null;
  open: boolean;
  onClick: () => void;
  ref?: Ref<HTMLButtonElement>;
}) {
  const { t } = useTranslation("live");
  if (props.device === null)
    return (
      <button
        ref={props.ref}
        type="button"
        className="p-button lv-castbtn"
        aria-label={t("cast.button")}
        title={t("cast.button")}
        aria-expanded={props.open}
        aria-controls="lv-cast"
        onClick={props.onClick}
      >
        <PIcon name="cast" />
      </button>
    );
  return (
    <button
      ref={props.ref}
      type="button"
      className="p-button lv-castbtn is-on"
      aria-label={t("cast.buttonOn", { device: props.device })}
      title={t("cast.buttonOnTitle", { device: props.device })}
      aria-expanded={props.open}
      aria-controls="lv-cast"
      onClick={props.onClick}
    >
      <PIcon name="cast" />
      <span>{props.device}</span>
    </button>
  );
}

export function CastPanel(props: {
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
  const { t } = useTranslation(["live", "player"]);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    markOpened(ref.current);
    // The device it plays on may not be listed.
    const rows = ref.current?.querySelector(".p-rows");
    (rows?.querySelector<HTMLElement>('[aria-pressed="true"]') ?? rows?.querySelector("button"))?.focus({
      preventScroll: true,
    });
  }, []);
  const here = props.on === null;
  const hint = here
    ? props.behindMs >= 2000
      ? t("cast.hintBehind", { behind: behindWords(props.behindMs) })
      : t("cast.hintHere")
    : t("cast.hintRemote", { device: props.device });
  return (
    <div ref={ref} className="p-panel lv-castpanel" id="lv-cast" role="dialog" aria-labelledby="lv-cast-h">
      <div className="p-view-head p-sheet-head">
        <h2 id="lv-cast-h">{props.name ? t("cast.panelTitle", { name: props.name }) : t("cast.panelTitleUnnamed")}</h2>
        <button type="button" className="p-quiet p-done" onClick={props.onClose}>
          {t("player:panels.done")}
        </button>
      </div>
      <p className="p-hint">{hint}</p>
      <div className="p-rows">
        <button type="button" className="p-row" aria-pressed={here} onClick={() => props.onChoose(null)}>
          <PIcon name="computer" />
          <span>
            {t("cast.thisBrowser")}
            <small>{here ? t("cast.playingHere") : t("cast.withPause")}</small>
          </span>
          {here && <PIcon name="check" className="lv-castcheck" />}
        </button>
        {props.devices.map((target) => {
          const chosen = props.on === target.id;
          const line = chosen ? null : playingLine(target);
          return (
            <button
              key={target.id}
              type="button"
              className="p-row"
              aria-pressed={chosen}
              onClick={() => props.onChoose(target)}
            >
              <PIcon name="tv" />
              <span>
                {target.name}
                <small>
                  {chosen
                    ? t("cast.playingThis", { kind: kindName(target), name: props.name })
                    : line
                      ? t("cast.kindAndLine", { kind: kindName(target), line })
                      : kindName(target)}
                </small>
              </span>
              {chosen && <PIcon name="check" className="lv-castcheck" />}
            </button>
          );
        })}
      </div>
    </div>
  );
}
