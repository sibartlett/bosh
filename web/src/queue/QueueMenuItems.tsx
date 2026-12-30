// Play next and Add to queue (specs/web.md#a-title; DESIGN.md#the-queue):
// first in a title's More, while something plays where Play goes (this
// browser's player, or the device chosen in the cast menu), each saying
// where the title goes ("After Slow Horses here", "After 3 more on Kitchen
// TV"). With nothing playing there they aren't offered: Play is the same
// thing then. Built for any menu that holds a title (a film's More, an
// episode row's ⋯), so each says what was done with Undo its own way.
import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { t } from "../i18n";
import { usePlayingSession } from "../player/store";
import { playingLine } from "../shell/DeviceMenu";
import { destinationSession, sessionName, useSessions } from "../remote/groups";
import { playsOn, useRemote } from "../remote/socket";
import { addedEntry, change, entryLabel, queueQuery, type At, type Queue } from "./data";
import { QIcon } from "./icons";
import "./queue.css";

/** Where Play goes, while something plays there: whose queue a title joins. */
export interface QueueTarget {
  /** The playback session whose queue it is. */
  session: string;
  /** A device's name; null for this browser. */
  device: string | null;
  /** What plays there, as the device says it, until its queue is read. */
  playing: string | null;
  /** How many are in Up next, until its queue is read. */
  count: number;
}

/**
 * Whose queue Play next and Add to queue go to: the device Play goes to
 * while it plays something, or this browser's player while it plays; null
 * while nothing plays there. Follows Play as it moves (#250).
 */
export function useQueueTarget(): QueueTarget | null {
  const remote = useRemote();
  const here = usePlayingSession();
  const { sessions } = useSessions();
  const group = destinationSession(sessions, remote);
  if (remote.group || (remote.chosen && group)) {
    if (!group || group.queue_version == null) return null;
    return { session: group.id, device: sessionName(group, remote), playing: null, count: 0 };
  }
  if (remote.chosen) {
    const on = playsOn(remote);
    if (!on?.queue || !playingLine(on)) return null;
    return { session: on.queue.session, device: on.name, playing: on.state.title ?? null, count: on.queue.count };
  }
  return here ? { session: here, device: null, playing: null, count: 0 } : null;
}

/** What plays now, as "After …" names it: a show by its name, a film by its title. */
function playingName(queue: Queue | undefined, target: QueueTarget): string {
  const now = queue?.now;
  if (now) return now.kind === "episode" && now.show ? now.show : now.title;
  return target.playing ?? t("queue:more.whatPlays");
}

/** What was done, said under the menu, and its Undo. */
export interface Added {
  message: string;
  undo: () => Promise<string>;
}

/**
 * The two items, then a rule before the rest of the menu. `onAdded` is
 * told what was done, with Undo; `onProblem` why it wasn't.
 */
export function QueueMenuItems(props: {
  target: QueueTarget;
  work: string;
  title: string;
  onPick: () => void;
  onAdded: (added: Added) => void;
  onProblem: (message: string) => void;
}) {
  const { t } = useTranslation("queue");
  const { target } = props;
  const queue = useQuery(queueQuery(target.session));
  const count = queue.data?.next.length ?? target.count;
  const name = playingName(queue.data, target);
  const device = target.device;
  const add = (where: At) => {
    props.onPick();
    change.add(target.session, [props.work], where).then(
      (answer) => {
        queue.refetch().catch(() => undefined);
        const entry = addedEntry(answer, props.work, where);
        const what = entry ? entryLabel(entry) : props.title;
        const message =
          where === "next"
            ? device
              ? t("more.playsNextOn", { title: what, name: device })
              : t("more.playsNextHere", { title: what })
            : device
              ? t("more.inQueueOn", { title: what, name: device })
              : t("more.inQueueHere", { title: what });
        props.onAdded({
          message,
          undo: async () => {
            if (entry) await change.remove(answer.session, entry.id);
            void queue.refetch();
            return t("more.undone");
          },
        });
      },
      (error: Error) => props.onProblem(error.message),
    );
  };
  return (
    <>
      <button type="button" onClick={() => add("next")}>
        <QIcon name="next" className="icon q-menu-icon" />
        <span>
          {t("more.playNext")}
          <small>
            {device ? t("more.afterOn", { title: name, name: device }) : t("more.afterHere", { title: name })}
          </small>
        </span>
      </button>
      <button type="button" onClick={() => add("last")}>
        <QIcon name="last" className="icon q-menu-icon" />
        <span>
          {t("more.addToQueue")}
          <small>
            {count > 0
              ? device
                ? t("more.afterMoreOn", { count, name: device })
                : t("more.afterMoreHere", { count })
              : device
                ? t("more.upNextOn", { name: device })
                : t("more.upNextHere")}
          </small>
        </span>
      </button>
      <hr className="menu-rule" />
    </>
  );
}
