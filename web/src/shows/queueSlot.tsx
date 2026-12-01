// An aired episode's More (⋯), with Play next and Add to queue for it
// (DESIGN.md#episode-row, #the-queue): drawn only while something plays
// where Play goes, at the start of the row's heading. What was done is
// said beside the season's Mark, with Undo.
import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { QueueMenuItems, useQueueTarget } from "../queue/QueueMenuItems";
import { Icon, Menu } from "../ui";

/** What a row's menu did, said under the season's bar. */
export interface Said {
  message: string;
  undo?: () => void;
}

export function EpisodeQueueMenu(props: {
  episode: string;
  label: string;
  title: string;
  onSaid: (said: Said) => void;
}) {
  const { t } = useTranslation("work");
  const target = useQueueTarget();
  const [open, setOpen] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  if (!target) return null;
  return (
    <div className="ep-more-group">
      <button
        ref={trigger}
        type="button"
        className="ep-more"
        aria-label={t("more.for", { title: props.label })}
        title={t("more.title")}
        aria-expanded={open}
        aria-haspopup="dialog"
        onClick={() => setOpen(!open)}
      >
        <Icon name="more" />
      </button>
      <Menu
        label={t("more.for", { title: props.label })}
        title={props.label}
        open={open}
        onClose={() => setOpen(false)}
        trigger={trigger}
        className="more-menu ep-queue-menu"
      >
        <QueueMenuItems
          target={target}
          work={props.episode}
          title={props.title}
          onPick={() => {
            setOpen(false);
            trigger.current?.focus();
          }}
          onAdded={(added) =>
            props.onSaid({
              message: added.message,
              undo: () =>
                void added.undo().then(
                  (message) => props.onSaid({ message }),
                  (error: Error) => props.onSaid({ message: error.message }),
                ),
            })
          }
          onProblem={(message) => props.onSaid({ message })}
        />
      </Menu>
    </div>
  );
}
