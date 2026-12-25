// Playlists (DESIGN.md#collections-and-playlists): the sidebar's Playlists,
// one list of the profile's own, each a square cover, its name and how
// many ("Updates itself · …" for a smart one), with New playlist at the
// head; and a playlist's page: the square cover in the collection's place,
// "Your playlist · 5 titles", Play, Shuffle and More (Rename, Make it
// update itself, Delete the playlist), then its entries as the ordered
// list, films, episodes and shows mixed. A smart playlist's entries are
// numbered rows without Move or Remove, its rule in words above them.
import { useInfiniteQuery, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link, useNavigate, useParams } from "react-router";
import { Failure, type Me } from "../api";
import { SearchBack } from "../SearchBack";
import { PlayMark } from "../browse";
import { NothingHere } from "../nothingHere";
import {
  AskFirst,
  Button,
  buttonClass,
  EmptyState,
  Icon,
  LoadMore,
  MenuButton,
  pagesItems,
  Problem,
  Skeleton,
  Stale,
  UndoNote,
  usePageTitle,
  NamesIn,
} from "../ui";
import { PlaylistCover, titlesCount } from "./covers";
import {
  allEntries,
  change,
  entriesPages,
  movedTo,
  playlistQuery,
  playlistsQuery,
  refreshPlaylists,
  type Playlist,
} from "./data";
import { CardWithMenu } from "./CardMenu";
import { PlaylistCardMenu } from "./listMenus";
import { OrderedList } from "./OrderedList";
import { librariesQuery } from "../shell";
import { onTv } from "../shell/tv";
import { usePlayList } from "./playing";
import { libraryNames, readRule, ruleWords } from "./rules";
import { useSay } from "./say";
import { UnreadableRuleArea } from "./UnreadableRule";
import "./collections.css";

function RowsSkeleton() {
  return (
    <ul className="pl-list" aria-busy="true">
      {[0, 1, 2].map((n) => (
        <li key={n} className="pl-row">
          <Skeleton className="pl-cover" />
          <span className="pl-row-text">
            <Skeleton className="line-bone" />
            <Skeleton className="line-bone short" />
          </span>
        </li>
      ))}
    </ul>
  );
}

/** A playlist's line: "5 titles", or "Updates itself · 5 titles". */
function lineOf(playlist: Playlist, t: (key: "playlists.updatesItself", options: { line: string }) => string): string {
  const titles = titlesCount(playlist.count);
  return playlist.smart ? t("playlists.updatesItself", { line: titles }) : titles;
}

export function PlaylistsPage(_props: { me: Me }) {
  const { t } = useTranslation("collections");
  usePageTitle(t("playlists.title"));
  const list = useQuery(playlistsQuery);
  const newLink = (kind: "primary" | "secondary") => (
    <Link className={buttonClass(kind)} to="/playlists/new">
      <Icon name="plus" />
      {t("playlists.new")}
    </Link>
  );
  return (
    <div className="pl-page">
      <div className="pl-page-head">
        <h1>{t("playlists.title")}</h1>
        {list.data && list.data.items.length > 0 && newLink("secondary")}
      </div>
      <Stale className="mb-4" error={list.isRefetchError ? list.error : null} retry={() => void list.refetch()} />
      {list.error && !list.data ? (
        <Problem error={list.error} retry={() => void list.refetch()} />
      ) : !list.data ? (
        <RowsSkeleton />
      ) : list.data.items.length === 0 ? (
        <EmptyState icon="playlist" title={t("playlists.emptyTitle")} action={newLink("primary")}>
          {t("playlists.emptyBody")}
        </EmptyState>
      ) : (
        <PlaylistRows items={list.data.items} />
      )}
    </div>
  );
}

export function PlaylistRows({
  items,
  searchFrom,
  onSelect,
}: {
  items: Playlist[];
  searchFrom?: string;
  onSelect?: () => void;
}) {
  const { t } = useTranslation("collections");
  return (
    <ul className="pl-list">
      {items.map((playlist) => {
        const line = lineOf(playlist, t);
        return (
          <li key={playlist.id} onClickCapture={onSelect}>
            <CardWithMenu
              className="card pl-card"
              label={playlist.title}
              menu={(props) => <PlaylistCardMenu playlist={playlist} {...props} />}
            >
              {(handlers) => (
                <Link
                  className="pl-row"
                  state={searchFrom ? { searchFrom } : null}
                  to={`/playlists/${playlist.id}`}
                  {...handlers}
                >
                  <PlaylistCover playlist={playlist} />
                  <span className="pl-row-text">
                    <strong>
                      <bdi>{playlist.title}</bdi>
                    </strong>{" "}
                    <small>
                      {playlist.smart && <Icon name="rule" />}
                      {line}
                    </small>
                  </span>
                </Link>
              )}
            </CardWithMenu>
          </li>
        );
      })}
    </ul>
  );
}

export function PlaylistPage(props: { me: Me }) {
  const { id = "" } = useParams();
  return <Playlist_ key={id} id={id} me={props.me} />;
}

