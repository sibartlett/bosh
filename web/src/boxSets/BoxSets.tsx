// Box sets (DESIGN.md#box-sets; mockups/web/box-sets.js): a movie
// library's Box sets tab, a box set's page with the films the server
// doesn't have as empty frames, the "Part of" strip on a film's page, and
// the administrators' editor (its poster and backdrop, and hiding it). A
// box set is drawn as a collection is: its cover the server's picture. The server has
// applied the profile's limits: a limited profile reads only the films it
// may watch, without the ones that aren't here or how many there are.
import { SearchBack } from "../SearchBack";
import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useId, useState } from "react";
import { Trans, useTranslation } from "react-i18next";
import { Link, useParams } from "react-router";
import { Failure, isAdmin, type Library, type Me, type WorkInfo } from "../api";
import { GridSkeleton, MissingArt, Picture, PlayMark, POSTER_ROW } from "../browse";
import { wideWidths } from "../pictures";
import { count, duration } from "../format";
import { NothingHere } from "../nothingHere";
import { MissingFilmRequest } from "../requests/NotHere";
import { useSetCurrentLibrary } from "../shell";
import {
  EmptyState,
  Icon,
  LoadMore,
  pagesItems,
  Problem,
  Skeleton,
  Stale,
  Switch,
  VirtualList,
  buttonClass,
  usePageTitle,
} from "../ui";
import { usePlayList } from "../collections/playing";
import { onTv } from "../shell/tv";
import {
  CardFoot,
  CardMenu,
  CardWithMenu,
  type CardHandlers,
  type CardMenuProps,
  type CardNote,
} from "../collections/CardMenu";
import { useSay } from "../collections/say";
import { ArtTiles, savedPick, samePick, type Added, type ArtworkKind, type ArtworkPick } from "../collections/artwork";
import { CoverArt } from "../collections/covers";
import {
  boxSetArtworkQuery,
  boxSetQuery,
  changeBoxSet,
  filmsOf,
  libraryBoxSetsQuery,
  nextUp,
  ownTitle,
  refreshBoxSets,
  workBoxSetQuery,
  type BoxSetCard as Card,
  type BoxSetPart,
} from "./data";
import "../collections/collections.css";
import "../work.css";
import "./box-sets.css";

/** How many films: "2 of 6 films" for a profile that sees the whole server, else "2 films". */
function useFilmsLine() {
  const { t } = useTranslation("collections");
  return (set: Pick<Card, "have" | "of">) =>
    set.of != null
      ? t("boxSets.filmsOf", {
          count: set.of,
          have: count(set.have),
          shown: count(set.of),
        })
      : t("boxSets.films", { count: set.have, shown: count(set.have) });
}

/** Its cover, drawn as a collection's: TMDB's poster, one chosen, or the cover the server makes. */
export function BoxSetCover({ set, className }: { set: Pick<Card, "poster" | "have">; className?: string }) {
  return <CoverArt poster={set.poster} count={set.have} className={className} />;
}

/** A box set as a poster: its cover, its name and how many films, and its ⋯. */
export function BoxSetCard({ set, searchFrom }: { set: Card; searchFrom?: string }) {
  const { t } = useTranslation("collections");
  const me = useQueryClient().getQueryData<Me>(["me"]);
  const admin = isAdmin(me);
  const line = useFilmsLine()(set);
  const card = (handlers: CardHandlers = {}) => (
    <Link
      className={set.hidden ? "entry bs-is-hidden" : "entry"}
      to={`/box-sets/${set.id}`}
      state={searchFrom ? { searchFrom } : null}
      aria-label={t(set.hidden ? "boxSets.cardHidden" : "boxSets.card", {
        name: set.name,
        line,
      })}
      {...handlers}
    >
      <BoxSetCover set={set} />
      <strong>
        <bdi>{set.name}</bdi>
      </strong>
      <small>{line}</small>
    </Link>
  );
  // With none of its films here, a watcher's has nothing to do.
  if (set.have === 0 && !admin) return card();
  return (
    <CardWithMenu label={set.name} menu={(props) => <BoxSetCardMenu set={set} admin={admin} {...props} />}>
      {card}
    </CardWithMenu>
  );
}

