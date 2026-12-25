// A collection's items for administrators (DESIGN.md#collections-and-playlists):
// Edit (or Edit the rule), the rows it's shown as, Choose artwork and
// Delete the collection, with their dialogs. Its page's More holds them,
// with Change the order after Edit; its card's ⋯ holds them behind Manage
// (DESIGN.md#adding-to-a-playlist), the order left to the page.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type ReactNode, type RefObject } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { andList, count } from "../format";
import { AskFirst, Icon, type Note } from "../ui";
import { CollectionArtworkDialog } from "./artwork";
import {
  change,
  collectionQuery,
  collectionUses,
  refreshCollections,
  rowsQuery,
  toolName,
  type Collection,
} from "./data";

/** How many of what uses a collection are named before its deletion; the rest are counted. */
const USERS_NAMED = 3;

/** What a collection's action says: its words, an Undo, and where to arrange the rows. */
export interface CollectionNote extends Note {
  arrange?: string;
}

export function useCollectionManage(props: {
  collection: Collection;
  libraryName: string;
  /** Whether its menu is open, so the rows' places are asked for. */
  open: boolean;
  /** Where focus goes back to once a dialog closes: More, or the card's ⋯. */
  trigger: RefObject<HTMLElement | null>;
  onNote: (note: CollectionNote | null) => void;
  /** Deleted; given the lists of collections being asked for again. */
  onDeleted: (refreshed: Promise<unknown>) => void;
  /** A dialog closed, focus back on its trigger. */
  onDialogClosed?: () => void;
}) {
  const { collection, onNote } = props;
  const { t } = useTranslation("collections");
  const client = useQueryClient();
  const [dialog, setDialog] = useState<"art" | "delete" | null>(null);
  const [deleting, setDeleting] = useState(false);
  const [deleteError, setDeleteError] = useState<unknown>(null);
  const homeRows = useQuery({ ...rowsQuery("home"), enabled: props.open || dialog === "delete" });
  const libraryRows = useQuery({
    ...rowsQuery("library", collection.library),
    enabled: props.open || dialog === "delete",
  });
  // Asked as the question opens, each time and never again while it's read,
  // so it can't show an answer from before; at once without a connection.
  const uses = useMutation({ mutationFn: () => collectionUses(collection.id), networkMode: "always" });
  const made = collection.made;
  const tool = toolName(collection, t);
  const homeRow = made?.home_row ?? null;
  const libraryRow = made?.library_row ?? null;
  const smart = made?.kind === "smart";
  const where = (row: number | null, rows: number | undefined) =>
    row ? t("more.rowOf", { row: count(row), of: count(rows ?? row) }) : t("more.notARow");
  const shut = () => {
    setDialog(null);
    setDeleteError(null);
    props.onDialogClosed?.();
    // Once the dialog has gone: while it's open, the page under it can't take focus.
    setTimeout(() => props.trigger.current?.focus(), 0);
  };
  const pin = async (place: "home" | "library", on: boolean) => {
    const body = place === "home" ? { on_home: on } : { on_library_home: on };
    try {
      const answer = await change.collection(collection.id, body);
      client.setQueryData(collectionQuery(collection.id).queryKey, answer);
      void refreshCollections(client);
      const row = place === "home" ? answer.made?.home_row : answer.made?.library_row;
      const placeName = place === "home" ? t("more.home") : t("more.libraryHome", { name: props.libraryName });
      onNote({
        text: on
          ? t("more.pinned", { place: placeName, row: count(row ?? 0) })
          : t("more.unpinned", { place: placeName }),
        arrange: place === "home" ? "/rows/home" : `/libraries/${collection.library}/rows`,
        undo: () =>
          void change.collection(collection.id, place === "home" ? { on_home: !on } : { on_library_home: !on }).then(
            (back) => {
              client.setQueryData(collectionQuery(collection.id).queryKey, back);
              void refreshCollections(client);
              onNote({ text: t("more.undone") });
            },
            (error: Error) => onNote({ text: error.message }),
          ),
      });
    } catch (error) {
      onNote({ text: (error as Error).message });
    }
  };
  const remove = async () => {
    setDeleting(true);
    setDeleteError(null);
    try {
      await change.deleteCollection(collection.id);
      client.removeQueries({ queryKey: collectionQuery(collection.id).queryKey });
      setDialog(null);
      props.onDeleted(refreshCollections(client));
    } catch (error) {
      setDeleteError(error);
    } finally {
      setDeleting(false);
    }
  };
  const leaves = [
    homeRow ? t("delete.leavesHome") : null,
    libraryRow ? t("delete.leavesLibrary", { name: props.libraryName }) : null,
  ].filter((x): x is string => !!x);
  // What its deletion takes from the rules that name it. Another person's
  // playlist is only counted: its name is theirs.
  const usedBy = (): string | null => {
    if (uses.isError) return t("delete.usesUnknown");
    if (!uses.data) return null;
    const { collections, playlists, others } = uses.data;
    const named = [
      ...collections.map((name) => t("delete.usesCollection", { name })),
      ...playlists.map((name) => t("delete.usesPlaylist", { name })),
    ];
    const more = named.length > USERS_NAMED ? named.splice(USERS_NAMED - 1).length : 0;
    if (more) named.push(t("delete.usesMore", { n: count(more) }));
    if (others) named.push(t("delete.usesOthers", { count: others, n: count(others) }));
    const users = collections.length + playlists.length + others;
    return users ? t("delete.uses", { count: users, users: andList(named) }) : null;
  };
  /**
   * The items: `close` closes the menu (a row's change keeps it open on a
   * card, where its check takes it back), and `order` goes after Edit.
   */
  const items = ({ close, pinned, order }: { close: () => void; pinned: () => void; order?: ReactNode }) => (
    <>
      <Link to={`/collections/${collection.id}/edit`} className="cl-menu-link" onClick={close}>
        <Icon name="pencil" />
        <span>
          {smart ? t("more.editRule") : t("more.edit")}
          {tool && <small>{t("more.toolPutsBack", { name: tool })}</small>}
        </span>
      </Link>
      {order}
      <p className="menu-head" id={`rows-${collection.id}`}>
        {t("more.showAsRow")}
      </p>
      {/* Each a toggle: pressed while it's a row there. */}
      <div role="group" aria-labelledby={`rows-${collection.id}`} className="contents">
        <button
          type="button"
          aria-pressed={!!homeRow}
          onClick={() => {
            pinned();
            void pin("home", !homeRow);
          }}
        >
          <Icon name={homeRow ? "check" : "home"} />
          <span>
            {t("more.home")}
            <small>{where(homeRow, homeRows.data?.items.length)}</small>
          </span>
        </button>
        <button
          type="button"
          aria-pressed={!!libraryRow}
          onClick={() => {
            pinned();
            void pin("library", !libraryRow);
          }}
        >
          <Icon name={libraryRow ? "check" : "libraries"} />
          <span>
            {t("more.libraryHome", { name: props.libraryName })}
            <small>{where(libraryRow, libraryRows.data?.items.length)}</small>
          </span>
        </button>
      </div>
      <hr className="menu-rule" />
      <button
        type="button"
        onClick={() => {
          close();
          setDialog("art");
        }}
      >
        <Icon name="image" />
        <span>
          {t("art.chooseArtwork")}
          <small>{t("art.chooseArtworkHint")}</small>
        </span>
      </button>
      <button
        type="button"
        className="cl-danger"
        onClick={() => {
          close();
          setDialog("delete");
          uses.mutate();
        }}
      >
        <Icon name="trash" />
        <span>
          {t("more.delete")}
          <small>{t("more.deleteHint")}</small>
        </span>
      </button>
    </>
  );
  const dialogs = (
    <>
      {dialog === "art" && (
        <CollectionArtworkDialog
          collection={collection}
          onClose={(saved) => {
            shut();
            if (saved) onNote({ text: saved });
          }}
        />
      )}
      {dialog === "delete" && (
        <AskFirst
          title={t("delete.title", { name: collection.title })}
          confirm={t("delete.confirm")}
          kind="danger-fill"
          busy={deleting && t("delete.deleting")}
          error={deleteError}
          onConfirm={() => void remove()}
          onCancel={shut}
        >
          <p>
            {[
              t("delete.worksStay"),
              leaves.length ? t("delete.leaves", { rows: leaves.join(t("delete.and")) }) : null,
              made?.builtin ? t("delete.builtin") : null,
            ]
              .filter(Boolean)
              .join(" ")}
          </p>
          {/* Said to screen readers too when it comes after the question. */}
          <p role="status" className="empty:-mt-2">
            {usedBy()}
          </p>
        </AskFirst>
      )}
    </>
  );
  return { items, dialogs, dialogOpen: dialog !== null };
}
