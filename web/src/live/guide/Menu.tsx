// The guide's menus (DESIGN.md#live-tv, "On phones and short windows"):
// a sheet from the bottom on phones, a dialog on paper elsewhere, a 52px
// row each, the chosen one `tint` with a tick; focus starts on the chosen
// row (or the first). The phones' Show and day, and a run of short
// programs everywhere.
import { useEffect, useRef, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Icon } from "../../ui";

export interface MenuRow {
  key: string;
  main: ReactNode;
  sub?: ReactNode;
  chosen?: boolean;
  onChoose: () => void;
}

export function Menu(props: { title: string; rows: MenuRow[]; onClose: () => void }) {
  const { t } = useTranslation("live");
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const element = dialog.current;
    if (!element) return;
    if (typeof element.showModal === "function") element.showModal();
    else element.setAttribute("open", "");
    (
      element.querySelector<HTMLElement>('[aria-current="true"]') ?? element.querySelector<HTMLElement>(".lv-menu-row")
    )?.focus();
    return () => {
      if (typeof element.close === "function" && element.open) element.close();
    };
  }, []);
  return (
    <dialog
      ref={dialog}
      className="lv-dialog lv-menu-dlg"
      aria-labelledby="lv-menu-title"
      onCancel={(event) => {
        event.preventDefault();
        props.onClose();
      }}
      onClick={(event) => {
        // A click on the backdrop closes it.
        if (event.target === dialog.current) props.onClose();
      }}
    >
      <div className="lv-rule-head">
        <h2 id="lv-menu-title">{props.title}</h2>
        <button type="button" className="lv-dlg-x on-paper" aria-label={t("picker.close")} onClick={props.onClose}>
          <Icon name="close" className="lv-icon" />
        </button>
      </div>
      <ul className="lv-menu-list">
        {props.rows.map((row) => (
          <li key={row.key}>
            <button
              type="button"
              className="lv-menu-row"
              aria-current={row.chosen ? "true" : undefined}
              onClick={row.onChoose}
            >
              <span>
                <strong>{row.main}</strong>
                {row.sub && <small>{row.sub}</small>}
              </span>
              {row.chosen && <Icon name="check" className="lv-icon lv-menu-check" />}
            </button>
          </li>
        ))}
      </ul>
    </dialog>
  );
}
