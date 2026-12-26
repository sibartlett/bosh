// Titles that aren't here (specs/automation.md#titles-that-arent-here,
// DESIGN.md#requests): as a card, its poster through the
// server, title and year, "Not here" (or the person's part), and Request
// under it; and its own page, a work's page without the library: the
// poster blurred behind and sharp at its right, the facts, the overview,
// then Request or its state, My List and Remove request. Once requested
// its work is here, placed in its library: the page goes on to the work's.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useLayoutEffect, useRef, useState, type MouseEvent } from "react";
import { useTranslation } from "react-i18next";
import { Link, Navigate, useLocation, useParams } from "react-router";
import { api, call, Failure } from "../api";
import { libraryKindOf, MissingArt, Picture } from "../browse";
import { longDate } from "../format";
import { NothingHere } from "../nothingHere";
import { SearchBack } from "../SearchBack";
import {
  announce,
  BareButton,
  Icon,
  kindIcon,
  PHONE,
  Problem,
  Skeleton,
  Unseen,
  useMediaQuery,
  usePageTitle,
} from "../ui";
import { Sheet, WorkHero } from "../work";
import {
  askedFor,
  notHerePath,
  notHereQuery,
  REQUESTS,
  stateWords,
  useMe,
  useRequestNow,
  useShownRequests,
  type NotHereCard as Card,
  type NotHerePage as Page,
  type RequestView,
} from "./data";
import { Asks, CardBar, RequestButton, RequestLine } from "./Request";
import "../work.css";

/** A poster through the server, at a card's width. */
function posterAt(address: string, width: number): string {
  return `${address}${address.includes("?") ? "&" : "?"}width=${width}`;
}

/** The poster of a title that isn't here, or the missing art of its kind. */
export function NotHerePoster({ card, width = 480 }: { card: Pick<Card, "poster" | "kind">; width?: number }) {
  const [failed, setFailed] = useState(false);
  if (!card.poster || failed) return <MissingArt icon={kindIcon(libraryKindOf(card.kind))} />;
  return <Picture src={posterAt(card.poster.address, width)} onError={() => setFailed(true)} />;
}

/**
 * A title that isn't here, as a card: it opens the title's page, never a
 * library's; Request (or, once asked, its state) under it. `plain` leaves
 * out "Not here", where every card is (Requests' rows).
 */
export function NotHereCardView({
  card,
  part,
  plain = false,
  searchFrom,
}: {
  card: Card;
  part?: string;
  plain?: boolean;
  searchFrom?: string;
}) {
  const { t } = useTranslation("requests");
  // Request pressed: once it gives way to the request's state, the poster
  // takes the focus it had (or lost while busy), so a remote stays here.
  const { asked, offered, wentTo, box, onClickCapture, ask } = useAskedHere(card.kind, card.tmdb, ".entry");
  const year = card.year ?? null;
  // Its state is under the card, and a part ("Out 12 March") takes Not here's place.
  const unseen = asked ? stateWords(asked, { admin: false }).short : part != null && !plain && t("notHere");
  const to = asked ? `/works/${asked.work}` : notHerePath(card);
  const caption = [year, part ?? (asked || plain ? null : t("notHere"))].filter((x) => x != null && x !== "");
  return (
    <div className="rq-card" ref={box} onClickCapture={onClickCapture}>
      <Link className="entry" to={to} state={searchFrom ? { searchFrom } : null}>
        <span className="cover">
          <NotHerePoster card={card} />
          <CardBar request={asked ?? undefined} />
        </span>
        <strong dir="auto">{card.title}</strong> <small>{caption.join(" · ")}</small>
        <Unseen>{unseen}</Unseen>
      </Link>
      {asked ? (
        <RequestLine request={asked} />
      ) : (
        // What a show's request leaves to ask for is by season, on its page.
        (offered || card.kind === "show") && (
          <RequestButton
            subject={{ tmdb: card.tmdb, kind: card.kind, title: card.title, wentTo }}
            size="card"
            show={card.kind === "show" ? { seasons: [] } : undefined}
            {...ask}
          />
        )
      )}
    </div>
  );
}

/** `/not-here/:kind/:tmdb`: a title that isn't here, for a profile shown them; else Nothing here. */
export function NotHerePage() {
  const { kind = "", tmdb = "" } = useParams();
  const title = useQuery({ ...notHereQuery(kind, tmdb), retry: false });
  usePageTitle(title.data?.title);
  const error = title.error;
  // Here after all: its work's page.
  if (error instanceof Failure && error.status === 409 && typeof error.details.work === "string")
    return <Navigate to={`/works/${error.details.work}`} replace />;
  if ((error instanceof Failure && error.status === 404) || !["movie", "show"].includes(kind)) return <NothingHere />;
  if (error && !title.data) return <Problem error={error} retry={() => void title.refetch()} />;
  if (!title.data) {
    return (
      <div className="title" aria-busy="true">
        <Skeleton className="film-banner" />
      </div>
    );
  }
  return <Loaded key={`${kind}/${tmdb}`} page={title.data} />;
}

