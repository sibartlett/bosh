// The player's layer (DESIGN.md#the-player): over the whole window at
// `/play/:work`, and in a corner of the page once the person leaves it
// while it plays, until it's closed. It sits beside the pages rather than
// in one, so the video carries on from page to page. The player's code
// (and hls.js with it) loads only once something is played
// (specs/web.md#performance).
import { useTranslation } from "react-i18next";
import { lazy, Suspense, useEffect, useRef, type RefObject } from "react";
import { matchPath, useLocation, useNavigate, useParams } from "react-router";
import { withWords } from "../i18n";
import { castOf, casts, handOver, watchGoesTo } from "../live/cast";
import { chooseTarget, currentRemote, playsOn, type Target } from "../remote/socket";
import { LoadBoundary, Spinner } from "../ui";
import {
  closeLive,
  closePlayer,
  openLive,
  openPlayer,
  usePlaying,
  useWatching,
  type Opened,
  type Watching,
  type WatchOpened,
} from "./store";

const PlayerPage = lazy(() =>
  withWords(
    import("../Player").then((m) => ({ default: m.PlayerPage })),
    ["player"],
  ),
);
// Live TV's player, with mpegts.js and hls.js, loads only once a channel is watched.
const LivePlayer = lazy(() => withWords(import("../live/player/LivePlayer"), ["player", "live"]));
// A device's remote, for a channel cast there.
const CastRemote = lazy(() => withWords(import("../live/player/CastRemote"), ["player", "live"]));

/** The player's address: opens the work it names, once someone is signed in. */
export function PlayerRoute() {
  const { work } = useParams();
  const location = useLocation();
  useEffect(() => {
    if (work) openPlayer(work, (location.state as Opened | null) ?? null);
    // Each time the address is opened, with what opened it.
  }, [work, location.key]);
  return null;
}

/**
 * Where a channel opened at its address plays (DESIGN.md#live-tv,
 * "Casting a channel"): on the device `?on=` names (just this time), here
 * with `?here`, here when it plays here already (the small player's Open),
 * on the device already playing it for this profile (its remote opens),
 * else where Play goes. A TV's browser never casts.
 */
export function whereToWatch(channel: string, search: URLSearchParams, watching: Watching | null): string | null {
  if (!casts()) return null;
  const on = search.get("on");
  if (on && /^[\w-]{1,64}$/.test(on)) return on;
  if (search.has("here")) return null;
  if (watching?.channel === channel && watching.on === null) return null;
  const remote = currentRemote();
  const playing = castOf(remote, channel);
  if (playing) return playing.id;
  return watchGoesTo(remote)?.id ?? null;
}

/** A channel's address, `/live/watch/:channel`: watches it, here or on a device, once someone is signed in. */
export function LiveRoute() {
  const { channel } = useParams();
  const location = useLocation();
  const watching = useWatching();
  useEffect(() => {
    if (!channel) return;
    const on = whereToWatch(channel, new URLSearchParams(location.search), watching);
    openLive(channel, (location.state as WatchOpened | null) ?? null, on);
  }, [channel, location.key]);
  return null;
}

/** Where the player is drawn: whole at its address, else small in a corner. */
export function PlayerLayer() {
  const location = useLocation();
  const at = matchPath("/play/:work", location.pathname) ?? matchPath("/live/watch/:channel", location.pathname);
  // The page the player was opened from, if it was opened from one here.
  const cameFrom = useRef(false);
  useEffect(() => {
    if (!at) cameFrom.current = true;
  }, [!at]);
  // Signing out, or a session that ends, leads to sign-in: what played
  // there stops, and isn't left for whoever signs in next.
  const signedOut =
    location.pathname === "/sign-in" || location.pathname === "/setup" || location.pathname.startsWith("/setup/");
  useEffect(() => {
    if (!signedOut) return;
    closePlayer();
    closeLive();
  }, [signedOut]);
  // A test takes the layer away: what played stops.
  useEffect(
    () => () => {
      closePlayer();
      closeLive();
    },
    [],
  );
  if (signedOut) return null;
  // One plays at a time (the store sees to it): a film, or a channel.
  return (
    <>
      <LiveLayer cameFrom={cameFrom} />
      <FilmLayer cameFrom={cameFrom} />
    </>
  );
}

/** The small players up now: a film's and a remote can both be. */
let smallUp = 0;

/**
 * The page keeps room for a small player while one is up: counted, so a
 * film's small player keeps its room when the small remote beside it goes.
 */
function useSmall(small: boolean) {
  useEffect(() => {
    if (!small) return;
    smallUp += 1;
    document.body.classList.add("has-mini");
    return () => {
      smallUp -= 1;
      if (smallUp === 0) document.body.classList.remove("has-mini");
    };
  }, [small]);
}