function Playlist_({ id }: { id: string; me: Me }) {
  const { t } = useTranslation("collections");
  const client = useQueryClient();
  const navigate = useNavigate();
  const info = useQuery(playlistQuery(id));
  usePageTitle(info.data?.title ?? t("playlists.title"));
  const entries = useInfiniteQuery(entriesPages(id));
  const player = usePlayList();
  // On a TV, Play has focus first, and the playlist isn't changed there (DESIGN.md#states).
  const playRef = useRef<HTMLButtonElement>(null);
  const shown = !!info.data && !!entries.data;
  useEffect(() => {
    if (shown && onTv()) playRef.current?.focus();
  }, [shown]);
  const { say, live } = useSay();
  const [note, setNote] = useState<{ text: string; undo?: () => void } | null>(null);
  // What a rule names by its id.
  const libraries = useQuery(librariesQuery);
  if (info.error instanceof Failure && info.error.status === 404) return <NothingHere />;
  if (info.error && !info.data) return <Problem error={info.error} retry={() => void info.refetch()} />;
  const playlist = info.data;
  if (!playlist)
    return (
      <div className="cl-page" aria-busy="true">
        <div className="cl-head pl-head">
          <Skeleton className="pl-cover big" />
          <div className="cl-head-text">
            <Skeleton className="title-bone" />
            <Skeleton className="line-bone" />
          </div>
        </div>
        <RowsSkeleton />
      </div>
    );
  // What's loaded: always the playlist's first entries, a page at a time.
  const rows = pagesItems(entries.data, (entry) => entry.id).map((entry) => ({ key: entry.id, work: entry.work }));
  const works = rows.map((row) => row.work);
  const name = playlist.title;
  const rule = playlist.smart && playlist.rule ? readRule(playlist.rule) : null;
  const words = rule ? ruleWords(rule, libraryNames(libraries.data?.items)) : null;
  const refresh = () => Promise.all([entries.refetch(), refreshPlaylists(client)]);
  const playAt = async (at: number) => {
    setNote(null);
    try {
      if (!(await player.play({ kind: "playlist", id }, works, at))) setNote({ text: t("page.nothingToPlay") });
    } catch (error) {
      setNote({ text: (error as Error).message });
    }
  };
  // Shuffle takes the whole playlist, not only what's loaded.
  const shuffle = async () => {
    try {
      const every = entries.hasNextPage ? (await allEntries(id)).map((entry) => entry.work) : works;
      if (!(await player.shuffle(every))) setNote({ text: t("page.nothingToPlay") });
    } catch (error) {
      setNote({ text: (error as Error).message });
    }
  };
  const line = titlesCount(playlist.count);
  return (
    <div className="cl-page pl-page-one">
      {live}
      <SearchBack plainClass="cl-back">
        <Link className="cl-back" to="/playlists">
          <Icon name="left" />
          {t("playlist.back")}
        </Link>
      </SearchBack>
      <Stale
        className="cl-stale"
        error={info.isRefetchError ? info.error : entries.isRefetchError ? entries.error : null}
        retry={() => void refresh()}
      />
      <div className="cl-head pl-head">
        <div className="cl-head-art">
          <PlaylistCover playlist={playlist} className="big" />
        </div>
        <div className="cl-head-text">
          <h1>
            <bdi>{name}</bdi>
          </h1>
          <p className="cl-facts">
            {playlist.smart ? t("playlist.yoursSmart", { line }) : t("playlist.yours", { line })}
          </p>
          {words && (
            <div className="cl-source">
              <Icon name="rule" />
              <div className="cl-words">
                <span className="cl-rule-lead">{words.lead}</span>
                {words.lines.length > 0 && (
                  <ul className="cl-rule-list">
                    {words.lines.map((text, i) => (
                      <li key={i}>
                        <NamesIn text={text} names={words.named} />
                      </li>
                    ))}
                  </ul>
                )}
              </div>
            </div>
          )}
          <div className="cl-actions">
            <button
              ref={playRef}
              type="button"
              className="cl-play"
              aria-disabled={works.length === 0 || undefined}
              onClick={() => works.length > 0 && void playAt(0)}
            >
              <PlayMark />
              {t("page.play")}
            </button>
            <Button
              kind="quiet"
              icon="shuffle"
              disabled={works.length < 2 && !entries.hasNextPage}
              onClick={() => void shuffle()}
            >
              {t("page.shuffle")}
            </Button>
            {!onTv() && (
              <PlaylistMore
                playlist={playlist}
                onDeleted={() =>
                  void navigate("/playlists", { replace: true, state: { flash: t("playlist.deleted", { name }) } })
                }
              />
            )}
          </div>
          <UndoNote className="cl-note" note={note} />
        </div>
      </div>
      {entries.error && !entries.data && <Problem error={entries.error} retry={() => void entries.refetch()} />}
      {!entries.data && !entries.error && <RowsSkeleton />}
      <UnreadableRuleArea
        shown={playlist.rule_unreadable && !!entries.data && rows.length === 0}
        edit={`/playlists/${id}/edit`}
      />
      {entries.data &&
        rows.length === 0 &&
        !playlist.rule_unreadable &&
        (playlist.smart ? (
          <EmptyState
            icon="sliders"
            title={t("playlist.noMatch")}
            action={
              <Link className={buttonClass("secondary")} to={`/playlists/${id}/edit`}>
                {t("playlist.editRule")}
              </Link>
            }
          >
            {t("playlist.noMatchHow")}
          </EmptyState>
        ) : (
          <EmptyState icon="playlist" title={t("playlist.empty", { name })}>
            {t("playlist.emptyHow")}
          </EmptyState>
        ))}
      {rows.length > 0 && (
        <OrderedList
          label={t("playlist.listLabel", { name })}
          rows={rows}
          place={`playlist:${id}`}
          fixed={playlist.smart || onTv()}
          say={say}
          onPlay={(at) => void playAt(at)}
          onMove={async (key, to) => {
            try {
              // Right after the entry now before it: those not loaded, or not seen by this profile, stay put.
              await change.moveEntry(
                id,
                key,
                movedTo(
                  rows.map((row) => row.key),
                  key,
                  to,
                ),
              );
            } catch (error) {
              setNote({ text: (error as Error).message });
            }
            await entries.refetch();
          }}
          onRemove={async (row, at) => {
            // Undo puts it back after the entry it followed: those not loaded, or not seen by this profile, stay put.
            const before = at > 0 ? rows[at - 1]?.key : undefined;
            try {
              await change.removeEntry(id, row.key);
              await refresh();
              setNote({
                text: t("playlist.removed", { title: row.work.title, name }),
                undo: () =>
                  void (
                    before
                      ? change.addEntries(id, [row.work.id]).then((added) => {
                          const entry = added.items[0]?.id;
                          if (!entry) throw new Error(t("playlist.notPutBack", { title: row.work.title }));
                          return change.moveEntry(id, entry, { after: before });
                        })
                      : change.addEntries(id, [row.work.id], 0)
                  )
                    .then(
                      () => setNote({ text: t("playlist.putBack", { title: row.work.title }) }),
                      (error: Error) => setNote({ text: error.message }),
                    )
                    .finally(() => void refresh()),
              });
            } catch (error) {
              setNote({ text: (error as Error).message });
            }
          }}
        />
      )}
      <LoadMore list={entries} />
    </div>
  );
}

