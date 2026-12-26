// A request on a work's page (DESIGN.md#requests): a film
// with no copy here offers Request, or, once asked, its state in Request's
// place and Remove request beside My List. A show here with seasons that
// aren't offers a quiet Request whose choice lists them, marks each
// season's tile, and says in a season's panel (the specials' too) how many
// episodes aren't here, with Request season N or the state, once there.
import { useQuery } from "@tanstack/react-query";
import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { isAdmin, type Me, type WorkDetail } from "../api";
import { Icon, cx } from "../ui";
import { SPECIALS, type ShowDetail } from "../shows/episodes";
import {
  askedFor,
  follows,
  goingOfWants,
  placesFor,
  stateWords,
  whoAsked,
  useMe,
  useRequestOptions,
  useRequestsOf,
  wantedQuery,
  whatAsked,
  type RequestView,
} from "./data";
import {
  AgainButton,
  RemoveRequest,
  RequestButton,
  RequestState,
  StateBar,
  useCanRequest,
  useMayAskAgain,
  type Subject,
} from "./Request";

/** What a work's page draws of a request: its lead (Request or the state), and Remove. */
export interface WorkRequestParts {
  lead: ReactNode;
  remove: ReactNode;
}

/**
 * A film's request parts: none for a film here; else Request, or the
 * state of the profile's request (or anyone's, for an administrator), or
 * of the wants others made.
 */
export function useFilmRequest(work: WorkDetail, me: Me | undefined): WorkRequestParts {
  const film = work.kind === "movie";
  const options = useRequestOptions();
  const { asked: own, offered, wentTo } = askedFor(useRequestsOf(work.id, me), null, me);
  const subject: Subject = { work: work.id, kind: "movie", title: work.title, library: work.library?.id, wentTo };
  const absent = film && work.copies.length === 0;
  const wants = useQuery({ ...wantedQuery(work.id), enabled: absent && !own && options !== undefined });
  const going = own ? null : goingOfWants(wants.data?.wants ?? []);
  const can = useCanRequest(subject);
  if (!absent) return { lead: null, remove: null };
  if (own)
    return {
      lead: (
        <div className="rq-state-slot">
          <RequestState request={own} subject={subject} date={work.date} />
        </div>
      ),
      remove: <RemoveRequest request={own} title={work.title} me={me} />,
    };
  if (going)
    return {
      lead: (
        <div className="rq-state-slot">
          <RequestState
            request={{ ...going, episodes: "all", library: work.library?.id ?? "" }}
            subject={subject}
            plain
          />
        </div>
      ),
      remove: null,
    };
  return { lead: can && offered ? <RequestButton subject={subject} size="page" pageStart /> : null, remove: null };
}

/** A show's seasons with episodes missing, its own (specials apart). */
export function missingSeasons(show: ShowDetail): { number: number; missing: number; all: boolean }[] {
  return show.seasons
    .filter((s) => s.number !== SPECIALS && s.missing > 0)
    .map((s) => ({ number: s.number, missing: s.missing, all: s.copied === 0 }));
}

/**
 * What `asked` covers, for a season's box: its state and Remove request are
 * the whole request's, not the season's own. Nothing for a request for that
 * season alone, which its tab already names.
 */
function whatElseAsked(asked: RequestView): string | null {
  return asked.episodes === "seasons" && asked.seasons.length === 1 ? null : whatAsked(asked);
}

/** The quiet Request in a show's hero: its choice lists the seasons with episodes missing, not yet asked for or gone since. */
export function ShowRequest({ show }: { show: ShowDetail }) {
  const me = useMe();
  const requests = useRequestsOf(show.id, me);
  const places = placesFor(useRequestOptions(), "show");
  const home = show.library?.id;
  const offered = missingSeasons(show).flatMap((s) => {
    const { offered, wentTo } = askedFor(requests, s.number, me);
    return offered ? [{ ...s, library: places.some((p) => p.library === wentTo) ? wentTo : home }] : [];
  });
  // One choice goes to one library: a season that went to another is asked for in its own box.
  const library = offered.some((s) => s.library === home) ? home : offered[0]?.library;
  const missing = offered.filter((s) => s.library === library);
  const subject: Subject = { work: show.id, kind: "show", title: show.title, library };
  if (missing.length === 0) return null;
  // Its coming episodes are on their way with a request that follows it, or go where the show is.
  const following = requests.some((r) => r.profile === me?.profile.id && follows(r));
  return (
    <RequestButton subject={subject} size="quiet" show={{ missing, withoutComing: following || library !== home }} />
  );
}