/**
 * A box set's menu, as its page: Play, from the first film here not
 * watched, named as on its page; Manage holds Edit, where its poster and
 * backdrop are chosen. No Shuffle.
 */
function BoxSetCardMenu({ set, admin, more, onDone }: CardMenuProps & { set: Card; admin: boolean }) {
  const { t } = useTranslation("collections");
  const client = useQueryClient();
  const info = useQuery(boxSetQuery(set.id));
  const player = usePlayList();
  const [note, setNote] = useState<CardNote | null>(null);
  const films = info.data ? filmsOf(info.data.parts) : [];
  const next = nextUp(films);
  const nextFilm = next ? films[next.at] : undefined;
  // Its films are asked for as the menu opens; Play pressed before they're in waits for them.
  const play = async () => {
    try {
      const shown = info.data ? films : filmsOf((await client.fetchQuery(boxSetQuery(set.id))).parts);
      const from = nextUp(shown);
      if (!from) return setNote({ text: t("boxSets.nothingToPlay") });
      if (await player.play({ kind: "box_set", id: set.id }, shown, from.at, !set.hidden)) onDone();
      else setNote({ text: t("boxSets.nothingToPlay") });
    } catch (error) {
      setNote({ text: (error as Error).message });
    }
  };
  return (
    <CardMenu
      title={set.name}
      more={more}
      onClose={onDone}
      foot={<CardFoot note={note} />}
      manage={
        admin ? (
          <Link className="cl-menu-link" to={`/box-sets/${set.id}/edit`} onClick={onDone}>
            <Icon name="pencil" />
            <span>{t("boxSets.edit")}</span>
          </Link>
        ) : undefined
      }
      items={() =>
        set.have > 0 && (
          <button type="button" onClick={() => void play()}>
            <Icon name="play" />
            <span>
              {next?.started && nextFilm
                ? t("boxSets.playNext", { title: ownTitle(set.name, nextFilm.title) })
                : t("boxSets.play")}
            </span>
          </button>
        )
      }
    />
  );
}

function Grid({ sets, place }: { sets: Card[]; place: string }) {
  return (
    <VirtualList
      className="poster-grid bs-tab"
      role="list"
      items={sets}
      itemKey={(set) => set.id}
      estimate={POSTER_ROW}
      place={place}
    >
      {(set) => (
        <li>
          <BoxSetCard set={set} />
        </li>
      )}
    </VirtualList>
  );
}

/** A movie library's Box sets: those with two of their films here, by name; hidden ones apart, for administrators. */
export function BoxSetsTab({ library }: { library: Library }) {
  const { t } = useTranslation("collections");
  const list = useInfiniteQuery(libraryBoxSetsQuery(library.id));
  if (list.error && !list.data) return <Problem error={list.error} retry={() => void list.refetch()} />;
  if (!list.data) return <GridSkeleton count={6} />;
  const items = pagesItems(list.data, (set) => set.id);
  const shown = items.filter((set) => !set.hidden);
  const hidden = items.filter((set) => set.hidden);
  if (items.length === 0)
    return (
      <EmptyState
        icon="stack"
        title={t("boxSets.empty", { name: library.name })}
        action={
          <Link className={buttonClass("secondary")} to={`/libraries/${library.id}`}>
            {t("boxSets.browse", { name: library.name })}
          </Link>
        }
      >
        {t("boxSets.emptyBody", { name: library.name })}
      </EmptyState>
    );
  return (
    <>
      <Stale className="mb-4" error={list.isRefetchError ? list.error : null} retry={() => void list.refetch()} />
      <h2 className="sr-only">{t("boxSets.heading")}</h2>
      {shown.length > 0 && <Grid sets={shown} place={`box-sets:${library.id}`} />}
      {hidden.length > 0 && (
        <section className="bs-hidden-shelf" aria-labelledby="bs-hidden-h">
          <h2 id="bs-hidden-h">{t("boxSets.hidden")}</h2>
          <Grid sets={hidden} place={`box-sets:${library.id}:hidden`} />
        </section>
      )}
      <LoadMore list={list} />
    </>
  );
}

