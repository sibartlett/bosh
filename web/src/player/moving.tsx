// What plays here moving to a device (specs/web.md#casting-and-remote-control):
// chosen in the player's panel or the cast menu, the device takes the title
// from where it is, with its copy, audio, subtitles and queue. It's paused
// here meanwhile, and plays on here if the device doesn't take it.
import { useEffect, useRef, useState } from "react";
import { Trans, useTranslation } from "react-i18next";
import { api, call, Failure } from "../api";
import { castsChannels, nothingToStop } from "../live/cast";
import { clock } from "../format";
import { asSaid, sentence, worded, type Sentence } from "../i18n";
import {
  chooseTarget,
  playsOn,
  Refused,
  sendCommand,
  stoppedFirst,
  useRemote,
  type Remote,
  type Target,
} from "../remote/socket";
import { lookForDevices, ordered } from "../shell/DeviceMenu";
import { Card } from "./cards";
import { PairingCard } from "./CastPanel";
import type { Handle } from "./media";
import { PIcon } from "./icons";

/** How often the server is asked to look for devices while the controls show: it forgets one not seen for 5 minutes. */
const LOOK_EVERY_MS = 60_000;
/** How long the small player says why a device didn't take it. */
const SAID_FOR_MS = 10_000;

/** What moves: the session that plays, where it is, and what it plays. */
export interface Moves {
  session: string;
  at: number;
  copy: string;
  audio: number | null;
  subtitles: number | null;
}

/** Whether a title can play on `target`. */
const takesTitles = (target: Target) => target.reachable && target.can.includes("play");

/** The devices a title moves to, in the cast menu's order: without the browsers it folds under More. */
export function titleDevices(remote: Remote): Target[] {
  return ordered(remote.targets.filter(takesTitles), playsOn(remote)?.id ?? null).first;
}

/** Plays `what` on `to`: settles once it plays there (a player: once it takes it). */
async function playThere(to: Target, work: string, title: string | null, what: Moves) {
  const asked = {
    work,
    start_ms: what.at,
    copy: what.copy,
    ...(what.audio === null ? {} : { audio: what.audio }),
    subtitles: what.subtitles,
    queue_from: what.session,
  };
  // The server casts to these, and answers once it knows; the remote's Play says only that it has begun.
  if (castsChannels(to)) await call(api.POST("/api/v1/cast", { body: { device: to.id, ...asked } }));
  else await sendCommand(to.id, { type: "play", ...(title ? { title } : {}), ...asked });
}

const coded = (failed: Error) => (failed instanceof Failure || failed instanceof Refused ? failed.code : undefined);

/** A move under way: where to, from where, and whether it played here. */
interface Move {
  to: Target;
  what: Moves;
  played: boolean;
  /** The device wants a PIN first. */
  pairing?: boolean;
}

