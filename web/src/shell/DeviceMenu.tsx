// Casting and remote control (specs/web.md#casting-and-remote-control;
// mockups/web/index.html, `#device-picker`): the one place for every
// playback target, in the top bar. Its list says where Play and Resume
// send things, this browser first, then the account's other players
// (and, with casting, its devices); above it, what the chosen one plays,
// with its controls. While one is chosen, the trigger says its name.
import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { api } from "../api";
import { clock } from "../format";
import { i18n, t } from "../i18n";
import { deviceId } from "../profile";
import { away, chooseTarget, playsOn, sendCommand, useRemote, type Command, type Target } from "../remote/socket";
import { cx, Icon, Menu } from "../ui";

/** What a target is, for the line under its name: a Jellyfin app by its own name ("Swiftfin 1.3"). */
function kindOf(target: Target): string {
  if (target.kind === "player" && target.device === deviceId()) return t("shell:devices.anotherTab");
  if (target.kind === "jellyfin_app" && target.app) return target.app;
  const kind = `shell:devices.kinds.${target.kind}`;
  return i18n.exists(kind)
    ? t(kind as `shell:devices.kinds.${"player" | "google_cast" | "airplay" | "jellyfin_app"}`)
    : t("shell:devices.player");
}

/** A target's icon: a computer for a browser, a phone for a Jellyfin app but on a TV, else a TV. */
function iconOf(target: Target): "computer" | "phone" | "tv" {
  if (target.kind === "player") return "computer";
  if (target.kind === "jellyfin_app" && !/\btv/i.test(`${target.app ?? ""} ${target.name}`)) return "phone";
  return "tv";
}

/**
 * "Playing Heat", "Paused Heat", or nothing when nothing plays. A cast
 * device playing what this profile may not see says only "Playing".
 */
export function playingLine(target: Target): string | null {
  const { state } = target;
  const title = state.title;
  switch (state.playing) {
    case "playing":
    case "buffering":
      return title ? t("shell:devices.playingTitle", { title }) : t("shell:devices.playing");
    case "paused":
      return title ? t("shell:devices.pausedTitle", { title }) : t("shell:devices.paused");
    case "starting":
      return title ? t("shell:devices.startingTitle", { title }) : t("shell:devices.starting");
    default:
      return null;
  }
}

/** Has the server look for cast devices, as the menu opens: it looks when its last look is over 30 seconds old. */
function lookForDevices() {
  // Only the household's accounts cast; for others it's refused, and
  // nothing changes.
  void api.GET("/api/v1/cast/devices").catch(() => undefined);
}

const row =
  "flex min-h-[54px] w-full cursor-pointer items-center gap-3 rounded-sm px-2 text-left text-base text-ink hover:bg-well aria-disabled:cursor-default aria-disabled:text-muted aria-disabled:hover:bg-transparent";
const rowIcon = "size-[34px] rounded-sm bg-sunken p-2 text-primary-soft";

