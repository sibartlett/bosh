// The player's queue (DESIGN.md#the-queue): a panel beside the picture, as
// How it plays is, headed "Queue" with Close; on phones a sheet from the
// bottom. The queue's own view draws its sections, and the profile's
// Autoplay switch sits at its foot.
import { useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import { AutoplaySwitch } from "../queue/Autoplay";
import type { Entry, Queue } from "../queue/data";
import { QueueView } from "../queue/QueueView";
import { focusable } from "../ui/focusable";
import { PIcon } from "./icons";

export function QueuePanel(props: {
  queue: Queue | undefined;
  /** Why the queue can't be shown, if it can't. */
  problem: string | null;
  nowLine: string | null;
  ownDevice: string | null;
  onPlay?: (entry: Entry) => void;
  onClose: () => void;
  say: (text: string) => void;
  onProblem: (message: string) => void;
}) {
  const { t } = useTranslation("queue");
  const close = useRef<HTMLButtonElement>(null);
  const root = useRef<HTMLElement>(null);
  // Opening, focus goes to Up next's first row, else Close.
  useEffect(() => {
    const first = root.current?.querySelector<HTMLElement>(".q-list button.q-main");
    (first ?? close.current)?.focus({ preventScroll: true });
  }, [!!props.queue]);
  return (
    <aside
      onKeyDown={(event) => {
        if (event.key !== "Tab") return;
        const buttons = Array.from(event.currentTarget.querySelectorAll<HTMLElement>(focusable)).filter(
          (el) => !el.closest("[hidden],[inert]") && el.tabIndex >= 0,
        );
        const edge = event.shiftKey ? buttons[0] : buttons.at(-1);
        if (event.target === edge) {
          event.preventDefault();
          (event.shiftKey ? buttons.at(-1) : buttons[0])?.focus();
        }
      }}
      ref={root}
      className="p-queue q-night"
      id="p-queue"
      aria-labelledby="p-queue-title"
      data-tv="panel"
    >
      <div className="p-view-head">
        <h2 id="p-queue-title">{t("title")}</h2>
        <button
          ref={close}
          type="button"
          className="p-button"
          aria-label={t("close")}
          title={t("close")}
          onClick={props.onClose}
        >
          <PIcon name="close" />
        </button>
      </div>
      <div className="p-queue-body">
        {props.queue ? (
          <QueueView
            queue={props.queue}
            id="pq"
            nowLine={props.nowLine}
            ownDevice={props.ownDevice}
            onPlay={props.onPlay}
            say={props.say}
            night
          />
        ) : props.problem ? (
          <p className="q-hint" role="alert">
            {props.problem}
          </p>
        ) : (
          <div className="p-queue-wait" aria-busy="true" />
        )}
      </div>
      <AutoplaySwitch say={props.say} onProblem={props.onProblem} />
    </aside>
  );
}
