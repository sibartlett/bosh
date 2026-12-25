// What plays here moving to a device (specs/web.md#casting-and-remote-control):
// chosen in the player's panel or the cast menu, the device takes the title
// from where it is, with its copy, audio, subtitles and queue. It's paused
// here meanwhile, and plays on here if the device doesn't take it.
import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { api, call, type Failure } from "../api";
import { castsChannels, nothingToStop, stopOn } from "../live/cast";
import { asSaid, sentence, worded, type Sentence } from "../i18n";
import {
  chooseTarget,
  currentRemote,
  playsOn,
  sendCommand,
  stoppedFirst,
  useRemote,
  type Remote,
  type Target,
} from "../remote/socket";
import { lookForDevices, ordered } from "../shell/DeviceMenu";
import { refreshWatchState } from "../watchState";
import { MovingCard } from "./cards";
import { PairingCard } from "./CastPanel";
import type { Handle } from "./media";

/** How often the server is asked to look for devices while the controls show: it forgets one not seen for 5 minutes. */
const LOOK_EVERY_MS = 60_000;
/** When it was last asked, by any title's player. */
let lookedAt = -LOOK_EVERY_MS;
/** How long the small player says why a device didn't take it. */
const SAID_FOR_MS = 10_000;
/** A cast given up is waited for this long: the server answers it soon after its Stop, once the device let go. */
const LET_GO_WITHIN_MS = 10_000;
/** A Stop the server heard before the cast is said again this many times, this long after. */
const STOP_AGAIN = 3;
const STOP_AGAIN_MS = 1_000;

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

/**
 * Plays `what` on `to`: settles once it plays there (a player: once it takes
 * it). A player asks for a stream of its own as soon as it's told, so where
 * the profile's limit has room for one, `end` has ended this one's by then.
 */
async function playThere(to: Target, work: string, title: string | null, what: Moves, end: () => Promise<unknown>) {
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
  else {
    await end();
    await sendCommand(to.id, { type: "play", ...(title ? { title } : {}), ...asked });
  }
}