export function DeviceMenu() {
  const remote = useRemote();
  const { t } = useTranslation("shell");
  const [open, setOpen] = useState(false);
  const [note, setNote] = useState("");
  const trigger = useRef<HTMLButtonElement>(null);
  const on = playsOn(remote);
  const missing = away(remote);
  const playing = remote.targets.filter((t) => t.reachable && playingLine(t)).length;
  const label = on ? t("devices.labelGoesTo", { name: on.name }) : t("devices.label");
  const choose = (target: Target | null) => {
    if (target && !target.reachable) {
      setNote(t("devices.onAnotherProfileNote", { name: target.name }));
      return;
    }
    setNote("");
    // The chosen one again goes back to here.
    chooseTarget(target && target.id !== on?.id ? target : null);
  };
  return (
    <div className="relative">
      <button
        ref={trigger}
        type="button"
        aria-label={label}
        title={on ? t("devices.titleGoesTo", { name: on.name }) : t("devices.label")}
        aria-expanded={open}
        onClick={() => {
          if (!open) lookForDevices();
          setOpen(!open);
        }}
        className={cx(
          "relative grid h-[42px] min-w-[42px] cursor-pointer place-items-center rounded-full text-ink hover:bg-tint-soft",
          on && "bg-tint-soft text-primary-strong wide:grid-flow-col wide:gap-2 wide:pr-4 wide:pl-[11px]",
        )}
      >
        <Icon name="cast" className="size-6 -translate-y-px stroke-[1.7]" />
        {on && <span className="hidden max-w-[14rem] truncate text-sm font-medium wide:inline">{on.name}</span>}
        {playing > 0 && (
          <span aria-hidden="true" className="absolute top-[7px] right-[6px] size-2.5 rounded-full bg-accent shadow-[0_0_0_2px_var(--color-paper)]" />
        )}
      </button>
      <Menu
        label={t("devices.label")}
        title={t("devices.casting")}
        open={open}
        onClose={() => setOpen(false)}
        trigger={trigger}
        className="wide:top-full wide:right-0 wide:mt-2 wide:w-[22rem]"
      >
        <h2 className="hidden px-2 pt-1 font-display text-subheading wide:block">{t("devices.casting")}</h2>
        <div id="remote" aria-live="polite">
          {on && <NowPlaying key={on.id} target={on} />}
          {missing && <p className="px-2.5 pt-1 pb-2 text-sm text-muted">{missing}</p>}
        </div>
        <p className="px-2.5 pt-1 pb-1.5 text-xs font-medium text-muted">{t("devices.goTo")}</p>
        <div id="device-list" className="flex flex-col gap-0.5">
          <button type="button" aria-pressed={!remote.chosen} className={row} onClick={() => choose(null)}>
            <Icon name="computer" className={rowIcon} />
            <span className="flex min-w-0 flex-1 flex-col">
              {t("devices.thisBrowser")}
              <small className="text-xs text-muted">{t("devices.playsHere")}</small>
            </span>
            {!remote.chosen && <Icon name="check" className="size-5 text-accent" />}
          </button>
          {remote.targets.map((target) => {
            const line = playingLine(target);
            const chosen = on?.id === target.id;
            return (
              <button
                key={target.id}
                type="button"
                aria-pressed={chosen}
                aria-disabled={!target.reachable || undefined}
                className={row}
                onClick={() => choose(target)}
              >
                <Icon name={iconOf(target)} className={rowIcon} />
                <span className="flex min-w-0 flex-1 flex-col">
                  <span className="truncate">{target.name}</span>
                  <small className="truncate text-xs text-muted">
                    {target.reachable ? (line ? t("devices.kindAndLine", { kind: kindOf(target), line }) : kindOf(target)) : t("devices.onAnotherProfile")}
                  </small>
                  {target.reachable && target.problem && !line && (
                    <small className="truncate text-xs text-danger">{target.problem}</small>
                  )}
                </span>
                {chosen && <Icon name="check" className="size-5 text-accent" />}
              </button>
            );
          })}
        </div>
        {!remote.online ? (
          <p className="px-2.5 pt-1 pb-2 text-sm text-muted">{t("devices.offline")}</p>
        ) : remote.targets.length === 0 ? (
          <p className="px-2.5 pt-1 pb-2 text-sm text-muted">{t("devices.none")}</p>
        ) : null}
        <p role="status" className="px-2.5 text-sm text-muted empty:hidden">
          {note}
        </p>
      </Menu>
    </div>
  );
}

/** What the chosen target plays, with Pause or Resume, and Stop. */
function NowPlaying({ target }: { target: Target }) {
  const [problem, setProblem] = useState("");
  const { t } = useTranslation("shell");
  const line = playingLine(target);
  if (!line) return null;
  const { state } = target;
  const paused = state.playing === "paused";
  const title = state.title ?? t("devices.whatPlays");
  const send = (command: Command) => {
    setProblem("");
    sendCommand(target.id, command).catch((failed: Error) => setProblem(failed.message));
  };
  const place =
    typeof state.position_ms === "number" && state.duration_ms
      ? t("devices.place", { position: clock(state.position_ms), duration: clock(state.duration_ms) })
      : null;
  return (
    <div className="mb-2 border-b border-line pb-2">
      <p className="px-2.5 pt-1 pb-1.5 text-xs font-medium text-muted">{t("devices.nowPlaying")}</p>
      <div className="flex items-center gap-1.5 py-1.5 pl-2.5">
        <p className="min-w-0 flex-1">
          <strong className="block truncate font-semibold">{target.name}</strong>
          <small className="block truncate text-xs text-muted">
            {place ? t("devices.kindAndLine", { kind: line, line: place }) : line}
          </small>
        </p>
        {target.can.includes("pause") && (
          <button
            type="button"
            aria-label={paused ? t("devices.resumeOn", { title, name: target.name }) : t("devices.pauseOn", { title, name: target.name })}
            title={paused ? t("devices.resume") : t("devices.pause")}
            onClick={() => send({ type: paused ? "resume" : "pause" })}
            className="grid size-9 shrink-0 cursor-pointer place-items-center rounded-full bg-well hover:bg-tint"
          >
            <Icon name={paused ? "play" : "pause"} className="size-4 stroke-[2.2]" />
          </button>
        )}
        {target.can.includes("stop") && (
          <button
            type="button"
            aria-label={t("devices.stopOn", { title, name: target.name })}
            title={t("devices.stop")}
            onClick={() => send({ type: "stop" })}
            className="grid size-9 shrink-0 cursor-pointer place-items-center rounded-full bg-well hover:bg-tint"
          >
            <Icon name="stop" className="size-4 stroke-[2.2]" />
          </button>
        )}
      </div>
      {problem && (
        <p role="alert" className="px-2.5 text-sm text-danger">
          {problem}
        </p>
      )}
    </div>
  );
}
