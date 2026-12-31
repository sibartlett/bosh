// The player's layer (DESIGN.md#the-player): over the whole window at
// `/play/:work`, and in a corner of the page once the person leaves it
// while it plays, until it's closed. It sits beside the pages rather than
// in one, so the video carries on from page to page. The player's code
// (and hls.js with it) loads only once something is played
// (specs/web.md#performance).
import { useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { Suspense, useEffect, useRef, useState, type ComponentType, type ReactNode, type RefObject } from "react";
import { matchPath, useLocation, useNavigate, useNavigationType, useParams } from "react-router";
import { pages } from "../ahead";
import { movedOnFrom } from "../askedAs";
import { withWords, worded } from "../i18n";
import { once, onDemand } from "../onDemand";
import { leaveThen } from "../collections/leaving";
import { castOf, castsChannels, handOver, watchGoesTo } from "../live/cast";
import { notSentTo } from "../live/notSent";
import { chooseTarget, currentRemote, onRemote, playsOn, type Target } from "../remote/socket";
import { announce, LoadBoundary, Spinner } from "../ui";
import { OverPlayer } from "./over";
import {
  closeLive,
  closePlayer,
  liveSessionHere,
  MINI_GAP,
  openAddress,
  openLive,
  openPlayer,
  stillOpen,
  useIncoming,
  usePlaying,
  type Playing,
  useWatching,
  type Opened,
  type Watching,
  type WatchOpened,
} from "./store";
import { openUnpressed } from "./unpressed";
import { forgetWhose, isAnothers, openedFor, useHomeInstead } from "./whose";

function Starting() {
  const { t } = useTranslation("player");
  return (
    <p
      className="fixed inset-0 z-[35] flex items-center justify-center gap-3 bg-night text-on-night-soft"
      aria-busy="true"
    >
      <Spinner />
      {t("layer.starting")}
    </p>
  );
}

// Suspense can keep the fallback up for another 300 ms even when the
// import was fetched ahead. Mount the player as soon as its code and
// words arrive. Only the mounted player may ask for a session.
export function playerOnDemand<P extends { mini: boolean }>(load: () => Promise<{ default: ComponentType<P> }>) {
  type Page = { default: ComponentType<P> };
  let ready: Page | undefined;
  return function OnDemand(props: P) {
    const [page, setPage] = useState<Page | { error: unknown } | undefined>(ready);
    useEffect(() => {
      if (page) return;
      let closed = false;
      void load().then(
        (loaded) => {
          ready = loaded;
          if (!closed) setPage(loaded);
        },
        (error: unknown) => {
          if (!closed) setPage({ error });
        },
      );
      return () => {
        closed = true;
      };
    }, [page]);
    if (!page) return props.mini ? null : <Starting />;
    if ("error" in page) throw page.error;
    return <page.default {...props} />;
  };
}

// Loaded ahead once a title's page shows (ahead.ts).
const PlayerPage = playerOnDemand(pages.player);
// Live TV's player, with mpegts.js and hls.js, loads only once a channel is watched.
const LivePlayer = playerOnDemand(once(() => withWords(import("../live/player/LivePlayer"), ["player", "live"])));
// A device's remote, for a channel cast there.
const CastRemote = onDemand(
  () => withWords(import("../live/player/CastRemote"), ["player", "live"]),
  (m) => m.default,
);

/**
 * Whether a player's address, drawn for `profile`, still opens what it names:
 * not for a profile the page moved on from, nor another's address (whose.ts).
 * What a switch just stopped would play on as the next profile.
 */
function useOpens(profile: string): () => boolean {
  const { key } = useLocation();
  const home = useHomeInstead();
  return () => {
    openedFor(key, profile);
    if (movedOnFrom(profile)) return false;
    if (!isAnothers(key, profile)) return true;
    home();
    return false;
  };
}

// Keep only the load boundary's generic notice for this visit. The
// server's Stop still discards the failed player and its private ticket.
const loadFailures = new WeakMap<Opened, ReactNode>();

/** The player's address: opens the work it names, once `profile` is signed in. */
export function PlayerRoute({ profile }: { profile: string }) {
  const { work } = useParams();
  const location = useLocation();
  const opens = useOpens(profile);
  const home = useHomeInstead();
  const playing = usePlaying();
  const opened = location.state as Opened | null;
  const navigate = useNavigate();
  const attached = useRef<string | undefined>(undefined);
  const notice = !playing && opened?.synchronized && loadFailures.get(opened);
  useEffect(
    () => () => {
      if (opened?.synchronized) loadFailures.delete(opened);
    },
    [opened],
  );
  useEffect(() => {
    // An ordinary address remains reloadable during attachment. Remember
    // the current visit only, so terminal Stop also closes that address.
    if (!playing && attached.current === location.key) home();
    attached.current = playing?.receiver?.original && playing.work === work ? location.key : undefined;
    if (notice || !opened?.synchronized) return;
    if (!playing || playing.work !== work) home();
    else if (!playing.receiver) void navigate(location.pathname, { replace: true, state: null });
  }, [playing, location.key]);
  useEffect(() => {
    if (work && opens() && !opened?.synchronized)
      openPlayer(work, opened, () => {
        void navigate(location.pathname, { replace: true, state: { synchronized: true } satisfies Opened });
      });
    // Each time the address is opened, with what opened it.
  }, [work, location.key]);
  return notice || null;
}

/**
 * Where a channel opened at its address plays (DESIGN.md#live-tv,
 * "Casting a channel"): on the device `?on=` names (just this time), here
 * with `?here`, here when it plays here already (the small player's Open),
 * on the device already playing it for this profile (its remote opens),
 * else where Play goes.
 */
export function whereToWatch(channel: string, search: URLSearchParams, watching: Watching | null): string | null {
  const on = search.get("on");
  if (on && /^[\w-]{1,64}$/.test(on)) return on;
  if (search.has("here")) return null;
  if (watching?.channel === channel && watching.on === null) return null;
  const remote = currentRemote();
  const playing = castOf(remote, channel);
  if (playing) return playing.id;
  return watchGoesTo(remote)?.id ?? null;
}

/** How long a channel's address waits for the account's devices before it plays here, on a page just loaded. */
export const LIST_WITHIN_MS = 5000;

/** The page has waited for the devices once (listed, or not in time): it never waits again. */
let waited = false;

/**
 * Whether where a channel plays waits for the account's devices to be
 * listed: with neither `?on=` nor `?here`, Play may go to a device, or one
 * may play the channel already, which only the list says. Only on a page
 * just loaded: a socket down later doesn't hold up each channel opened.
 */
function waitsForList(channel: string, search: URLSearchParams, watching: Watching | null): boolean {
  if (waited || search.has("on") || search.has("here")) return false;
  if (watching?.channel === channel && watching.on === null) return false;
  if (currentRemote().listed) {
    waited = true;
    return false;
  }
  return true;
}

/** For tests: a tab just opened; `kept`, or a page just loaded again in it. */
export function forgetPage(kept = false) {
  waited = false;
  forgetWhose(kept);
}

/** A channel's address, `/live/watch/:channel`: watches it, here or on a device, once `profile` is signed in. */
export function LiveRoute({ profile }: { profile: string }) {
  const { channel } = useParams();
  const location = useLocation();
  const watching = useWatching();
  const client = useQueryClient();
  const navigate = useNavigate();
  const { t } = useTranslation("shell");
  const [problem, setProblem] = useState("");
  const back = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (problem) back.current?.focus({ preventScroll: true });
  }, [problem]);
  const [waiting, setWaiting] = useState(false);
  const opens = useOpens(profile);
  useEffect(() => {
    if (!channel || !opens()) return;
    setProblem("");
    if ((location.state as WatchOpened | null)?.synchronized) {
      setWaiting(false);
      return;
    }
    let current = true;
    // A private plan replaces this route too. Remember the session
    // already installed at departure, never one arriving after Back.
    let received: string | undefined;
    const leave = () => {
      current = false;
      received = liveSessionHere();
    };
    const search = new URLSearchParams(location.search);
    const opened = (location.state as WatchOpened | null) ?? null;
    // Asked again: the wait for the devices may have seen the page go to another profile.
    const open = () => {
      if (!opens()) return;
      const group = currentRemote().group;
      if (group && !search.has("here") && !search.has("on") && (watching?.channel !== channel || watching.stopped)) {
        setWaiting(true);
        void import("../remote/startGroup")
          .then(({ startGroup }) =>
            current
              ? startGroup(client, group, { channel }, { cancelled: (id) => !current && (!id || received !== id) })
              : undefined,
          )
          .then(
            (session) => {
              if (current && session && opens() && !group.members.includes(currentRemote().self ?? ""))
                void navigate("/live", { replace: true });
            },
            (error: Error) => {
              if (current && opens()) {
                setWaiting(false);
                setProblem(error.message);
              }
            },
          );
        return;
      }
      const on = whereToWatch(channel, search, watching);
      // Reopening this receiver from the guide also needs a way back
      // when the server stops it.
      if (!on && watching?.receiver && watching.channel === channel) {
        void navigate(location.pathname, { replace: true, state: { synchronized: true } satisfies WatchOpened });
        return;
      }
      openLive(channel, opened, on, on !== null ? null : search.has("here") ? "asked" : notSentTo());
    };
    if (!waitsForList(channel, search, watching)) {
      setWaiting(false);
      open();
      return leave;
    }
    // The devices first, a moment at most: then it plays where Play goes.
    setWaiting(true);
    let done = false;
    const go = () => {
      if (done) return;
      done = true;
      waited = true;
      stop();
      clearTimeout(timer);
      setWaiting(false);
      open();
    };
    const stop = onRemote(() => {
      if (currentRemote().listed) go();
    });
    const timer = setTimeout(go, LIST_WITHIN_MS);
    return () => {
      leave();
      done = true;
      stop();
      clearTimeout(timer);
    };
  }, [channel, location.key]);
  useEffect(() => {
    if ((location.state as WatchOpened | null)?.synchronized && !watching?.receiver && !watching?.stopped)
      void navigate("/live", { replace: true });
  }, [watching, location.key]);
  if (problem)
    return (
      <div className="fixed inset-0 z-[35] flex flex-col items-center justify-center gap-4 bg-night text-on-night">
        <p role="alert">{problem}</p>
        <button
          ref={back}
          className="cursor-pointer rounded-sm bg-well px-4 py-3 text-ink"
          onClick={() => navigate("/live", { replace: true })}
        >
          {t("groups.guide")}
        </button>
      </div>
    );
  return waiting && !watching?.receiver ? <Starting /> : null;
}