/**
 * A season's tile's mark: "Not here", "Partly here", or the request's
 * state. Specials are marked only once asked for: few shows have them all.
 */
export function useSeasonMarks(show: ShowDetail): Map<number, { text: string; asked: boolean; absent: boolean }> {
  const me = useMe();
  const { t } = useTranslation("requests");
  const requests = useRequestsOf(show.id, me);
  const subject: Subject = { work: show.id, kind: "show", title: show.title, library: show.library?.id };
  const can = useCanRequest(subject);
  const marks = new Map<number, { text: string; asked: boolean; absent: boolean }>();
  for (const s of show.seasons) {
    if (s.missing === 0) continue;
    const absent = s.copied === 0;
    const { asked, offered } = askedFor(requests, s.number, me);
    // Marked where it can be requested, or once it is.
    if (!asked && (!can || !offered || s.number === SPECIALS)) continue;
    const text = asked ? stateWords(asked, { admin: isAdmin(me) }).short : absent ? t("notHere") : t("partlyHere");
    marks.set(s.number, { text, asked: !!asked, absent });
  }
  return marks;
}

/**
 * What a season's box shows: the season, its request if one is open, and
 * whether the box is drawn at all. Worked out once by its season, which
 * passes it to `SeasonRequest`.
 */
export function useSeasonBox(show: ShowDetail, number: number) {
  const me = useMe();
  const season = show.seasons.find((s) => s.number === number);
  const requests = useRequestsOf(show.id, me);
  const { asked, offered: again, wentTo } = askedFor(requests, number, me);
  const subject: Subject = { work: show.id, kind: "show", title: show.title, library: show.library?.id, wentTo };
  const missing = !!season && season.missing > 0;
  const offered = useCanRequest(subject) && again;
  return { number, season, asked, offered, subject, shown: missing && (!!asked || offered) };
}

export type SeasonBox = ReturnType<typeof useSeasonBox>;

/**
 * The box after a season's bar: "2 episodes aren't here" with Request
 * season 2, or the request's state with Remove request, and Request season 2
 * where some of it came and has gone; said once there, not on each missing
 * episode.
 */
export function SeasonRequest({ show, box }: { show: ShowDetail; box: SeasonBox }) {
  const me = useMe();
  const { t } = useTranslation("requests");
  const { number, season, asked, offered, shown, subject } = box;
  const mayAgain = useMayAskAgain();
  if (!season || !shown) return null;
  const words = asked ? stateWords(asked, { admin: isAdmin(me) }) : null;
  // Only who made it: others who share some of what it wants may not have asked for all it covers.
  const who = asked && whoAsked(asked, me, [asked.profile]);
  const request = (
    <RequestButton
      subject={subject}
      size="page"
      label={number === SPECIALS ? t("requestSpecials") : t("requestSeason", { number })}
      direct={{ seasons: [number] }}
    />
  );
  return (
    <div className={cx("rq-season", words && `is-${words.tone}`)}>
      <Icon name={words?.icon ?? "request"} />
      {asked ? (
        <>
          <p>
            <strong>{words?.head}</strong>
            <StateBar request={asked} label={words?.head ?? ""} />
            <span>{[words?.sub, whatElseAsked(asked), who].filter(Boolean).join(" · ")}</span>
          </p>
          {asked.state === "failed" && mayAgain && <AgainButton request={asked} title={show.title} />}
          {offered && request}
          <RemoveRequest request={asked} title={show.title} me={me} />
        </>
      ) : (
        <>
          <p>
            <strong>{t("missingEpisodes", { count: season.missing })}</strong>
          </p>
          {request}
        </>
      )}
    </div>
  );
}
