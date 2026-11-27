// The player's layer (DESIGN.md#the-player): over the whole window at
// `/play/:work`, and in a corner of the page once the person leaves it
// while it plays, until it's closed. It sits beside the pages rather than
// in one, so the video carries on from page to page. The player's code
// (and hls.js with it) loads only once something is played
// (specs/web.md#performance).
import { useTranslation } from "react-i18next";
import { lazy, Suspense, useEffect, useRef } from "react";
import { matchPath, useLocation, useNavigate, useParams } from "react-router";
import { withWords } from "../i18n";
import { LoadBoundary, Spinner } from "../ui";
import { closePlayer, openPlayer, usePlaying, type Opened } from "./store";

const PlayerPage = lazy(() => withWords(import("../Player").then((m) => ({ default: m.PlayerPage })), ["player"]));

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

/** Where the player is drawn: whole at its address, else small in a corner. */
export function PlayerLayer() {
  const { t } = useTranslation(["common", "player"]);
  const playing = usePlaying();
  const location = useLocation();
  const navigate = useNavigate();
  const at = matchPath("/play/:work", location.pathname)?.params.work;
  const full = !!playing && at === playing.work;
  // The page the player was opened from, if it was opened from one here.
  const cameFrom = useRef(false);
  useEffect(() => {
    if (!at) cameFrom.current = true;
  }, [at]);
  // Signing out, or a session that ends, leads to sign-in: what played
  // there stops, and isn't left for whoever signs in next.
  const signedOut = location.pathname === "/sign-in" || location.pathname === "/setup" || location.pathname.startsWith("/setup/");
  useEffect(() => {
    if (signedOut) closePlayer();
  }, [signedOut]);
  // A test takes the layer away: what played stops.
  useEffect(() => () => closePlayer(), []);
  useEffect(() => {
    document.body.classList.toggle("has-mini", !!playing && !full);
    return () => document.body.classList.remove("has-mini");
  }, [playing, full]);
  if (!playing || signedOut) return null;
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
            <p className="fixed inset-0 z-[35] flex items-center justify-center gap-3 bg-night text-on-night-soft" aria-busy="true">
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
