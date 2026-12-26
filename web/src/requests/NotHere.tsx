// Cards and requests for titles outside the library (specs/automation.md#titles-that-arent-here).
import { useLayoutEffect, useRef, useState, type MouseEvent } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { libraryKindOf, MissingArt, Picture } from "../browse";
import { kindIcon, Unseen } from "../ui";
import {
  askedFor,
  notHerePath,
  stateWords,
  useMe,
  useRequestNow,
  useShownRequests,
  type NotHereCard as Card,
  type RequestView,
} from "./data";
import { CardBar, RequestButton, RequestLine } from "./Request";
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
