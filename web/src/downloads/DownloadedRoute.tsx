// A download kept here, played in the online app (`/play/:work/downloaded`,
// specs/web.md#offline-downloads): Play where Bosh can't be reached, or
// the ▾'s "Play the downloaded copy". One plays at a time, so what streams
// stops; leaving goes back to where it was opened from. While Bosh answers
// it offers Stream instead, and an episode's end plays the next episode:
// its download where that's kept here, else its stream.
import { lazy, Suspense, useEffect } from "react";
import { useLocation, useNavigate, useParams } from "react-router";
import { useQueryClient, type QueryClient } from "@tanstack/react-query";
import { withWords } from "../i18n";
import { reachable, useAnswers } from "../offline/reach";
import type { DownloadedChoice } from "../play";
import { closeLive, closePlayer, type Opened } from "../player/store";
import { playable, seasonQuery } from "../shows/progress";
import type { Kept } from "./kept";
import { downloadedPath } from "./playHere";

const OfflinePlayer = lazy(() =>
  withWords(
    import("./OfflinePlayer").then((m) => ({ default: m.OfflinePlayer })),
    ["player"],
  ),
);

/** An episode, by its season and number. */
interface Episode {
  id: string;
  season: number;
  number: number;
}

/** The episode after `kept`'s that can be played: later in its season, else the next season's first. */
export async function episodeAfter(client: QueryClient, kept: Kept): Promise<Episode | null> {
  const show = kept.show;
  if (!show || show.season == null || show.number == null) return null;
  const season = (number: number) => client.fetchQuery(seasonQuery(show.id, number)).catch(() => null);
  const now = await season(show.season);
  const later = (now?.episodes ?? [])
    .filter((e) => (e.number ?? 0) > (show.number ?? 0) && playable(e))
    .sort((a, b) => (a.number ?? 0) - (b.number ?? 0))[0];
  if (later) return { id: later.id, season: show.season, number: later.number ?? 0 };
  // Specials (season 0) are never followed by season 1.
  if (show.season === 0) return null;
  const first = (await season(show.season + 1))?.episodes.find(playable);
  return first ? { id: first.id, season: show.season + 1, number: first.number ?? 0 } : null;
}

/** Where an episode comes in its show. */
const order = (season: number, number: number) => season * 100_000 + number;

/**
 * What plays after an episode while Bosh answers: the next download kept
 * here where it comes first (one the server can't play now among them),
 * else the next episode's stream; null for nothing.
 */
export function nextToPlay(
  keptNext: Kept | null,
  next: Episode | null,
): { download: string } | { stream: string } | null {
  const show = keptNext?.show;
  if (keptNext && show && (!next || order(show.season ?? 0, show.number ?? 0) <= order(next.season, next.number)))
    return { download: keptNext.work };
  return next ? { stream: next.id } : null;
}

export function DownloadedRoute({ profile }: { profile: string }) {
  const { work = "" } = useParams();
  const location = useLocation();
  const navigate = useNavigate();
  const online = useAnswers();
  const client = useQueryClient();
  // One plays at a time: what streamed, a film or a channel, stops.
  useEffect(() => {
    closePlayer();
    closeLive();
  }, [work]);
  // Back where it was opened from; else (opened at its address, or after autoplay) the work's page.
  const back = (location.state as DownloadedChoice | null)?.back === true;
  const leave = () => (back ? void navigate(-1) : void navigate(`/works/${work}`, { replace: true }));
  // Its stream in its place, leaving to where this was opened from; the work's own title names it.
  const stream = (to: string, opened: Opened) =>
    void navigate(`/play/${to}`, { replace: true, state: { ...opened, back } satisfies Opened });
  return (
    <Suspense fallback={<section className="player" aria-busy="true" />}>
      <OfflinePlayer
        profile={profile}
        work={work}
        online={online}
        pathOf={downloadedPath}
        leave={leave}
        onStream={(at) => stream(work, { start_ms: at })}
        playNext={async (kept, keptNext) => {
          // Asked afresh: the answer every 10 seconds may be out of date by the end.
          if (!(await reachable())) return false;
          const plays = nextToPlay(keptNext, await episodeAfter(client, kept));
          if (!plays) return false;
          if ("download" in plays)
            void navigate(downloadedPath(plays.download), {
              replace: true,
              state: { back } satisfies DownloadedChoice,
            });
          else stream(plays.stream, { resume: true });
          return true;
        }}
      />
    </Suspense>
  );
}
