// The live player (specs/web.md#live-tv; DESIGN.md#live-tv, "The live
// player"): the player's night layer with Live TV's parts. It asks the
// server for a session, plays the raw MPEG-TS or the transcoder's HLS as
// the server answers, reports while it plays (or is paused) so the session
// lives, and stops on purpose as it closes, so the connection is free at
// once. The bar is the pause buffer: pause, rewind within it, and Back to
// live. Left while it plays, it carries on small in a corner, keeping its
// place behind live. A card over the picture says why nothing plays: no
// connection free (with who holds them, and Take over where the rules
// allow), the channel off the air, or the session ended by someone else.
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState, type CSSProperties } from "react";
import { useTranslation } from "react-i18next";
import { PIcon } from "../../player/icons";
import { useFullScreen, useVolume } from "../../player/hooks";
import type { Receiver } from "../../player/synchronized";
import { followChannel } from "./synchronized";
import type { WatchOpened } from "../../player/store";
import { whyNoStreams } from "../../profile";
import {
  chooseTarget,
  obey,
  playsOn,
  reportState,
  useRemote,
  type Target,
  type PlayerCommand,
} from "../../remote/socket";
import { useSessionStatus } from "../../remote/GroupRows";
import { useSessions, sessionName } from "../../remote/groups";
import { useDevicesLookedFor } from "../../shell/DeviceMenu";
import { STOPPED_EVENT, type StoppedNote } from "../../shell/events";
import { castsChannels, channelDevices, takeHandedOver } from "../cast";
import { notSentTo, takeUnsaid, type NotSent } from "../notSent";
import { ChannelLogo } from "../logo";
import { RegionTag, twinRegion } from "../region";
import {
  askSmaller,
  channelLabel,
  LIVE_ENDED_EVENT,
  report,
  stop,
  watch,
  type Busy,
  type Ended,
  type SessionState,
  type Watching,
} from "../watch";
import { BusyCard, EndedCard, FailedCard, OfflineCard } from "./cards";
import { CastButton } from "../../player/CastPanel";
import { sayOver } from "../../player/unpressed";
import { ChannelCastPanel } from "./CastPanel";
import { LIVE_WITHIN_MS } from "../data";
import { GuideBand } from "./GuideBand";
import { NamesLine, usePageTitle } from "../../ui";
import { giveBack, modalOpen } from "../../ui/modal";
import { LiveHelp } from "./LiveHelp";
import { useNotice } from "./notice";
import { PlayerRecord, RecordingPill, useRecorder } from "../recordings/PlayerRecord";
import {
  behindWords,
  channelQuery,
  neighborsQuery,
  nowAndNext,
  programLine,
  progressAt,
  spokenBehind,
  timeSpan,
} from "./data";
import { playHls, playTs, type Stream } from "./stream";
import { every } from "./ticker";
import { timeOfDay } from "../../format";
import "../../player/player.css";
import "./livePlayer.css";

/** A report every so often, playing or paused: a session lives 20 s unheard. */
const REPORT_EVERY_MS = 10_000;
/** The controls hide after this long without a touch, while it plays. */
const HIDE_AFTER_MS = 3000;
/** Seeking steps by this much. */
const STEP_MS = 10_000;

/** The pause buffer before the server has said what it holds. */
const NOTHING_HELD = { at: 0, held: 0, growing: true };

/** Why nothing plays. */
type Card =
  | { kind: "starting" }
  | { kind: "busy"; connections: Busy[] }
  | { kind: "offline" }
  | { kind: "ended"; ended: Ended }
  | { kind: "failed"; message: string };

// A stop sent as the last channel went, waited for before the next is
// asked for: its connection is free by then (live.md#connections).
let stopping: Promise<void> = Promise.resolve();

