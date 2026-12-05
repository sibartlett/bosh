// Covers (DESIGN.md#collections-and-playlists): a collection's is 2:3 like
// a film's, its name over it in the display face; the picture is the one
// the server gives (chosen artwork, a box set's own, the first work's).
// A smart one without a picture gets one drawn: its rule's mark (a person,
// where it's different for each person) on one of four dark fields, picked
// by the collection so a shelf of them isn't one cover four times. A
// playlist's is square: four posters in a 2×2 when it has four, else its
// first, and a drawn list on `tint-soft` when it's empty.
import { Link } from "react-router";
import { useTranslation } from "react-i18next";
import { Picture } from "../browse";
import { sized } from "../pictures";
import { Icon } from "../ui";
import { madeKind, type Collection, type Playlist } from "./data";
import { kindWord } from "./rules";
import "./collections.css";

const TONES = ["forest", "deep", "night", "primary"] as const;

/** The dark field a drawn cover takes, the same each time for a collection. */
export function toneOf(id: string): (typeof TONES)[number] {
  return TONES[[...id].reduce((sum, ch) => sum + ch.charCodeAt(0), 0) % TONES.length] ?? "forest";
}

/** The rule's mark, drawn: a funnel, or a person for one different for each person. */
function Mark({ viewer }: { viewer: boolean }) {
  return (
    <svg className="cl-cover-mark" viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <path
        d={viewer ? "M12 12a4 4 0 1 0 0-8 4 4 0 0 0 0 8z M4.5 20.5a7.5 7.5 0 0 1 15 0" : "M4 5h16l-6 7v6l-4 2v-8z"}
      />
    </svg>
  );
}

export function CollectionCover({
  collection,
  className,
}: {
  collection: Pick<Collection, "id" | "title" | "poster" | "for_whoever_is_looking" | "made">;
  className?: string;
}) {
  const drawn = !collection.poster && (collection.made?.kind === "smart" || collection.for_whoever_is_looking);
  const look = ["cover collection-cover", drawn ? `drawn tone-${toneOf(collection.id)}` : null, className]
    .filter(Boolean)
    .join(" ");
  return (
    <span className={look}>
      {collection.poster ? (
        <Picture src={collection.poster.address} width={collection.poster.width} height={collection.poster.height} />
      ) : drawn ? (
        <Mark viewer={collection.for_whoever_is_looking} />
      ) : null}
      <span className="lettering" aria-hidden="true">
        <bdi>{collection.title}</bdi>
      </span>
    </span>
  );
}

/** The kind of works a collection holds, by its library's kind, for its count ("12 films"). */
export function worksWord(libraryKind: string | undefined, n: number): string {
  return kindWord(libraryKind === "shows" ? "show" : libraryKind === "movies" ? "movie" : "title", n);
}

/**
 * A collection as a poster: its cover, its name and how many. Administrators
 * also read what keeps it ("Smart · 12 films").
 */
export function CollectionCard({ collection, libraryKind }: { collection: Collection; libraryKind?: string }) {
  const { t } = useTranslation("collections");
  const made = madeKind(collection);
  const n = collection.count;
  const what = worksWord(libraryKind, n);
  const line = made === "smart" ? t("card.smart", { what }) : what;
  return (
    <Link
      className="entry"
      to={`/collections/${collection.id}`}
      aria-label={t("card.label", { title: collection.title, line })}
    >
      <CollectionCover collection={collection} />
      <strong>
        <bdi>{collection.title}</bdi>
      </strong>
      <small>{line}</small>
    </Link>
  );
}

/** A playlist's square cover. */
export function PlaylistCover({ playlist, className }: { playlist: Pick<Playlist, "covers">; className?: string }) {
  const covers = playlist.covers;
  if (covers.length === 0)
    return (
      <span className={["pl-cover empty", className].filter(Boolean).join(" ")} aria-hidden="true">
        <Icon name="playlist" />
      </span>
    );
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
