// What plays here moving to a device (specs/web.md#casting-and-remote-control):
// chosen in the player's panel or the cast menu, the device takes the title
// from where it is, with its copy, audio, subtitles and queue. It's paused
// here meanwhile, and plays on here if the device doesn't take it.
import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { api, call, type Failure } from "../api";
import { castsChannels, giveUpCast, nothingToStop, stopOn } from "../live/cast";
import {
  MAX_DEVICES,
  sessionWith,
  eligible,
  selected,
  selectionName,
  sessionName,
  useGroups,
  useSessions,
  type Selection,
  type Session,
} from "../remote/groups";
import { receivingSession, stagingSession } from "./store";
import { startGroup, control, UncertainStart } from "../remote/startGroup";
import { beginLaunch, chooseGroup } from "../remote/socket";
import { newUuid } from "../profile";
import { asSaid, sentence, worded, type Sentence } from "../i18n";
import {
  chooseTarget,
  currentRemote,
  lastPlay,
  notePlay,
  playsOn,
  sendCommand,
  stoppedFirst,
  useRemote,
  type Remote,
  type Target,
} from "../remote/socket";
import { ordered, useDevicesLookedFor } from "../shell/DeviceMenu";
import { refreshWatchState } from "../watchState";
import { MovingCard } from "./cards";
import { PairingCard } from "./CastPanel";
import type { Handle } from "./media";

/** How long the small player says why a device didn't take it. */
const SAID_FOR_MS = 10_000;
/** A cast given up is waited for this long: the server answers it soon after its Stop, once the device let go. */
const LET_GO_WITHIN_MS = 10_000;
/** A Stop that came too soon, or didn't get through, is said again: this many times in all, this far apart. */
const STOPS = 6;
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

/** Plays `what` on `to`, as the cast `id` where the server casts to it: settles once it plays there (a player: once it takes it). */
async function playThere(to: Target, id: string | undefined, work: string, title: string | null, what: Moves) {
  const asked = {
    work,
    start_ms: what.at,
    copy: what.copy,
    ...(what.audio === null ? {} : { audio: what.audio }),
    subtitles: what.subtitles,
    queue_from: what.session,
  };
  // The server casts to these, and answers once it knows; the remote's Play says only that it has begun.
  if (id) {
    notePlay(to.id);
    await call(api.POST("/api/v1/cast", { body: { id, device: to.id, ...asked } }));
  } else await sendCommand(to.id, { type: "play", ...(title ? { title } : {}), ...asked });
}

/** A move under way: where to, from where, and whether it played here. */
interface Move {
  to: Target;
  what: Moves;
  played: boolean;
  /** The device wants a PIN first. */
  pairing?: boolean;
  /** What its cast is called, to give up that one alone: a player has none. */
  cast?: string;
  /** Which time its device was asked to play something (`notePlay`), once it was. */
  turn?: number;
  /** What came of that: no word at all may mean it plays there yet. */
  came?: "plays" | "refused" | "unknown";
  /** Stopped there since. */
  stopped?: boolean;
}

