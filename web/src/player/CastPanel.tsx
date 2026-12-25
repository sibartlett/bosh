// The players' cast button and its panel (DESIGN.md#the-players-controls,
// "The cast button"): in the top bar, between the title and Keyboard
// shortcuts. This browser comes first, then each device as a toggle with
// its kind and what plays there, the one it plays on checked. A sheet on
// phones. The films' player and Live TV's draw it alike, each with its own
// words for what moves.
import { useEffect, useRef, type Ref } from "react";
import { useTranslation } from "react-i18next";
import { CastPin } from "../remote/CastPin";
import type { Target } from "../remote/socket";
import { iconOf, kindOf, playingLine } from "../shell/DeviceMenu";
import { markOpened } from "../ui/modal";
import { PIcon } from "./icons";

/** The cast button: Watch on another device; on a device's remote, the device it plays on. */
export function CastButton(props: {
  device: string | null;
  open: boolean;
  onClick: () => void;
  ref?: Ref<HTMLButtonElement>;
}) {
  const { t } = useTranslation("player");
  const { device } = props;
  return (
    <button
      ref={props.ref}
      type="button"
      className={device === null ? "p-button p-castbtn" : "p-button p-castbtn is-on"}
      aria-label={device === null ? t("cast.button") : t("cast.buttonOn", { device })}
      title={device === null ? t("cast.button") : t("cast.buttonOnTitle", { device })}
      aria-expanded={props.open}
      aria-controls="p-cast"
      onClick={props.onClick}
    >
      <PIcon name="cast" />
      {device !== null && <span>{device}</span>}
    </button>
  );
}

export function CastPanel(props: {
  title: string;
  /** What moving there changes, said once. */
  hint: string;
  /** What plays, for the line under the device it plays on. */
  name: string;
  devices: Target[];
  /** The device it plays on, by its id; null for this browser. */
  on: string | null;
  /** The line under This browser while it plays on a device; none, no line. */
  hereLine?: string;
  onChoose: (target: Target | null) => void;
  onClose: () => void;
}) {
  const { t } = useTranslation("player");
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
  return (
    <div ref={ref} className="p-panel p-castpanel" id="p-cast" role="dialog" aria-labelledby="p-cast-h">
      <div className="p-view-head p-sheet-head">
        <h2 id="p-cast-h">{props.title}</h2>
        <button type="button" className="p-quiet p-done" onClick={props.onClose}>
          {t("panels.done")}
        </button>
      </div>
      <p className="p-hint">{props.hint}</p>
      <div className="p-rows">
        <button type="button" className="p-row" aria-pressed={here} onClick={() => props.onChoose(null)}>
          <PIcon name="computer" />
          <span>
            {t("cast.thisBrowser")}
            <small>{here ? t("cast.playingHere") : props.hereLine}</small>
          </span>
          {here && <PIcon name="check" className="p-castcheck" />}
        </button>
        {props.devices.map((target) => {
          const chosen = props.on === target.id;
          const line = chosen ? null : playingLine(target);
          const kind = kindOf(target);
          return (
            <button
              key={target.id}
              type="button"
              className="p-row"
              aria-pressed={chosen}
              onClick={() => props.onChoose(target)}
            >
              <PIcon name={iconOf(target)} />
              <span>
                {target.name}
                <small>
                  {chosen
                    ? t("cast.playingThis", { kind, name: props.name })
                    : line
                      ? t("cast.kindAndLine", { kind, line })
                      : kind}
                </small>
              </span>
              {chosen && <PIcon name="check" className="p-castcheck" />}
            </button>
          );
        })}
      </div>
    </div>
  );
}

/**
 * The card for an AirPlay device's PIN. Live TV's guide hides it, as it does
 * the other cards, and it keeps the PIN typed so far. It has the focus when it's shown and when what was
 * over it (the guide, or the keyboard help) closes.
 */
export function PairingCard(props: {
  target: { id: string; name: string };
  hidden?: boolean;
  behind?: boolean;
  onPaired: () => void;
  onCancel: () => void;
}) {
  const box = useRef<HTMLDivElement>(null);
  const front = !props.hidden && !props.behind;
  useEffect(() => {
    if (front) box.current?.querySelector<HTMLElement>("input, button")?.focus({ preventScroll: true });
  }, [front]);
  return (
    <div ref={box} className="p-overlay" hidden={props.hidden}>
      <div className="p-card">
        <CastPin target={props.target} onPaired={props.onPaired} onCancel={props.onCancel} />
      </div>
    </div>
  );
}
