// A download kept here, played in the online app (`/play/:work/downloaded`,
// specs/web.md#play-and-a-download): Play where Bosh can't be reached, or
// the ▾'s "Play the downloaded copy". One plays at a time, so what streams
// stops; leaving goes back to where it was opened from. While Bosh answers
// it offers Stream instead, and an episode's end with nothing more of the
// show kept here streams the next.
import { lazy, Suspense, useEffect } from "react";
import { useLocation, useNavigate, useParams } from "react-router";
import { api, call } from "../api";
import { withWords } from "../i18n";
import { useAnswers } from "../offline/reach";
import type { DownloadedChoice } from "../play";
import { closeLive, closePlayer, type Opened } from "../player/store";
import { playable } from "../shows/progress";
import type { Kept } from "./kept";
import { downloadedPath } from "./playHere";

const OfflinePlayer = lazy(() =>
  withWords(
    import("./OfflinePlayer").then((m) => ({ default: m.OfflinePlayer })),
    ["player"],
  ),
);

/** The episode after `kept`'s that can be played: later in its season, else the next season's first. */
export async function episodeAfter(kept: Kept): Promise<string | null> {
  const show = kept.show;
  if (!show || show.season == null || show.number == null) return null;
  const season = (number: number) =>
    call(api.GET("/api/v1/shows/{id}/seasons/{number}", { params: { path: { id: show.id, number } } })).catch(
      () => null,
    );
  const now = await season(show.season);
  const later = (now?.episodes ?? [])
    .filter((e) => (e.number ?? 0) > (show.number ?? 0) && playable(e))
    .sort((a, b) => (a.number ?? 0) - (b.number ?? 0))[0];
  if (later) return later.id;
  // Specials (season 0) are never followed by season 1.
  if (show.season === 0) return null;
  const following = await season(show.season + 1);
  return following?.episodes.find(playable)?.id ?? null;
}

export function DownloadedRoute({ profile }: { profile: string }) {
  const { work = "" } = useParams();
  const location = useLocation();
  const navigate = useNavigate();
  const online = useAnswers();
  const fromStart = (location.state as DownloadedChoice | null)?.fromStart === true;
  // One plays at a time: what streamed, a film or a channel, stops.
  useEffect(() => {
    closePlayer();
    closeLive();
  }, [work]);
  // Back where it was opened from; opened at its address, the work's page.
  const leave = () => (location.key !== "default" ? void navigate(-1) : void navigate(`/works/${work}`));
  const stream = (to: string, opened: Opened) => void navigate(`/play/${to}`, { replace: true, state: opened });
  return (
    <Suspense fallback={<section className="player" aria-busy="true" />}>
      <OfflinePlayer
        profile={profile}
        work={work}
        fromStart={fromStart}
        online={online}
        pathOf={downloadedPath}
        leave={leave}
        onStream={(at, title) => stream(work, { title, start_ms: at })}
        streamNext={async (kept) => {
          const next = await episodeAfter(kept);
          if (next) stream(next, { title: kept.show?.title, resume: true });
          return !!next;
        }}
      />
    </Suspense>
  );
}