function Loaded({ page }: { page: Page }) {
  const { t } = useTranslation("requests");
  const wide = !useMediaQuery(PHONE);
  const client = useQueryClient();
  const searchFrom = (useLocation().state as { searchFrom?: string } | null)?.searchFrom;
  const [made, setMade] = useState<RequestView | null>(null);
  const [listed, setListed] = useState(page.my_list);
  const list = useMutation({
    mutationFn: (to: boolean) =>
      call(
        api.PUT("/api/v1/not-here/{kind}/{tmdb}/my-list", {
          params: { path: { kind: page.kind, tmdb: page.tmdb } },
          body: { listed: to },
        }),
      ),
    onSuccess: (answer) => {
      setListed(answer.listed);
      announce(answer.listed ? t("list.added", { title: page.title }) : t("list.removed", { title: page.title }));
      void client.invalidateQueries({ queryKey: ["my-list"] });
      void client.invalidateQueries({ queryKey: ["home"] });
      void client.invalidateQueries({ queryKey: [REQUESTS, "not-here"] });
    },
  });
  // Requested, its work is here: its page follows it, from its library.
  if (made) return <Navigate to={`/works/${made.work}`} replace state={searchFrom ? { searchFrom } : null} />;
  const comes = page.date && Date.parse(page.date) > Date.now() ? t("state.out", { date: longDate(page.date) }) : null;
  const facts = [
    page.year != null ? String(page.year) : null,
    page.kind === "show"
      ? page.seasons?.length
        ? t("page.seasons", { count: page.seasons.length })
        : t("page.show")
      : t("page.film"),
    comes,
  ].filter((x): x is string => !!x);
  const actions = (
    <div className="sheet-actions rq-actions" data-start-row="">
      <RequestButton
        subject={{ tmdb: page.tmdb, kind: page.kind, title: page.title }}
        size="page"
        pageStart
        show={page.kind === "show" ? { seasons: page.seasons ?? [] } : undefined}
        onRequested={setMade}
      />
      <Asks error={list.error?.message}>
        <BareButton
          className="sheet-secondary"
          aria-pressed={listed}
          disabled={list.isPending}
          onClick={() => list.mutate(!listed)}
        >
          <Icon name={listed ? "check" : "plus"} />
          {listed ? t("list.inMyList") : t("list.myList")}
        </BareButton>
      </Asks>
    </div>
  );
  const poster = page.poster
    ? { address: page.poster.address, hash: page.poster.hash ?? "", width: null, height: null }
    : null;
  return (
    <article className="title rq-page">
      <WorkHero
        work={{
          title: page.title,
          backdrop: null,
          poster,
          logo: null,
          logo_tone: null,
          library: null,
          summary: page.overview,
        }}
        wide={wide}
        back={<SearchBack art>{<BackLink />}</SearchBack>}
        facts={
          <p className="sheet-facts">
            {facts.map((fact) => (
              <span key={fact}>{fact}</span>
            ))}
            <span className="rq-not-here">{t("notHere")}</span>
          </p>
        }
        actions={actions}
        aside={
          <div className="rq-poster">
            <NotHerePoster card={page} />
          </div>
        }
      />
      <Sheet notice={null} story={wide ? null : page.overview} />
    </article>
  );
}

/** Back, to wherever the title was met. */
function BackLink() {
  const { t } = useTranslation("requests");
  return (
    <button type="button" className="back on-art" onClick={() => history.back()}>
      <Icon name="left" />
      {t("page.back")}
    </button>
  );
}

/**
 * Under a box set's film that isn't here: Request, or, once asked, its
 * state. The frame stays empty until a copy arrives; the request is
 * known by the film's TMDB id.
 */
export function MissingFilmRequest({ tmdb, title }: { tmdb: string; title: string }) {
  // Request gives way to the state line, which takes its focus (or the
  // focus lost while it was busy), so it isn't left on the page.
  const { asked, made, offered, wentTo, box, onClickCapture, ask } = useAskedHere("movie", tmdb, ".rq-line");
  return (
    <div ref={box} className="contents" onClickCapture={onClickCapture}>
      {asked ? (
        <RequestLine request={asked} focusable={!!made} />
      ) : (
        offered && <RequestButton subject={{ tmdb, kind: "movie", title, wentTo }} size="card" {...ask} />
      )}
    </div>
  );
}

/**
 * A title's request, where Request is pressed for it: asked for here, as
 * the list now has it (until the list it's in is asked for again), or
 * before this was drawn (drawn again from its cache, on Back). Once
 * Request, pressed, gives way to the state, `focus` in `box` takes the
 * focus it had (or lost while busy); what takes it says the state, so the
 * request isn't announced as well.
 */
function useAskedHere(kind: string, tmdb: string, focus: string) {
  const me = useMe();
  const [made, setMade] = useState<RequestView | null>(null);
  const now = useRequestNow(made, me);
  const requests = useShownRequests(me).filter((r) => r.kind === kind && r.tmdb === tmdb);
  const { asked: before, offered, wentTo } = askedFor(requests, null, me);
  const box = useRef<HTMLDivElement>(null);
  const pressed = useRef(false);
  // Not one whose title has come and gone since: it can be asked for again.
  const asked = (now?.state === "gone" ? null : now) ?? before ?? null;
  // Asked for again, it's shown once the list has it anew.
  const shown = !!asked;
  useLayoutEffect(() => {
    if (!made || !shown || !pressed.current) return;
    pressed.current = false;
    if (focusWithin(box.current)) box.current?.querySelector<HTMLElement>(focus)?.focus();
  }, [made, shown, focus]);
  return {
    asked,
    made,
    offered,
    wentTo,
    box,
    onClickCapture: (e: MouseEvent) => {
      if ((e.target as Element).closest(".rq-control")) pressed.current = true;
    },
    ask: { onRequested: setMade, saysItself: () => pressed.current && focusWithin(box.current) },
  };
}

/** Whether the focus is in `box`, or was lost from it (to the page): where a press there may move it. */
function focusWithin(box: HTMLElement | null): boolean {
  const at = document.activeElement;
  return !at || at === document.body || !!box?.contains(at);
}
