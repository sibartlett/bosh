import { useTranslation } from "react-i18next";
import { useQueryClient } from "@tanstack/react-query";
import { LIVE_WITHIN_MS } from "./data";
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
  const atLive = live.edge_ms - session.position_ms < LIVE_WITHIN_MS;
  const icon = (
    name: "chDown" | "chUp" | "fwd10" | "back10",
    label: string,
    action: Parameters<typeof send>[0],
    disabled = false,
  ) => (
    <button
      type="button"
      className="grid size-11 cursor-pointer place-items-center rounded-full text-ink-soft enabled:hover:bg-well disabled:cursor-default disabled:opacity-40"
      aria-label={label}
      title={label}
      disabled={disabled}
      onClick={() => send(action)}
    >
      <PIcon className="size-5" name={name} />
    </button>
  );
  return (
    <div className="flex items-center justify-between gap-1" role="group" aria-label={live.name}>
      {icon("chDown", t("watch.channelDown"), { action: "previous" })}
      {icon(
        "back10",
        t("player:ui.back10"),
        { action: "seek", position_ms: session.position_ms - 10000 },
        session.position_ms <= live.start_ms,
      )}
      <button
        type="button"
        className="min-h-11 cursor-pointer rounded-sm px-1.5 text-sm font-semibold text-accent enabled:hover:bg-well disabled:cursor-default disabled:opacity-40"
        disabled={atLive && session.mode === "play"}
        onClick={() => send({ action: "live" })}
      >
        {t("watch.backToLive")}
      </button>
      {icon("fwd10", t("player:ui.forward10"), { action: "seek", position_ms: session.position_ms + 10000 }, atLive)}
      {icon("chUp", t("watch.channelUp"), { action: "next" })}
    </div>
  );
}