/** One of a box set's films: a link to it, the film whose page this is, or an empty frame for one that isn't here. */
function Part({ part, current }: { part: BoxSetPart; current?: boolean }) {
  const { t } = useTranslation("collections");
  if (part.missing) {
    const { title, year } = part.missing;
    return (
      <li
        className="entry bs-missing"
        aria-label={
          year != null ? t("boxSets.notHereLabel", { title, year }) : t("boxSets.notHereLabelNoYear", { title })
        }
      >
        <span className="cover bs-absent" aria-hidden="true">
          <Icon name="movie" />
        </span>
        <strong aria-hidden="true">
          <bdi>{title}</bdi>
        </strong>
        <small aria-hidden="true">{[year, t("boxSets.notHere")].filter((x) => x != null).join(" · ")}</small>
        {part.missing.tmdb && <MissingFilmRequest tmdb={part.missing.tmdb} title={title} />}
      </li>
    );
  }
  const work = part.work as WorkInfo;
  const poster = (
    <span className="cover">
      {work.poster ? (
        <Picture src={work.poster.address} width={work.poster.width} height={work.poster.height} />
      ) : (
        <MissingArt icon="movie" />
      )}
    </span>
  );
  if (current)
    return (
      <li className="entry bs-current" aria-current="page">
        {poster}
        <strong>
          <bdi>{work.title}</bdi>
        </strong>
        <small>{[work.year, t("boxSets.thisFilm")].filter((x) => x != null).join(" · ")}</small>
      </li>
    );
  const watched = !!work.watched;
  const { title, year } = work;
  const label =
    year != null
      ? t(watched ? "boxSets.filmLabelWatched" : "boxSets.filmLabel", {
          title,
          year,
        })
      : watched
        ? t("boxSets.filmLabelWatchedNoYear", { title })
        : title;
  return (
    <li>
      <Link className={work.available ? "entry" : "entry unavailable"} to={`/works/${work.id}`} aria-label={label}>
        {poster}
        <strong>
          <bdi>{work.title}</bdi>
        </strong>
        <small>{[work.year, watched ? t("boxSets.watched") : null].filter((x) => x != null).join(" · ")}</small>
      </Link>
    </li>
  );
}

export function BoxSetPage({ me }: { me: Me }) {
  const { id = "" } = useParams();
  return <BoxSetPage_ key={id} id={id} me={me} />;
}