/** A move under way: where to, from where, and whether it played here. */
interface Move {
  to: Target;
  what: Moves;
  played: boolean;
  /** The device wants a PIN first. */
  pairing?: boolean;
  /** Asked of the server, and answered. */
  sent?: boolean;
  answered?: boolean;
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
  onAgain: (at: number, session: string, copy: string) => void;
  onProblem: (why: Sentence) => void;
  say: (text: string) => void;
  onExpand: () => void;
}) {
  const { t } = useTranslation(["player", "remote"]);
  const remote = useRemote();
  const client = useQueryClient();
  const { work } = props;
  const now = useRef(props);
  now.current = props;
  // The move under way, for its answers: one given up is nobody's.
  const move = useRef<Move | null>(null);
  const [shownMove, setShownMove] = useState<Move | null>(null);
  const show = (next: Move | null) => {
    move.current = next;
    setShownMove(next);
  };
  const [failed, setFailed] = useState<Sentence | null>(null);
  useEffect(() => {
    if (!failed) return;
    const gone = setTimeout(() => setFailed(null), SAID_FOR_MS);
    return () => clearTimeout(gone);
  }, [failed]);
  // What last moved, until its session is known to play on: a limit with no
  // room for both ends it before the device plays.
  const asked = useRef<Moves | null>(null);
  // That session is known to have ended.
  const gone = useRef(false);
  // Whether it's to play here: as it was before the move, then as the person has it.
  const wanted = useRef(false);
  // Casts and Stops not answered yet: until they are, a cast given up may hold what a limit has.
  const open = useRef(new Set<Promise<unknown>>());
  const waitFor = (answer: Promise<unknown>) => {
    const settled = answer.catch(() => undefined).finally(() => open.current.delete(settled));
    open.current.add(settled);
  };
  const letGo = async () => {
    let timer: ReturnType<typeof setTimeout>;
    const long = new Promise((resolve) => (timer = setTimeout(resolve, LET_GO_WITHIN_MS)));
    await Promise.race([Promise.all(open.current), long]).finally(() => clearTimeout(timer));
  };

  // Paused here while it moves, whichever stream takes over meanwhile.
  const { handle } = props;
  useEffect(() => {
    if (shownMove) handle?.video.pause();
  }, [shownMove, handle]);

  const { shown } = props;
  useEffect(() => {
    if (!shown) return;
    let again: ReturnType<typeof setTimeout>;
    const look = () => {
      const due = lookedAt + LOOK_EVERY_MS - performance.now();
      if (due <= 0) {
        lookedAt = performance.now();
        lookForDevices();
      }
      again = setTimeout(look, due <= 0 ? LOOK_EVERY_MS : due);
    };
    look();
    return () => clearTimeout(again);
  }, [shown]);

  /** Says what went wrong: in the small player, in its line and to a screen reader. */
  const tell = (said: Sentence) => {
    setFailed(said);
    if (now.current.mini) now.current.say(worded(said));
    else now.current.onProblem(said);
  };

  /**
   * Stops what `given` began on its device. One that waits for a PIN, or its
   * turn, began nothing. Heard before the cast, the Stop is said again.
   */
  const stopThere = (given: Move, quiet = false) => {
    if (given.pairing || !given.sent) return;
    const { id } = given.to;
    const stop = async (times: number): Promise<void> => {
      try {
        await stopOn(id);
      } catch (why) {
        if (!nothingToStop(why as Error)) {
          if (!quiet) tell(asSaid((why as Error).message));
        } else if (times > 0 && !given.answered) {
          await new Promise((resolve) => setTimeout(resolve, STOP_AGAIN_MS));
          if (!given.answered && move.current?.to.id !== id) await stop(times - 1);
        }
      }
    };
    waitFor(stop(STOP_AGAIN));
  };

  /** Given up, it plays there all the same (its Stop came first): stopped again, unless it's wanted there since. */
  const stopLate = (given: Move) => {
    const { id } = given.to;
    const there = currentRemote().targets.find((target) => target.id === id)?.state.work;
    if (move.current?.to.id !== id && (!there || there === work)) stopThere(given, true);
  };

  // Closed, or another title played instead: it isn't wanted there any more.
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      const given = move.current;
      move.current = null;
      if (given) stopThere(given);
    };
  }, []);

  /** Plays here again from `at`, its session gone, once no cast given up holds what a limit has. */
  const again = (at: number) => {
    const what = asked.current;
    if (!what) return;
    wanted.current = true;
    void letGo().then(() => {
      // Moved again meanwhile, closed, paused, or played again already.
      if (!mounted.current || move.current || asked.current !== what || !wanted.current) return;
      asked.current = null;
      gone.current = false;
      now.current.onAgain(at, what.session, what.copy);
    });
  };

  /** Play goes to this browser again, if it went to `to`. */
  const unchoose = (to: Target) => {
    const { chosen } = currentRemote();
    if (chosen && (chosen.id === to.id || (chosen.device && chosen.device === to.device))) chooseTarget(null);
  };

  /** It stays here, and so does what's played next: playing on if `plays`. Paused with its session gone, it waits for Play. */
  const stay = (given: Move, plays = given.played) => {
    show(null);
    unchoose(given.to);
    wanted.current = plays;
    if (!plays) return;
    if (gone.current) again(given.what.at);
    else void now.current.handle?.video.play()?.catch(() => undefined);
  };

  // Played by whatever means after it stayed paused: its session gone, it's asked for afresh.
  useEffect(() => {
    if (!handle) return;
    const { video } = handle;
    const played = () => {
      if (move.current) return;
      wanted.current = true;
      if (gone.current) {
        video.pause();
        again(handle.position());
      }
    };
    const paused = () => {
      if (!move.current && !gone.current) wanted.current = false;
    };
    video.addEventListener("play", played);
    video.addEventListener("pause", paused);
    return () => {
      video.removeEventListener("play", played);
      video.removeEventListener("pause", paused);
    };
  }, [handle]);

  /** Ends the session here, its place kept, for a player that takes the title. */
  const endHere = ({ session, at }: Moves) => {
    gone.current = true;
    return api
      .POST("/api/v1/playback/{id}/report", {
        params: { path: { id: session } },
        body: { position_ms: at, state: "stopped" },
      })
      .catch(() => undefined);
  };

  const send = async (given: Move) => {
    const { title, mini } = now.current;
    const { name } = given.to;
    if (mini) now.current.say(t("player:cast.startingTitleUnnamed", { name }));
    // A cast given up for this one lets go of its stream first.
    if (open.current.size) await letGo();
    if (move.current !== given) return;
    given.sent = true;
    const answer = playThere(given.to, work, title, given.what, () => endHere(given.what)).finally(
      () => (given.answered = true),
    );
    waitFor(answer);
    try {
      await answer;
    } catch (failed) {
      if (move.current !== given) return;
      const why = failed as Partial<Failure> & Error;
      if (why.code === "pairing_needed") {
        show({ ...given, pairing: true });
        // The small player has no room to type it.
        if (now.current.mini) now.current.onExpand();
        return;
      }
      // Stopped from a remote before it played: that's no failure, and it stays paused.
      if (stoppedFirst(why)) return stay(given, false);
      // No word from the server itself: it may start there yet.
      if (!why.code) stopThere(given, true);
      tell(sentence((t) => t("player:play.cantPlayOn", { name, why: why.message })));
      return stay(given);
    }
    if (move.current !== given) return stopLate(given);
    show(null);
    // Its last report found the session gone, and refreshed nothing.
    if (gone.current) void refreshWatchState(client, work);
    now.current.onMoved(sentence((t) => t("player:play.playingOn", { title: title ?? "", name })));
  };

  const moveTo = (to: Target) => {
    const before = move.current;
    if (before?.to.id === to.id) return;
    const what = before?.what ?? now.current.what();
    if (!what) return;
    // Another device chosen while it starts on one, or while it's asked for here again.
    const played = before?.played ?? (gone.current ? wanted.current : now.current.handle?.video.paused === false);
    if (before) stopThere(before);
    if (what.session !== asked.current?.session) gone.current = false;
    asked.current = what;
    const given: Move = { to, what, played };
    setFailed(null);
    show(given);
    now.current.onStart();
    void send(given);
  };

  /** Given up: it stays here, playing on if `plays`. */
  const keepHere = (plays?: boolean) => {
    const given = move.current;
    if (!given) return false;
    stopThere(given);
    stay(given, plays);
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
    // A channel moved there, from its remote over this.
    if (remote.chosen?.channel) return;
    const target = playsOn(remote);
    if (target && takesTitles(target)) moveTo(target);
  }, [chosen]);

  let card = null;
  if (shownMove?.pairing) {
    card = (
      <PairingCard
        target={shownMove.to}
        cancel={t("player:cast.keepHere")}
        onPaired={() => {
          const given: Move = { ...shownMove, pairing: false, sent: false, answered: false };
          show(given);
          void send(given);
        }}
        onCancel={() => keepHere()}
      />
    );
  } else if (shownMove) {
    card = (
      <MovingCard
        key={shownMove.to.id}
        title={props.title}
        device={shownMove.to.name}
        at={shownMove.what.at}
        onKeep={() => keepHere()}
      />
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
    /** Play, pressed while it moves or waits to play here again, keeps it here. False: neither. */
    play: () => {
      if (keepHere(true)) return true;
      if (!gone.current) return false;
      again(now.current.handle?.position() ?? asked.current?.at ?? 0);
      return true;
    },
    /** The server took a report: a session a move asked for plays on, and ends later as any does. */
    heard: () => {
      if (!move.current && !gone.current && !open.current.size) asked.current = null;
    },
    /**
     * The server ended `session`: whether that was to make room for the
     * move, and it's seen to here (played again, once it isn't to play
     * there). `stopped`, somebody ended it: the move is given up too.
     */
    ended: (session: string, at: number, stopped: boolean) => {
      const given = move.current;
      if (stopped) {
        asked.current = null;
        gone.current = false;
        if (given) {
          stopThere(given);
          show(null);
          unchoose(given.to);
        }
        return false;
      }
      if (!given && session !== asked.current?.session) return false;
      gone.current = true;
      if (!given && wanted.current) again(at);
      return true;
    },
    /** The stream failed: whether that's as its session ended for a move, and seen to here as `ended` is. */
    failing: () => {
      if (move.current) gone.current = true;
      return gone.current;
    },
  };
}
