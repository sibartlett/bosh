// Covers (DESIGN.md#collections-and-playlists): a collection's is 2:3 like
// a film's, its name under it, never over it. The picture is the one the
// server gives: a poster chosen, a box set's own from TMDB, or the cover it
// composes of the first works' posters. One with works but no poster among
// them gets the poster's missing art with its kind's icon; an empty one,
// the missing art alone (H1). A playlist's is square: four posters in a
// 2×2 when it has four, else its first, and the missing art when empty.
import { useQueryClient } from "@tanstack/react-query";
import { Link } from "react-router";
import type { Me } from "../api";
import { useTranslation } from "react-i18next";
import { MissingArt, Picture } from "../browse";
import { sized } from "../pictures";
import { kindIcon } from "../ui";
import { madeKind, type Collection, type Playlist } from "./data";
import { kindWord } from "./rules";
import { CardWithMenu, type CardHandlers } from "./CardMenu";
import { CollectionCardMenu, collectionHasMenu } from "./listMenus";
import "./collections.css";

/** A cover's picture, or the missing art: with its kind's icon when it holds anything. */
export function CoverArt({
  poster,
  count,
  libraryKind,
  className,
}: {
  poster?: { address: string; width?: number | null; height?: number | null } | null;
  count: number;
  libraryKind?: string;
  className?: string;
}) {
  return (
    <span className={["cover collection-cover", className].filter(Boolean).join(" ")}>
      {poster ? (
        <Picture src={poster.address} width={poster.width} height={poster.height} />
      ) : (
        <MissingArt icon={count > 0 ? kindIcon(libraryKind ?? "movies") : undefined} />
      )}
    </span>
  );
}

export function CollectionCover({
  collection,
  libraryKind,
  className,
}: {
  collection: Pick<Collection, "poster" | "count">;
  libraryKind?: string;
  className?: string;
}) {
  return (
    <CoverArt poster={collection.poster} count={collection.count} libraryKind={libraryKind} className={className} />
  );
}

/** The years a collection or a box set spans: one, when it's all from one year. */
export function yearSpan(from: number, to: number): string {
  return from === to ? `${from}` : `${from}–${to}`;
}

/** The kind of works a collection holds, by its library's kind, for its count ("12 films"). */
export function worksWord(libraryKind: string | undefined, n: number): string {
  return kindWord(libraryKind === "shows" ? "show" : libraryKind === "movies" ? "movie" : "title", n);
}

/**
 * A collection as a poster: its cover, its name and how many, and its ⋯.
 * Administrators also read what keeps it ("Smart · 12 films").
 */
export function CollectionCard({
  collection,
  libraryKind,
  searchFrom,
}: {
  collection: Collection;
  libraryKind?: string;
  searchFrom?: string;
}) {
  const { t } = useTranslation("collections");
  const me = useQueryClient().getQueryData<Me>(["me"]);
  const made = madeKind(collection);
  const n = collection.count;
  const what = worksWord(libraryKind, n);
  const line = made === "smart" ? t("card.smart", { what }) : what;
  const card = (handlers: CardHandlers = {}) => (
    <Link
      className="entry"
      to={`/collections/${collection.id}`}
      state={searchFrom ? { searchFrom } : null}
      {...handlers}
    >
      <CollectionCover collection={collection} libraryKind={libraryKind} />
      <strong>
        <bdi>{collection.title}</bdi>
      </strong>{" "}
      <small>{line}</small>
    </Link>
  );
  // A watcher's collection with nothing in it for them has no ⋯.
  if (!collectionHasMenu(collection, me)) return card();
  return (
    <CardWithMenu label={collection.title} menu={(props) => <CollectionCardMenu collection={collection} {...props} />}>
      {card}
    </CardWithMenu>
  );
}

/** A playlist's square cover. */
export function PlaylistCover({ playlist, className }: { playlist: Pick<Playlist, "covers">; className?: string }) {
  const covers = playlist.covers;
  if (covers.length === 0) return <MissingArt className={["pl-cover empty", className].filter(Boolean).join(" ")} />;
  const shown = covers.length >= 4 ? covers.slice(0, 4) : covers.slice(0, 1);
  return (
    <span
      className={["pl-cover", shown.length === 4 ? "four" : null, className].filter(Boolean).join(" ")}
      aria-hidden="true"
    >
      {shown.map((picture, i) => (
        <img key={i} src={picture.address} {...sized(picture, "auto, 160px")} alt="" loading="lazy" decoding="async" />
      ))}
    </span>
  );
}

/** "5 titles", as a playlist's line counts them. */
export function titlesCount(n: number): string {
  return kindWord("title", n);
}