function BoxSetPage_({ id, me }: { id: string; me: Me }) {
  const { t } = useTranslation("collections");
  const admin = isAdmin(me);
  const info = useQuery(boxSetQuery(id));
  const set = info.data;
  usePageTitle(set?.name);
  const library = set?.library ?? undefined;
  useSetCurrentLibrary(library?.id ?? null);
  const filmsLine = useFilmsLine();
  const player = usePlayList();
  const [note, setNote] = useState<string | null>(null);
  const [failed, setFailed] = useState<string>();
  if (info.error instanceof Failure && info.error.status === 404) return <NothingHere />;
  if (info.error && !set) return <Problem error={info.error} retry={() => void info.refetch()} />;
  if (!set)
    return (
      <div className="cl-page bs-page" aria-busy="true">
        <div className="cl-head">
          <Skeleton className="cover cl-head-art" />
          <div>
            <Skeleton className="title-bone" />
            <Skeleton className="line-bone" />
            <Skeleton className="line-bone" />
          </div>
        </div>
        <GridSkeleton count={6} />
      </div>
    );
  const films = filmsOf(set.parts);
  const next = nextUp(films);
  const nextFilm = next ? films[next.at] : undefined;
  const years = set.years
    ? set.years.from === set.years.to
      ? `${set.years.from}`
      : `${set.years.from}–${set.years.to}`
    : null;
  const facts = [filmsLine(set), years, set.runtime_minutes ? duration(set.runtime_minutes * 60_000) : null].filter(
    Boolean,
  );
  const backdrop = set.backdrop && set.backdrop.address !== failed ? set.backdrop : null;
  const play = async () => {
    if (!next) return setNote(t("boxSets.nothingToPlay"));
    setNote(null);
    // A hidden one isn't a source the queue follows (only administrators
    // see it): its films go in Up next as shown.
    try {
      if (!(await player.play({ kind: "box_set", id }, films, next.at, !set.hidden)))
        setNote(t("boxSets.nothingToPlay"));
    } catch (error) {
      setNote((error as Error).message);
    }
  };
  const back = (
    <SearchBack art={!!backdrop}>
      {library && (
        <Link className={backdrop ? "back on-art" : "back"} to={`/libraries/${library.id}/box-sets`}>
          <Icon name="left" />
          {t("boxSets.back", { name: library.name })}
        </Link>
      )}
    </SearchBack>
  );
  return (
    <div className="cl-page bs-page">
      <div className={backdrop ? "film-banner cl-banner" : "film-banner cl-banner poster-only"}>
        {backdrop && (
          <Picture
            key={backdrop.address}
            src={backdrop.address}
            width={backdrop.width}
            height={backdrop.height}
            widths={wideWidths}
            sizes="100vw"
            eager
            onError={() => setFailed(backdrop.address)}
          />
        )}
        {back}
      </div>
      <Stale className="cl-stale" error={info.isRefetchError ? info.error : null} retry={() => void info.refetch()} />
      <div className="cl-head">
        <div className="cl-head-art">
          <BoxSetCover set={set} />
        </div>
        <div className="cl-head-text">
          <h1>
            <bdi>{set.name}</bdi>
          </h1>
          <p className="cl-facts">{facts.join(" · ")}</p>
          {set.summary && (
            <p className="cl-summary" dir="auto">
              {set.summary}
            </p>
          )}
          {admin && set.hidden && (
            <div className="cl-source">
              <Icon name="eye" />
              <p>
                <span className="cl-source-name">{t("boxSets.hiddenName")}</span>
                {t("boxSets.hiddenBody")} {!onTv() && <Link to={`/box-sets/${id}/edit`}>{t("boxSets.showAgain")}</Link>}
              </p>
            </div>
          )}
          <div className="cl-actions">
            <button
              data-page-start=""
              type="button"
              className="cl-play"
              aria-disabled={!next || undefined}
              onClick={() => void play()}
            >
              <PlayMark />
              {next?.started && nextFilm
                ? t("boxSets.playNext", {
                    title: ownTitle(set.name, nextFilm.title),
                  })
                : t("boxSets.play")}
            </button>
            {admin && !onTv() && (
              <Link className="sheet-secondary" to={`/box-sets/${id}/edit`}>
                <Icon name="pencil" />
                {t("boxSets.edit")}
              </Link>
            )}
          </div>
          <p className="status-line cl-note" role="status">
            {note}
          </p>
        </div>
      </div>
      <ol className="poster-grid bs-grid" aria-label={t("boxSets.inOrder", { name: set.name })}>
        {set.parts.map((part, i) => (
          <Part key={part.work?.id ?? `missing-${i}`} part={part} />
        ))}
      </ol>
    </div>
  );
}

/**
 * Part of, on a film's page: the box set's films here, in release order,
 * this one marked; with no other film here, the heading alone, which opens
 * the box set.
 */
export function PartOf({ work }: { work: string }) {
  const { t } = useTranslation("collections");
  const set = useQuery(workBoxSetQuery(work));
  const filmsLine = useFilmsLine();
  const heading = useId();
  if (!set.data) return null;
  const parts = set.data.parts;
  const row = parts.length >= 2;
  return (
    <section className={row ? "movie-shelf bs-strip" : "movie-shelf bs-strip alone"} aria-labelledby={heading}>
      <div className="heading">
        <h2 id={heading}>
          <Trans
            t={t}
            i18nKey="boxSets.partOf"
            values={{ name: set.data.name }}
            components={{ set: <Link to={`/box-sets/${set.data.id}`} /> }}
          />
        </h2>
        <p className="bs-strip-count">{filmsLine(set.data)}</p>
      </div>
      {row && (
        <ol className="poster-row bs-row">
          {parts.map((part, i) => (
            <Part key={part.work?.id ?? `missing-${i}`} part={part} current={part.current} />
          ))}
        </ol>
      )}
    </section>
  );
}

export function EditBoxSetPage({ me }: { me: Me }) {
  const { id = "" } = useParams();
  if (!isAdmin(me) || onTv()) return <NothingHere />;
  return <Editor key={id} id={id} />;
}

