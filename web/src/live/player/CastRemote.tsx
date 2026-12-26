// The live player as a device's remote (DESIGN.md#live-tv, "Casting a
// channel"): the channel plays on a Google Cast or AirPlay device, as a
// viewer of this profile's, and nothing plays here. The middle says where
// it plays; where the pause buffer's bar was, one line says the device has
// no pause or rewind, with Watch here.
// Channel up and down are the server's (round at the ends), Stop frees
// the connection, the guide's channels play on the device, and Google
// Cast devices take their volume from here. A card says why nothing
// plays: no connection free for the device (Take over casts at once),
// the channel off air, or a cast that stopped, and why.
import { useQuery } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { savesData } from "../../ahead";
import { PIcon } from "../../player/icons";
import type { WatchOpened } from "../../player/store";
import { currentRemote, useRemote, type Target } from "../../remote/socket";
import {
  CAST_STOPPED_EVENT,
  kindName,
  nothingToStop,
  useCastStopsWhileAlone,
  castChannel,
  giveUpCast,
  DROPPED_WITHIN_MS,
  mayHaveDropped,
  channelDevices,
  hasVolume,
  stepChannel,
  stopOn,
  volumeOn,
  type Cast,
  type CastChannel,
  type CastStopped,
} from "../cast";
import { ChannelLogo } from "../logo";
import { ProgramPicture } from "../picture";
import { PlayerRecord, RecordingPill, useRecorder } from "../recordings/PlayerRecord";
import { channelLabel, end as endSession, stop as stopSession, type Busy } from "../watch";
import { BusyCard, Card, EndedCard, FailedCard, OfflineCard } from "./cards";
import { CastButton, PairingCard } from "../../player/CastPanel";
import { sayOver } from "../../player/unpressed";
import { ChannelCastPanel } from "./CastPanel";
import {
  castSessionQuery,
  channelQuery,
  minutesLeft,
  useSteps,
  nowAndNext,
  programLine,
  progressAt,
  timeSpan,
} from "./data";
import { GuideBand } from "./GuideBand";
import { Failure } from "../../api";
import { NamesLine, usePageTitle } from "../../ui";
import { newUuid } from "../../profile";
import { giveBack, modalOpen } from "../../ui/modal";
import { LiveHelp } from "./LiveHelp";
import { useNotice } from "./notice";
import { timeOfDay } from "../../format";
import "../../player/player.css";
import "./livePlayer.css";

/** How long the remote waits for the device list before it casts anyway, on a page just loaded. */
const LIST_WITHIN_MS = 5000;
/** How long a device gone quiet waits for a stop's reason before the remote closes. */
const REASON_WITHIN_MS = 2000;
/** The volume sent at most this often while the slider moves. */
const VOLUME_EVERY_MS = 200;

/** The pixels across of the program's picture: a card's, as it's drawn blurred. */
const PICTURE_WIDTH = 480;

/** The remote's controls never hide, so a question from Record needs nothing of it. */
const ignore = () => {};

/** Why Stop didn't stop the device, for the remote of the channel it changed to all the same. */
let untold: string | null = null;
/** The channel a device changed to, still to be read out: the remote of the one before goes, its words with it. */
let changedTo: { channel: string; said: string } | null = null;

/** A channel up or down: from the one the device plays, or from one it couldn't play (`from`), whatever plays there. */
interface Step {
  direction: "next" | "previous";
  from: string | null;
  /** Pressed while the device plays its own channel, so on no card. */
  playing?: boolean;
  /** The channel it comes to, where it's known. */
  to: { id: string; name: string; number?: string | null } | null;
}

/** What the remote shows. */
type Phase =
  | { kind: "listing" }
  /** `name` null: another channel, not known by name. */
  | { kind: "starting"; name: string | null }
  | { kind: "playing" }
  | { kind: "busy"; connections: Busy[]; channel: CastChannel | null; step: Step | null }
  /** `stopped`: what the device played had to stop to make way for it. */
  | { kind: "offline"; channel: CastChannel; stopped: boolean }
  | { kind: "pairing"; step: Step | null }
  /** `step`, what failed; null: the remote's own channel. */
  | { kind: "failed"; message: string; step: Step | null }
  | { kind: "stopped"; stopped: CastStopped };

