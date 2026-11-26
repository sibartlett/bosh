// Holds the remote socket (./socket) while someone's signed in, as their
// profile: a new profile connects afresh. A remote's Play opens the player
// here at the work, as this browser's own Play would, so it plays with this
// browser's session and its reports keep the profile's place
// (specs/playback.md#sessions). The other commands are the player's.
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef } from "react";
import { useLocation, useNavigate } from "react-router";
import type { Opened } from "../player/store";
import { meQuery } from "../signin/session";
import { startRemote, type PlayCommand } from "./socket";

export function RemoteLink() {
  const client = useQueryClient();
  // Only read here: the pages ask who's signed in.
  const me = useQuery({ ...meQuery, enabled: false });
  const { pathname } = useLocation();
  const navigate = useNavigate();
  const go = useRef(navigate);
  go.current = navigate;
  const outside = pathname === "/sign-in" || pathname === "/setup" || pathname.startsWith("/setup/");
  const profile = !outside && !me.error ? me.data?.profile.id : undefined;
  useEffect(() => {
    if (!profile) return;
    return startRemote({
      onPlay: (command: PlayCommand) => {
        const opened: Opened = {
          ...(command.title ? { title: command.title } : {}),
          ...(typeof command.start_ms === "number" ? { start_ms: command.start_ms } : { resume: true }),
          ...(command.copy ? { copy: command.copy } : {}),
          ...(typeof command.audio === "number" ? { audio: command.audio } : {}),
          ...(command.subtitles === undefined ? {} : { subtitles: command.subtitles }),
        };
        go.current(`/play/${command.work}`, { state: opened });
      },
      onSignedOut: () => void client.invalidateQueries({ queryKey: ["me"] }),
    });
  }, [profile, client]);
  return null;
}