/** The administrators' editor: its poster and backdrop, each saved as it's chosen, and whether anyone else sees it. Its films and their order are TMDB's. */
function Editor({ id }: { id: string }) {
  const { t } = useTranslation("collections");
  const client = useQueryClient();
  const info = useQuery(boxSetQuery(id));
  const art = useQuery(boxSetArtworkQuery(id));
  usePageTitle(info.data && t("boxSets.editor.title", { name: info.data.name }));
  const name = useId();
  const { say, live } = useSay();
  const [saved, setSaved] = useState<{ poster?: boolean; backdrop?: boolean; show?: boolean }>({});
  const [added, setAdded] = useState<Record<ArtworkKind, Added[]>>({ poster: [], backdrop: [] });
  const change = useMutation({
    // The artwork read again before the pick stops pending, so the tile
    // checked doesn't step back meanwhile.
    mutationFn: async (body: { poster?: ArtworkPick; backdrop?: ArtworkPick; hidden?: boolean }) => {
      const answer = await changeBoxSet(id, body);
      if (body.poster || body.backdrop) await art.refetch();
      return answer;
    },
    onSuccess: (answer, body) => {
      client.setQueryData(boxSetQuery(id).queryKey, answer);
      void refreshBoxSets(client);
      if (body.hidden !== undefined) {
        setSaved((s) => ({ ...s, show: true }));
        say(body.hidden ? t("boxSets.editor.hiddenSaid") : t("boxSets.editor.shownSaid"));
      } else if (body.poster) {
        setSaved((s) => ({ ...s, poster: true }));
        say(t("boxSets.editor.posterSaid"));
      } else {
        setSaved((s) => ({ ...s, backdrop: true }));
        say(t("boxSets.editor.backdropSaid"));
      }
    },
  });
  if (info.error instanceof Failure && info.error.status === 404) return <NothingHere />;
  if (info.error && !info.data) return <Problem error={info.error} retry={() => void info.refetch()} />;
  const set = info.data;
  if (!set) return <GridSkeleton count={4} />;
  const savedNote = (on?: boolean) =>
    on && (
      <span className="inline-flex items-center gap-1 text-sm text-primary-strong" aria-hidden="true">
        <Icon name="check" className="size-4" />
        {t("boxSets.editor.saved")}
      </span>
    );
  // The pick being saved shows checked meanwhile.
  const pending = change.isPending ? change.variables : undefined;
  const part = (kind: ArtworkKind) => (
    <section className="bs-ed-part" aria-labelledby={`${name}-${kind}`}>
      <div className="bs-ed-head">
        <h2 id={`${name}-${kind}`}>{kind === "poster" ? t("boxSets.editor.poster") : t("boxSets.editor.backdrop")}</h2>
        {savedNote(saved[kind] && !change.isPending)}
      </div>
      {art.error && !art.data ? (
        <Problem error={art.error} retry={() => void art.refetch()} />
      ) : !art.data ? (
        <GridSkeleton count={4} />
      ) : (
        <ArtTiles
          kind={kind}
          side={art.data[kind]}
          chosen={pending?.[kind] ?? savedPick(art.data[kind])}
          added={added[kind]}
          busy={change.isPending}
          onChoose={(pick) => {
            if (art.data && samePick(pick, savedPick(art.data[kind]))) return;
            change.mutate(kind === "poster" ? { poster: pick } : { backdrop: pick });
          }}
          onAdd={(picture) => setAdded((now) => ({ ...now, [kind]: [...now[kind], picture] }))}
        />
      )}
    </section>
  );
  return (
    <div className="cl-page bs-page">
      {live}
      <Link className="cl-back" to={`/box-sets/${id}`}>
        <Icon name="left" />
        {set.name}
      </Link>
      <div className="bs-editor">
        <h1>{t("boxSets.editor.title", { name: set.name })}</h1>
        <p className="bs-ed-lede">{t("boxSets.editor.lede")}</p>
        {part("poster")}
        {part("backdrop")}
        <section className="bs-ed-part" aria-labelledby={`${name}-show`}>
          <div className="bs-ed-head">
            <h2 id={`${name}-show`}>{t("boxSets.editor.whoSees")}</h2>
            {savedNote(saved.show && !change.isPending)}
          </div>
          <Switch
            className="switch-row"
            label={t("boxSets.editor.show")}
            hint={t("boxSets.editor.showHint")}
            checked={!set.hidden}
            disabled={change.isPending}
            onChange={(on) => change.mutate({ hidden: !on })}
          />
        </section>
        {change.error && <Problem error={change.error as Error} />}
      </div>
    </div>
  );
}
