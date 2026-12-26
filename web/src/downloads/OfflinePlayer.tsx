// A download played with no server (DESIGN.md#downloads, "Playing
// offline"): the player's own controls and panels, playing the file kept
// here, with the subtitles kept beside it. What needs the server isn't
// there: the queue, a choice of quality, How it plays. Where it got to is
// kept in IndexedDB and sent once Bosh answers (collector.ts). Played in
// the online app (Play, where Bosh can't be reached, or its ▾), it leaves
// to where it was opened from and, while Bosh answers, offers Stream
// instead; at an episode's end with nothing more of the show kept here,
// the next streams while Bosh answers, else it stops and says so.
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useLocation, useNavigate } from "react-router";
import type { DownloadedChoice } from "../play";
import { clock } from "../format";
import { languageName } from "../names";
import { PIcon } from "../player/icons";
import { cueFor, CUES_CHANGED, keepCuesClear } from "../player/cueLift";
import { commandFor } from "../player/keys";
import { useMedia, type Handle } from "../player/media";
import { OfflineSettingsPanel, TracksPanel } from "../player/panels";
import { useFullScreen, useVolume } from "../player/hooks";
import { loadStyle, saveStyle, SPEEDS } from "../player/prefs";
import { SeekBar } from "../player/SeekBar";
import { episodeCode } from "../shows/episodes";
import { addCues, parseCues } from "../subtitles";
import { NamesLine, usePageTitle } from "../ui";
import { giveBack } from "../ui/modal";
import { watchedHere } from "./collector";
import { sizeWords } from "./data";
import { beginsInTurn, finishedAt, sameRun, type Told, type Turn } from "./inTurn";
import type { NextPlay } from "./playHere";
import { alsoKept, keptOf, notePlayed, playable, playedOf, readFile, subtitleName, wholeFile, type Kept } from "./kept";
import "../player/player.css";

const NO_MARKERS = { chapters: [], intros: [], credits: [], credits_ms: null, preview: null };

/** How often where it got to is kept while it plays, in ms. */
const NOTE_EVERY_MS = 10_000;

/** Started again from the top when within this of the end, in ms. */
const NEAR_END_MS = 30_000;

/** The download of `work` this profile keeps here and can play, and the next of its show after it. */
export function playableHere(kept: Kept[], work: string, now = Date.now()): { kept: Kept | null; next: Kept | null } {
  const here = kept.filter((k) => playable(k, now));
  const found = here.find((k) => k.work === work) ?? null;
  const show = found?.show;
  if (!found || !show) return { kept: found, next: null };
  const order = (k: Kept) => (k.show?.season ?? 0) * 100_000 + (k.show?.number ?? 0);
  const next =
    here.filter((k) => k.show?.id === show.id && order(k) > order(found)).sort((a, b) => order(a) - order(b))[0] ??
    null;
  return { kept: found, next };
}

const placeOf = (kept: Kept) => ({ show: kept.show?.id, season: kept.show?.season });