export function useMoving(props: {
  work: string;
  title: string | null;
  mini: boolean;
  /** Whether the controls show, and so the button. */
  shown: boolean;
  panel: boolean;
  /** What would move now; null while nothing plays. */
  what: () => Moves | null;
  handle: Handle | null;
  /** The move began: the panels close. */
  onStart: () => void;
  /** It plays there. */
  onMoved: (said: Sentence) => void;
  /** Plays on here from `at`, the session having ended for the move. */
  onAgain: (at: number, session: string, copy: string) => void;
  /** The stream being made ready beside it failed meanwhile: it's asked for outright. */
  onNotReady: () => void;
  onProblem: (why: Sentence) => void;
  say: (text: string) => void;
  onExpand: () => void;
}) {
  const { t } = useTranslation(["player", "remote"]);
  const remote = useRemote();
  const client = useQueryClient();
  const { data: listing, available: groups } = useGroups(props.shown || props.panel, props.panel);
  const { sessions } = useSessions(remote.self, props.panel || props.shown || undefined);
  const canJoin =
    listing?.devices.some((d) => d.id === remote.self && eligible(d)) && !sessionWith(sessions, remote.self);
  const joinable = canJoin ? sessions.filter((s) => !s.live && s.members.length < MAX_DEVICES) : [];
  const { work } = props;
  const now = useRef(props);
  now.current = props;
  // The move under way, for its answers: one given up is nobody's.
  const move = useRef<Move | null>(null);
  const [sending, setSending] = useState<{
    choice: Selection;
    owner: ReturnType<typeof beginLaunch>;
    pick?: number;
    at: number;
    playing: boolean;
  }>();
  const pending = useRef<typeof sending>(undefined);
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
  // Where the stream that played it failed: it has no place of its own any more.
  const lostAt = useRef<number | null>(null);
  // Waiting for a cast given up, to play here again.
  const [waiting, setWaiting] = useState(false);
  // A stream made ready beside the one that moves failed meanwhile.
  const unready = useRef(false);
  // Whether it's to play here: as it was before the move, then as the person has it.
  const wanted = useRef(false);
  // Casts and Stops not answered yet: until they are, a cast given up may hold what a limit has.
  const open = useRef(new Set<Promise<unknown>>());
  const waitFor = (answer: Promise<unknown>) => {
    const settled = answer.catch(() => undefined).finally(() => open.current.delete(settled));
    open.current.add(settled);
  };
  const letGo = async () => {
    let late = false;
    let timer: ReturnType<typeof setTimeout>;
    const long = new Promise<void>(
      (resolve) => (timer = setTimeout(() => resolve(void (late = true)), LET_GO_WITHIN_MS)),
    );
    // A cast that plays all the same has its Stop to wait for next.
    while (open.current.size && !late) await Promise.race([Promise.all(open.current), long]);
    clearTimeout(timer!);
  };

  // Paused here while it moves, whichever stream takes over meanwhile.
  const { handle } = props;
  useEffect(() => {
    if (shownMove || sending) handle?.video.pause();
  }, [shownMove, sending, handle]);

  useDevicesLookedFor(props.shown);

  /** Says what went wrong: in the small player, in its line and to a screen reader. */
  const tell = (said: Sentence) => {
    setFailed(said);
    if (now.current.mini) now.current.say(worded(said));
    else now.current.onProblem(said);
  };

  /**
   * Stops what `given` began on its device, and nothing asked of it since or
   * playing there before. One that waits for a PIN, or its turn, began
   * nothing. The server gives up a cast by its name, whichever it hears
   * first. A player's Stop may be heard before it has opened, and either may
   * not get through: it's said again. `quiet`: a failure isn't said.
   */
  const stopThere = (given: Move, quiet = false) => {
    if (given.pairing || !given.turn) return;
    const { id } = given.to;
    const { cast } = given;
    const stop = async () => {
      for (let left = STOPS; left > 0; left--) {
        if (given.stopped || given.came === "refused" || (!cast && lastPlay(id) !== given.turn)) return;
        const { came } = given;
        try {
          await (cast ? giveUpCast(cast) : stopOn(id));
          // A player that hadn't heard of it may play it yet: its answer says.
          given.stopped = !!cast || !!came;
          return;
        } catch (why) {
          const again = cast ? !(why as Partial<Failure>).code && left > 1 : nothingToStop(why as Error);
          if (!again && !quiet) return tell(asSaid((why as Error).message));
        }
        await new Promise((resolve) => setTimeout(resolve, STOP_AGAIN_MS));
      }
    };
    waitFor(stop());
  };

  // Closed, or another title played instead: it isn't wanted there any more.
  const mounted = useRef(true);
  const handedOff = useRef<string | undefined>(undefined);
  useEffect(() => {
    mounted.current = true;
    return () => {
      // Remember who took over at unmount. Losing that receiver later
      // must not turn a successful handoff into a Stop for every room.
      handedOff.current = receivingSession();
      mounted.current = false;
      const given = move.current;
      move.current = null;
      if (given) stopThere(given);
    };
  }, []);

  /** Plays on here, as it was: afresh where a stream made ready beside it failed. */
  const resume = () => {
    if (unready.current) {
      unready.current = false;
      now.current.onNotReady();
    } else void now.current.handle?.video.play()?.catch(() => undefined);
  };

  /** Plays here again from `at`, its session gone, once no cast given up holds what a limit has. */
  const again = (at: number) => {
    const what = asked.current;
    if (!what) return;
    wanted.current = true;
    setWaiting(true);
    void letGo().then(() => {
      setWaiting(false);
      // Moved again meanwhile, closed, paused, or played again already.
      if (!mounted.current || move.current || pending.current || asked.current !== what || !wanted.current) return;
      asked.current = null;
      gone.current = false;
      unready.current = false;
      lostAt.current = null;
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
    else resume();
  };

  // Played by whatever means after it stayed paused: its session gone, it's asked for afresh.
  useEffect(() => {
    if (!handle) return;
    const { video } = handle;
    const played = () => {
      if (move.current || pending.current) return;
      wanted.current = true;
      if (gone.current) {
        video.pause();
        again(lostAt.current ?? handle.position());
      } else if (unready.current) resume();
    };
    const paused = () => {
      if (!move.current && !pending.current && !gone.current) wanted.current = false;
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
    // A player asks for a stream of its own as it's told to play: where the
    // profile's limit has room for one, this one's has ended by then.
    if (move.current === given && !castsChannels(given.to)) await endHere(given.what);
    if (move.current !== given) return;
    given.cast = castsChannels(given.to) ? newUuid() : undefined;
    const asking = playThere(given.to, given.cast, work, title, given.what);
    given.turn = lastPlay(given.to.id);
    const answer = asking.then(
      () => null,
      (why: Partial<Failure> & Error) => why,
    );
    waitFor(
      answer.then((why) => {
        given.came = !why ? "plays" : why.code ? "refused" : "unknown";
        // Given up, it plays there all the same, or may: stopped again.
        if (move.current !== given) stopThere(given, true);
      }),
    );
    const why = await answer;
    if (move.current !== given) return;
    if (why) {
      if (why.code === "pairing_needed") {
        show({ ...given, pairing: true });
        // The small player has no room to type it.
        if (now.current.mini) now.current.onExpand();
        return;
      }
      // Something else was asked of the device here since: that's what plays there now.
      if (lastPlay(given.to.id) !== given.turn) {
        wanted.current = false;
        return show(null);
      }
      // Stopped from a remote before it played: that's no failure, and it stays paused.
      if (stoppedFirst(why)) return stay(given, false);
      // No word from the server itself: it may start there yet.
      if (!why.code) stopThere(given, true);
      tell(sentence((t) => t("player:play.cantPlayOn", { name, why: why.message })));
      return stay(given);
    }
    show(null);
    // Its last report found the session gone, and refreshed nothing.
    if (gone.current) void refreshWatchState(client, work);
    now.current.onMoved(sentence((t) => t("player:play.playingOn", { title: title ?? "", name })));
  };

  const moveTo = (to: Target) => {
    const group = pending.current;
    const before = move.current;
    if (before?.to.id === to.id) return;
    const here = before?.what ?? now.current.what();
    if (!here) return keepLocal();
    if (group) hold();
    const what = { ...here, at: group?.at ?? lostAt.current ?? here.at };
    // Another device chosen while it starts on one, or while it's asked for here again.
    const played =
      before?.played ?? group?.playing ?? (gone.current ? wanted.current : now.current.handle?.video.paused === false);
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

  // A selection including this browser is handed off by the receiver.
  // Otherwise release the local stream just before sending, as for an individual device.
  const hold = (next?: typeof sending) => {
    pending.current = next;
    setSending(next);
  };
  const keepLocal = () => {
    const sent = pending.current;
    if (!sent) return;
    hold();
    if (!sent.owner.latest()) {
      wanted.current = false;
      return;
    }
    if (currentRemote().group && currentRemote().groupPick === sent.pick) chooseGroup();
    wanted.current = sent.playing;
    if (sent.playing) {
      if (gone.current) again(sent.at);
      else resume();
    }
  };
  const lastGroup = useRef(remote.groupPick);
  useEffect(() => {
    if (pending.current && !pending.current.owner.latest()) {
      hold();
      wanted.current = false;
    }
    if (remote.group && remote.groupPick === lastGroup.current) return;
    lastGroup.current = remote.groupPick;
    const before = pending.current;
    const choice = remote.group;
    if (!choice) {
      if (before && !remote.chosen) keepLocal();
      return;
    }
    const single = move.current;
    const here = single?.what ?? now.current.what();
    if (!here) return;
    if (single) {
      stopThere(single);
      show(null);
    }
    const playing =
      single?.played ?? before?.playing ?? (gone.current ? wanted.current : now.current.handle?.video.paused === false);
    const owner = beginLaunch(choice);
    const sent = { choice, owner, pick: remote.groupPick, at: lostAt.current ?? here.at, playing };
    if (here.session !== asked.current?.session) gone.current = false;
    asked.current = here;
    hold(sent);
    now.current.onStart();
    now.current.handle?.video.pause();
    const includesHere = !!remote.self && choice.members.includes(remote.self);
    const cancelled = (id?: string) =>
      pending.current !== sent || (!mounted.current && (!id || handedOff.current !== id));
    const beforeSend = async () => {
      if (!includesHere && !gone.current && !cancelled()) await endHere({ ...here, at: sent.at });
    };
    const launch = async () => {
      if (open.current.size) await letGo();
      if (cancelled() || !owner.latest()) return owner.finish();
      const request = startGroup(
        client,
        choice,
        { work, start_ms: sent.at },
        { owner, cancelled, beforeSend, staged: includesHere ? stagingSession : undefined },
      );
      waitFor(request);
      return request;
    };
    void launch().then(
      (session) => {
        if (cancelled() || !mounted.current) return;
        hold();
        if (!owner.latest() || !session) {
          wanted.current = false;
          return;
        }
        if (!includesHere) {
          void refreshWatchState(client, work);
          now.current.onMoved(
            sentence((t) =>
              t(session.mode === "pause" ? "player:play.pausedOn" : "player:play.playingOn", {
                title: props.title ?? "",
                name: selectionName(choice),
              }),
            ),
          );
        }
      },
      (error: Error) => {
        if (cancelled() || !mounted.current) return;
        if (!owner.latest()) {
          hold();
          wanted.current = false;
          return;
        }
        tell(asSaid(error.message));
        if (error instanceof UncertainStart) {
          wanted.current = false;
          hold();
        } else keepLocal();
      },
    );
  }, [remote.group, remote.groupPick]);

  // A device chosen, in the panel or the cast menu, takes what plays; This browser keeps it here.
  const chosen = remote.chosen?.id ?? null;
  const wasChosen = useRef(chosen);
  useEffect(() => {
    const was = wasChosen.current;
    wasChosen.current = chosen;
    if (chosen === was) return;
    if (!chosen) return void keepHere();
    // A channel moved there, from its remote over this.
    const target = !remote.chosen?.channel && playsOn(remote);
    if (target && takesTitles(target)) moveTo(target);
    else if (pending.current) keepLocal();
  }, [chosen]);

  let card = null;
  if (sending)
    card = <MovingCard title={props.title} device={selectionName(sending.choice)} at={sending.at} onKeep={keepLocal} />;
  else if (shownMove?.pairing) {
    card = (
      <PairingCard
        target={shownMove.to}
        cancel={t("player:cast.keepHere")}
        onPaired={() => {
          // Given up while the PIN was checked.
          if (move.current !== shownMove) return;
          const given: Move = { ...shownMove, pairing: false, turn: undefined, came: undefined };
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
    groups,
    joinable,
    chooseGroup: (group: Parameters<typeof selected>[0]) => chooseGroup(selected(group)),
    join: (session: Session) => {
      if (!remote.self) return;
      now.current.onStart();
      const name = sessionName(session, remote);
      props.say(t("player:cast.startingTitleUnnamed", { name }));
      void control(client, session.id, { action: "join", target: remote.self }).catch((error: Error) =>
        tell(asSaid(error.message)),
      );
    },
    /** Over the picture while it moves. */
    card,
    /** What the small player says of it, under the title. */
    line: sending
      ? sentence((t) => t("player:cast.startingTitleUnnamed", { name: selectionName(sending.choice) }))
      : shownMove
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
      if (sending) {
        keepLocal();
        return true;
      }
      if (keepHere(true)) return true;
      if (!gone.current) return false;
      again(lostAt.current ?? now.current.handle?.position() ?? asked.current?.at ?? 0);
      return true;
    },
    /** The server took a report: a session a move asked for plays on, and ends later as any does. */
    heard: () => {
      if (!move.current && !pending.current && !gone.current && !open.current.size) asked.current = null;
    },
    /**
     * The server ended `session`: whether that was to make room for the
     * move, and it's seen to here (played again, once it isn't to play
     * there). `stopped`, somebody ended it: the move is given up too.
     */
    ended: (session: string, at: number, stopped: boolean) => {
      const given = move.current;
      if (stopped) {
        const group = pending.current;
        if (group) {
          hold();
          if (group.owner.latest() && currentRemote().groupPick === group.pick && currentRemote().group) chooseGroup();
        }
        asked.current = null;
        gone.current = false;
        lostAt.current = null;
        if (given) {
          stopThere(given);
          show(null);
          unchoose(given.to);
        }
        return false;
      }
      if (!given && session !== asked.current?.session) return false;
      gone.current = true;
      if (!given && !pending.current && wanted.current) again(at);
      return true;
    },
    /** Paused by a remote, which may be while it waits to play here again: then it doesn't. */
    pause: () => void (wanted.current = false),
    /**
     * A stream failed, the one playing (`active`) or one made ready beside
     * it: whether that's as it moves, its session perhaps ended for that,
     * and seen to here once it stays.
     */
    failing: (active: boolean, at: number) => {
      if ((move.current || pending.current) && active) gone.current = true;
      else if (move.current || pending.current) unready.current = true;
      if (active && gone.current) lostAt.current ??= move.current?.what.at ?? at;
      return !!move.current || !!pending.current || (active && gone.current);
    },
    /** It waits to play here again. */
    waiting,
  };
}
