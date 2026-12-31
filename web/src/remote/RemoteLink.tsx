// Holds the remote socket (./socket) while someone's signed in. A switch of
// profile keeps it: the server switches it in place, at once when it's this
// page that switched (`profileSwitched`). A remote's Play opens the player
// here at the work, as this browser's own Play would, so it plays with this
// browser's session and its reports keep the profile's place
// (specs/playback.md#sessions). The other commands are the player's.
import { useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { useEffect, useRef } from "react";
import { useLocation, useNavigate } from "react-router";
import type { Me } from "../api";
import type { Opened } from "../player/store";
import { openUnpressed, playUnpressed } from "../player/unpressed";
import { onSwitchedElsewhere, profileTakenUp, takeUp } from "../askedAs";
import { askWho, meQuery, nowWatching } from "../signin/session";
import { currentRemote, profileSwitched, startRemote, type PlayCommand } from "./socket";

export function RemoteLink() {
  const client = useQueryClient();
  // Only read here: the pages ask who's signed in.
  const me = useQuery({ ...meQuery, enabled: false });
  const { pathname } = useLocation();
  const path = useRef(pathname);
  path.current = pathname;
  const navigate = useNavigate();
  const go = useRef(navigate);
  go.current = navigate;
  const outside = pathname === "/sign-in" || pathname === "/setup" || pathname.startsWith("/setup/");
  const profile = !outside && !me.error ? me.data?.profile.id : undefined;
  // Another account (an invitation taken while signed in) connects afresh.
  const account = profile ? me.data?.account.id : undefined;
  const was = useRef<string | undefined>(undefined);
  useEffect(() => {
    if (!profile) {
      was.current = profile;
      return;
    }
    // The first profile this page is shown is the one it took up. Another
    // than the one taken up, asked again and found switched elsewhere
    // (another tab, perhaps while this page was out of reach or signed
    // out): taken up as a switch here would be.
    const taken = profileTakenUp();
    if (taken === null) takeUp(profile);
    else if (profile !== taken && me.data) nowWatching(client, me.data);
    if (was.current && profile !== was.current) profileSwitched();
    was.current = profile;
  }, [profile]);
  // A request refused as the session is on another profile: asked for afresh,
  // whatever is on its way or waiting for the network. One that can't be read
  // is asked for as the page does, which says why.
  useEffect(
    () =>
      onSwitchedElsewhere(() => askWho(client).catch(() => client.invalidateQueries({ queryKey: meQuery.queryKey }))),
    [client],
  );
  useEffect(() => {
    if (!account) return;
    return startRemote({
      account,
      onSynchronized: (work, ordinary, channel) => {
        // An abandoned channel's plan can beat its POST response.
        // Keep a newer Watch on its own route until its plan arrives.
        if (
          channel &&
          path.current.startsWith("/live/watch/") &&
          path.current !== `/live/watch/${work}` &&
          currentRemote().group?.starting
        )
          return;
        openUnpressed(
          () =>
            void go.current(channel ? `/live/watch/${work}` : `/play/${work}`, {
              replace: path.current.startsWith("/play/") || path.current.startsWith("/live/watch/"),
              state: ordinary ? null : ({ synchronized: true } satisfies Opened),
            }),
        );
      },
      onPlay: (command: PlayCommand) => {
        const opened: Opened = {
          ...(command.title ? { title: command.title } : {}),
          ...(typeof command.start_ms === "number" ? { start_ms: command.start_ms } : { resume: true }),
          ...(command.copy ? { copy: command.copy } : {}),
          ...(typeof command.audio === "number" ? { audio: command.audio } : {}),
          ...(command.subtitles === undefined ? {} : { subtitles: command.subtitles }),
          // Played from a list (a playlist, say): the queue follows it.
          ...(command.from
            ? {
                from: {
                  kind: command.from.kind,
                  id: command.from.id,
                  ...(typeof command.from.at === "number" ? { at: command.from.at } : {}),
                },
              }
            : {}),
          // Moved here from another player: its queue comes with it.
          ...(command.queue_from ? { queue_from: command.queue_from } : {}),
          // A list shuffled, or in another order: the rest go in Up next, in
          // place of the list's before, though none follow.
          ...(command.then ? { then: command.then } : {}),
        };
        playUnpressed(command.work, opened, () => void go.current(`/play/${command.work}`, { state: opened }));
      },
      onSignedOut: () => void client.invalidateQueries({ queryKey: ["me"] }),
      onProfile: () => switchedElsewhere(client),
    });
  }, [account, client]);
  return null;
}

/**
 * The session switched profile, perhaps in another tab: who's signed in is
 * asked again, and a profile other than the one shown is taken up as a
 * switch here would (`nowWatching`): what plays here stops, as it was the
 * profile before's (its reports would be refused now), and nothing that
 * one saw shows to the new one. A switch made here has done so already.
 * True when it was another profile than the one taken up as it began.
 */
export async function switchedElsewhere(client: QueryClient): Promise<boolean> {
  const before = profileTakenUp();
  let me: Me;
  try {
    me = await client.fetchQuery({ ...meQuery, staleTime: 0 });
  } catch {
    // Signed out, or out of reach: the pages' own asking says so.
    return false;
  }
  return me.profile.id !== before;
}