export function useMoving(props: {
  work: string;
  title: string | null;
  mini: boolean;
  /** Whether the controls show, and so the button. */
  shown: boolean;
  /** What would move now; null while nothing plays. */
  what: () => Moves | null;
  handle: Handle | null;
  /** The move began: the panels close. */
  onStart: () => void;
  /** It plays there. */
  onMoved: (said: Sentence) => void;
  /** Plays on here from `at`, the session having ended for the move. */
  onAgain: (at: number, session: string) => void;
  onProblem: (why: Sentence) => void;
  say: (text: string) => void;
  onExpand: () => void;
}) {
  const { t } = useTranslation(["player", "remote"]);
  const remote = useRemote();
  const now = useRef(props);
  now.current = props;
  // The move under way, for its answers: one given up is nobody's.
  const move = useRef<Move | null>(null);
  const [shownMove, setShownMove] = useState<Move | null>(null);
  const show = (next: Move | null) => {
    move.current = next;
    setShownMove(next);
  };
  useEffect(() => () => void (move.current = null), []);
  const [failed, setFailed] = useState<Sentence | null>(null);
  useEffect(() => {
    if (!failed) return;
    const gone = setTimeout(() => setFailed(null), SAID_FOR_MS);
    return () => clearTimeout(gone);
  }, [failed]);
  // The session last asked to move: a limit with no room for both ends it before the device plays.
  const asked = useRef<string | null>(null);
  const lost = useRef(false);

  // Paused here while it moves, whichever stream takes over meanwhile.
  const { handle } = props;
  useEffect(() => {
    if (shownMove) handle?.video.pause();
  }, [shownMove, handle]);

  const { shown } = props;
  const looked = useRef(-LOOK_EVERY_MS);
  useEffect(() => {
    if (!shown || performance.now() - looked.current < LOOK_EVERY_MS) return;
    looked.current = performance.now();
    lookForDevices();
  }, [shown]);

  /** Stops what `given` began on its device. One that waits for a PIN began nothing. */
  const stopThere = (given: Move) => {
    if (given.pairing) return;
    sendCommand(given.to.id, { type: "stop" }).catch((why: Error) => {
      if (!nothingToStop(why)) now.current.onProblem(asSaid(why.message));
    });
  };

  /** It stays here, and so does what's played next; playing on, if it did. */
  const stay = (given: Move, plays = given.played) => {
    show(null);
    if (playsOn(remoteNow.current)?.id === given.to.id) chooseTarget(null);
    if (lost.current) now.current.onAgain(given.what.at, given.what.session);
    else if (plays) void now.current.handle?.video.play()?.catch(() => undefined);
  };
  const remoteNow = useRef(remote);
  remoteNow.current = remote;

  const send = (given: Move) => {
    const { work, title, mini } = now.current;
    const { name } = given.to;
    if (mini) now.current.say(t("player:cast.startingTitleUnnamed", { name }));
    playThere(given.to, work, title, given.what).then(
      () => {
        if (move.current !== given) return;
        show(null);
        now.current.onMoved(sentence((t) => t("player:play.playingOn", { title: title ?? "", name })));
      },
      (why: Error) => {
        if (move.current !== given) return;
        if (coded(why) === "pairing_needed") {
          show({ ...given, pairing: true });
          // The small player has no room to type it.
          if (now.current.mini) now.current.onExpand();
          return;
        }
        // Stopped from a remote before it played: that's no failure, and it stays paused.
        const { reason } = why as Failure;
        if (stoppedFirst(why) || (coded(why) === "cast_failed" && reason === "stopped")) return stay(given, false);
        const said = sentence((t) => t("player:play.cantPlayOn", { name, why: why.message }));
        setFailed(said);
        if (now.current.mini) now.current.say(worded(said));
        else now.current.onProblem(said);
        stay(given);
      },
    );
  };

  const moveTo = (to: Target) => {
    const before = move.current;
    if (before?.to.id === to.id) return;
    const what = before?.what ?? now.current.what();
    if (!what) return;
    // Another device chosen while it starts on one.
    if (before) stopThere(before);
    else lost.current = false;
    const given = { to, what, played: before?.played ?? now.current.handle?.video.paused === false };
    asked.current = what.session;
    setFailed(null);
    show(given);
    now.current.onStart();
    send(given);
  };

  /** Given up: it plays on here. */
  const keepHere = () => {
    const given = move.current;
    if (!given) return false;
    stopThere(given);
    stay(given, true);
    return true;
  };

  // A device chosen, in the panel or the cast menu, takes what plays; This browser keeps it here.
  const chosen = remote.chosen?.id ?? null;
  const wasChosen = useRef(chosen);
  useEffect(() => {
    const was = wasChosen.current;
    wasChosen.current = chosen;
    if (chosen === was) return;
    if (!chosen) return void keepHere();
    const target = playsOn(remote);
    if (target && takesTitles(target)) moveTo(target);
  }, [chosen]);

  let card = null;
  if (shownMove?.pairing) {
    card = (
      <PairingCard
        target={shownMove.to}
        onPaired={() => {
          const given = { ...shownMove, pairing: false };
          show(given);
          send(given);
        }}
        onCancel={keepHere}
      />
    );
  } else if (shownMove) {
    const { name } = shownMove.to;
    card = (
      <Card key={shownMove.to.id} className="p-starting" role="status">
        <svg className="p-card-spinner" viewBox="0 0 48 48" aria-hidden="true">
          <circle cx="24" cy="24" r="20" />
        </svg>
        <h2 id="p-overlay-title">
          {props.title ? (
            <Trans
              t={t}
              i18nKey="player:cast.startingTitle"
              components={{ title: <bdi>{props.title}</bdi> }}
              values={{ name }}
            />
          ) : (
            t("player:cast.startingTitleUnnamed", { name })
          )}
        </h2>
        <p>{t("player:cast.startingBody", { at: clock(shownMove.what.at) })}</p>
        <div className="p-card-actions">
          <button type="button" className="p-action" onClick={keepHere}>
            <PIcon name="play" />
            {t("player:cast.keepHere")}
          </button>
        </div>
      </Card>
    );
  }

  return {
    devices: titleDevices(remote),
    /** Over the picture while it moves. */
    card,
    /** What the small player says of it, under the title. */
    line: shownMove
      ? sentence((t) =>
          shownMove.pairing
            ? t("remote:pin.wants", { name: shownMove.to.name })
            : t("player:cast.startingTitleUnnamed", { name: shownMove.to.name }),
        )
      : failed,
    /** The panel's choice. False: it stays here, with nothing under way. */
    choose: (target: Target | null) => {
      // The device Play goes to already takes it now; another choice moves it as the cast menu's does.
      if (target && target.id === playsOn(remote)?.id) moveTo(target);
      else chooseTarget(target);
    },
    keepHere,
    /** The player closes: what it moved to stops too. */
    giveUp: () => {
      if (move.current) stopThere(move.current);
      show(null);
    },
    /**
     * The server ended `session`: whether that was to make room for the
     * move, and it's seen to here (played again, once it isn't to play there).
     */
    ended: (session: string, at: number) => {
      if (session !== asked.current) return false;
      if (move.current) lost.current = true;
      else now.current.onAgain(at, session);
      return true;
    },
  };
}