/** A channel's player: whole at its address, else small in a corner. */
function LiveLayer({ cameFrom }: { cameFrom: RefObject<boolean> }) {
  const { t } = useTranslation(["common", "player"]);
  const watching = useWatching();
  const location = useLocation();
  const navigate = useNavigate();
  const at = matchPath("/live/watch/:channel", location.pathname)?.params.channel;
  const full = !!watching && at === watching.channel;
  // A film's player, while a remote is open over it: one thing plays here at a time.
  const film = usePlaying();
  useSmall(!!watching && !full);
  if (!watching) return null;
  // Back where the player was opened from; else the guide.
  const back = () => {
    if (cameFrom.current) navigate(-1);
    else navigate("/live");
  };
  const on = watching.on;
  // Another channel, from the player, plays where this one does: here, even while Play goes to a device.
  const here = () => (watchGoesTo(currentRemote()) ? "?here" : "");
  /** The channel moves to `target`, which becomes where Play goes (as the cast menu's choice does). */
  const moveTo = (target: Target, opened: WatchOpened) => {
    chooseTarget(target);
    if (opened.replaces) handOver(opened.replaces);
    navigate(`/live/watch/${watching.channel}?on=${target.id}`, { replace: full, state: opened });
  };
  const fallback = full && (
    <p
      className="fixed inset-0 z-[35] flex items-center justify-center gap-3 bg-night text-on-night-soft"
      aria-busy="true"
    >
      <Spinner />
      {t("player:layer.starting")}
    </p>
  );
  if (on !== null)
    return (
      <LoadBoundary what={t("player:layer.what")}>
        <Suspense fallback={fallback}>
          <CastRemote
            key={watching.key}
            channel={watching.channel}
            opened={watching.opened}
            on={on}
            mini={!full}
            // A film's small player keeps the corner: leaving the remote closes it, the device playing on.
            onLeave={() => {
              if (film) closeLive(watching.key);
              back();
            }}
            onClose={() => {
              closeLive(watching.key);
              if (full) back();
            }}
            onExpand={() => navigate(`/live/watch/${watching.channel}?on=${on}`)}
            // The device plays another channel: the remote follows it, small or whole where it is.
            onSwitch={(channel, opened) => {
              if (full) navigate(`/live/watch/${channel}?on=${on}`, { replace: true, state: opened });
              else openLive(channel, opened, on);
            }}
            onMove={(target) =>
              moveTo(target, { ...watching.opened, replaces: undefined, started: false, moveFrom: on })
            }
            onHere={() => {
              // Watch here makes This browser where Play goes only if Play went to that device.
              if (playsOn(currentRemote())?.id === on) chooseTarget(null);
              navigate(`/live/watch/${watching.channel}?here`, {
                replace: full,
                state: { ...watching.opened, replaces: undefined, started: false, moveFrom: undefined },
              });
            }}
            onGuide={() => navigate("/live")}
          />
        </Suspense>
      </LoadBoundary>
    );
  return (
    <LoadBoundary what={t("player:layer.what")}>
      <Suspense fallback={fallback}>
        <LivePlayer
          key={watching.key}
          channel={watching.channel}
          opened={watching.opened}
          mini={!full}
          onLeave={back}
          onClose={() => {
            closeLive(watching.key);
            if (full) back();
          }}
          onExpand={() => navigate(`/live/watch/${watching.channel}`)}
          // Another channel, from the player: its address, in place of this one's.
          onSwitch={(channel, opened) => navigate(`/live/watch/${channel}${here()}`, { replace: true, state: opened })}
          onCast={(target, session, opened) => moveTo(target, { ...opened, replaces: session ?? undefined })}
          onGuide={() => navigate("/live")}
        />
      </Suspense>
    </LoadBoundary>
  );
}

/** A film's or an episode's player. */
function FilmLayer({ cameFrom }: { cameFrom: RefObject<boolean> }) {
  const { t } = useTranslation(["common", "player"]);
  const playing = usePlaying();
  const location = useLocation();
  const navigate = useNavigate();
  const at = matchPath("/play/:work", location.pathname)?.params.work;
  const full = !!playing && at === playing.work;
  useSmall(!!playing && !full);
  if (!playing) return null;
  // Back where the player was opened from; else the work's page.
  const back = () => {
    if (cameFrom.current) navigate(-1);
    else navigate(`/works/${playing.work}`);
  };
  return (
    <LoadBoundary what={t("player:layer.what")}>
      <Suspense
        fallback={
          full && (
            <p
              className="fixed inset-0 z-[35] flex items-center justify-center gap-3 bg-night text-on-night-soft"
              aria-busy="true"
            >
              <Spinner />
              {t("player:layer.starting")}
            </p>
          )
        }
      >
        <PlayerPage
          key={`${playing.work}:${playing.key}`}
          work={playing.work}
          opened={playing.opened}
          mini={!full}
          onLeave={back}
          onClose={() => {
            closePlayer(playing.key);
            if (full) back();
          }}
          onExpand={(title) => navigate(`/play/${playing.work}`, { state: title ? { title } : null })}
        />
      </Suspense>
    </LoadBoundary>
  );
}