export default function LivePlayer(props: {
  channel: string;
  receiver?: Receiver;
  stopped?: boolean;
  opened: WatchOpened | null;
  /** Play goes to this target, which takes no channel: said once, as it plays here. */
  notSentTo: NotSent | null;
  /** Small in a corner, while the person browses. */
  mini: boolean;
  /** Leaves the player, which plays on in a corner. */
  onLeave: () => void;
  /** Stops the channel and closes the player. */
  onClose: () => void;
  /** Brings the small player back over the window. */
  onExpand: () => void;
  /**
   * A card arrived in the small player, which has no room to say why: opens
   * it, though nobody pressed. False over changes not saved, where it waits.
   */
  onCard: () => boolean;
  /** Another channel, from the player: it opens afresh, in place of this one. */
  onSwitch: (channel: string, opened: WatchOpened) => void;
  /** The whole guide: the player shrinks, and the guide page opens. */
  onGuide: () => void;
  /**
   * The channel moves to a device, chosen in the player's panel or the
   * cast menu: this browser's session, handed over, ends as the device's
   * starts, and the player becomes its remote.
   */
  onCast: (target: Target, session: string | null, opened: WatchOpened) => void;
}) {
  const { t } = useTranslation(["live", "player", "common", "shell"]);
  const { channel, mini, receiver, stopped } = props;
  const client = useQueryClient();
  const [local, setWatching] = useState<Watching | null>(null);
  const watching = local ?? receiver?.plan.live;
  // Start with the server's delivery. Only a fallback during this session overrides it.
  const [fallback, setFallback] = useState(false);
  const delivery = receiver ? "hls" : local && (fallback ? "hls" : local.delivery);
  const [card, setCard] = useState<Card | null>({ kind: "starting" });
  const carded = card !== null && card.kind !== "starting";
  const [state, setState] = useState<SessionState | null>(null);
  // What's known of the channel: the guide's row (its logo, group, now and next).
  const brief = state?.channel.id === channel ? state.channel : null;
  const info = useQuery({ ...channelQuery(channel), retry: false });
  const view = info.data?.channel;
  const neighbors = useQuery({
    ...neighborsQuery(channel, view?.number ?? props.opened?.number ?? brief?.number ?? null),
    retry: false,
  });
  // Asked again: Try again, or Take over a connection.
  const [attempt, setAttempt] = useState<{ n: number; takeOver: string | null }>({ n: 0, takeOver: null });
  const miniRef = useRef(mini);
  miniRef.current = mini;
  const session = local?.session ?? null;
  const sessionRef = useRef(session);
  sessionRef.current = session;
  // Lets the session go now, on purpose, as a failure leaves nothing playing.
  const release = useRef<() => void>(() => {});

  // ---- The session: asked for, and stopped on purpose as it goes ----
  useEffect(() => {
    if (stopped) {
      setPanel(null);
      setCard({ kind: "ended", ended: { reason: "gone" } });
      return;
    }
    if (receiver) {
      setCard(null);
      const sync = () => setPaused(receiver.paused());
      sync();
      return receiver.subscribe(sync);
    }
    let cancelled = false;
    let mine: string | null = null;
    setWatching(null);
    setState(null);
    setCard({ kind: "starting" });
    // Try again keeps this player: the new session plays, from live, whatever the last one did.
    setFallback(false);
    setPaused(false);
    pausedAt.current = null;
    behind.current = 0;
    held.current = NOTHING_HELD;
    setShown({ behind: 0, held: 0 });
    // As on the first try: the spinner until there's a picture, and no still to show before it.
    setWaiting(true);
    if (snapshot.current) snapshot.current.width = 0;
    // A switch of feeds is the last session's: this one didn't make it. Other notices still hold.
    wasFailing.current = false;
    if (notice === t("watch.switched")) setNotice(null);
    void (async () => {
      await stopping;
      if (cancelled) return;
      // Said before it's asked for: a channel here would only take a connection it can't play.
      const why = whyNoStreams();
      if (why) return setCard({ kind: "failed", message: t(`player:noStreams.${why}`) });
      const asked = await watch(channel, { small: miniRef.current, takeOver: attempt.takeOver });
      if (cancelled) {
        if (asked.kind === "watching") void stop(asked.watching.session, true);
        return;
      }
      switch (asked.kind) {
        case "watching":
          mine = asked.watching.session;
          setWatching(asked.watching);
          setState(asked.watching.state);
          setCard(null);
          // Recently watched has it now.
          void client.invalidateQueries({ queryKey: ["live", "groups"] });
          void client.invalidateQueries({ queryKey: ["live", "guide"] });
          return;
        case "busy":
          setCard({ kind: "busy", connections: asked.connections });
          return;
        case "offline":
          setCard({ kind: "offline" });
          return;
        case "gone":
          setCard({ kind: "ended", ended: { reason: "not_allowed" } });
          return;
        case "ended":
          setCard({ kind: "ended", ended: asked.ended });
          return;
        case "failed":
          setCard({ kind: "failed", message: asked.message });
          return;
      }
    })();
    // A page closed or reloaded lets the tuner linger a moment; anything
    // else here is on purpose.
    const leaving = () => {
      if (mine) void stop(mine, false);
      mine = null;
    };
    globalThis.addEventListener("pagehide", leaving);
    release.current = () => {
      if (mine) stopping = stop(mine, true);
      mine = null;
    };
    return () => {
      cancelled = true;
      globalThis.removeEventListener("pagehide", leaving);
      release.current = () => {};
      // Handed to a device, the cast ends it as the device starts, keeping its tuner.
      if (mine && !takeHandedOver(mine)) stopping = stop(mine, true);
    };
  }, [channel, attempt, stopped]);

  // ---- Ended by someone else, as the event stream says ----
  useEffect(() => {
    if (!session) return;
    const ended = (event: Event) => {
      const detail = (event as CustomEvent<Ended & { session: string }>).detail;
      if (detail?.session !== session) return;
      endWith(detail);
    };
    const stopped = (event: Event) => {
      const note = (event as CustomEvent<StoppedNote>).detail;
      if (note?.session !== session) return;
      endWith({ reason: "stopped", stopped_by: note.by, message: note.message });
    };
    globalThis.addEventListener(LIVE_ENDED_EVENT, ended);
    globalThis.addEventListener(STOPPED_EVENT, stopped);
    return () => {
      globalThis.removeEventListener(LIVE_ENDED_EVENT, ended);
      globalThis.removeEventListener(STOPPED_EVENT, stopped);
    };
  }, [session]);

  const endWith = (ended: Ended) => {
    setWatching(null);
    setCard({ kind: "ended", ended });
  };

  // ---- Playing: the picture, the pause buffer and where it is in it ----
  const video = useRef<HTMLVideoElement>(null);
  const snapshot = useRef<HTMLCanvasElement>(null);
  const stream = useRef<Stream | null>(null);
  // Each new reader of the raw stream (a seek, back to live, playing on after a pause, a freeze).
  const [reader, setReader] = useState(0);
  const lastReader = useRef<number | null>(null);
  // The session that asked for a smaller picture: once each.
  const askedSmaller = useRef<string | null>(null);
  const [paused, setPaused] = useState(false);
  const [waiting, setWaiting] = useState(true);
  // Where it plays, behind live: kept here for the raw stream; HLS says it.
  const behind = useRef(0);
  const pausedAt = useRef<number | null>(null);
  const [shown, setShown] = useState({ behind: 0, held: 0 });
  const held = useRef(NOTHING_HELD);
  useEffect(() => {
    if (!state) return;
    const was = held.current;
    held.current = {
      at: performance.now(),
      held: state.held_ms,
      growing: state.held_ms > was.held + 1000 || was.held === 0,
    };
  }, [state]);
  const heldNow = () => {
    if (receiver?.plan.live) return receiver.plan.live.edge_ms - receiver.plan.live.start_ms;
    const h = held.current;
    return h.growing ? h.held + (performance.now() - h.at) : h.held;
  };
  const behindNow = () => {
    if (delivery === "hls") return stream.current?.behind() ?? behind.current;
    const base = behind.current + (pausedAt.current === null ? 0 : performance.now() - pausedAt.current);
    return Math.min(base, Math.max(heldNow(), behind.current));
  };

  // The stream itself.
  const { volume, setVolume, setVolumeNow } = useVolume(false, receiver);
  const [notice, setNotice] = useNotice();
  const tsPaused = delivery === "ts" && paused;
  useEffect(() => {
    const element = video.current;
    const watching = local;
    if (element && receiver) {
      const opened = followChannel(receiver, element, setWaiting, () => {
        setVolumeNow((v) => ({ ...v, muted: true }));
        setNotice(t("player:ui.soundTurnedOff"));
      });
      stream.current = opened;
      return () => {
        opened.close();
        stream.current = null;
      };
    }
    if (!element || !watching || !delivery || tsPaused) return;
    const events = {
      onWaiting: setWaiting,
      onMuted: () => {
        setVolumeNow((v) => ({ ...v, muted: true }));
        setNotice(t("player:ui.soundTurnedOff"));
      },
      onFrozen: (again: "reader" | "hls") => {
        // Reported first, so the session is seen across the gap.
        void report(watching.session, "buffering", behindNow()).then((answer) => {
          // An answer for a session that's gone since says nothing of this one.
          if (sessionRef.current !== watching.session) return;
          if (answer.kind === "ended") return endWith(answer.ended);
          if (again === "hls" && watching.hls) {
            setFallback(true);
            return;
          }
          lastReader.current = performance.now();
          behind.current = 0;
          setReader((n) => n + 1);
        });
      },
      onFailed: (message: string) => failed(message),
      onUndecodable: (message: string) => {
        // Once a session, a smaller picture, apart from the channel's own (the
        // browser can't decode the channel's 4K): played from live again.
        const asked = watching.session;
        if (delivery !== "hls" || askedSmaller.current === asked) return failed(message);
        askedSmaller.current = asked;
        setWaiting(true);
        void askSmaller(asked).then((answer) => {
          if (sessionRef.current !== asked) return;
          if (answer.kind === "ended") return endWith(answer.ended);
          if (!answer.smaller) return failed(message);
          behind.current = 0;
          setReader((n) => n + 1);
        });
      },
    };
    const failed = (message: string) => {
      if (delivery === "ts" && watching.hls) {
        setFallback(true);
        return;
      }
      // Nothing plays behind the card: no more reports keeping the
      // session, and its connection, alive. Try again asks afresh.
      setWatching(null);
      setCard({ kind: "failed", message });
      release.current();
    };
    element.muted = volume.muted || volume.level === 0;
    element.volume = volume.level / 100;
    let opened: Stream;
    if (delivery === "ts") {
      const from = Math.round(behind.current);
      const url = from >= LIVE_WITHIN_MS ? `${watching.stream}?behind_ms=${from}` : watching.stream;
      opened = playTs(element, url, events, () => !pausedRef.current, lastReader.current);
    } else {
      opened = playHls(
        element,
        watching.hls && watching.delivery === "ts" ? watching.hls : watching.stream,
        events,
        behind.current,
        () => !pausedRef.current,
      );
    }
    stream.current = opened;
    return () => {
      opened.close();
      if (stream.current === opened) stream.current = null;
    };
  }, [local, receiver, delivery, reader, tsPaused]);
  const pausedRef = useRef(paused);
  pausedRef.current = paused;

  useEffect(() => {
    const element = video.current;
    if (!element) return;
    element.volume = volume.level / 100;
    element.muted = volume.muted || volume.level === 0;
  }, [volume]);

  // What's shown of the buffer, a few times a second.
  useEffect(() => {
    if (!watching) return;
    const every = setInterval(() => setShown({ behind: behindNow(), held: heldNow() }), 500);
    return () => clearInterval(every);
  }, [watching, delivery]);

  // A card arriving in the small player (the session ended, the channel
  // went off air) opens the player, so the card says why: the small bar
  // has no room for it. Over changes not saved it waits there, a sign in the
  // bar, until it's opened.
  // Only a card that arrives: leaving one stops the channel (below).
  useEffect(() => {
    if (miniRef.current && carded && !props.onCard())
      sayOver(t(name ? "watch.saidNotPlaying" : "watch.saidNotPlayingUnnamed", { name }));
  }, [card?.kind]);

  // ---- Reports: every 10 s, and as it pauses or plays on ----
  const reportNow = useRef<() => void>(() => {});
  reportNow.current = () => {
    const watching = local;
    if (!watching) return;
    const at = behindNow();
    const asked = watching.session;
    void report(asked, paused ? "paused" : waiting ? "buffering" : "playing", at, miniRef.current).then((answer) => {
      if (sessionRef.current !== asked) return;
      if (answer.kind === "state") setState(answer.state);
      else if (answer.kind === "ended") endWith(answer.ended);
    });
  };
  // A worker's timer: a page's own is held back in a tab in the
  // background, and a paused raw stream, read by nothing, lives only by
  // its reports.
  useEffect(() => {
    if (!watching) return;
    return every(REPORT_EVERY_MS, () => reportNow.current());
  }, [watching]);
  // At once as it pauses or plays on, and as it goes small or whole: "No
  // connection free" says "in a small player" to whoever it's in the way of.
  useEffect(() => {
    if (watching) reportNow.current();
  }, [paused, mini]);

  // A feed failing over: said while it does, then a notice once it's done.
  const failing = !!state?.failing_over;
  const wasFailing = useRef(false);
  useEffect(() => {
    if (wasFailing.current && !failing) setNotice(t("watch.switched"));
    wasFailing.current = failing;
  }, [failing]);

  // ---- Said aloud ----
  const [said, setSaid] = useState({ text: "", n: 0 });
  const say = (text: string) => setSaid((before) => ({ text, n: before.n + 1 }));

  // Why it plays here, not where Play goes: once there's a picture, small or whole.
  const [whyHere, setWhyHere] = useNotice();
  const plays = !!watching && !card && !waiting;
  // Play sent since to a target that takes no channel: it stays here too.
  const [sentSince, setSentSince] = useState<NotSent | null>(null);
  const notSent = sentSince ?? props.notSentTo;
  useEffect(() => {
    if (!plays || !notSent || !takeUnsaid(notSent)) return;
    const why = t("watch.notSentTo", { name: notSent.name });
    setWhyHere(why);
    // Over a dialog, the player behind isn't heard.
    if (modalOpen()) sayOver(why);
    else say(why);
  }, [plays, notSent]);
  // Not once it has stopped: nothing plays here, nor while it's tuned again.
  useEffect(() => {
    if (!carded || !whyHere) return;
    setWhyHere(null);
    setSaid((before) => (before.text === whyHere ? { ...before, text: "" } : before));
  }, [carded]);

  // ---- Doing what's asked ----
  const blocked = card !== null || !watching;
  const isBehind = shown.behind >= LIVE_WITHIN_MS;
  // Only announce the latest request. Rapid seeks can supersede a
  // queued command before it reaches the server.
  const lastCommand = useRef(0);
  const feedback = (result: Promise<void>, message?: string) => {
    const turn = ++lastCommand.current;
    void result.then(
      () => {
        if (message && receiver?.active && turn === lastCommand.current) say(message);
      },
      (error: Error) => {
        if (receiver?.active && turn === lastCommand.current) setNotice(error.message);
      },
    );
  };
  const command = (action: Parameters<Receiver["control"]>[0], message?: string) => {
    if (receiver) feedback(receiver.control(action), message);
  };
  /** Moves to `ms` behind live, within the buffer. */
  const goBehind = (ms: number, announce = true) => {
    if (!watching) return;
    const to = Math.max(0, Math.min(ms, heldNow()));
    const from = behindNow();
    // Where it is already (live, or the same place): a raw stream isn't reopened for it.
    const there = Math.abs(to - from) < 500 || (to < LIVE_WITHIN_MS && from < LIVE_WITHIN_MS);
    const message = announce
      ? to < LIVE_WITHIN_MS
        ? t("watch.saidLive")
        : t("watch.saidBehind", { behind: spokenBehind(to) })
      : undefined;
    if (there) {
      if (message) say(message);
      return;
    }
    if (delivery === "hls") {
      const result = stream.current?.seekBehind(to);
      if (result) return feedback(result, message);
    } else {
      behind.current = to;
      if (pausedAt.current !== null) pausedAt.current = performance.now();
      else setReader((n) => n + 1);
    }
    setShown({ behind: to, held: heldNow() });
    if (message) say(message);
  };
  const toLive = () => {
    if (!watching) return;
    // Already live and playing: nothing to do (a raw stream would reopen).
    if (!paused && behindNow() < LIVE_WITHIN_MS) {
      say(t("watch.saidLive"));
      return;
    }
    if (receiver) return command({ action: "live" }, t("watch.saidBackToLive"));
    if (paused) {
      pausedAt.current = null;
      setPaused(false);
      if (delivery === "hls") video.current?.play()?.catch(() => undefined);
    }
    goBehind(0, false);
    say(t("watch.saidBackToLive"));
  };
  const toggle = () => {
    if (!watching || blocked) return;
    if (receiver)
      return paused
        ? command(
            { action: "resume" },
            isBehind
              ? t("watch.saidPlayingBehind", { behind: spokenBehind(shown.behind) })
              : t("watch.saidPlayingLive"),
          )
        : command({ action: "pause" }, t("watch.saidPaused"));
    const element = video.current;
    if (!paused) {
      // A raw stream is let go while paused, its last picture kept: it
      // plays on from where it was, a reader opened again from there.
      if (delivery === "ts" && element && snapshot.current && element.videoWidth > 0) {
        const canvas = snapshot.current;
        canvas.width = element.videoWidth;
        canvas.height = element.videoHeight;
        try {
          canvas.getContext("2d")?.drawImage(element, 0, 0);
        } catch {
          // A picture the browser won't copy: the frame goes dark instead.
        }
      }
      behind.current = behindNow();
      pausedAt.current = performance.now();
      element?.pause();
      setPaused(true);
      say(t("watch.saidPaused"));
    } else {
      behind.current = behindNow();
      pausedAt.current = null;
      setPaused(false);
      if (delivery === "hls") element?.play()?.catch(() => undefined);
      say(
        behind.current >= LIVE_WITHIN_MS
          ? t("watch.saidPlayingBehind", { behind: spokenBehind(behind.current) })
          : t("watch.saidPlayingLive"),
      );
    }
  };
  const goTo = (
    to: { id: string; name: string; number?: string | null; logo?: boolean; group?: string | null } | null | undefined,
  ) => {
    if (!to || stopped) return;
    setPanel(null);
    if (receiver) return command({ action: "channel", channel: to.id });
    props.onSwitch(to.id, { name: to.name, number: to.number, logo: to.logo, group: to.group });
  };
  const channelUp = () => (receiver ? command({ action: "next" }) : goTo(neighbors.data?.up));
  const channelDown = () => (receiver ? command({ action: "previous" }) : goTo(neighbors.data?.down));
  const changeVolume = (by: number) => {
    const level = Math.max(0, Math.min(100, volume.level + by));
    setVolume({ level, muted: false });
    say(level ? t("player:ui.volumeAt", { level }) : t("player:ui.muted"));
  };
  const toggleMute = () => {
    const muted = !(volume.muted || volume.level === 0);
    setVolume({ level: !muted && volume.level === 0 ? 50 : volume.level, muted });
    say(muted ? t("player:ui.muted") : t("player:ui.soundOn"));
  };
  const root = useRef<HTMLElement>(null);
  const fullScreen = useFullScreen();
  const toggleFullScreen = () => {
    if (document.fullscreenElement) void document.exitFullscreen?.()?.catch(() => undefined);
    else if (root.current?.requestFullscreen) void root.current.requestFullscreen().catch(() => undefined);
    else
      (video.current as (HTMLVideoElement & { webkitEnterFullscreen?: () => void }) | null)?.webkitEnterFullscreen?.();
  };

  // ---- Panels: the guide over the picture, and the keys ----
  const [panel, setPanel] = useState<"guide" | "cast" | null>(null);
  // Record's panel, over the controls.
  const [recording, setRecording] = useState(false);
  // A rule dialog or a question opened from it: the controls stay while it's up.
  const [asking, setAsking] = useState(false);
  const [help, setHelp] = useState(false);
  const guideButton = useRef<HTMLButtonElement>(null);
  const playButton = useRef<HTMLButtonElement>(null);
  const castButton = useRef<HTMLButtonElement>(null);
  const closeGuide = () => {
    giveBack([panel === "cast" ? castButton.current : guideButton.current], { preventScroll: true });
    setPanel(null);
  };

  // ---- Casting: a device chosen, here or in the cast menu, takes the channel ----
  const remote = useRemote();
  const [idle, setIdle] = useState(false);
  const { sessions } = useSessions(remote.self, receiver && (!idle || mini) ? true : undefined);
  const group = sessions.find((s) => s.id === receiver?.plan.session);
  const status = useSessionStatus(group);
  const groupName = group ? sessionName(group, remote) : null;
  const devices = receiver ? [] : channelDevices(remote);
  const chosen = remote.group ? remote.groupPick : (remote.chosen?.id ?? null);
  const wasChosen = useRef(chosen);
  const castTo = (target: Target) =>
    props.onCast(target, sessionRef.current, {
      ...(props.opened ?? {}),
      name,
      number: number ?? undefined,
      logo: logo.logo,
      group: view?.group ?? props.opened?.group ?? null,
    });
  useEffect(() => {
    const was = wasChosen.current;
    wasChosen.current = chosen;
    if (chosen === was || !chosen) return;
    const target = playsOn(remote);
    // One that takes no channel leaves it here, and says so.
    if (remote.group) {
      if (card || stopped) return;
      const choice = remote.group;
      void import("../../remote/startGroup")
        .then(({ startGroup }) => startGroup(client, choice, { channel }))
        .then(
          (started) => {
            if (started && !choice.members.includes(remote.self ?? "")) props.onClose();
          },
          (error: Error) => setNotice(error.message),
        );
      return;
    }
    if (receiver) return;
    if (target && !castsChannels(target)) return setSentSince(notSentTo());
    // It moves while it plays here (a card has nothing to move).
    if (target && !card) castTo(target);
  }, [chosen]);

  // Remote transport belongs to the group. Sound is local to this tab.
  const told = useRef<(action: PlayerCommand) => boolean>(() => false);
  told.current = (action) => {
    if (!receiver?.active) return false;
    switch (action.type) {
      case "volume":
        setVolume({
          level: action.level ?? volume.level,
          muted: action.muted ?? (action.level == null && volume.muted),
        });
        return true;
      case "resume":
      case "pause":
      case "stop":
        command({ action: action.type });
        return true;
      case "seek":
        command({ action: "seek", position_ms: action.position_ms });
        return true;
      default:
        return false;
    }
  };
  useEffect(() => {
    if (!receiver) return;
    const done = obey((action) => told.current(action));
    return () => {
      done();
      reportState({ playing: "idle" });
    };
  }, [receiver]);
  useEffect(() => {
    const live = receiver?.plan.live;
    if (live)
      reportState({
        channel: { id: channel, name: live.name, number: live.number },
        title: live.name,
        volume,
        playing: paused ? "paused" : waiting ? "buffering" : "playing",
      });
  }, [receiver, channel, paused, waiting, volume]);

  // ---- The controls hide while it plays ----
  // While its cast button shows: not over a card.
  useDevicesLookedFor(!receiver && !mini && !idle && (!card || card.kind === "starting"));
  const hideTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const canHide = !mini && !paused && !panel && !help && !blocked && !recording && !asking;
  const poke = () => {
    setIdle(false);
    clearTimeout(hideTimer.current);
    if (canHide) hideTimer.current = setTimeout(() => setIdle(true), HIDE_AFTER_MS);
  };
  useEffect(() => {
    poke();
    return () => clearTimeout(hideTimer.current);
  }, [canHide]);

  // ---- Keys, while the player covers the window ----
  const onKey = useRef<(event: KeyboardEvent) => void>(() => {});
  onKey.current = (event) => {
    if (event.defaultPrevented || event.ctrlKey || event.metaKey || event.altKey || modalOpen()) return;
    const target = event.target instanceof Element ? event.target : null;
    if (target?.closest("input, select, textarea")) return;
    if (event.key === "Escape") {
      if (help) setHelp(false);
      else if (recording) setRecording(false);
      else if (panel) closeGuide();
      else if (document.fullscreenElement) return;
      else leave();
      event.preventDefault();
      return;
    }
    if (help) return;
    poke();
    const onButton = !!target?.closest("button, a");
    const map: Record<string, () => void> = {
      " ": toggle,
      k: toggle,
      j: () => goBehind(behindNow() + STEP_MS),
      l: () => isBehind && goBehind(behindNow() - STEP_MS),
      arrowleft: () => goBehind(behindNow() + STEP_MS),
      arrowright: () => isBehind && goBehind(behindNow() - STEP_MS),
      e: toLive,
      g: () => (stopped ? props.onGuide() : panel === "guide" ? closeGuide() : setPanel("guide")),
      r: () => canRecord && !panel && setRecording((open) => !open),
      m: toggleMute,
      f: toggleFullScreen,
      arrowup: () => changeVolume(5),
      arrowdown: () => changeVolume(-5),
      pageup: channelUp,
      pagedown: channelDown,
      channelup: channelUp,
      channeldown: channelDown,
      "?": () => setHelp(true),
    };
    const key = event.key.length === 1 ? event.key.toLowerCase() : event.key.toLowerCase();
    const run = map[key];
    if (!run) return;
    if (onButton && [" ", "arrowleft", "arrowright", "arrowup", "arrowdown"].includes(key)) return;
    if (panel && ["arrowup", "arrowdown"].includes(key)) return;
    // A card has nothing playing: only changing channel, the guide and the keys work.
    if (blocked && !["pageup", "pagedown", "channelup", "channeldown", "g", "?", "f"].includes(key)) return;
    event.preventDefault();
    run();
  };
  useEffect(() => {
    if (mini) return;
    const listener = (event: KeyboardEvent) => onKey.current(event);
    document.addEventListener("keydown", listener);
    return () => document.removeEventListener("keydown", listener);
  }, [mini]);

  // ---- Leaving, and the small player ----
  // A card has nothing playing, so leaving it stops the channel.
  const leave = () => (carded ? props.onClose() : props.onLeave());
  useEffect(() => {
    if (!mini) return;
    setPanel(null);
    setHelp(false);
    setIdle(false);
    if (document.fullscreenElement) void document.exitFullscreen?.()?.catch(() => undefined);
    // Leaving a card: nothing plays, so the channel stops. (A card that
    // arrives in the small player opens the player instead, above.)
    if (carded) props.onClose();
  }, [mini]);
  // Over the window, the focus goes to Play unless a card holds it.
  useEffect(() => {
    if (!mini && !card) playButton.current?.focus({ preventScroll: true });
  }, [mini, card === null]);

  // ---- The system's media controls ----
  const now = nowAndNext(info.data?.programs ?? [], Date.now());
  // Record is there for a profile that records, while a program's on.
  const recorder = useRecorder();
  const canRecord = recorder.records && !!view && !!now.now;
  // A card takes Record's place: its panel isn't left open behind, to come back by itself.
  useEffect(() => {
    if (blocked) setRecording(false);
  }, [blocked]);
  const name = view?.name ?? state?.channel.name ?? props.opened?.name ?? "";
  const number = view?.number ?? state?.channel.number ?? props.opened?.number ?? null;
  const label = channelLabel({ name, number });
  const programTitle = now.now?.title ?? state?.now?.title ?? null;
  // The window's title, while the player covers it: what's on, then the channel.
  usePageTitle([programTitle, name], !mini);
  useEffect(() => {
    const session = globalThis.navigator?.mediaSession;
    if (!session) return;
    try {
      if (typeof MediaMetadata !== "undefined")
        session.metadata = new MediaMetadata({ title: programTitle ?? label, artist: label });
      session.setActionHandler("play", () => pausedRef.current && toggleRef.current());
      session.setActionHandler("pause", () => !pausedRef.current && toggleRef.current());
    } catch {
      // A browser without these.
    }
    return () => {
      try {
        session.setActionHandler("play", null);
        session.setActionHandler("pause", null);
        session.metadata = null;
      } catch {
        // As above.
      }
    };
  }, [programTitle, label]);
  const toggleRef = useRef(toggle);
  toggleRef.current = toggle;

  // ---- Drawn ----
  const logo = { id: channel, name, logo: view?.logo ?? props.opened?.logo ?? false, plate: view?.logo_plate };
  const playLabel = paused ? t("player:ui.play") : t("player:ui.pause");
  const quiet = volume.muted || volume.level === 0;
  const heldShown = Math.max(shown.held, shown.behind, 1);
  const at = Math.max(0, Math.min(1, 1 - shown.behind / heldShown));
  const progress = now.now ? progressAt(now.now, Date.now()) : null;
  // The Stop plan closes this receiver. Closing it locally first
  // would report a failed member while the shared Stop was in flight.
  const stopWatching = () => (receiver ? command({ action: "stop" }) : props.onClose());
  const stopLabel = groupName
    ? t("shell:devices.channel.stop", { channel: name, name: groupName })
    : receiver
      ? t("watch.stopGroup")
      : t(name ? "watch.stopWatching" : "watch.stopWatchingUnnamed", { name });
  const liveness = isBehind ? (
    <>
      <span className="lv-behind">{t("watch.behind", { time: behindWords(shown.behind) })}</span>
      <button
        type="button"
        className="lv-tolive"
        title={t("player:ui.withKey", { what: t("watch.backToLive"), key: "E" })}
        onClick={toLive}
      >
        <PIcon name="toLive" />
        {t("watch.backToLive")}
      </button>
    </>
  ) : (
    <span className="lv-islive">
      <i aria-hidden="true" />
      {t("watch.live")}
    </span>
  );

  let overlay = null;
  if (card?.kind === "busy")
    overlay = (
      <BusyCard
        name={name}
        connections={card.connections}
        onTakeOver={(connection) => setAttempt((a) => ({ n: a.n + 1, takeOver: connection }))}
        onChoose={() => setPanel("guide")}
        onRetry={() => setAttempt((a) => ({ n: a.n + 1, takeOver: null }))}
      />
    );
  else if (card?.kind === "offline")
    overlay = <OfflineCard name={name} onNext={neighbors.data?.up ? channelUp : null} onGuide={props.onGuide} />;
  else if (card?.kind === "ended")
    overlay = (
      <EndedCard
        name={name}
        ended={card.ended}
        onChoose={stopped ? undefined : () => setPanel("guide")}
        onGuide={props.onGuide}
      />
    );
  else if (card?.kind === "failed")
    overlay = (
      <FailedCard
        name={name}
        message={card.message}
        onRetry={() => setAttempt((a) => ({ n: a.n + 1, takeOver: null }))}
        onGuide={props.onGuide}
      />
    );
  else if (card?.kind === "starting" && !mini)
    overlay = (
      <div className="p-overlay" role="status">
        <div className="p-card">
          <svg className="p-card-spinner" viewBox="0 0 48 48" aria-hidden="true">
            <circle cx="24" cy="24" r="20" />
          </svg>
          <h2>{t(label ? "watch.tuning" : "watch.tuningUnnamed", { name: label })}</h2>
        </div>
      </div>
    );
  const showing = overlay && card?.kind !== "starting";
  // A card drawn in the full player (the guide band hides it) stands in for
  // the plate, as the mockup has it: Tuning's heading over the program's
  // title would have the two drawn over each other.
  const covered = !mini && !!overlay && panel !== "guide";

  return (
    <section
      ref={root}
      className={[
        "player",
        "lv-player",
        mini && "mini",
        paused && "is-paused",
        showing && "is-blocked",
        covered && card?.kind === "starting" && "is-tuning",
        idle && !mini && "p-idle",
      ]
        .filter(Boolean)
        .join(" ")}
      role={mini ? undefined : "main"}
      aria-labelledby="lv-p-title"
      onPointerMove={() => !mini && poke()}
    >
      <div
        className="p-frame"
        onClick={() => {
          if (mini) props.onExpand();
          else if (panel) setPanel(null);
          else toggle();
        }}
      >
        {!stopped && <video ref={video} playsInline aria-label={t("player:ui.video")} hidden={!watching || tsPaused} />}
        <canvas ref={snapshot} className="lv-still" hidden={!tsPaused} aria-hidden="true" />
        {!watching && !covered && (
          <span className="p-noframe lv-plate" aria-hidden="true">
            <ChannelLogo {...logo} className="lv-plate-logo" />
            <span>{programTitle ?? name}</span>
          </span>
        )}
      </div>
      {!mini && (
        <>
          <div className="p-scrim" aria-hidden="true" />
          {watching && (waiting || failing) && !paused && !card && (
            <div className="p-spinner" aria-hidden="true">
              <svg viewBox="0 0 48 48">
                <circle cx="24" cy="24" r="20" />
              </svg>
            </div>
          )}
          <div className="p-top">
            <button
              type="button"
              className="p-button"
              aria-label={showing ? t("watch.backToGuide") : t("player:ui.leaveKeeps")}
              title={showing ? t("watch.backToGuide") : t("player:ui.leave")}
              onClick={leave}
            >
              <PIcon name={showing ? "left" : "minimize"} />
            </button>
            <div className="p-titles lv-ptitles">
              <ChannelLogo {...logo} className="lv-ptitle-logo" />
              <div>
                <h1 id="lv-p-title">
                  <span className="lv-program-title" dir="auto">
                    {programTitle ?? name}
                  </span>
                  <RecordingPill channel={view} program={now.now} />
                </h1>
                <p>
                  <NamesLine
                    lead={<RegionTag region={view ? twinRegion(view) : null} className="lv-region lv-pregion" />}
                    text={[
                      groupName,
                      receiver ? status : null,
                      label,
                      now.now ? programLine(now.now) : null,
                      now.now ? timeSpan(now.now.start, now.now.stop) : null,
                    ]
                      .filter(Boolean)
                      .join(" · ")}
                    names={[name, now.now?.subtitle, groupName]}
                  />
                </p>
              </div>
            </div>
            {(devices.length > 0 || panel === "cast") && !showing && (
              <CastButton
                ref={castButton}
                open={panel === "cast"}
                onClick={() => (panel === "cast" ? closeGuide() : setPanel("cast"))}
              />
            )}
            <button
              type="button"
              className="p-button p-help-button"
              aria-label={t("player:help.title")}
              title={t("player:ui.withKey", { what: t("player:help.title"), key: "?" })}
              onClick={() => setHelp(true)}
            >
              <PIcon name="keyboard" />
            </button>
            {!showing && (
              <button
                type="button"
                className="p-button"
                aria-label={stopLabel}
                title={receiver ? stopLabel : t("watch.stopTitle")}
                onClick={stopWatching}
              >
                <PIcon name="close" />
              </button>
            )}
          </div>
          <div className="p-center">
            {/* On a phone the steps sit either side of play, as the films' player has them. */}
            <button
              type="button"
              className="p-button p-skip-step"
              aria-label={t("player:ui.back10")}
              tabIndex={-1}
              onClick={() => goBehind(behindNow() + STEP_MS)}
            >
              <PIcon name="back10" />
            </button>
            <button type="button" className="p-button p-big" aria-label={playLabel} tabIndex={-1} onClick={toggle}>
              <PIcon name={paused ? "play" : "pause"} />
            </button>
            <button
              type="button"
              className="p-button p-skip-step"
              aria-label={t("player:ui.forward10")}
              tabIndex={-1}
              aria-disabled={!isBehind || undefined}
              onClick={() => isBehind && goBehind(behindNow() - STEP_MS)}
            >
              <PIcon name="fwd10" />
            </button>
          </div>
          <div className="p-cornered lv-cornered">
            {whyHere && <p className="p-notice">{whyHere}</p>}
            <div className="p-notice lv-failover" role="status" hidden={!notice && !failing}>
              {failing ? (
                <p>
                  <PIcon name="swap" />
                  <span>
                    <strong>{t("watch.switching")}</strong>{" "}
                    {t(name ? "watch.switchingLine" : "watch.switchingLineUnnamed", { name })}
                  </span>
                </p>
              ) : (
                notice
              )}
            </div>
          </div>
          <div className="p-bottom">
            <div className="lv-seek">
              <span className="lv-buf-label" aria-hidden="true">
                {t("watch.held", { time: behindWords(shown.held) })}
              </span>
              <div
                className="p-bar lv-bar-live"
                role="slider"
                tabIndex={blocked ? -1 : 0}
                aria-label={t("watch.buffer")}
                aria-valuemin={0}
                aria-valuemax={Math.round(heldShown / 1000)}
                aria-valuenow={Math.round((heldShown - shown.behind) / 1000)}
                aria-valuetext={
                  isBehind ? t("watch.saidBehind", { behind: spokenBehind(shown.behind) }) : t("watch.live")
                }
                aria-disabled={blocked || undefined}
                onClick={(event) => {
                  const box = event.currentTarget.getBoundingClientRect();
                  const share = box.width > 0 ? (event.clientX - box.left) / box.width : 1;
                  goBehind((1 - Math.max(0, Math.min(1, share))) * heldShown);
                }}
                onKeyDown={(event) => {
                  if (event.key === "ArrowLeft") goBehind(behindNow() + STEP_MS);
                  else if (event.key === "ArrowRight") goBehind(behindNow() - STEP_MS);
                  else if (event.key === "Home") goBehind(heldNow());
                  else if (event.key === "End") toLive();
                  else return;
                  event.preventDefault();
                  event.stopPropagation();
                }}
              >
                <div className="p-track">
                  <span className="p-buffered" style={{ left: 0, width: "100%" }} />
                  <span className="p-played" style={{ left: 0, width: `${at * 100}%` }} />
                </div>
                <span className="p-thumb" style={{ left: `${at * 100}%` } as CSSProperties} />
              </div>
              <span className="lv-liveness">{liveness}</span>
            </div>
            {now.now && (
              <div className="lv-prog" aria-hidden="true">
                <span>{timeOfDay(now.now.start)}</span>
                <span className="lv-prog-bar">
                  <i style={{ width: `${(progress ?? 0) * 100}%` }} />
                </span>
                <span>{timeOfDay(now.now.stop)}</span>
                {now.next && (
                  <span className="lv-next">
                    <NamesLine text={t("watch.next", { title: now.next.title })} names={[now.next.title]} />
                  </span>
                )}
              </div>
            )}
            <div className="p-controls">
              <div className="p-group">
                <button
                  ref={playButton}
                  type="button"
                  className="p-button p-play"
                  aria-label={playLabel}
                  title={t("player:ui.withKey", { what: playLabel, key: "K" })}
                  onClick={toggle}
                >
                  <PIcon name={paused ? "play" : "pause"} />
                </button>
                <button
                  type="button"
                  className="p-button p-step"
                  aria-label={t("player:ui.back10")}
                  title={t("player:ui.withKey", { what: t("player:ui.back10"), key: "J" })}
                  onClick={() => goBehind(behindNow() + STEP_MS)}
                >
                  <PIcon name="back10" />
                </button>
                <button
                  type="button"
                  className="p-button p-step"
                  aria-label={t("player:ui.forward10")}
                  title={t("player:ui.withKey", { what: t("player:ui.forward10"), key: "L" })}
                  aria-disabled={!isBehind || undefined}
                  onClick={() => isBehind && goBehind(behindNow() - STEP_MS)}
                >
                  <PIcon name="fwd10" />
                </button>
                <span className="lv-sep" aria-hidden="true" />
                <button
                  type="button"
                  className="p-button lv-ch"
                  aria-label={
                    neighbors.data?.up
                      ? t("watch.channelUpTo", { name: channelLabel(neighbors.data.up) })
                      : t("watch.channelUp")
                  }
                  title={t("player:ui.withKey", { what: t("watch.channelUp"), key: t("keys.pageUp") })}
                  aria-disabled={(!receiver && !neighbors.data?.up) || undefined}
                  onClick={channelUp}
                >
                  <PIcon name="chUp" />
                </button>
                <button
                  type="button"
                  className="p-button lv-ch"
                  aria-label={
                    neighbors.data?.down
                      ? t("watch.channelDownTo", { name: channelLabel(neighbors.data.down) })
                      : t("watch.channelDown")
                  }
                  title={t("player:ui.withKey", { what: t("watch.channelDown"), key: t("keys.pageDown") })}
                  aria-disabled={(!receiver && !neighbors.data?.down) || undefined}
                  onClick={channelDown}
                >
                  <PIcon name="chDown" />
                </button>
                <div className="p-volume">
                  <button
                    type="button"
                    className="p-button"
                    aria-label={quiet ? t("player:ui.unmute") : t("player:ui.mute")}
                    title={t("player:ui.withKey", {
                      what: quiet ? t("player:ui.unmute") : t("player:ui.mute"),
                      key: "M",
                    })}
                    onClick={toggleMute}
                  >
                    <PIcon name={quiet ? "muted" : "volume"} />
                  </button>
                  <input
                    type="range"
                    min={0}
                    max={100}
                    step={5}
                    value={quiet ? 0 : volume.level}
                    aria-label={t("player:ui.volume")}
                    aria-valuetext={quiet ? t("player:ui.muted") : t("player:ui.percent", { level: volume.level })}
                    onChange={(event) => {
                      const level = Number(event.target.value);
                      setVolume({ level, muted: level === 0 });
                    }}
                  />
                </div>
              </div>
              <div className="p-group">
                <PlayerRecord
                  channel={view}
                  program={now.now}
                  open={recording && !blocked}
                  onOpen={setRecording}
                  onAsking={setAsking}
                />
                <button
                  ref={guideButton}
                  type="button"
                  className="p-button"
                  aria-label={t("watch.guide")}
                  title={t("player:ui.withKey", { what: t("watch.guide"), key: "G" })}
                  aria-expanded={panel === "guide"}
                  aria-controls="lv-pguide"
                  onClick={() => (panel ? closeGuide() : setPanel("guide"))}
                >
                  <PIcon name="guide" />
                </button>
                <button
                  type="button"
                  className="p-button"
                  aria-label={fullScreen ? t("player:ui.exitFullScreen") : t("player:ui.fullScreen")}
                  title={t("player:ui.withKey", {
                    what: fullScreen ? t("player:ui.exitFullScreen") : t("player:ui.fullScreen"),
                    key: "F",
                  })}
                  onClick={toggleFullScreen}
                >
                  <PIcon name={fullScreen ? "unfull" : "full"} />
                </button>
              </div>
            </div>
          </div>
          {panel !== "guide" && overlay}
          {panel === "guide" && (
            <GuideBand
              channel={channel}
              group={view?.group ?? props.opened?.group ?? null}
              onWatch={goTo}
              onClose={() => (card ? setPanel(null) : closeGuide())}
              onWholeGuide={props.onGuide}
            />
          )}
          {panel === "cast" && !showing && (
            <ChannelCastPanel
              name={name}
              devices={devices}
              on={null}
              behindMs={shown.behind}
              onChoose={(target) => {
                if (target === null) {
                  // This browser, chosen here, is where Play goes from now on.
                  chooseTarget(null);
                  closeGuide();
                }
                // The device Play goes to already: the channel moves there now.
                else if (chosen === target.id) castTo(target);
                // The choice moves the channel there, as the cast menu's does (above).
                else chooseTarget(target);
              }}
              onClose={closeGuide}
            />
          )}
          {help && <LiveHelp onClose={() => setHelp(false)} />}
        </>
      )}
      {mini && (
        <div className="p-mini-bar lv-mini-bar">
          <button type="button" className="p-mini-open" onClick={props.onExpand}>
            <span className="sr-only">{t("player:ui.openThe")} </span>
            <strong dir="auto">
              {groupName ? (
                <NamesLine
                  text={[groupName, programTitle].filter(Boolean).join(" · ")}
                  names={[groupName, programTitle]}
                />
              ) : (
                (programTitle ?? name)
              )}
            </strong>
            <small>
              <span className="lv-mini-ch">
                <NamesLine text={label} names={[name]} />
              </span>
              <span aria-hidden="true">·</span>
              <span className="lv-mini-state">
                {carded ? (
                  <span className="lv-mini-not">
                    <PIcon name="alert" />
                    <span>{t("watch.notPlaying")}</span>
                  </span>
                ) : !watching ? (
                  <span className="lv-behind">{t("watch.starting")}</span>
                ) : isBehind ? (
                  <span className="lv-behind">{t("watch.behind", { time: behindWords(shown.behind) })}</span>
                ) : (
                  <span className="lv-islive">
                    <i aria-hidden="true" />
                    {t("watch.live")}
                  </span>
                )}
              </span>
            </small>
            {receiver && notice ? (
              <small role="status" className="p-mini-said">
                {notice}
              </small>
            ) : (
              whyHere && <small className="p-mini-said">{whyHere}</small>
            )}
          </button>
          {watching && isBehind && (
            <button
              type="button"
              className="p-button lv-mini-tolive"
              aria-label={t("watch.backToLive")}
              title={t("watch.backToLive")}
              onClick={toLive}
            >
              <PIcon name="toLive" />
              <span aria-hidden="true">{t("watch.live")}</span>
            </button>
          )}
          <button
            type="button"
            className="p-button"
            aria-label={playLabel}
            onClick={toggle}
            aria-disabled={!watching || undefined}
          >
            <PIcon name={paused ? "play" : "pause"} />
          </button>
          <button
            type="button"
            className="p-button p-mini-expand"
            aria-label={t("player:ui.open")}
            title={t("player:ui.open")}
            onClick={props.onExpand}
          >
            <PIcon name="expand" />
          </button>
          <button
            type="button"
            className="p-button"
            aria-label={stopLabel}
            title={receiver ? stopLabel : t("watch.stopTitle")}
            onClick={stopWatching}
          >
            <PIcon name="close" />
          </button>
          {!carded && progress !== null && (
            <span className="p-mini-progress" aria-hidden="true">
              <span style={{ width: `${progress * 100}%` }} />
            </span>
          )}
        </div>
      )}
      <p className="sr-only" aria-live="polite">
        <span key={said.n}>{said.text}</span>
      </p>
    </section>
  );
}
