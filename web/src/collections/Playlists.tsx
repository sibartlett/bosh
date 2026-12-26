// Playlists (DESIGN.md#collections-and-playlists): the sidebar's Playlists,
// one list of the profile's own, each a square cover, its name, how many
// and how long they run ("Updates itself · …" for a smart one), with New
// playlist at the head; and a playlist's page: the square cover in the
// collection's place, "Your playlist · 5 titles · 7 hr 8 min", Play, Shuffle
// and More (Rename, Make it update itself, Delete the playlist), then its
// entries as the ordered list, films, episodes and shows mixed. A smart
// playlist's entries are numbered rows without Move or Remove, its rule in
// words above them.
import { useInfiniteQuery, useQuery, useQueryClient } from "@tanstack/react-query";
import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link, useNavigate, useParams } from "react-router";
import { Failure, type Me, type WorkInfo } from "../api";
import { duration } from "../format";
import { NothingHere } from "../nothingHere";
import {
  AskFirst,
  buttonClass,
  EmptyState,
  Icon,
  LoadMore,
  MenuButton,
  pagesItems,
  Problem,
  Skeleton,
  Stale,
  usePageTitle,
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
import { ListHead, ListHeadSkeleton, RuleBox } from "./ListHead";
import { PlaylistCardMenu } from "./listMenus";
import { OrderedList } from "./OrderedList";
import { librariesQuery } from "../shell";
import { onTv } from "../shell/tv";
import { anyPlays, usePlayList, useStarts } from "./playing";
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

/** `words`, then how long the playlist runs, where something says: "5 titles · 7 hr 8 min". */
function withLength(words: string, { runtime_minutes: minutes }: Playlist): string {
  return minutes ? `${words} · ${duration(minutes * 60_000)}` : words;
}

/** A playlist's line: "5 titles · 7 hr 8 min", or "Updates itself · 5 titles · 7 hr 8 min". */
function lineOf(playlist: Playlist, t: (key: "playlists.updatesItself", options: { line: string }) => string): string {
  const titles = titlesCount(playlist.count);
  return withLength(playlist.smart ? t("playlists.updatesItself", { line: titles }) : titles, playlist);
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
  const { say, live } = useSay();
  const [note, setNote] = useState<{ text: string; undo?: () => void } | null>(null);
  const starts = useStarts(setNote, t("page.nothingToPlay"));
  // What a rule names by its id.
  const libraries = useQuery(librariesQuery);
  if (info.error instanceof Failure && info.error.status === 404) return <NothingHere />;
  if (info.error && !info.data) return <Problem error={info.error} retry={() => void info.refetch()} />;
  const playlist = info.data;
  if (!playlist)
    return (
      <div className="cl-page" aria-busy="true">
        <ListHeadSkeleton square />
        <RowsSkeleton />
      </div>
    );
  // What's loaded: always the playlist's first entries, a page at a time.
  const rows = pagesItems(entries.data, (entry) => entry.id).map((entry) => ({ key: entry.id, work: entry.work }));
  const works = rows.map((row) => row.work);
  const name = playlist.title;
  const rule = playlist.smart && playlist.rule ? readRule(playlist.rule) : null;
  const words = rule ? ruleWords(rule, libraryNames(libraries.data?.items)) : null;
  /** After a change of them. Unlike `entries.refetch`, not waited for with no connection: the change is made. */
  const entriesAgain = () => client.refetchQueries({ queryKey: entriesPages(id).queryKey });
  const refresh = () => Promise.all([entriesAgain(), refreshPlaylists(client)]);
  const everything = async () => (await allEntries(id)).map((entry) => entry.work);
  const playAt = (at: number) =>
    starts(async (read) => {
      const from = (list: WorkInfo[]) => player.play({ kind: "playlist", id }, list, at);
      // With nothing to play in what's loaded, the rest may have something.
      return (await from(works)) || (entries.hasNextPage && from(await read(everything())));
    });
  // Shuffle takes the whole playlist, not only what's loaded.
  const shuffle = () => starts(async (read) => player.shuffle(entries.hasNextPage ? await read(everything()) : works));
  const line = titlesCount(playlist.count);
  return (
    <div className="cl-page">
      {live}
      <ListHead
        back={{ to: "/playlists", label: t("playlist.back") }}
        stale={{
          error: info.isRefetchError ? info.error : entries.isRefetchError ? entries.error : null,
          retry: () => void refresh(),
        }}
        cover={<PlaylistCover playlist={playlist} />}
        name={name}
        // With no rule to put in words, its line says it's smart, as its row's does.
        facts={withLength(
          playlist.smart && !words ? t("playlist.yoursSmart", { line }) : t("playlist.yours", { line }),
          playlist,
        )}
        about={words && <RuleBox words={words} />}
        play={{
          ready: entries.hasNextPage || anyPlays(works),
          loading: entries.isPending,
          start: entries.data && (() => void playAt(0)),
        }}
        shuffle={{ ready: entries.hasNextPage || (works.length > 1 && anyPlays(works)), start: () => void shuffle() }}
        // On a TV the playlist isn't changed (DESIGN.md#states).
        actions={
          !onTv() && (
            <PlaylistMore
              playlist={playlist}
              onDeleted={() =>
                void navigate("/playlists", { replace: true, state: { flash: t("playlist.deleted", { name }) } })
              }
            />
          )
        }
        note={note}
      />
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
              // As it is now, once it can be read: the list isn't held for it.
              void entries.refetch();
              return false;
            }
            await entriesAgain();
            return true;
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
