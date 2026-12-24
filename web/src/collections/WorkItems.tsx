// What a work's page holds of collections and playlists
// (DESIGN.md#adding-to-a-playlist): in More, Add to a playlist ("In Family
// Night and 1 more", or "Yours alone, in the order you choose") and, for
// administrators, Add to a collection ("Everyone sees it"), each opening
// its picker by More; and after the credits, the collections it's in, as
// a shelf of their posters ("In a collection" or "In collections").
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type RefObject } from "react";
import { useTranslation } from "react-i18next";
import { Shelf } from "../browse";
import { count } from "../format";
import { Icon } from "../ui";
import { CollectionCard, CollectionCover, worksWord } from "./covers";
import {
  change,
  libraryCollectionsQuery,
  playlistsQuery,
  refreshCollections,
  workCollectionsQuery,
  workPlaylistsQuery,
  type Collection,
} from "./data";
import { PickerMenu, PickRow, useTicks } from "./Picker";
import { PlaylistPicker } from "./PlaylistPicker";
import "./collections.css";

/** More's Add to a playlist, and Add to a collection for administrators. */
export function useWorkListItems(props: {
  work: { id: string; title: string; library?: { id: string; kind: string } | null };
  admin: boolean;
  trigger: RefObject<HTMLElement | null>;
  menuOpen: boolean;
  /** The pickers' place, on a card's menu. */
  className?: string;
  /** A picker closed, focus back on the trigger. */
  onPickerClosed?: () => void;
}) {
  const { t } = useTranslation("collections");
  const [picker, setPicker] = useState<"playlist" | "collection" | null>(null);
  const closePicker = () => {
    setPicker(null);
    props.onPickerClosed?.();
  };
  const holding = useQuery({ ...workPlaylistsQuery(props.work.id), enabled: props.menuOpen });
  const playlists = useQuery({
    ...playlistsQuery,
    enabled: props.menuOpen && (holding.data?.playlists.length ?? 0) > 0,
  });
  const held = holding.data?.playlists ?? [];
  const first = playlists.data?.items.find((p) => p.id === held[0])?.title;
  const line =
    held.length && first
      ? t("work.inPlaylists", { count: held.length, name: first, rest: count(held.length - 1) })
      : t("work.yoursAlone");
  const items = (close: () => void) => (
    <>
      <button
        type="button"
        onClick={() => {
          close();
          setPicker("playlist");
        }}
      >
        <Icon name="playlist" />
        <span>
          {t("work.addToPlaylist")}
          <small>{line}</small>
        </span>
      </button>
      {props.admin &&
        props.work.library &&
        (props.work.library.kind === "movies" || props.work.library.kind === "shows") && (
          <button
            type="button"
            onClick={() => {
              close();
              setPicker("collection");
            }}
          >
            <Icon name="libraries" />
            <span>
              {t("work.addToCollection")}
              <small>{t("work.everyoneSees")}</small>
            </span>
          </button>
        )}
    </>
  );
  const pickers = (
    <>
      {picker === "playlist" && (
        <PlaylistPicker
          work={props.work.id}
          title={props.work.title}
          open
          onClose={closePicker}
          trigger={props.trigger}
          className={props.className}
        />
      )}
      {picker === "collection" && props.work.library && (
        <CollectionPicker
          work={props.work.id}
          title={props.work.title}
          library={props.work.library.id}
          libraryKind={props.work.library.kind}
          onClose={closePicker}
          trigger={props.trigger}
          className={props.className}
        />
      )}
    </>
  );
  return { items, pickers, picking: picker !== null };
}

/** Add to a collection: the library's collections made by hand, ticked where the work is. */
function CollectionPicker(props: {
  work: string;
  title: string;
  library: string;
  libraryKind: string;
  onClose: () => void;
  trigger: RefObject<HTMLElement | null>;
  className?: string;
}) {
  const { t } = useTranslation("collections");
  const client = useQueryClient();
  const list = useQuery(libraryCollectionsQuery(props.library));
  const inThem = useQuery(workCollectionsQuery(props.work));
  const manual = (list.data?.items ?? []).filter((c) => c.made?.kind === "manual");
  const { isIn, toggle, said } = useTicks<Collection>({
    work: props.work,
    held: (c) => inThem.data?.some((i) => i.id === c.id) ?? false,
    readAt: inThem.dataUpdatedAt,
    change: async (collection, to) => {
      if (to) await change.addWorks(collection.id, [props.work]);
      else await change.removeWork(collection.id, props.work);
      return to ? t("work.addedTo", { name: collection.title }) : t("work.takenOut", { name: collection.title });
    },
    settle: () => refreshCollections(client),
  });
  return (
    <PickerMenu
      label={t("work.pickCollection", { title: props.title })}
      title={t("work.addToCollection")}
      what={props.title}
      open
      onClose={props.onClose}
      trigger={props.trigger}
      className={props.className}
      said={said}
    >
      {!list.data && !list.error && <p className="pick-wait">{t("picker.loading")}</p>}
      {list.error && <p className="pick-err">{list.error.message}</p>}
      {list.data && manual.length === 0 && <p className="pick-wait">{t("work.noManual")}</p>}
      {manual.length > 0 && (
        <div className="pick-list" role="group" aria-label={t("work.addToCollection")}>
          {manual.map((collection) => (
            <PickRow
              key={collection.id}
              checked={isIn(collection)}
              onToggle={() => void toggle(collection)}
              art={
                <CollectionCover collection={collection} libraryKind={props.libraryKind} className="pick-art tall" />
              }
              name={collection.title}
              line={worksWord(props.libraryKind, collection.count)}
            />
          ))}
        </div>
      )}
    </PickerMenu>
  );
}

/** After the credits: the collections a work is in, as a shelf of their posters. */
export function InCollections({ work, libraryKind }: { work: string; libraryKind?: string }) {
  const { t } = useTranslation("collections");
  const list = useQuery(workCollectionsQuery(work));
  const items = list.data ?? [];
  if (items.length === 0) return null;
  return (
    <section className="in-collections">
      <Shelf title={items.length === 1 ? t("work.inACollection") : t("work.inCollections")}>
        {items.map((collection) => (
          <CollectionCard key={collection.id} collection={collection} libraryKind={libraryKind} />
        ))}
      </Shelf>
    </section>
  );
}