export function OfflinePlayer(props: {
  profile: string;
  work: string;
  /** Whether Bosh answers now. */
  online?: boolean;
  /** The address that plays another download here (the next episode's). */
  pathOf?: (work: string) => string;
  /** Leaves the player ("Leave the player"); else back to Downloads. */
  leave?: () => void;
  /** Streams it instead from `at`, in ms: offered while Bosh answers. */
  onStream?: (at: number) => void;
  /**
   * What plays after `kept` while Bosh answers: its next episode's
   * download where that's kept here (`keptNext` or before), else its
   * stream; "unreached" when Bosh doesn't answer after all.
   */
  whatNext?: (kept: Kept, keptNext: Kept | null) => Promise<NextPlay | "unreached">;
  /** Streams another work, come to by `turn`, in this one's place. */
  onStreamNext?: (work: string, turn: Turn) => void;
  /** While Bosh answers: what it says of a work as it's come to; nothing where it doesn't say soon. */
  tell?: (work: string) => Promise<{ told?: Told; fromMs?: number }>;
}) {
  const { t } = useTranslation(["player", "downloads", "queue"]);
  const pathOf = props.pathOf ?? ((work: string) => `/play/${work}`);
  const location = useLocation();
  const opened = location.state as DownloadedChoice | null;
  const navigate = useNavigate();
  // Where it was asked to start (Play's From the start, the page's place, or
  // how it was come to): once, and for the work it was asked for, so a
  // reload or coming back here goes on from where it got to.
  const asked = useRef({ work: props.work, choice: opened });
  if (asked.current.work !== props.work) asked.current = { work: props.work, choice: opened };
  const [found, setFound] = useState<{ kept: Kept | null; next: Kept | null } | null>(null);
  const [src, setSrc] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);
  const video = useRef<HTMLVideoElement>(null);
  const [handle, setHandle] = useState<Handle | null>(null);
  const media = useMedia(handle);
  const { volume, setVolume } = useVolume();
  const [rate, setRate] = useState(1);
  const [style, setStyleState] = useState(loadStyle);
  const [subtitles, setSubtitles] = useState<number | null>(null);
  const [panel, setPanel] = useState<{ name: "tracks" | "settings"; view: string } | null>(null);
  const tracksButton = useRef<HTMLButtonElement>(null);
  const settingsButton = useRef<HTMLButtonElement>(null);
  const closePanel = () => {
    giveBack([panel?.name === "tracks" ? tracksButton.current : settingsButton.current], { preventScroll: true });
    setPanel(null);
  };
  const togglePanel = (name: "tracks" | "settings") =>
    panel?.name === name ? closePanel() : setPanel({ name, view: "main" });
  const [idle, setIdle] = useState(false);
  const fullScreen = useFullScreen();
  const root = useRef<HTMLElement>(null);
  // The seek bar and buttons, which subtitles keep clear of while they show.
  const bottom = useRef<HTMLDivElement>(null);
  const kept = found?.kept ?? null;
  // The download playing, for the next one's subtitles.
  const shown = useRef<Kept | null>(null);
  useEffect(() => {
    shown.current = kept;
  }, [kept]);
  const leave = props.leave ?? (() => void navigate("/downloads"));
  const back = () => {
    ending.current += 1;
    leave();
  };
  const backLabel = props.leave ? t("player:ui.leave") : t("downloads:backToDownloads");
  // Ended with nothing more of the show here, and Bosh out of reach: stopped, saying so,
  // until another plays here or Bosh answers again.
  const [stopped, setStopped] = useState(false);
  useEffect(() => setStopped(false), [props.work]);
  // What the end asked for, while the next is looked up: leaving or Next drops it.
  const ending = useRef(0);
  /** The work Bosh is being asked of, to go on to. */
  const telling = useRef<string | null>(null);
  useEffect(() => () => void (ending.current += 1), []);

  // The download, and its file as an address the video plays.
  useEffect(() => {
    let gone = false;
    let made: string | null = null;
    void keptOf(props.profile)
      .catch(() => [] as Kept[])
      .then(async (all) => {
        if (gone) return;
        const now = playableHere(all, props.work);
        setFound(now);
        // Subtitles stay on into the next episode, in the same language where it has it.
        setSubtitles((was) => {
          if (was === null) return null;
          const language = shown.current?.subtitles.find((s) => s.track === was)?.language;
          const same = now.kept?.subtitles.find((s) => (language ? s.language === language : s.track === was));
          return same?.track ?? null;
        });
        if (!now.kept) return;
        const file = await wholeFile(now.kept);
        if (gone) return;
        if (!file) return setFailed(true);
        made = URL.createObjectURL(file);
        setSrc(made);
      });
    return () => {
      gone = true;
      if (made) URL.revokeObjectURL(made);
      setSrc(null);
      setFailed(false);
    };
  }, [props.profile, props.work]);

  // Nothing here to play: leaves (offline, to Downloads).
  useEffect(() => {
    if (!found || found.kept) return;
    if (props.leave) props.leave();
    else void navigate("/downloads", { replace: true });
  }, [found, navigate]);

  // From where it got to, once the video can say how long it is.
  useEffect(() => {
    const v = video.current;
    if (!v || !src || !kept) return;
    let gone = false;
    const start = () =>
      void playedOf(props.profile).then((plays) => {
        if (gone) return;
        const choice = asked.current.work === kept.work ? asked.current.choice : null;
        const { fromStart, fromMs, turn } = choice ?? {};
        // This device's unsent play, the newest it did; else the later of where
        // it got to when kept or last sent and where the page said it got to
        // (watched elsewhere since), as the server's place says not when.
        const unsent = plays.find((p) => p.work === kept.work)?.positionMs;
        // Come to in turn, the server's own word, as its stream would.
        const here = unsent ?? (turn?.told && fromMs ? fromMs : Math.max(kept.resumeMs ?? 0, fromMs ?? 0));
        const begins = fromStart || (!!turn && beginsInTurn(turn, kept, unsent));
        const at = begins ? 0 : here;
        if (fromStart || fromMs !== undefined || turn) {
          asked.current = { work: kept.work, choice: null };
          const state = { back: opened?.back } satisfies DownloadedChoice;
          void navigate(location.pathname, { replace: true, state });
        }
        const length = Number.isFinite(v.duration) ? v.duration * 1000 : (kept.durationMs ?? 0);
        if (at > 0 && at < length - NEAR_END_MS) v.currentTime = at / 1000;
        v.play()?.catch(() => undefined);
      });
    v.addEventListener("loadedmetadata", start, { once: true });
    setHandle({ video: v, position: () => v.currentTime * 1000, seek: (ms) => (v.currentTime = ms / 1000) });
    return () => {
      gone = true;
      v.removeEventListener("loadedmetadata", start);
    };
  }, [src, kept, props.profile]);

  // Where it got to, kept as it plays, on pausing, and on leaving.
  useEffect(() => {
    const v = video.current;
    if (!v || !src || !kept) return;
    let since: number | null = null;
    const note = () => {
      const now = Date.now();
      const playedMs = since === null ? 0 : now - since;
      since = v.paused ? null : now;
      if (v.currentTime === 0 && playedMs === 0) return;
      void notePlayed({
        profile: props.profile,
        work: kept.work,
        copy: kept.copy,
        positionMs: Math.round(v.currentTime * 1000),
        playedMs,
        at: now,
      });
    };
    const playing = () => (since = Date.now());
    const every = setInterval(() => !v.paused && note(), NOTE_EVERY_MS);
    v.addEventListener("playing", playing);
    v.addEventListener("pause", note);
    window.addEventListener("pagehide", note);
    return () => {
      clearInterval(every);
      v.removeEventListener("playing", playing);
      v.removeEventListener("pause", note);
      window.removeEventListener("pagehide", note);
      note();
      // Watched to the end where this device removes downloads once watched: gone, once left.
      const at = Math.round(v.currentTime * 1000);
      void watchedHere(props.profile, kept.work, at);
    };
  }, [src, kept, props.profile]);

  // The subtitles chosen, from their kept file.
  useEffect(() => {
    const v = video.current;
    if (!v || !kept || subtitles === null || typeof VTTCue === "undefined") return;
    const track = v.addTextTrack("subtitles", t("player:panels.subtitles"));
    track.mode = "showing";
    let gone = false;
    void readFile(kept.id, subtitleName(subtitles))
      .then((file) => file?.text())
      .then((text) => {
        if (gone || !text) return;
        addCues(track, new Map(), parseCues(text), (cue) => cueFor(track, cue));
        v.dispatchEvent(new Event(CUES_CHANGED));
      });
    return () => {
      gone = true;
      track.mode = "disabled";
    };
  }, [kept, src, subtitles, t]);
  // Subtitles rise above the controls while they show, as when streaming.
  useEffect(() => {
    const v = video.current;
    if (!v) return;
    return keepCuesClear(v, bottom.current, !idle);
  }, [src, idle]);

  useEffect(() => {
    const v = video.current;
    if (!v) return;
    v.volume = volume.level / 100;
    v.muted = volume.muted || volume.level === 0;
    v.playbackRate = rate;
  }, [volume, rate, src]);

  // The controls fade while it plays and nothing moves.
  const [poked, setPoked] = useState(0);
  const poke = () => setPoked((n) => n + 1);
  useEffect(() => {
    setIdle(false);
    if (media.paused || panel) return;
    const later = setTimeout(() => setIdle(true), 3_000);
    return () => clearTimeout(later);
  }, [poked, media.paused, panel]);

  const toggle = () => {
    const v = video.current;
    if (!v) return;
    // Stopped at the end with nothing more here: nothing to play.
    if (stopped) return;
    if (v.paused) v.play()?.catch(() => undefined);
    else v.pause();
  };
  const seekBy = (ms: number) => handle?.seek(Math.max(0, media.time + ms));
  const next = found?.next ?? null;
  // The next download in place of this one, played to its end or left, leaving to where this was
  // opened from; or with none, `stream`. It starts as Bosh says, where it can be `asked`.
  const goNext = (ended = false, { stream, ask = props.online }: { stream?: string; ask?: boolean } = {}) => {
    const work = stream ?? next?.work;
    // Pressed again while Bosh is asked of it: the first press goes on.
    if (!work || !kept || (!ended && telling.current === work)) return;
    const asked = ++ending.current;
    // A stream is of this show's next episode, never its own after a special.
    const finished =
      (ended || finishedAt(kept, media.time)) && (!!stream || (!!next && sameRun(placeOf(next), placeOf(kept))));
    const go = ({ told, fromMs }: { told?: Told; fromMs?: number }) => {
      // Left, or on to something else, meanwhile.
      if (asked !== ending.current) return;
      ending.current += 1;
      const turn = { finished, told };
      if (stream) return props.onStreamNext?.(stream, turn);
      const state = { back: opened?.back, fromMs, turn } satisfies DownloadedChoice;
      void navigate(pathOf(work), { replace: true, state });
    };
    if (!ask || !props.tell) return go({});
    telling.current = work;
    void props
      .tell(work)
      .finally(() => (telling.current = null))
      .then(go);
  };
  const toggleFullScreen = () => {
    if (document.fullscreenElement) void document.exitFullscreen?.();
    else void root.current?.requestFullscreen?.()?.catch(() => undefined);
  };
  const quiet = volume.muted || volume.level === 0;

  // Ended: while Bosh answers, the next episode (its download where it's
  // kept here, else its stream); else the next of the show kept here, else
  // an episode stops, saying nothing more is here. A film leaves, as does
  // an episode with nothing after it.
  const afterEnd = () => {
    if (!kept?.show) return back();
    const offline = () => (next ? goNext(true, { ask: false }) : setStopped(true));
    if (!props.online) return offline();
    // Bosh answers, and the app was opened offline: back in Downloads, it can be opened whole again.
    if (!props.whatNext) return next ? goNext(true) : back();
    const asked = ++ending.current;
    void props.whatNext(kept, next).then((plays) => {
      // Left, or on to something else, meanwhile.
      if (asked !== ending.current) return;
      if (plays === "unreached") offline();
      else if (plays === null) back();
      else goNext(true, "stream" in plays ? plays : {});
    });
  };
  useEffect(() => {
    const v = video.current;
    if (!v) return;
    v.addEventListener("ended", afterEnd);
    return () => v.removeEventListener("ended", afterEnd);
  });
  // Stopped offline at the end, then Bosh answers: what's next, after all.
  useEffect(() => {
    if (stopped && props.online) afterEnd();
  }, [props.online]);

  // The player's keys, bar the server's (the queue, skipping the intro).
  useEffect(() => {
    const down = (event: KeyboardEvent) => {
      if (event.ctrlKey || event.metaKey || event.altKey) return;
      if (event.key === "Escape") {
        if (panel) closePanel();
        else back();
        return;
      }
      const target = event.target as HTMLElement | null;
      const command = commandFor(event.key, {
        inField: !!target?.closest("input, select, textarea"),
        onButton: !!target?.closest("button, a"),
        inPanel: panel !== null,
      });
      if (command === null) return;
      const length = media.length ?? 0;
      if (typeof command === "object") handle?.seek((length * command.jump) / 10);
      else if (command === "toggle") toggle();
      else if (command === "back10") seekBy(-10_000);
      else if (command === "forward10") seekBy(10_000);
      else if (command === "back5") seekBy(-5_000);
      else if (command === "forward5") seekBy(5_000);
      else if (command === "louder") setVolume({ level: Math.min(100, volume.level + 5), muted: false });
      else if (command === "quieter") setVolume({ ...volume, level: Math.max(0, volume.level - 5) });
      else if (command === "mute") setVolume({ ...volume, muted: !quiet });
      else if (command === "fullScreen") toggleFullScreen();
      else if (command === "subtitles")
        setSubtitles((was) => (was === null ? (kept?.subtitles[0]?.track ?? null) : null));
      else if (command === "next") goNext();
      else if (command === "slower" || command === "faster") {
        const at = SPEEDS.indexOf(rate as (typeof SPEEDS)[number]);
        const to = SPEEDS[Math.min(SPEEDS.length - 1, Math.max(0, at + (command === "faster" ? 1 : -1)))];
        if (to) setRate(to);
      } else return;
      event.preventDefault();
      poke();
    };
    window.addEventListener("keydown", down);
    return () => window.removeEventListener("keydown", down);
  });

  const episode =
    kept?.show && kept.show.season != null && kept.show.number != null
      ? `${kept.show.title} · ${episodeCode(kept.show.season, kept.show.number, alsoKept(kept.show))}`
      : null;
  // The window's title, over Downloads', once it's found: what plays, as the heading has it.
  usePageTitle([episode, kept?.title], !!kept);
  if (!found || !kept) return <section className="player" aria-busy="true" />;
  const length = media.length ?? kept.durationMs ?? 0;
  const playLabel = media.paused ? t("player:ui.play") : t("player:ui.pause");
  const audio = [{ id: 0, label: kept.audio ? languageName(kept.audio) : t("player:panels.audio") }];
  const subtitleTracks = kept.subtitles.map((s) => ({
    id: s.track,
    label: s.language ? languageName(s.language) : t("player:panels.subtitles"),
  }));
  return (
    <section
      ref={root}
      className={["player", media.paused && "is-paused", idle && "p-idle"].filter(Boolean).join(" ")}
      role="main"
      aria-labelledby="p-title"
      data-sub-size={style.size}
      data-sub-color={style.color}
      data-sub-back={style.back}
      onPointerMove={poke}
    >
      <div
        className="p-frame"
        onClick={() => {
          if (panel) setPanel(null);
          else toggle();
        }}
      >
        {src && (
          <video
            ref={video}
            src={src}
            autoPlay
            playsInline
            preload="auto"
            hidden={stopped}
            aria-label={t("player:ui.video")}
          />
        )}
        {failed && (
          <p className="p-noframe">
            <PIcon name="movie" />
            <span>{t("downloads:offline.missing")}</span>
          </p>
        )}
        {/* Kept in the page, so filling it is read out. */}
        <p className={stopped ? "p-noframe" : "sr-only"} role="status">
          {stopped && <PIcon name="offline" />}
          <span>{stopped ? t("downloads:offline.nothingMore", { show: kept.show?.title ?? kept.title }) : ""}</span>
        </p>
      </div>
      <div className="p-scrim" aria-hidden="true" />
      <div className="p-top">
        <button type="button" className="p-button" aria-label={backLabel} title={backLabel} onClick={back}>
          <PIcon name="close" />
        </button>
        <div className="p-titles">
          <h1 id="p-title">
            <NamesLine text={kept.title} names={[kept.title]} />
          </h1>
          {episode && (
            <p className="p-episode">
              <NamesLine text={episode} names={[kept.show?.title]} />
            </p>
          )}
        </div>
      </div>
      <div className="p-center">
        <button
          type="button"
          className="p-button p-skip-step"
          aria-label={t("player:ui.back10")}
          onClick={() => seekBy(-10_000)}
        >
          <PIcon name="back10" />
        </button>
        <button type="button" className="p-button p-big" aria-label={playLabel} tabIndex={-1} onClick={toggle}>
          <PIcon name={media.paused ? "play" : "pause"} />
        </button>
        <button
          type="button"
          className="p-button p-skip-step"
          aria-label={t("player:ui.forward10")}
          onClick={() => seekBy(10_000)}
        >
          <PIcon name="fwd10" />
        </button>
      </div>
      <div ref={bottom} className="p-bottom">
        <SeekBar
          time={media.time}
          length={length}
          loadedTo={media.loadedTo}
          markers={NO_MARKERS}
          seekable={!!src}
          onSeek={(ms) => handle?.seek(ms)}
          onDragging={() => poke()}
        />
        <div className="p-controls">
          <div className="p-group">
            <button
              type="button"
              className="p-button p-play"
              aria-label={playLabel}
              title={t("player:ui.withKey", { what: playLabel, key: "K" })}
              onClick={toggle}
            >
              <PIcon name={media.paused ? "play" : "pause"} />
            </button>
            <button
              type="button"
              className="p-button p-step"
              aria-label={t("player:ui.back10")}
              title={t("player:ui.withKey", { what: t("player:ui.back10"), key: "J" })}
              onClick={() => seekBy(-10_000)}
            >
              <PIcon name="back10" />
            </button>
            <button
              type="button"
              className="p-button p-step"
              aria-label={t("player:ui.forward10")}
              title={t("player:ui.withKey", { what: t("player:ui.forward10"), key: "L" })}
              onClick={() => seekBy(10_000)}
            >
              <PIcon name="fwd10" />
            </button>
            {next && (
              <button
                type="button"
                className="p-button"
                aria-label={t("queue:next", { title: next.title })}
                title={t("player:ui.withKey", { what: t("player:ui.next"), key: "N" })}
                onClick={() => goNext()}
              >
                <PIcon name="next" />
              </button>
            )}
            <div className="p-volume">
              <button
                type="button"
                className="p-button"
                aria-label={quiet ? t("player:ui.unmute") : t("player:ui.mute")}
                onClick={() =>
                  setVolume({ ...volume, muted: !quiet, level: quiet && volume.level === 0 ? 50 : volume.level })
                }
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
            <p className="p-time-inline">
              <span>{clock(media.time)}</span> / <span>{clock(length)}</span>
            </p>
          </div>
          <div className="p-group">
            <span className="p-mode is-fact">
              <span>{t("player:mode.downloaded", { size: sizeWords(kept.size) })}</span>
            </span>
            <button
              ref={tracksButton}
              type="button"
              className="p-button"
              aria-label={t("player:panels.tracks")}
              title={t("player:panels.tracks")}
              aria-expanded={panel?.name === "tracks"}
              aria-controls="p-tracks"
              onClick={() => togglePanel("tracks")}
            >
              <PIcon name="subtitles" />
            </button>
            <button
              ref={settingsButton}
              type="button"
              className="p-button"
              aria-label={t("player:panels.settings")}
              title={t("player:panels.settings")}
              aria-expanded={panel?.name === "settings"}
              aria-controls="p-settings"
              onClick={() => togglePanel("settings")}
            >
              <PIcon name="gear" />
            </button>
            <button
              type="button"
              className="p-button"
              aria-label={fullScreen ? t("player:ui.exitFullScreen") : t("player:ui.fullScreen")}
              onClick={toggleFullScreen}
            >
              <PIcon name={fullScreen ? "unfull" : "full"} />
            </button>
          </div>
        </div>
      </div>
      {panel?.name === "tracks" && (
        <TracksPanel
          view={panel.view}
          onView={(view) => setPanel({ name: "tracks", view })}
          onClose={closePanel}
          audio={audio}
          audioPlaying={0}
          onAudio={() => undefined}
          subtitles={subtitleTracks}
          subtitlesShown={subtitles}
          onSubtitles={setSubtitles}
          changing={false}
          style={style}
          onStyle={(next) => {
            setStyleState(next);
            saveStyle(next);
          }}
          timing={false}
          offset={0}
          onOffset={() => undefined}
          note={t("player:panels.onlyDownloaded")}
        />
      )}
      {panel?.name === "settings" && (
        <OfflineSettingsPanel
          view={panel.view}
          onView={(view) => setPanel({ name: "settings", view })}
          onClose={closePanel}
          size={sizeWords(kept.size)}
          rate={rate}
          onRate={setRate}
          onStream={
            props.online && props.onStream
              ? () => {
                  ending.current += 1;
                  props.onStream?.(Math.round(media.time));
                }
              : undefined
          }
        />
      )}
    </section>
  );
}
