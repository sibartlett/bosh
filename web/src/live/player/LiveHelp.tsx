// The live player's keys, listed with `?` (DESIGN.md#live-tv, "Keys"): the
// player's own, with Live TV's beside them. A dialog that keeps the focus
// on its Close and gives it back as it closes.
import { useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import { PIcon } from "../../player/icons";
import { markOpened } from "../../ui/modal";

const KEYS = ["toggle", "seek", "live", "channel", "guide", "record", "volume", "fullScreen", "mute", "leave"] as const;

/** The keys on a device's remote: channel, the guide, Record, Mute where the device has volume, and leaving. */
const REMOTE_KEYS = ["channel", "guide", "record", "mute", "leave"] as const;

export function LiveHelp({ onClose, remote }: { onClose: () => void; remote?: { device: string; volume: boolean } }) {
  const { t } = useTranslation(["live", "player"]);
  const help = useRef<HTMLDivElement>(null);
  const close = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    const before = document.activeElement as HTMLElement | null;
    if (help.current) markOpened(help.current);
    close.current?.focus();
    return () => before?.focus?.({ preventScroll: true });
  }, []);
  return (
    <div ref={help} className="p-help" role="dialog" aria-modal="true" aria-labelledby="lv-help-title">
      <div className="p-help-card">
        <div className="p-view-head">
          <h3 id="lv-help-title">{t("player:help.title")}</h3>
          <button
            ref={close}
            type="button"
            className="p-button"
            aria-label={t("player:help.close")}
            onClick={onClose}
            onKeyDown={(event) => {
              if (event.key === "Tab") event.preventDefault();
            }}
          >
            <PIcon name="close" />
          </button>
        </div>
        <dl className="p-keys">
          {remote &&
            REMOTE_KEYS.filter((key) => key !== "mute" || remote.volume).map((key) => (
              <div key={key}>
                <dt>
                  {t(`live:keys.${key}.keys`)
                    .split("|")
                    .map((k, i) => (
                      <span key={k}>
                        {i > 0 && ` ${t("live:keys.or")} `}
                        <kbd>{k}</kbd>
                      </span>
                    ))}
                </dt>
                <dd>{t(`live:keys.remote.${key}`, { device: remote.device })}</dd>
              </div>
            ))}
          {!remote &&
            KEYS.map((key) => (
              <div key={key}>
                <dt>
                  {t(`live:keys.${key}.keys`)
                    .split("|")
                    .map((k, i) => (
                      <span key={k}>
                        {i > 0 && ` ${t("live:keys.or")} `}
                        <kbd>{k}</kbd>
                      </span>
                    ))}
                </dt>
                <dd>{t(`live:keys.${key}.does`)}</dd>
              </div>
            ))}
        </dl>
        {remote && <p className="p-hint lv-help-note">{t("live:keys.remote.note", { device: remote.device })}</p>}
      </div>
    </div>
  );
}