export default function CastRemote(props: {
  channel: string;
  opened: WatchOpened | null;
  /** The device, by its id as a target of the cast menu. */
  on: string;
  mini: boolean;
  /** Leaves the remote: the device plays on. */
  onLeave: () => void;
  /** Closes the remote, the device stopped or gone. */
  onClose: () => void;
  onExpand: () => void;
  /** A card arrived in the small remote: opens it, though nobody pressed. False over changes not saved, where it waits. */
  onCard: () => boolean;
  /** Another channel now plays on the device (`started`), or should (a channel chosen in the guide). */
  onSwitch: (channel: string, opened: WatchOpened) => void;
  /** Another device, from the panel: the channel moves there from those it plays or starts on (`from`). */
  onMove: (target: Target, from: string[]) => void;
  /** The channel has moved here: the server stopped it on the others. */
  onMoved: () => void;
  /** Watch here: the device stopped, the channel plays in this browser. */
  onHere: () => void;
  onGuide: () => void;
}) {
  const { t } = useTranslation(["live", "player", "common"]);
  const { channel, on, mini } = props;
  const remote = useRemote();
  const target = remote.targets.find((d) => d.id === on) ?? null;
  // Its name and kind, kept once seen: a device that drops off the list is still named on its card.
  // One not listed yet has the name it was chosen by, where Play goes or as this opened, or the server's as it asks
  // for its PIN.
  const chosen = (remote.chosen?.id === on ? remote.chosen.name : props.opened?.device) ?? "";
  const known = useRef<{ name: string; kind: string; volume: boolean; reading: Target["state"]["volume"] }>({
    name: chosen,
    kind: "",
    volume: false,
    reading: null,
  });
  if (target)
    known.current = {
      name: target.name,
      kind: kindName(target),
      volume: hasVolume(target),
      reading: target.state.volume,
    };
  const device = known.current.name;

  /** The live session it plays as on the device, where an answer or the devices' list said it: kept without them. */
  const session = useRef(props.opened?.started ? props.opened.session : undefined);
  const listedSession = target?.state.channel?.id === channel ? target.state.channel.session : null;
  useEffect(() => {
    if (listedSession) session.current = listedSession;
  }, [listedSession]);
  const [phase, setPhase] = useState<Phase>(props.opened?.started ? { kind: "playing" } : { kind: "listing" });
  const phaseRef = useRef(phase);
  phaseRef.current = phase;
  // The channel's guide row is read by its id. Its name and number for the label until then: as the device,
  // a cast's answer or its stop said them, kept once heard: an idle device no longer says them.
  const heard = useRef<{ channel: string; name: string; number?: string | null } | null>(null);
  const spoken = [
    target?.state.channel,
    phase.kind === "busy" ? phase.channel : null,
    phase.kind === "stopped" ? phase.stopped.channel : null,
  ].find((c) => c?.id === channel);
  if (spoken) heard.current = { channel, name: spoken.name, number: spoken.number };
  const told = heard.current?.channel === channel ? heard.current : null;
  const info = useQuery({
    ...channelQuery(channel),
    retry: false,
  });
  const view = info.data?.channel;
  /** The channel off air a card is about: channel up and down go on from it, not back onto it. */
  const offAir =
    phase.kind === "offline"
      ? phase.channel
      : phase.kind === "stopped" && phase.stopped.reason === "off_air"
        ? phase.stopped.channel
        : null;
  /** The channel any card is about: channel up and down go on from that one, whatever the device plays. */
  const tried =
    offAir ?? (phase.kind === "busy" ? phase.channel : phase.kind === "failed" ? (phase.step?.to ?? null) : null);
  const steps = useSteps(
    tried?.id ?? channel,
    tried ? (tried.number ?? null) : (view?.number ?? props.opened?.number ?? null),
  );
  const name = view?.name ?? props.opened?.name ?? told?.name ?? "";
  const number = view?.number ?? props.opened?.number ?? told?.number ?? null;
  const label = channelLabel({ name, number });
  /** What a card's channel is called: one the device was asked for, which may play on what it was, or this one. "" where it isn't known. */
  const stepped = (phase.kind === "pairing" || phase.kind === "failed") && phase.step;
  const cardOf = stepped ? (stepped.to?.name ?? "") : (tried?.name ?? name);

  // Asked again: Take over, Try again, Play again.
  const [attempt, setAttempt] = useState<{ n: number; takeOver: string | null }>({ n: 0, takeOver: null });

  // ---- Said aloud ----
  const [said, setSaid] = useState({ text: "", n: 0 });
  const sayHere = (text: string) => setSaid((before) => ({ text, n: before.n + 1 }));
  /** Over a dialog, the remote behind isn't heard. */
  const say = (text: string) => (modalOpen() ? sayOver(text) : sayHere(text));

  // ---- Stopping the device ----
  // The remote may have been left or opened by the time a cast or Stop is answered.
  const latest = useRef(props);
  latest.current = props;
  /** A Stop is asked for, not answered yet. */
  const stopping = useRef(false);
  /** The device was stopped: this remote closes, whatever its cast then answers. */
  const stopped = useRef(false);
  /** What the last cast or change of channel asked for is called, to give it up alone. */
  const cast = useRef<string | null>(null);
  /** What a cast answered while its Stop was asked for: shown if it didn't stop it. */
  const unshown = useRef<{ answer: Cast; show: () => void } | null>(null);
  /** Shows what the cast or change of channel called `asked` answered, but one its Stop gave up. */
  const heardCast = (asked: string, answer: Cast, show: () => void) => {
    // A later one took its place, whose answer says how it went.
    if (stopped.current || asked !== cast.current) return;
    if (stopping.current) unshown.current = { answer, show };
    else show();
  };

  /** The devices the channel moves here from, until it plays here: it may play on at each. */
  // A page kept from an older version has one device there, not a list.
  const leaving = useRef([props.opened?.moveFrom ?? []].flat().filter((from) => from !== on));
  /**
   * Whether the server lists `device` as playing something else than a
   * channel of this profile's (`ours`), which Stop leaves alone. One may be
   * starting there all the same: the server gives that up with the move.
   */
  const playsOther = (device: string, ours: (id: string) => boolean = () => true) => {
    const there = currentRemote().targets.find((d) => d.id === device)?.state;
    return !!there && there.playing !== "idle" && !(there.channel && ours(there.channel.id));
  };
  /** Whether the remote's channel plays on its device, as the menu lists it. */
  const playsHere = () => {
    const there = currentRemote().targets.find((d) => d.id === on)?.state;
    return there?.channel?.id === channel && there.playing !== "idle";
  };
  /** Stops the channel on the devices it moves here from. Fails, saying why, while it may play on at one. */
  const stopLeaving = async () => {
    for (const from of leaving.current) {
      if (!playsOther(from))
        await stopOn(from).catch((failed: Error) => {
          if (!nothingToStop(failed)) throw failed;
        });
      leaving.current = leaving.current.filter((left) => left !== from);
    }
  };

  /** The device asks for its PIN, for the remote's channel or a `step` from it. */
  const askPin = (named: string, step: Step | null) => {
    if (!known.current.name) known.current = { ...known.current, name: named };
    setPhase({ kind: "pairing", step });
  };

  // ---- The cast: asked for once the device list is known, unless the device plays it already ----
  const listed = remote.online && remote.targets.length > 0;
  const [waited, setWaited] = useState(false);
  useEffect(() => {
    const gone = setTimeout(() => setWaited(true), LIST_WITHIN_MS);
    return () => clearTimeout(gone);
  }, []);
  const ready = listed || waited;
  /** Watch here, pressed before then, goes on. */
  const onReady = useRef<(() => void) | null>(null);
  // It then stayed all the same: the remote does as it would have.
  const [stayed, setStayed] = useState(false);
  useEffect(() => {
    if (!ready) return;
    // Watch here, pressed before then: nothing is cast unless it stays.
    if (stopping.current && phaseRef.current.kind === "listing") {
      onReady.current?.();
      onReady.current = null;
      return;
    }
    if (attempt.n === 0 && phaseRef.current.kind === "playing") return;
    // Moving, the server says whether it plays there still: its answer comes in one step with the other devices' stop.
    if (attempt.n === 0 && playsHere() && !leaving.current.length) {
      setPhase({ kind: "playing" });
      if (props.opened?.replaces) void stopSession(props.opened.replaces, true);
      return;
    }
    let cancelled = false;
    // Watch here has just said why it stays, which is heard first.
    const whySaid = stayed && phaseRef.current.kind === "listing";
    setPhase({ kind: "starting", name: label });
    const replaces = attempt.n === 0 ? (props.opened?.replaces ?? null) : null;
    const moving = attempt.n === 0 && !!(replaces || leaving.current.length);
    if (!whySaid)
      say(
        moving
          ? t("cast.said.moving", { name: name || label, device })
          : t("cast.said.starting", { name: name || label, device }),
      );
    const show = (answer: Cast) => {
      if (cancelled) return;
      switch (answer.kind) {
        case "playing":
          session.current = answer.session;
          setPhase({ kind: "playing" });
          say(t("cast.said.playing", { name: answer.channel.name, device }));
          if (leaving.current.length) latest.current.onMoved();
          leaving.current = [];
          return;
        case "busy":
          setPhase({ kind: "busy", connections: answer.connections, channel: answer.channel, step: null });
          return;
        case "offline":
          setPhase({ kind: "offline", channel: answer.channel, stopped: answer.stopped });
          return;
        case "pairing":
          askPin(answer.device, null);
          return;
        case "stopped":
          latest.current.onClose();
          return;
        case "failed":
          setPhase({ kind: "failed", message: answer.message, step: null });
          return;
      }
    };
    const id = (cast.current = newUuid());
    void castChannel(on, channel, { id, takeOver: attempt.takeOver, replaces, movesFrom: leaving.current }).then(
      (answer) => {
        // Handed over for the cast to end, which it hasn't: also once the remote has closed.
        if (answer.kind !== "playing" && replaces) void stopSession(replaces, true);
        heardCast(id, answer, () => show(answer));
      },
    );
    return () => {
      cancelled = true;
    };
  }, [ready, attempt, stayed]);

  /** The device dropped its channel for that one, which didn't start: kept for the answer. */
  const dropped = useRef<CastStopped | null>(null);
  // ---- Stopped from elsewhere, or moved on: the cast's event says why; the device's state says where ----
  useEffect(() => {
    const stopped = (event: Event) => {
      const detail = (event as CustomEvent<CastStopped>).detail;
      if (detail?.device !== on) return;
      if (!["playing", "starting", "pairing"].includes(phaseRef.current.kind)) return;
      // The channel this one takes the place of: its own answer says how it went.
      if (detail.channel.id !== channel) return;
      // So does the answer of a change of channel under way, or the change its PIN is asked for.
      if (phaseRef.current.kind !== "playing" && detail.reason === "change_failed") {
        dropped.current = detail;
        return;
      }
      setPhase({ kind: "stopped", stopped: detail });
    };
    globalThis.addEventListener(CAST_STOPPED_EVENT, stopped);
    return () => globalThis.removeEventListener(CAST_STOPPED_EVENT, stopped);
  }, [on, channel]);
  // Over the window the shell's event stream is gone: the remote hears its stop itself.
  useCastStopsWhileAlone(!mini);
  const plays = target?.state.channel ?? null;
  // Without the devices' list (its connection never came, or was lost), no device missing from it has stopped:
  // the session itself says whether it still plays.
  const alone = useQuery({
    ...castSessionQuery(session.current ?? ""),
    enabled: phase.kind === "playing" && !remote.listed && !!session.current,
    retry: false,
  });
  // Ended, or the profile no longer watches Live TV (403), which ends it too.
  const over = alone.error instanceof Failure && [403, 404, 410].includes(alone.error.status);
  const idle = remote.listed ? !target || target.state.playing === "idle" || !plays : over;
  useEffect(() => {
    if (phase.kind !== "playing") return;
    // Another channel there (channel up from the cast menu): the remote follows it.
    if (plays && plays.id !== channel && !idle) {
      props.onSwitch(plays.id, { name: plays.name, number: plays.number, started: true, device });
      return;
    }
    if (!idle) return;
    // Stopped on purpose elsewhere (the cast menu's Stop, another remote), which the server
    // gives no reason for: the remote goes, unless a reason comes after all.
    const gone = setTimeout(() => {
      if (phaseRef.current.kind === "playing") latest.current.onClose();
    }, REASON_WITHIN_MS);
    return () => clearTimeout(gone);
  }, [phase.kind, plays?.id, idle]);

  // A card arriving in the small remote opens it, so the card says why; or
  // waits, a sign in the bar, until it's opened.
  const carded = phase.kind !== "playing" && phase.kind !== "starting" && phase.kind !== "listing";
  useEffect(() => {
    if (mini && carded && !props.onCard())
      sayOver(t(cardOf ? "cast.said.notOn" : "cast.said.notOnUnnamed", { name: cardOf, device }));
  }, [phase.kind]);

  // ---- Doing what's asked ----
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => void (mounted.current = false);
  }, []);
  const [panel, setPanel] = useState<"guide" | "cast" | null>(null);
  const [recording, setRecording] = useState(false);
  const [help, setHelp] = useState(false);
  const castButton = useRef<HTMLButtonElement>(null);
  const guideButton = useRef<HTMLButtonElement>(null);
  // A card takes an open menu's place: it isn't left open behind, to come back by itself.
  useEffect(() => {
    if (!carded) return;
    setPanel((open) => (open === "cast" ? null : open));
    setRecording(false);
  }, [carded]);
  /** A refused change of channel, said once the device is known to play its channel on. */
  const refusal = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(refusal.current), []);
  const takeStep = (taking: Step, takeOver: string | null = null) => {
    const { direction, from, to } = taking;
    setPanel(null);
    clearTimeout(refusal.current);
    setPhase({ kind: "starting", name: to ? channelLabel(to) : null });
    // Pressed on a card, which had the focus and has gone.
    const onCard = !!from && !taking.playing;
    /** It, tried again from a card. */
    const again: Step = { direction, from, to };
    if (onCard)
      say(
        to ? t("cast.said.starting", { name: channelLabel(to), device }) : t("cast.said.startingUnnamed", { device }),
      );
    dropped.current = null;
    const show = (answer: Cast) => {
      // The remote closed meanwhile: the device's channel is the cast menu's to say.
      if (!mounted.current) return;
      // Its own channel stopped meanwhile for a reason of its own, which its card says.
      if (phaseRef.current.kind === "stopped" && answer.kind !== "playing" && answer.kind !== "stopped") return;
      switch (answer.kind) {
        case "playing": {
          const plays = t("cast.said.playing", { name: answer.channel.name, device });
          // The only channel it sees, or round to it past those refused: it plays on, the same.
          if (answer.channel.id === channel) {
            say(plays);
            steps.refused(direction, null);
            session.current = answer.session;
            setPhase({ kind: "playing" });
          } else {
            changedTo = { channel: answer.channel.id, said: plays };
            latest.current.onSwitch(answer.channel.id, {
              name: answer.channel.name,
              number: answer.channel.number,
              started: true,
              device,
              session: answer.session,
            });
          }
          return;
        }
        case "busy":
          setPhase({ kind: "busy", connections: answer.connections, channel: answer.channel, step: again });
          return;
        case "offline":
          setPhase({ kind: "offline", channel: answer.channel, stopped: answer.stopped });
          return;
        case "pairing":
          askPin(answer.device, again);
          return;
        case "stopped":
          latest.current.onClose();
          return;
        case "failed": {
          const why = answer.message;
          const tried = answer.channel ?? to;
          // One reason: that its channel stopped for this one says it all. A stop for one tried before is late news.
          const other = tried && dropped.current?.changed_to && dropped.current.changed_to !== tried.name;
          if (dropped.current && !other) setPhase({ kind: "stopped", stopped: dropped.current });
          // Pressed on a card, a card says how it went, to go on from.
          else if (onCard) setPhase({ kind: "failed", message: why, step: { ...again, to: tried } });
          else {
            setPhase({ kind: "playing" });
            if (answer.channel) steps.refused(direction, answer.channel);
            // It stays on its channel; or, where the change reached it, it may have just dropped that one, which its
            // stop is about to say.
            if (!mayHaveDropped(answer)) tellWhy(why);
            else
              refusal.current = setTimeout(() => {
                if (phaseRef.current.kind === "playing") tellWhy(why);
              }, DROPPED_WITHIN_MS);
          }
        }
      }
    };
    const id = (cast.current = newUuid());
    void stepChannel(on, direction, { id, from, takeOver }).then((answer) => heardCast(id, answer, () => show(answer)));
  };
  const step = (direction: "next" | "previous") => {
    if (!["playing", "busy", "failed"].includes(phase.kind) && !offAir) return;
    // From the channel on the card, or where which it was isn't known, the one its step went from.
    const before = phase.kind === "busy" || phase.kind === "failed" ? phase.step?.from : null;
    // Playing, past one the device refused.
    const plays = phase.kind === "playing" || playsHere();
    const from = tried?.id ?? (plays ? steps.from(direction) : (before ?? channel));
    // Those either side are of the remote's channel, or of the one on its card.
    const known = plays || from === (tried?.id ?? channel);
    const playing = plays && !tried;
    takeStep({ direction, from, playing, to: (known && (direction === "next" ? steps.up : steps.down)) || null });
  };
  const playChannel = (
    to: { id: string; name: string; number?: string | null; logo?: boolean; group?: string | null } | null | undefined,
  ) => {
    if (!to) return;
    setPanel(null);
    if (to.id === channel && phase.kind === "playing") return;
    // Chosen as this one moves: it stops where that moved from.
    const moveFrom = leaving.current.length ? { moveFrom: leaving.current } : {};
    props.onSwitch(to.id, { name: to.name, number: to.number, logo: to.logo, group: to.group, device, ...moveFrom });
  };
  // With no connection to send Stop over, its live session is ended: the device has nothing more to play. Not while
  // it starts a channel, which has no session yet.
  const stopDevice = async () => {
    // What starts goes by its name, as a Stop heard before it would stop whatever plays there till then. The channel
    // it was changing from stops too.
    if (phase.kind === "starting" && cast.current) {
      await giveUpCast(cast.current);
      const there = currentRemote().targets.find((d) => d.id === on)?.state;
      if (remote.online ? !there?.channel?.session || there.playing === "idle" : !session.current) return;
    }
    await (remote.online || !session.current ? stopOn(on) : endSession(session.current, true));
  };
  // Why the device wasn't stopped: the remote stays, as it may play on.
  const [notice, setNotice] = useNotice();
  // The same, in the small remote's bar until it's opened, which says it there.
  const [waits, setWaits] = useState<string | null>(null);
  useEffect(() => {
    if (mini || !waits) return;
    setNotice(waits);
    setWaits(null);
  }, [mini]);
  // Older news than a card.
  useEffect(() => {
    if (carded) setWaits(null);
  }, [carded]);
  /**
   * Why the device wasn't stopped, or didn't change channel, seen and heard. As a card does, it opens the small
   * remote to be seen, or over changes not saved waits.
   */
  const tellWhy = (why: string) => {
    // A refusal still to be said is older news.
    clearTimeout(refusal.current);
    const { mini, onCard } = latest.current;
    if (mini && !onCard()) {
      setWaits(why);
      sayOver(why);
      return;
    }
    // Opened by now, over a dialog that goes with its page.
    if (mini) sayHere(why);
    else say(why);
    setNotice(why);
  };
  useEffect(() => {
    if (untold) tellWhy(untold);
    // Over what's open by now: a dialog of the remote's before may have gone with it.
    else if (changedTo?.channel === channel) sayOver(changedTo.said);
    untold = null;
    changedTo = null;
  }, []);
  /** This browser's own session, handed over for the cast to end, which isn't made. */
  const endReplaced = () => {
    if (props.opened?.replaces) void stopSession(props.opened.replaces, true);
  };
  /**
   * Stops the device, and those the channel moves here from, then does
   * `next`. While one may play on, the remote stays instead and says why.
   * Pressed before the devices are listed, it waits for them: what plays
   * there may be something else, which it doesn't stop.
   */
  const stopThen = async (next: () => void) => {
    if (stopping.current) return;
    // What it cast has stopped.
    if (phase.kind === "stopped") return next();
    const uncast = phase.kind === "listing";
    stopping.current = true;
    setNotice(null);
    setWaits(null);
    if (uncast) await new Promise<void>((resolve) => (onReady.current = resolve));
    // Those it leaves first: the remote is this device's, should one of them play on.
    const failed = await stopLeaving()
      .then(() => (uncast && playsOther(on, (id) => id === channel) ? undefined : stopDevice()))
      .then(
        () => null,
        (error: Error) => error,
      );
    stopping.current = false;
    const waiting = unshown.current;
    unshown.current = null;
    if (!failed || (!leaving.current.length && (nothingToStop(failed) || waiting?.answer.kind === "stopped"))) {
      stopped.current = true;
      if (uncast) endReplaced();
      if (mounted.current) next();
      return;
    }
    if (!mounted.current) return;
    if (waiting?.answer.kind === "playing" && waiting.answer.channel.id !== channel) {
      // The device changed channel all the same: that one's remote says it.
      untold = failed.message;
      waiting.show();
      return;
    }
    waiting?.show();
    if (uncast) setStayed(true);
    tellWhy(failed.message);
    // The panel that asked is over what's said: it closes, as once a device is chosen there.
    if (document.activeElement?.closest(".p-castpanel")) giveBack([castButton.current], { preventScroll: true });
    setPanel((open) => (open === "cast" ? null : open));
  };
  const closeNow = () => {
    const { mini, onClose } = latest.current;
    const at = document.activeElement;
    const refocus = mini && (at === document.body || at?.closest(".lv-player"));
    onClose();
    if (refocus) document.querySelector<HTMLElement>("main")?.focus({ preventScroll: true });
  };
  const closeStopped = () => {
    // Not here: this remote goes before it's heard.
    sayOver(t("cast.said.stopped", { name, device }));
    closeNow();
  };
  const stopHere = () => {
    if (phase.kind !== "listing" || leaving.current.length) return void stopThen(closeStopped);
    // Nothing is cast yet, and closed, nothing will be.
    void stopDevice().catch(() => undefined);
    endReplaced();
    closeStopped();
  };
  // Never both: it plays here once the device has stopped.
  const watchHere = () => void stopThen(() => latest.current.onHere());
  const whyNot = () => say(t("cast.said.noPause", { device }));

  // ---- Volume, Google Cast's own ----
  const volume = known.current.reading ?? null;
  const [level, setLevel] = useState<number | null>(null);
  const sentAt = useRef(0);
  const pending = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const shownLevel = level ?? volume?.level ?? 0;
  const muted = volume?.muted ?? false;
  const sendLevel = (to: number) => {
    setLevel(to);
    clearTimeout(pending.current);
    const send = () => {
      sentAt.current = performance.now();
      // Not heard: back to what the device last said.
      void volumeOn(on, { level: to, muted: false }).catch(() => setLevel(null));
    };
    const wait = VOLUME_EVERY_MS - (performance.now() - sentAt.current);
    if (wait <= 0) send();
    else pending.current = setTimeout(send, wait);
  };
  useEffect(() => () => clearTimeout(pending.current), []);
  // The device's own reading wins once it answers, or is listed again.
  useEffect(() => setLevel(null), [volume?.level, remote.listed]);
  const toggleMute = () => {
    if (!known.current.volume) {
      say(t("cast.said.noVolume", { device }));
      return;
    }
    void volumeOn(on, { muted: !muted }).then(
      () => say(muted ? t("cast.said.soundOn", { device }) : t("cast.said.muted", { device })),
      () => undefined,
    );
  };

  // ---- Keys, while the remote covers the window ----
  const recorder = useRecorder();
  const now = nowAndNext(info.data?.programs ?? [], Date.now());
  const canRecord = recorder.records && !!view && !!now.now;
  const showing = carded && panel !== "guide";
  const onKey = useRef<(event: KeyboardEvent) => void>(() => {});
  onKey.current = (event) => {
    if (event.defaultPrevented || event.ctrlKey || event.metaKey || event.altKey || modalOpen()) return;
    const el = event.target instanceof Element ? event.target : null;
    if (el?.closest("input, select, textarea")) return;
    if (event.key === "Escape") {
      if (help) setHelp(false);
      else if (recording) setRecording(false);
      else if (panel) closePanel();
      else leave();
      event.preventDefault();
      return;
    }
    if (help) return;
    const key = event.key.toLowerCase();
    const map: Record<string, () => void> = {
      pageup: () => step("next"),
      pagedown: () => step("previous"),
      channelup: () => step("next"),
      channeldown: () => step("previous"),
      g: () => (panel === "guide" ? closePanel() : setPanel("guide")),
      r: () => canRecord && !panel && setRecording((open) => !open),
      m: toggleMute,
      "?": () => setHelp(true),
      " ": whyNot,
      k: whyNot,
      j: whyNot,
      l: whyNot,
      e: whyNot,
      arrowleft: whyNot,
      arrowright: whyNot,
    };
    const run = map[key];
    if (!run) return;
    if (el?.closest("button, a") && [" ", "arrowleft", "arrowright"].includes(key)) return;
    if (showing && !["pageup", "pagedown", "channelup", "channeldown", "g", "?"].includes(key)) return;
    event.preventDefault();
    run();
  };
  useEffect(() => {
    if (mini) return;
    const listener = (event: KeyboardEvent) => onKey.current(event);
    document.addEventListener("keydown", listener);
    return () => document.removeEventListener("keydown", listener);
  }, [mini]);
  const closePanel = () => {
    giveBack([panel === "cast" ? castButton.current : guideButton.current], { preventScroll: true });
    setPanel(null);
  };
  // A card has nothing playing on the device: leaving it closes the remote.
  const leave = () => (carded ? props.onClose() : props.onLeave());
  useEffect(() => {
    if (!mini) return;
    setPanel(null);
    setHelp(false);
    if (carded) props.onClose();
  }, [mini]);
  // Over the window, the focus goes to the cast button, which says where it plays, unless a card holds it.
  useEffect(() => {
    if (!mini && !carded) castButton.current?.focus({ preventScroll: true });
  }, [mini, carded]);

  // ---- Drawn ----
  const logo = { id: channel, name, logo: view?.logo ?? props.opened?.logo ?? false, plate: view?.logo_plate };
  const programTitle = now.now?.title ?? null;
  // The window's title, while the remote covers it: what's on, then the channel.
  usePageTitle([programTitle, name], !mini);
  const progress = now.now ? progressAt(now.now, Date.now()) : null;
  const left = now.now ? minutesLeft(now.now, Date.now()) : 0;
  const starting = phase.kind === "starting" || phase.kind === "listing";
  // Its own name may come after its cast was asked for.
  const startingName = phase.kind === "starting" && phase.name !== "" ? phase.name : label;
  const stopLabel = name ? t("cast.stopOn", { name, device }) : t("cast.stopOnUnnamed", { device });
  const forPill = t("cast.for", { device });
  const wasPill = t("cast.wasOn", { device });
  const devices = channelDevices(remote);

  let overlay = null;
  if (phase.kind === "busy") {
    const asked = phase.channel?.name ?? name;
    overlay = (
      <BusyCard
        name={asked}
        connections={phase.connections}
        device={device}
        pill={forPill}
        onTakeOver={(connection) =>
          phase.step ? takeStep(phase.step, connection) : setAttempt((a) => ({ n: a.n + 1, takeOver: connection }))
        }
        onChoose={() => setPanel("guide")}
        onRetry={() => (phase.step ? takeStep(phase.step) : setAttempt((a) => ({ n: a.n + 1, takeOver: null })))}
      />
    );
  } else if (phase.kind === "offline")
    overlay = (
      <OfflineCard
        name={phase.channel.name}
        pill={forPill}
        nextLabel={t("cast.stopped.nextOn", { device })}
        note={phase.stopped ? t("cast.madeWay", { device }) : plays && !idle ? t("cast.busyKeeps", { device }) : null}
        onNext={() => step("next")}
        onGuide={props.onGuide}
      />
    );
  else if (phase.kind === "failed") {
    const failed = phase.step ? phase.step.to?.name : name;
    overlay = (
      <FailedCard
        name={failed ?? ""}
        title={failed ? t("cast.failed", { device, name: failed }) : t("cast.failedUnnamed", { device })}
        message={phase.message}
        pill={forPill}
        onRetry={() => (phase.step ? takeStep(phase.step) : setAttempt((a) => ({ n: a.n + 1, takeOver: null })))}
        onGuide={props.onGuide}
      />
    );
  } else if (phase.kind === "stopped")
    overlay = (
      <StoppedCard
        stopped={phase.stopped}
        device={device}
        pill={wasPill}
        onChoose={() => setPanel("guide")}
        onGuide={props.onGuide}
        onNext={() => step("next")}
        onAgain={() => setAttempt((a) => ({ n: a.n + 1, takeOver: null }))}
        onHere={props.onHere}
      />
    );

  return (
    <section
      className={[
        "player",
        "lv-player",
        "is-remote",
        mini && "mini",
        showing && "is-blocked",
        starting && "is-starting",
      ]
        .filter(Boolean)
        .join(" ")}
      role={mini ? undefined : "main"}
      aria-labelledby="lv-p-title"
    >
      <div className="p-frame lv-castframe" onClick={() => mini && props.onExpand()}>
        {/* The program's picture, standing back. */}
        {!savesData() && (
          <ProgramPicture
            work={now.now?.work}
            movie={now.now?.movie ?? false}
            width={PICTURE_WIDTH / (globalThis.devicePixelRatio || 1)}
          />
        )}
        <span className="lv-castframe-mark" aria-hidden="true">
          <PIcon name="cast" />
          <span>{device}</span>
        </span>
      </div>
      {!mini && (
        <>
          <div className="p-scrim" aria-hidden="true" />
          <div className="p-top">
            <button
              type="button"
              className="p-button"
              aria-label={showing ? t("watch.backToGuide") : t("cast.leave", { device })}
              title={showing ? t("watch.backToGuide") : t("cast.leaveTitle")}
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
                    text={[
                      label,
                      now.now ? programLine(now.now) : null,
                      now.now ? timeSpan(now.now.start, now.now.stop) : null,
                    ]
                      .filter(Boolean)
                      .join(" · ")}
                    names={[name, now.now?.subtitle]}
                  />
                </p>
              </div>
            </div>
            {!showing && (
              <CastButton
                ref={castButton}
                device={device}
                open={panel === "cast"}
                onClick={() => (panel === "cast" ? closePanel() : setPanel(carded ? null : "cast"))}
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
                title={t("cast.stopTitle", { device })}
                onClick={stopHere}
              >
                <PIcon name="stop" />
              </button>
            )}
          </div>
          <div className="p-center lv-onair">
            <div className="lv-onair-box">
              {starting ? (
                <svg className="p-card-spinner lv-onair-spin" viewBox="0 0 48 48" aria-hidden="true">
                  <circle cx="24" cy="24" r="20" />
                </svg>
              ) : (
                <PIcon name="cast" className="lv-onair-icon" />
              )}
              <p className="lv-onair-kicker">
                {!starting
                  ? t("cast.playingOn")
                  : startingName === null
                    ? t("cast.startingOnUnnamed")
                    : t("cast.startingOn", { name: startingName })}
              </p>
              <p className="lv-onair-device">{device}</p>
              <p className="lv-onair-kind">{known.current.kind}</p>
            </div>
          </div>
          <div className="p-cornered lv-cornered">
            <p className="p-notice" hidden={!notice}>
              {notice}
            </p>
          </div>
          <div className="p-bottom">
            <div className="lv-castbar">
              <span className="lv-islive">
                <i aria-hidden="true" />
                {t("watch.live")}
              </span>
              <p className="lv-castnote">{t("cast.noPause", { device })}</p>
              <button type="button" className="lv-tolive lv-castnote-btn" onClick={watchHere}>
                <PIcon name="play" className="lv-fill" />
                {t("cast.watchHere")}
              </button>
            </div>
            {now.now && (
              <>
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
                <p className="sr-only">
                  {now.next
                    ? t("cast.endsAtNext", {
                        title: now.now.title,
                        time: timeOfDay(now.now.stop),
                        count: left,
                        next: now.next.title,
                      })
                    : t("cast.endsAt", { title: now.now.title, time: timeOfDay(now.now.stop), count: left })}
                </p>
              </>
            )}
            <div className="p-controls">
              <div className="p-group">
                <button
                  type="button"
                  className="p-button lv-ch"
                  aria-label={
                    steps.up
                      ? t("cast.channelUpOn", { device, name: channelLabel(steps.up) })
                      : t("cast.channelUpOnNext", { device })
                  }
                  title={t("player:ui.withKey", { what: t("watch.channelUp"), key: t("keys.pageUp") })}
                  onClick={() => step("next")}
                >
                  <PIcon name="chUp" />
                </button>
                <button
                  type="button"
                  className="p-button lv-ch"
                  aria-label={
                    steps.down
                      ? t("cast.channelDownOn", { device, name: channelLabel(steps.down) })
                      : t("cast.channelDownOnNext", { device })
                  }
                  title={t("player:ui.withKey", { what: t("watch.channelDown"), key: t("keys.pageDown") })}
                  onClick={() => step("previous")}
                >
                  <PIcon name="chDown" />
                </button>
                {known.current.volume && (
                  <>
                    <span className="lv-sep" aria-hidden="true" />
                    <div className="p-volume lv-castvol">
                      <button
                        type="button"
                        className="p-button"
                        aria-label={t("cast.mute", { device })}
                        aria-pressed={muted}
                        title={t("player:ui.withKey", { what: t("cast.mute", { device }), key: "M" })}
                        onClick={toggleMute}
                      >
                        <PIcon name={muted ? "muted" : "volume"} />
                      </button>
                      <input
                        type="range"
                        min={0}
                        max={100}
                        step={5}
                        value={muted ? 0 : shownLevel}
                        aria-label={t("cast.volume", { device })}
                        aria-valuetext={muted ? t("player:ui.muted") : t("player:ui.percent", { level: shownLevel })}
                        onChange={(event) => sendLevel(Number(event.target.value))}
                      />
                    </div>
                  </>
                )}
              </div>
              <div className="p-group">
                <PlayerRecord
                  channel={view}
                  program={now.now}
                  open={recording && !showing}
                  onOpen={setRecording}
                  onAsking={ignore}
                />
                <button
                  ref={guideButton}
                  type="button"
                  className="p-button"
                  aria-label={t("watch.guide")}
                  title={t("player:ui.withKey", { what: t("watch.guide"), key: "G" })}
                  aria-expanded={panel === "guide"}
                  aria-controls="lv-pguide"
                  onClick={() => (panel === "guide" ? closePanel() : setPanel("guide"))}
                >
                  <PIcon name="guide" />
                </button>
              </div>
            </div>
          </div>
          {panel !== "guide" && overlay}
          {phase.kind === "pairing" && device && (
            <PairingCard
              target={{ id: on, name: device }}
              hidden={panel === "guide"}
              behind={help}
              onPaired={() =>
                phase.step
                  ? // Its channel may have stopped for this one, with none left there to count from.
                    takeStep({ ...phase.step, from: phase.step.from ?? (playsHere() ? null : channel) })
                  : setAttempt((a) => ({ n: a.n + 1, takeOver: null }))
              }
              // Given up, a channel that stopped for it says so, and one the device plays on keeps its remote.
              onCancel={() => {
                if (phase.step && dropped.current) setPhase({ kind: "stopped", stopped: dropped.current });
                else if (phase.step && playsHere()) setPhase({ kind: "playing" });
                else props.onClose();
              }}
            />
          )}
          {panel === "guide" && (
            <GuideBand
              channel={channel}
              group={view?.group ?? props.opened?.group ?? null}
              onWatch={playChannel}
              onClose={() => (carded ? setPanel(null) : closePanel())}
              onWholeGuide={props.onGuide}
              device={device}
            />
          )}
          {panel === "cast" && !showing && (
            <ChannelCastPanel
              name={name}
              devices={devices}
              on={on}
              device={device}
              behindMs={0}
              onChoose={(chosen) => {
                if (chosen === null) watchHere();
                else if (chosen.id === on) closePanel();
                else props.onMove(chosen, [...leaving.current, on]);
              }}
              onClose={closePanel}
            />
          )}
          {help && <LiveHelp onClose={() => setHelp(false)} remote={{ device, volume: known.current.volume }} />}
        </>
      )}
      {mini && (
        <div className="p-mini-bar lv-mini-bar">
          <button type="button" className="p-mini-open" onClick={props.onExpand}>
            <span className="sr-only">{t("cast.openRemoteFor")}</span>
            {(!carded || cardOf) && <strong dir="auto">{carded ? cardOf : (programTitle ?? name)}</strong>}
            <small>
              {carded ? (
                <span className="lv-mini-not">
                  <PIcon name="alert" />
                  <span>{t("cast.miniNotOn", { device })}</span>
                </span>
              ) : (
                <>
                  <PIcon name="cast" className="lv-mini-cast" />
                  <span>
                    <NamesLine text={t("cast.miniOn", { channel: label, device })} names={[name, device]} />
                  </span>
                </>
              )}
            </small>
            {waits && <small className="p-mini-said">{waits}</small>}
          </button>
          <button
            type="button"
            className="p-button p-mini-expand"
            aria-label={t("cast.openRemote")}
            title={t("cast.openRemote")}
            onClick={props.onExpand}
          >
            <PIcon name="expand" />
          </button>
          <button
            type="button"
            className="p-button"
            // With a card waiting the channel isn't playing there, and what is stays.
            aria-label={carded ? t("cast.closeRemote") : stopLabel}
            title={carded ? t("cast.closeRemote") : t("cast.stopTitle", { device })}
            onClick={carded ? closeNow : stopHere}
          >
            <PIcon name={carded ? "close" : "stop"} />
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

/** Why a cast stopped, its first focus its way on. */
function StoppedCard(props: {
  stopped: CastStopped;
  device: string;
  pill: string;
  onChoose: () => void;
  onGuide: () => void;
  onNext: () => void;
  onAgain: () => void;
  onHere: () => void;
}) {
  const { t } = useTranslation("live");
  const { stopped } = props;
  const device = props.device || stopped.device_name;
  const name = stopped.channel.name;
  const guide = (
    <button type="button" className="p-quiet" onClick={props.onGuide}>
      {t("offline.guide")}
    </button>
  );
  switch (stopped.reason) {
    case "taken_over": {
      const title = stopped.by_you
        ? stopped.taken_on
          ? t("cast.stopped.takenOverYouOn", { on: stopped.taken_on })
          : t("cast.stopped.takenOverYou")
        : stopped.by
          ? t("cast.stopped.takenOverBy", { by: stopped.by })
          : t("cast.stopped.takenOverSomeone");
      const { by, taken_channel: channel } = stopped;
      const line = stopped.by_you
        ? channel
          ? t("cast.stopped.takenOverLineYou", { name, device, channel })
          : t("cast.stopped.takenOverLineYouUnnamed", { name, device })
        : channel
          ? t("cast.stopped.takenOverLineBy", { name, device, by: by ?? t("busy.someone"), channel })
          : by
            ? t("cast.stopped.takenOverLineByUnnamed", { name, device, by })
            : t("cast.stopped.takenOverLine", { name, device });
      const limit =
        stopped.provider && stopped.provider_limit
          ? ` ${t("cast.stopped.limitLine", { provider: stopped.provider, count: stopped.provider_limit })}`
          : "";
      return (
        <Card icon="swap" title={title} pill={props.pill}>
          <p>
            {line}
            {limit}
          </p>
          <div className="p-card-actions">
            <button type="button" className="p-action p-first" onClick={props.onAgain}>
              <PIcon name="cast" />
              {t("cast.stopped.watchOn", { channel: channelLabel(stopped.channel), device })}
            </button>
            {guide}
          </div>
        </Card>
      );
    }
    case "taken_back":
      return (
        <Card icon="swap" title={t("cast.stopped.takenBack")} pill={props.pill}>
          <p>{t("cast.stopped.takenBackLine", { device, name })}</p>
          <div className="p-card-actions">
            <button type="button" className="p-action p-first" onClick={props.onChoose}>
              <PIcon name="guide" />
              {t("busy.choose")}
            </button>
            {guide}
          </div>
        </Card>
      );
    case "off_air":
      return (
        <Card icon="offline" title={t("cast.stopped.offAir", { name })} pill={props.pill}>
          <p>{t("cast.stopped.offAirLine", { device, name })}</p>
          <div className="p-card-actions">
            <button type="button" className="p-action p-first" onClick={props.onNext}>
              <PIcon name="chUp" />
              {t("cast.stopped.nextOn", { device })}
            </button>
            {guide}
          </div>
        </Card>
      );
    case "lost":
      return (
        <Card icon="cast" title={t("cast.stopped.lost", { device })} pill={props.pill}>
          <p>{t("cast.stopped.lostLine", { name })}</p>
          <div className="p-card-actions">
            <button type="button" className="p-action p-first" onClick={props.onAgain}>
              <PIcon name="cast" />
              {t("cast.stopped.again", { device })}
            </button>
            <button type="button" className="p-quiet" onClick={props.onHere}>
              {t("cast.stopped.watchHere")}
            </button>
            {guide}
          </div>
        </Card>
      );
    case "change_failed": {
      const to = stopped.changed_to;
      return (
        <Card
          icon="offline"
          title={
            to
              ? t("cast.stopped.changeFailed", { to, device })
              : t("cast.stopped.changeFailedUnnamed", { name, device })
          }
          pill={props.pill}
        >
          <p>
            {to ? t("cast.stopped.changeFailedLine", { name, device, to }) : t("cast.stopped.changeFailedLineUnnamed")}
          </p>
          <div className="p-card-actions">
            <button type="button" className="p-action p-first" onClick={props.onAgain}>
              <PIcon name="cast" />
              {t("cast.stopped.watchOn", { channel: channelLabel(stopped.channel), device })}
            </button>
            {guide}
          </div>
        </Card>
      );
    }
    case "recording":
      return (
        <EndedCard
          name={name}
          pill={props.pill}
          ended={{ reason: "recording", channel: stopped.taken_channel ?? null }}
          onChoose={props.onChoose}
          onGuide={props.onGuide}
        />
      );
    default:
      return (
        <EndedCard
          name={name}
          pill={props.pill}
          ended={{ reason: stopped.reason, stopped_by: stopped.stopped_by ?? null, message: stopped.message ?? null }}
          onChoose={props.onChoose}
          onGuide={props.onGuide}
        />
      );
  }
}