const FILM = "/play/:work";
const CHANNEL = "/live/watch/:channel";
/** A download kept here, played (downloads/DownloadedRoute.tsx). */
const DOWNLOADED = "/play/:work/downloaded";
/** Whether an address is a player's: over the whole window, out of the shell. */
export const isPlayer = (pathname: string) =>
  !!(matchPath(FILM, pathname) ?? matchPath(CHANNEL, pathname) ?? matchPath(DOWNLOADED, pathname));

/**
 * Whether a player's address (`pattern`) was opened from a page here, so
 * leaving it goes back there: each player its own, set as its address is
 * reached. Reached from the other player's address, back would open that
 * player again, so it's not; nor at a page load, or back or forward
 * through history. Another address of the same player (a change of
 * channel, a device chosen) keeps it.
 */
function useCameFrom(pattern: string): RefObject<boolean> {
  const location = useLocation();
  const how = useNavigationType();
  const before = useRef<string | null>(null);
  const cameFrom = useRef(false);
  useEffect(() => {
    const was = before.current;
    before.current = location.pathname;
    if (!matchPath(pattern, location.pathname)) return;
    if (was !== null && matchPath(pattern, was)) return;
    // Streamed in place of a download's player: as that was opened.
    if (pattern === FILM && how === "REPLACE" && was !== null && matchPath(DOWNLOADED, was)) {
      cameFrom.current = (location.state as Opened | null)?.back === true;
      return;
    }
    cameFrom.current = how === "PUSH" && was !== null && !isPlayer(was);
  }, [location.key]);
  return cameFrom;
}

