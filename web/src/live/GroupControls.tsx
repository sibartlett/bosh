import { useTranslation } from "react-i18next";
import { useQueryClient } from "@tanstack/react-query";
import { PIcon } from "../player/icons";
import { control } from "../remote/startGroup";
import type { Session } from "../remote/groups";

export function GroupControls({ session, problem }: { session: Session; problem: (message: string) => void }) {
  const { t } = useTranslation(["live", "player"]);
  const client = useQueryClient();
  const live = session.live;
  if (!live) return null;
  const send = (action: Parameters<typeof control>[2]) => {
    problem("");
    void control(client, session.id, action).catch((error: Error) => problem(error.message));
  };
  const button = "grid size-11 cursor-pointer place-items-center rounded-full text-ink-soft hover:bg-well";
  return (
    <div className="flex items-center justify-between gap-1" role="group" aria-label={live.name}>
      <button
        type="button"
        className={button}
        aria-label={t("watch.channelDown")}
        title={t("watch.channelDown")}
        onClick={() => send({ action: "previous" })}
      >
        <PIcon className="size-5" name="chDown" />
      </button>
      <button
        type="button"
        className={button}
        aria-label={t("player:ui.back10")}
        title={t("player:ui.back10")}
        onClick={() => send({ action: "seek", position_ms: session.position_ms - 10000 })}
      >
        <PIcon className="size-5" name="back10" />
      </button>
      <button
        type="button"
        className="min-h-11 cursor-pointer rounded-sm px-1.5 text-sm font-semibold text-accent hover:bg-well"
        onClick={() => send({ action: "live" })}
      >
        {t("watch.backToLive")}
      </button>
      <button
        type="button"
        className={button}
        aria-label={t("player:ui.forward10")}
        title={t("player:ui.forward10")}
        onClick={() => send({ action: "seek", position_ms: session.position_ms + 10000 })}
      >
        <PIcon className="size-5" name="fwd10" />
      </button>
      <button
        type="button"
        className={button}
        aria-label={t("watch.channelUp")}
        title={t("watch.channelUp")}
        onClick={() => send({ action: "next" })}
      >
        <PIcon className="size-5" name="chUp" />
      </button>
    </div>
  );
}
