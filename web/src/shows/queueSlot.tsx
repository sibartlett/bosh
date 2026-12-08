// An aired episode's More (⋯), with Play next and Add to queue for it
// (DESIGN.md#episode-row, #the-queue): drawn only while something plays
// where Play goes, at the start of the row's heading. What was done is
// said beside the season's Mark, with Undo (a `Note`).
import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { QueueMenuItems, useQueueTarget } from "../queue/QueueMenuItems";
import { Icon, MenuButton, type Note } from "../ui";

export function EpisodeQueueMenu(props: {
  episode: string;
  label: string;
  title: string;
  onSaid: (said: Note) => void;
}) {
  const { t } = useTranslation("work");
  const target = useQueueTarget();
  const [open, setOpen] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  if (!target) return null;
  return (
    <div className="ep-more-group">
      <MenuButton
        open={open}
        onOpenChange={setOpen}
        trigger={trigger}
        buttonClassName="ep-more"
        buttonLabel={t("more.for", { title: props.label })}
        buttonTitle={t("more.title")}
        button={<Icon name="more" />}
        label={t("more.for", { title: props.label })}
        title={props.label}
        menuClassName="more-menu ep-queue-menu"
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
              text: added.message,
              undo: () =>
                void added.undo().then(
                  (text) => props.onSaid({ text }),
                  (error: Error) => props.onSaid({ text: error.message }),
                ),
            })
          }
          onProblem={(text) => props.onSaid({ text })}
        />
      </MenuButton>
    </div>
  );
}
