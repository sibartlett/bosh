// Where a title plays now, on its page (DESIGN.md#hero-and-banner): a line
// under its actions for each device, with Stop, as the cast menu's row has
// it. Play itself is the pause of the one it goes to (play.tsx).
import { Trans, useTranslation } from "react-i18next";
import { sessionDestination, useSessions, type Destination } from "./remote/groups";
import { useRemote } from "./remote/socket";
import { Icon } from "./ui";

/** A device that plays a title now, or has it paused. */
export interface PlaysThere {
  target: Destination;
  paused: boolean;
}

/** The devices and players that play `work` now. */
export function usePlaysThere(work: string): PlaysThere[] {
  const remote = useRemote();
  const { sessions } = useSessions();
  const groups = sessions
    .filter((s) => s.work === work)
    .map((s) => ({ target: sessionDestination(s, remote), paused: s.mode === "pause" }));
  const devices = remote.targets
    .filter(
      ({ id, reachable, state }) =>
        !sessions.some((s) => s.members.some((m) => m.target === id)) &&
        reachable &&
        state.work === work &&
        ["playing", "buffering", "paused"].includes(state.playing ?? ""),
    )
    .map((target) => ({ target, paused: target.state.playing === "paused" }));
  return [...groups, ...devices];
}

/** "Playing on Kitchen TV" and Stop, for each of `there`; `code`, the episode's, on a show's page. */
export function CastLines(props: { there: PlaysThere[]; code?: string; onStop: (target: Destination) => void }) {
  const { t } = useTranslation("player");
  const { code } = props;
  return props.there.map(({ target, paused }) => {
    const { name } = target;
    const strong = { strong: <strong /> };
    return (
      <p key={target.id} className="cast-line">
        <Icon name="cast" />
        <span>
          {code ? (
            <Trans
              t={t}
              i18nKey={paused ? "play.codePausedThere" : "play.codePlaysThere"}
              values={{ code, name }}
              components={strong}
            />
          ) : (
            <Trans
              t={t}
              i18nKey={paused ? "play.pausedThere" : "play.playsThere"}
              values={{ name }}
              components={strong}
            />
          )}
        </span>
        {target.can.includes("stop") && (
          <button
            type="button"
            className="link-button"
            aria-label={t("play.stopOn", { name })}
            onClick={() => props.onStop(target)}
          >
            {t("play.stop")}
          </button>
        )}
      </p>
    );
  });
}
