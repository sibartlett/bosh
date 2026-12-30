// The keyboard shortcuts, listed with `?` (DESIGN.md#focus-and-keyboard): a
// dialog over the player that keeps the focus on its Close, and gives it
// back to where it was when it closes.
import { Fragment, useRef } from "react";
import { useTranslation } from "react-i18next";
import { DialogHead } from "../ui";
import { useOpenedOver } from "../ui/modal";
import { PIcon } from "./icons";
import { KEYS } from "./keys";

export function Help({ onClose, speed = true }: { onClose: () => void; speed?: boolean }) {
  const { t, i18n } = useTranslation("player");
  const box = useRef<HTMLDivElement>(null);
  const close = useRef<HTMLButtonElement>(null);
  const keyName = (key: string) => (i18n.exists(`player:help.keys.${key}`) ? t(`help.keys.${key as "space"}`) : key);
  useOpenedOver(box, close);
  return (
    <div ref={box} className="p-help" role="dialog" aria-modal="true" aria-labelledby="p-help-title">
      <div className="p-help-card">
        <DialogHead className="p-view-head">
          <h2 id="p-help-title">{t("help.title")}</h2>
          <button
            ref={close}
            type="button"
            className="p-button"
            aria-label={t("help.close")}
            onClick={onClose}
            onKeyDown={(event) => {
              // The only thing to focus in here.
              if (event.key === "Tab") event.preventDefault();
            }}
          >
            <PIcon name="close" />
          </button>
        </DialogHead>
        <dl className="p-keys">
          {KEYS.filter(([, , what]) => speed || what !== "speed").map(([keys, between, what]) => (
            <div key={what}>
              <dt>
                {keys.map((key, i) => (
                  <Fragment key={key}>
                    {i > 0 && (between ? ` ${t(`help.between.${between}`)} ` : "+")}
                    <kbd>{keyName(key)}</kbd>
                  </Fragment>
                ))}
              </dt>
              <dd>{t(`help.does.${what}`)}</dd>
            </div>
          ))}
        </dl>
      </div>
    </div>
  );
}