/** More on a playlist's page: Rename, Make it update itself (or Edit the rule), Delete the playlist. */
function PlaylistMore({ playlist, onDeleted }: { playlist: Playlist; onDeleted: () => void }) {
  const { t } = useTranslation("collections");
  const client = useQueryClient();
  const [open, setOpen] = useState(false);
  const [asking, setAsking] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [deleteError, setDeleteError] = useState<unknown>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const back = () => {
    setAsking(false);
    setDeleteError(null);
    // Once the dialog has gone: while it's open, the page under it can't take focus.
    setTimeout(() => trigger.current?.focus(), 0);
  };
  const remove = async () => {
    setDeleting(true);
    setDeleteError(null);
    try {
      await change.deletePlaylist(playlist.id);
      client.removeQueries({ queryKey: playlistQuery(playlist.id).queryKey });
      void refreshPlaylists(client);
      setAsking(false);
      onDeleted();
    } catch (error) {
      setDeleteError(error);
    } finally {
      setDeleting(false);
    }
  };
  return (
    <div className="more-group">
      <MenuButton
        open={open}
        onOpenChange={setOpen}
        trigger={trigger}
        buttonClassName="sheet-secondary"
        button={
          <>
            <Icon name="more" />
            {t("more.title")}
          </>
        }
        label={t("playlist.more", { name: playlist.title })}
        title={t("more.title")}
        menuClassName="more-menu"
      >
        <Link to={`/playlists/${playlist.id}/edit`} className="cl-menu-link" onClick={() => setOpen(false)}>
          <Icon name="pencil" />
          <span>{t("playlist.rename")}</span>
        </Link>
        <Link
          to={playlist.smart ? `/playlists/${playlist.id}/edit` : `/playlists/${playlist.id}/edit?rule=1`}
          className="cl-menu-link"
          onClick={() => setOpen(false)}
        >
          <Icon name="rule" />
          <span>{playlist.smart ? t("playlist.editRule") : t("playlist.makeSmart")}</span>
        </Link>
        <hr className="menu-rule" />
        <button
          type="button"
          className="cl-danger"
          onClick={() => {
            setOpen(false);
            setAsking(true);
          }}
        >
          <Icon name="trash" />
          <span>{t("playlist.delete")}</span>
        </button>
      </MenuButton>
      {asking && (
        <AskFirst
          title={t("playlist.deleteTitle", { name: playlist.title })}
          confirm={t("playlist.deleteConfirm")}
          kind="danger-fill"
          busy={deleting && t("delete.deleting")}
          error={deleteError}
          onConfirm={() => void remove()}
          onCancel={back}
        >
          <p>{t("playlist.deleteBody")}</p>
        </AskFirst>
      )}
    </div>
  );
}
