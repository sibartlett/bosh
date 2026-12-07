// A collection's and a playlist's card menus (DESIGN.md#adding-to-a-playlist
// › From a card): what its page has, nothing more. A collection's Play and
// Shuffle, then, for administrators, Manage: its page's More but Change the
// order, which needs the page. A playlist's Play, Shuffle (with two or
// more) and Rename (Edit the rule for a smart one): they're its owner's,
// so there's no Manage. Neither page has Play next or Add to queue, so
// their menus don't either.
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import type { Me } from "../api";
import { librariesQuery } from "../shell";
import { announce, Icon } from "../ui";
import { CardFoot, CardMenu, focusAfterLeaving, type CardMenuProps, type CardNote } from "./CardMenu";
import { allCollectionWorks, allEntries, collectionWorks, entriesPage, type Collection, type Playlist } from "./data";
import { useCollectionManage } from "./manage";
import { usePlayList } from "./playing";

/** Whether a collection's card has a ⋯: one that holds something, or any for administrators. */
export function collectionHasMenu(collection: Collection, me: Me | undefined): boolean {
  return collection.count > 0 || (!!me && me.profile.role !== "member");
}

/** Play and Shuffle, as the page has them. */
function PlayItems(props: {
  count: number;
  play: () => Promise<boolean>;
  shuffle: () => Promise<boolean>;
  onPlayed: () => void;
  onProblem: (text: string) => void;
}) {
  const { t } = useTranslation("collections");
  const run = async (how: () => Promise<boolean>) => {
    try {
      if (await how()) props.onPlayed();
      else props.onProblem(t("page.nothingToPlay"));
    } catch (error) {
      props.onProblem((error as Error).message);
    }
  };
  if (props.count === 0) return null;
  return (
    <>
      <button type="button" onClick={() => void run(props.play)}>
        <Icon name="play" />
        <span>{t("page.play")}</span>
      </button>
      {props.count > 1 && (
        <button type="button" onClick={() => void run(props.shuffle)}>
          <Icon name="shuffle" />
          <span>{t("page.shuffle")}</span>
        </button>
      )}
    </>
  );
}

export function CollectionCardMenu({ collection, more, onDone }: CardMenuProps & { collection: Collection }) {
  const { t } = useTranslation("collections");
  const client = useQueryClient();
  const me = client.getQueryData<Me>(["me"]);
  const admin = !!me && me.profile.role !== "member";
  const libraries = useQuery({ ...librariesQuery, enabled: admin });
  const libraryName = libraries.data?.items.find((l) => l.id === collection.library)?.name ?? "";
  const [menu, setMenu] = useState(true);
  // Whether the menu is drawn: once a dialog has replaced it, what's said is announced.
  const shown = useRef(true);
  // Gone altogether too (backed out before an answer came): what's said then is announced.
  useEffect(() => {
    shown.current = menu;
    return () => {
      shown.current = false;
    };
  }, [menu]);
  const [note, setNote] = useState<CardNote | null>(null);
  const player = usePlayList();
  const manage = useCollectionManage({
    collection,
    libraryName,
    open: admin && menu,
    trigger: more,
    onNote: (said) => {
      if (said && !shown.current) announce(said.text);
      setNote(
        said && {
          text: said.text,
          ...(said.undo ? { undo: said.undo } : {}),
          ...(said.arrange ? { arrange: { to: said.arrange, label: t("rows.arrangeShort") } } : {}),
        },
      );
    },
    onDialogClosed: onDone,
    onDeleted: (refreshed) => {
      // The card leaves the grid: focus goes to the card now in its place.
      const card = more.current?.closest(".card");
      const grid = card?.parentElement?.closest("[role=list], .poster-row") ?? null;
      const at = grid ? [...grid.querySelectorAll(".card")].indexOf(card as Element) : 0;
      announce(t("page.deleted", { name: collection.title }));
      onDone();
      void refreshed.then(() =>
        requestAnimationFrame(() =>
          focusAfterLeaving(grid, at, [".cl-nothing-found button", "a[href$='/collections/new']"]),
        ),
      );
    },
  });
  // Edit goes to its page (or a new tab), and a dialog that closes leaves nothing: done.
  const finished = !menu && !manage.dialogOpen;
  useEffect(() => {
    if (finished) onDone();
  }, [finished]);
  if (!menu) return <>{manage.dialogs}</>;
  return (
    <>
      <CardMenu
        title={collection.title}
        more={more}
        onClose={onDone}
        manage={
          admin
            ? manage.items({
                close: () => setMenu(false),
                pinned: () => undefined,
              })
            : undefined
        }
        foot={<CardFoot note={note} />}
        items={() => (
          <PlayItems
            count={collection.count}
            play={async () => {
              // Its first page plays on through the collection; one with nothing playable, the whole of it.
              const first = await collectionWorks(collection.id, "custom", "");
              const source = { kind: "collection" as const, id: collection.id };
              return (
                (await player.play(source, first.items)) ||
                (!!first.next && player.play(source, await allCollectionWorks(collection.id)))
              );
            }}
            shuffle={async () => player.shuffle(await allCollectionWorks(collection.id))}
            onPlayed={onDone}
            onProblem={(text) => setNote({ text })}
          />
        )}
      />
      {manage.dialogs}
    </>
  );
}

export function PlaylistCardMenu({ playlist, more, onDone }: CardMenuProps & { playlist: Playlist }) {
  const { t } = useTranslation("collections");
  const [note, setNote] = useState<CardNote | null>(null);
  const player = usePlayList();
  return (
    <CardMenu
      title={playlist.title}
      more={more}
      onClose={onDone}
      foot={<CardFoot note={note} />}
      items={() => (
        <>
          <PlayItems
            count={playlist.count}
            play={async () => {
              // Its first page plays on through the playlist; one with nothing playable, the whole of it.
              const first = await entriesPage(playlist.id, "");
              const source = { kind: "playlist" as const, id: playlist.id };
              return (
                (await player.play(
                  source,
                  first.items.map((entry) => entry.work),
                )) ||
                (!!first.next &&
                  player.play(
                    source,
                    (await allEntries(playlist.id)).map((entry) => entry.work),
                  ))
              );
            }}
            shuffle={async () => player.shuffle((await allEntries(playlist.id)).map((entry) => entry.work))}
            onPlayed={onDone}
            onProblem={(text) => setNote({ text })}
          />
          {playlist.count > 0 && <hr className="menu-rule" />}
          <Link to={`/playlists/${playlist.id}/edit`} className="cl-menu-link" onClick={onDone}>
            <Icon name={playlist.smart ? "rule" : "pencil"} />
            <span>{playlist.smart ? t("playlist.editRule") : t("playlist.rename")}</span>
          </Link>
        </>
      )}
    />
  );
}