/** Where the player is drawn: whole at its address, else small in a corner. */
export function PlayerLayer() {
  const location = useLocation();
  const liveFrom = useCameFrom(CHANNEL);
  const filmFrom = useCameFrom(FILM);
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
      <OverPlayer>
        <LiveLayer cameFrom={liveFrom} />
      </OverPlayer>
      <FilmLayer cameFrom={filmFrom} />
    </>
  );
}

// Keep the current corner until it would obscure a focused control.
// A full-width phone player can only move vertically.
function clearFocus() {
  const target = document.activeElement;
  if (!target?.matches(":focus-visible, .entry, .resume-card, .person-card, .pl-row") || target.matches("body, main"))
    return;
  const mini = document.querySelector(".player.mini:not([hidden])");
  if (!mini || mini.contains(target)) return;
  const box = target.getBoundingClientRect();
  const player = mini.getBoundingClientRect();
  if (
    !player.width ||
    box.right + MINI_GAP < player.left ||
    box.left - MINI_GAP > player.right ||
    box.bottom + MINI_GAP < player.top ||
    box.top - MINI_GAP > player.bottom
  )
    return;
  const left = box.left + box.right > window.innerWidth;
  const clearance = Math.min(player.left, window.innerWidth - player.right) + player.width + MINI_GAP;
  if (left ? box.left > clearance : box.right < window.innerWidth - clearance)
    document.body.classList.toggle("mini-left", left);
  else document.body.classList.toggle("mini-top", box.top + box.bottom > window.innerHeight);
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
    if (smallUp === 1) {
      document.body.classList.add("has-mini");
      document.addEventListener("focusin", clearFocus);
      document.addEventListener("scroll", clearFocus, true);
      window.addEventListener("resize", clearFocus);
      clearFocus();
    }
    return () => {
      smallUp -= 1;
      if (smallUp === 0) {
        document.body.classList.remove("has-mini", "mini-top", "mini-left");
        document.removeEventListener("focusin", clearFocus);
        document.removeEventListener("scroll", clearFocus, true);
        window.removeEventListener("resize", clearFocus);
      }
    };
  }, [small]);
}

