// The system's media controls (the Media Session API): what they name, and
// what they do, on a lock screen, a keyboard or a headset.
import { useEffect, useRef } from "react";
import type { Handle } from "./media";

/** What the system's controls do here, by its name for each. */
export type SessionActions = Partial<Record<MediaSessionAction, () => void>>;

/** Tells the system what plays, and does what its controls ask, for the player's life; `seekTo` takes ms. */
export function useMediaSession(props: {
  title: string | null;
  artwork: string | null;
  handle: Handle | null;
  actions: SessionActions;
  staged?: boolean;
  seekTo: (ms: number) => void;
}) {
  const { title, artwork, handle, seekTo } = props;
  const sessionActions = useRef(props.actions);
  sessionActions.current = props.actions;
  const seekToRef = useRef(seekTo);
  seekToRef.current = seekTo;
  useEffect(() => {
    const session = globalThis.navigator?.mediaSession;
    if (!session || props.staged) return;
    try {
      if (typeof MediaMetadata !== "undefined")
        session.metadata = new MediaMetadata({
          title: title ?? "",
          artwork: artwork ? [{ src: new URL(artwork, globalThis.location.origin).href }] : [],
        });
    } catch {
      // A browser that refuses the picture keeps what it had.
    }
    const actions: MediaSessionAction[] = ["play", "pause", "seekbackward", "seekforward", "nexttrack"];
    if (props.actions.previoustrack) actions.push("previoustrack");
    if (props.actions.stop) actions.push("stop");
    for (const action of actions) {
      try {
        session.setActionHandler(action, () => sessionActions.current[action]?.());
      } catch {
        // An action the browser doesn't have.
      }
    }
    try {
      session.setActionHandler("seekto", (details) => {
        if (typeof details.seekTime === "number") seekToRef.current(details.seekTime * 1000);
      });
    } catch {
      // An action the browser doesn't have.
    }
    return () => {
      for (const action of [...actions, "seekto" as const]) {
        try {
          session.setActionHandler(action, null);
        } catch {
          // As above.
        }
      }
      session.metadata = null;
    };
  }, [title, artwork, handle, props.staged]);
}
