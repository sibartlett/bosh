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
  goingOfWants,
  openRequestsOf,
  stateWords,
  whoAsked,
  useMe,
  useRequestOptions,
  useShownRequests,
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
  const subject: Subject = { work: work.id, kind: "movie", title: work.title, library: work.library?.id };
  const requests = useShownRequests(me);
  const film = work.kind === "movie";
  const options = useRequestOptions();
  const own = openRequestsOf(requests, work.id, me)[0];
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
  return { lead: can ? <RequestButton subject={subject} size="page" pageStart /> : null, remove: null };
}

/** A show's seasons with episodes missing, its own (specials apart). */
export function missingSeasons(show: ShowDetail): { number: number; missing: number; all: boolean }[] {
  return show.seasons
    .filter((s) => s.number !== SPECIALS && s.missing > 0)
    .map((s) => ({ number: s.number, missing: s.missing, all: s.copied === 0 }));
}

/**
 * The request of the profile's (or anyone's, for an administrator) that
 * asks for season `number`. A whole show's doesn't ask for its specials,
 * unless they were asked for beside it.
 */
function requestForSeason(requests: RequestView[], number: number): RequestView | undefined {
  return requests.find((r) => (r.episodes === "all" && number !== SPECIALS) || r.seasons.includes(number));
}

/**
 * What `asked` covers, for a season's box: its state and Remove request are
 * the whole request's, not the season's own. Nothing for a request for that
 * season alone, which its tab already names.
 */
function whatElseAsked(asked: RequestView): string | null {
  return asked.episodes === "seasons" && asked.seasons.length === 1 ? null : whatAsked(asked);
}

/** The quiet Request in a show's hero: its choice lists the seasons with episodes missing, not yet asked for. */
export function ShowRequest({ show }: { show: ShowDetail }) {
  const me = useMe();
  const requests = openRequestsOf(useShownRequests(me), show.id, me);
  const missing = missingSeasons(show).filter((s) => !requestForSeason(requests, s.number));
  const subject: Subject = { work: show.id, kind: "show", title: show.title, library: show.library?.id };
  if (missing.length === 0) return null;
  return <RequestButton subject={subject} size="quiet" show={{ missing }} />;
}

/**
 * A season's tile's mark: "Not here", "Partly here", or the request's
 * state. Specials are marked only once asked for: few shows have them all.
 */
export function useSeasonMarks(show: ShowDetail): Map<number, { text: string; asked: boolean; absent: boolean }> {
  const me = useMe();
  const { t } = useTranslation("requests");
  const requests = openRequestsOf(useShownRequests(me), show.id, me);
  const subject: Subject = { work: show.id, kind: "show", title: show.title, library: show.library?.id };
  const can = useCanRequest(subject);
  const marks = new Map<number, { text: string; asked: boolean; absent: boolean }>();
  for (const s of show.seasons) {
    if (s.missing === 0) continue;
    const absent = s.copied === 0;
    const asked = requestForSeason(requests, s.number);
    // Marked where it can be requested, or once it is.
    if (!asked && (!can || s.number === SPECIALS)) continue;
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
  const requests = openRequestsOf(useShownRequests(me), show.id, me);
  const subject: Subject = { work: show.id, kind: "show", title: show.title, library: show.library?.id };
  const can = useCanRequest(subject);
  const missing = !!season && season.missing > 0;
  const asked = missing ? requestForSeason(requests, number) : undefined;
  return { number, season, asked, subject, shown: missing && (!!asked || can) };
}

export type SeasonBox = ReturnType<typeof useSeasonBox>;

/**
 * The box after a season's bar: "2 episodes aren't here" with Request
 * season 2, or the request's state with Remove request; said once there,
 * not on each missing episode.
 */
export function SeasonRequest({ show, box }: { show: ShowDetail; box: SeasonBox }) {
  const me = useMe();
  const { t } = useTranslation("requests");
  const { number, season, asked, shown, subject } = box;
  const mayAgain = useMayAskAgain();
  if (!season || !shown) return null;
  const words = asked ? stateWords(asked, { admin: isAdmin(me) }) : null;
  // Only who made it: others who share some of what it wants may not have asked for all it covers.
  const who = asked && whoAsked(asked, me, [asked.profile]);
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
          <RemoveRequest request={asked} title={show.title} me={me} />
        </>
      ) : (
        <>
          <p>
            <strong>{t("missingEpisodes", { count: season.missing })}</strong>
          </p>
          <RequestButton
            subject={subject}
            size="page"
            label={number === SPECIALS ? t("requestSpecials") : t("requestSeason", { number })}
            show={{ missing: [{ number, missing: season.missing, all: season.copied === 0 }] }}
            direct={{ seasons: [number] }}
          />
        </>
      )}
    </div>
  );
}