/**
 * Opens the small player whole, once the page under it has asked. By then
 * Autoplay, or Play from another device, may have put another in its place
 * (unpressed.ts): that's the one opened.
 */
function useExpand(of: "film" | "channel") {
  const navigate = useNavigate();
  return (key: number, address: string, state: Opened | null = null) =>
    leaveThen(() => {
      const other = stillOpen(key) ? null : openAddress(of);
      navigate(other ?? address, { state: other ? null : state });
    });
}

/** A channel's player: whole at its address, else small in a corner. */
function LiveLayer({ cameFrom }: { cameFrom: RefObject<boolean> }) {
  const watching = useWatching();
  const location = useLocation();
  const navigate = useNavigate();
  const expand = useExpand("channel");
  const at = matchPath(CHANNEL, location.pathname)?.params.channel;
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
  // Another channel, from the player, plays where this one does: here, even while Play goes to a device,
  // or, asked for here, to a player that takes no channel.
  const here = () => {
    if (currentRemote().group) return "?here";
    const goesTo = playsOn(currentRemote());
    return goesTo && (castsChannels(goesTo) || watching.whyHere === "asked") ? "?here" : "";
  };
  /** The channel moves to `target`, which becomes where Play goes (as the cast menu's choice does). */
  const moveTo = (target: Target, opened: WatchOpened) => {
    chooseTarget(target, true);
    if (opened.replaces) handOver(opened.replaces);
    navigate(`/live/watch/${watching.channel}?on=${target.id}`, {
      replace: full,
      state: { ...opened, device: target.name, session: undefined },
    });
  };
  const closed = () => closeLive(watching.key);
  const synchronized = watching.receiver || watching.stopped ? { synchronized: true } : null;
  if (on !== null)
    return (
      <Opening key={watching.key} full={full} close={closed}>
        <CastRemote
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
          onExpand={() => expand(watching.key, `/live/watch/${watching.channel}?on=${on}`)}
          onCard={() => openUnpressed(() => navigate(`/live/watch/${watching.channel}?on=${on}`))}
          // The device plays another channel: the remote follows it, small or whole where it is.
          onSwitch={(channel, opened) => {
            if (full) navigate(`/live/watch/${channel}?on=${on}`, { replace: true, state: opened });
            else openLive(channel, opened, on);
          }}
          onMove={(target, from) =>
            moveTo(target, { ...watching.opened, replaces: undefined, started: false, moveFrom: from })
          }
          // Done: the page, reached again, moves it no more, whatever plays on the first device since.
          onMoved={() => {
            if (!full) return;
            const state = { ...watching.opened, moveFrom: undefined };
            navigate(`/live/watch/${watching.channel}?on=${on}`, { replace: true, state });
          }}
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
      </Opening>
    );
  return (
    <Opening key={watching.key} full={full} close={closed}>
      <LivePlayer
        receiver={watching.receiver}
        stopped={watching.stopped}
        channel={watching.channel}
        opened={watching.opened}
        notSentTo={watching.whyHere === "asked" ? null : watching.whyHere}
        mini={!full}
        onLeave={back}
        onClose={() => {
          closeLive(watching.key);
          if (full) back();
        }}
        onExpand={() => expand(watching.key, `/live/watch/${watching.channel}`, synchronized)}
        onCard={() => openUnpressed(() => navigate(`/live/watch/${watching.channel}`, { state: synchronized }))}
        // Another channel, from the player: its address, in place of this one's.
        onSwitch={(channel, opened) => navigate(`/live/watch/${channel}${here()}`, { replace: true, state: opened })}
        // Chosen in the cast menu, small over a page that may ask before it's left:
        // staying, it plays on here, and so does what's played next.
        onCast={(target, session, opened) =>
          leaveThen(
            () => moveTo(target, { ...opened, replaces: session ?? undefined }),
            () => chooseTarget(null),
          )
        }
        onGuide={() => navigate("/live")}
      />
    </Opening>
  );
}

/**
 * What's said where the player didn't load, or failed, while its address is
 * open. Left, or small already, it's closed: there's no player to carry on,
 * and playing the title again asks for its code again.
 */
function NotLoaded({
  full,
  close,
  failed,
  children,
}: {
  failed?: (notice: ReactNode) => void;
  full: boolean;
  close: () => void;
  children: ReactNode;
}) {
  const { t } = useTranslation("player");
  const wasFull = useRef(false);
  useEffect(() => failed?.(children), []);
  useEffect(() => {
    if (full) wasFull.current = true;
    else {
      if (!wasFull.current) announce(t("layer.closed"));
      close();
    }
    // Only as its address is left.
  }, [full]);
  return full ? children : null;
}

/** One opening of a player: its code loads as it's drawn. `full`, over the whole window, not small in a corner. */
function Opening({
  full,
  close,
  failed,
  children,
}: {
  failed?: (notice: ReactNode) => void;
  full: boolean;
  close: () => void;
  children: ReactNode;
}) {
  const { t } = useTranslation("player");
  const notLoaded = (notice: ReactNode) => (
    <NotLoaded full={full} close={close} failed={failed}>
      {notice}
    </NotLoaded>
  );
  return (
    <LoadBoundary what={t("layer.what")} wrapFailure={notLoaded}>
      <Suspense fallback={full && <Starting />}>{children}</Suspense>
    </LoadBoundary>
  );
}

/** A film's or an episode's player. */
function FilmLayer({ cameFrom }: { cameFrom: RefObject<boolean> }) {
  const current = usePlaying();
  const incoming = useIncoming();
  return [current, incoming].map(
    (playing) =>
      playing && <Film key={playing.key} playing={playing} staged={playing === incoming} cameFrom={cameFrom} />,
  );
}

function Film({ playing, staged, cameFrom }: { playing: Playing; staged: boolean; cameFrom: RefObject<boolean> }) {
  const location = useLocation();
  const navigate = useNavigate();
  const expand = useExpand("film");
  const at = matchPath(FILM, location.pathname)?.params.work;
  const full = !staged && at === playing.work;
  useSmall(!staged && !full);
  // Back where the player was opened from; else the work's page.
  const back = () => {
    if (cameFrom.current) navigate(-1);
    else navigate(`/works/${playing.work}`);
  };
  const close = () => {
    closePlayer(playing.key);
    if (full) back();
  };
  return (
    <Opening
      full={full}
      failed={(notice) => {
        if (!playing.receiver) return;
        const opened = location.state as Opened | null;
        if (full && opened?.synchronized) loadFailures.set(opened, notice);
        playing.receiver.fail();
      }}
      close={() => {
        if (!playing.receiver) closePlayer(playing.key);
      }}
    >
      <PlayerPage
        work={playing.work}
        opened={playing.opened}
        list={playing.list}
        receiver={playing.receiver}
        staged={staged}
        mini={!full}
        onLeave={back}
        onClose={close}
        onMoved={(said) => {
          announce(worded(said));
          close();
        }}
        onExpand={(title) =>
          expand(
            playing.key,
            `/play/${playing.work}`,
            playing.receiver && !playing.receiver.original ? { synchronized: true } : title ? { title } : null,
          )
        }
      />
    </Opening>
  );
}
