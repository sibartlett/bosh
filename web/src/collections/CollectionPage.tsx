// A collection's page (DESIGN.md#collections-and-playlists): back to its
// library's collections, then the head (the cover beside the name, a facts
// line, the summary, and Play, Shuffle and, for administrators, More),
// then the grid with a Sort above it. Administrators read how it's made in
// a quiet box under the summary; a watcher of one that's different for
// each person reads one line, "Made for whoever is looking". Change the
// order turns the grid into the ordered list.
import { keepPreviousData, useInfiniteQuery, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link, useNavigate, useParams } from "react-router";
import { Failure, isAdmin, type Me, type WorkInfo } from "../api";
import { GridSkeleton } from "../browse";
import { PosterGrid } from "../PosterGrid";
import { duration } from "../format";
import { NothingHere } from "../nothingHere";
import { librariesQuery, useSetCurrentLibrary } from "../shell";
import {
  Button,
  buttonClass,
  EmptyState,
  Icon,
  LoadMore,
  MenuButton,
  pagesItems,
  Problem,
  Stale,
  usePageTitle,
} from "../ui";
import {
  allCollectionWorks,
  change,
  collectionQuery,
  collectionWorks,
  COLLECTION_SORTS,
  madeKind,
  movedTo,
  orderable,
  refreshCollections,
  toolName,
  type Collection,
  type CollectionSort,
} from "./data";
import { CollectionCover, worksWord, yearSpan } from "./covers";
import { ListHead, ListHeadSkeleton, QuietBox, RuleBox } from "./ListHead";
import { useCollectionManage, type CollectionNote } from "./manage";
import { OrderedList } from "./OrderedList";
import { onTv } from "../shell/tv";
import { anyPlays, usePlayList, useStarts } from "./playing";
import { readRule, ruleWords } from "./rules";
import { useSay } from "./say";
import { UnreadableRuleArea } from "./UnreadableRule";
import { pagedQuery, readPressed } from "../queries";
import "./collections.css";

export function CollectionPage({ me }: { me: Me }) {
  const { id = "" } = useParams();
  return <Collection_ key={id} id={id} me={me} />;
}

/** The facts line: how many, the years they span and how long they run. */
function facts(
  collection: Collection,
  works: WorkInfo[] | undefined,
  libraryKind: string | undefined,
  all: boolean,
): string[] {
  const out = [worksWord(libraryKind, collection.count)];
  const years = (works ?? []).map((w) => w.year).filter((y): y is number => typeof y === "number");
  if (all && years.length > 0) {
    const [first, last] = [Math.min(...years), Math.max(...years)];
    // One year is all of them only when none is without one.
    if (first !== last || years.length === works?.length) out.push(yearSpan(first, last));
  }
  if (collection.runtime_minutes) out.push(duration(collection.runtime_minutes * 60_000));
  return out;
}

function Collection_({ id, me }: { id: string; me: Me }) {
  const { t } = useTranslation("collections");
  const client = useQueryClient();
  const navigate = useNavigate();
  const admin = isAdmin(me);
  const info = useQuery(collectionQuery(id));
  const collection = info.data;
  usePageTitle(collection?.title);
  const libraries = useQuery(librariesQuery);
  const library = libraries.data?.items.find((l) => l.id === collection?.library);
  useSetCurrentLibrary(collection?.library ?? null);
  const [sort, setSort] = useState<CollectionSort>("custom");
  // An order was chosen, so Sort stays whether it loads or not, the first one read again too.
  const [sorted, setSorted] = useState(false);
  const [ordering, setOrdering] = useState(false);
  const [note, setNote] = useState<{ text: string; undo?: () => void; arrange?: string } | null>(null);
  const { say, live } = useSay();
  const works = useInfiniteQuery({
    // A page's `next` is good for its own order only: each order is its own list.
    ...pagedQuery(["collection-works", id, sort], (after) => collectionWorks(id, sort, after)),
    enabled: !!collection,
    // The order before stays in sight, and Sort keeps the keyboard, until the new one has loaded.
    // Changing the order moves works in their own order only, so that one is waited for.
    placeholderData: ordering ? undefined : keepPreviousData,
  });
  /** After a change of them. Unlike `works.refetch`, not waited for with no connection: the change is made. */
  const worksAgain = () => client.refetchQueries({ queryKey: ["collection-works", id, sort] });
  const waiting = works.isPlaceholderData;
  const player = usePlayList();
  const starts = useStarts(setNote, t("page.nothingToPlay"));
  // Ordering shows every work, so each can be moved.
  useEffect(() => {
    // A page that fails stops it: the notice above the list asks once more.
    if (ordering && works.hasNextPage && !works.isFetchingNextPage && !works.isFetchNextPageError)
      void works.fetchNextPage();
  }, [ordering, works.hasNextPage, works.isFetchingNextPage, works.isFetchNextPageError]);
  const items = pagesItems(works.data, (work) => work.id);
  const total = works.data?.pages[0]?.total;
  // By what's shown: `hasNextPage` is the new order's, which says nothing while it loads.
  const more = !!works.data?.pages.at(-1)?.next;
  const loadedAll = !!works.data && !more;

  if (
    (info.error instanceof Failure && info.error.status === 404) ||
    (works.error instanceof Failure && works.error.status === 404)
  )
    return <NothingHere />;
  if (info.error && !collection) return <Problem error={info.error} retry={() => void info.refetch()} />;
  if (!collection)
    return (
      <div className="cl-page" aria-busy="true">
        <ListHeadSkeleton />
        <GridSkeleton />
      </div>
    );

  const made = madeKind(collection);
  const rule = made === "smart" && collection.made?.rule ? readRule(collection.made.rule) : null;
  const unreadable = !!collection.made?.rule_unreadable;
  const sorts = COLLECTION_SORTS;
  const playAt = (at: number) =>
    starts(async (read) => {
      const from = (list: WorkInfo[]) =>
        player.play({ kind: "collection", id }, list, at, sort === "custom" || sort === collection.sort);
      // With nothing to play in what's loaded, the rest may have something.
      return (await from(items)) || (!loadedAll && from(await read(allCollectionWorks(id, sort))));
    });
  // Shuffle takes the whole collection, not only what's loaded.
  const shuffle = () => starts(async (read) => player.shuffle(loadedAll ? items : await read(allCollectionWorks(id))));
  // Change the order moves works in the order the collection is listed in.
  // One a tool keeps sorted (by title, say) takes that order as its own at
  // the first move, on the server: starting changes nothing anyone sees.
  const startOrdering = () => {
    setSort("custom");
    setOrdering(true);
  };
  const empty = works.data && items.length === 0;
  const sorting = !ordering && !empty && (!!works.data || sorted);
  const name = collection.title;
  return (
    <div className="cl-page">
      {live}
      <ListHead
        back={library && { to: `/libraries/${library.id}/collections`, label: t("page.back", { name: library.name }) }}
        backdrop={collection.backdrop}
        stale={{
          error: info.isRefetchError ? info.error : works.isRefetchError ? works.error : null,
          retry: () => void (info.isRefetchError ? info.refetch() : works.refetch()),
        }}
        cover={<CollectionCover collection={collection} libraryKind={library?.kind} />}
        name={name}
        // With no rule to put in words, its line says it's smart, as its card's does.
        facts={
          unreadable
            ? t("card.smart", { what: worksWord(library?.kind, collection.count) })
            : facts(collection, items, library?.kind, loadedAll).join(" · ")
        }
        summary={collection.summary}
        about={
          admin ? (
            <SourceBox collection={collection} rule={rule} />
          ) : (
            collection.for_whoever_is_looking && (
              <p className="cl-for-you">
                <Icon name="person" />
                {t("page.forWhoever")}
              </p>
            )
          )
        }
        play={{
          ready: !waiting && (more || anyPlays(items)),
          loading: works.isPending || waiting,
          start: works.data && !waiting ? () => void playAt(0) : undefined,
        }}
        shuffle={{ ready: more || (items.length > 1 && anyPlays(items)), start: () => void shuffle() }}
        actions={
          admin &&
          !onTv() && (
            <CollectionMore
              collection={collection}
              libraryName={library?.name ?? ""}
              ordering={ordering}
              onOrder={startOrdering}
              onNote={setNote}
              onDeleted={() =>
                void navigate(library ? `/libraries/${library.id}/collections` : "/", {
                  replace: true,
                  state: { flash: t("page.deleted", { name }) },
                })
              }
            />
          )
        }
        note={note}
        noteLink={
          note?.arrange && (
            <Link className="link-button" to={note.arrange}>
              {t("rows.arrangeShort")}
            </Link>
          )
        }
      />
      {sorting && (
        <div className="cl-sort">
          <label>
            {t("page.sort")}
            <select
              value={sort}
              onChange={(event) => {
                setSort(event.target.value as CollectionSort);
                setSorted(true);
              }}
            >
              {sorts.map((s) => (
                <option key={s} value={s}>
                  {s === "custom"
                    ? made === "smart"
                      ? t("page.sorts.rule")
                      : t("page.sorts.custom")
                    : t(`page.sorts.${s}`)}
                </option>
              ))}
            </select>
          </label>
          <span role="status" aria-busy={waiting || undefined}>
            {total !== undefined && worksWord(library?.kind, total)}
          </span>
        </div>
      )}
      {works.error && !works.data && <Problem error={works.error} retry={() => void works.refetch()} />}
      {!works.data && !works.error && <GridSkeleton />}
      <UnreadableRuleArea shown={unreadable && !!empty} edit={`/collections/${id}/edit`} />
      {empty &&
        !unreadable &&
        (admin && made === "smart" ? (
          <EmptyState
            icon="sliders"
            title={t("page.noMatch")}
            action={
              <Link className={buttonClass("secondary")} to={`/collections/${id}/edit`}>
                {t("page.editRule")}
              </Link>
            }
          />
        ) : collection.for_whoever_is_looking ? (
          <EmptyState
            icon="check"
            title={t("page.allWatched", { name })}
            action={
              library && (
                <Link className={buttonClass("secondary")} to={`/libraries/${library.id}`}>
                  {t("page.browse", { name: library.name })}
                </Link>
              )
            }
          >
            {t("page.fillsAgain")}
          </EmptyState>
        ) : (
          <EmptyState icon="libraries" title={t("page.empty", { name })}>
            {admin ? t("page.emptyAdmin") : t("page.emptyMember")}
          </EmptyState>
        ))}
      {works.data && items.length > 0 && ordering && (
        <>
          <Stale
            className="mb-4"
            error={works.isFetchNextPageError ? works.error : null}
            retry={() => void works.fetchNextPage()}
          />
          <div className="cl-order-head">
            <p>{library?.kind === "shows" ? t("order.howShows") : t("order.howMovies")}</p>
            <Button kind="primary" onClick={() => setOrdering(false)}>
              {t("order.done")}
            </Button>
          </div>
          <OrderedList
            label={t("order.label", { name })}
            rows={items.map((work) => ({ key: work.id, work }))}
            place={`collection-order:${id}`}
            say={say}
            onPlay={(at) => void playAt(at)}
            onMove={async (key, to) => {
              try {
                // Right after the work now before it, so one not yet loaded stays put.
                await change.moveWork(
                  id,
                  key,
                  movedTo(
                    items.map((work) => work.id),
                    key,
                    to,
                  ),
                );
              } catch (error) {
                setNote({ text: (error as Error).message });
                // As it is now, once it can be read: the list isn't held for it.
                void works.refetch();
                return false;
              }
              // The first move puts a sorted one in its own order.
              if (collection.sort !== "custom") void info.refetch();
              await worksAgain();
              return true;
            }}
            onRemove={async (row, at) => {
              // Undo puts it back after the one that was before it; in one
              // still sorted then, its order puts it back, and nothing moves.
              const before = items[at - 1]?.id;
              try {
                await change.removeWork(id, row.key);
                await worksAgain();
                void refreshCollections(client);
                setNote({
                  text: t("order.removed", { title: row.work.title }),
                  undo: () =>
                    void change
                      .addWorks(id, [row.key])
                      .then(() => readPressed(client, { ...collectionQuery(id), staleTime: 0 }))
                      .then((now) =>
                        now.sort === "custom"
                          ? change.moveWork(id, row.key, before ? { after: before } : { index: 0 })
                          : undefined,
                      )
                      .then(
                        () => setNote({ text: t("order.putBack", { title: row.work.title }) }),
                        (error: Error) => setNote({ text: error.message }),
                      )
                      .finally(() => {
                        void works.refetch();
                        void refreshCollections(client);
                      }),
                });
              } catch (error) {
                setNote({ text: (error as Error).message });
              }
            }}
          />
        </>
      )}
      {works.data && items.length > 0 && !ordering && (
        <>
          <PosterGrid works={items} place={`collection:${id}:${sort}`} waiting={waiting} />
          {!waiting && <LoadMore list={works} />}
        </>
      )}
    </div>
  );
}

/**
 * What only administrators read (DESIGN.md): how it's kept, in a quiet
 * box: a rule in words, or a tool that keeps it.
 */
function SourceBox({ collection, rule }: { collection: Collection; rule: ReturnType<typeof readRule> | null }) {
  const { t } = useTranslation("collections");
  const made = collection.made;
  if (!made) return null;
  const tool = made.kept_by;
  const kept = tool !== undefined && tool !== null;
  const words = rule ? ruleWords(rule) : null;
  return (
    <>
      {words && <RuleBox words={words} forEach={collection.for_whoever_is_looking} />}
      {kept && (
        <QuietBox icon="refresh" name={tool ? t("source.keptBy", { name: tool }) : t("source.keptByAnother")}>
          {t("source.keptHow")}
        </QuietBox>
      )}
    </>
  );
}

/** More (administrators): Edit, Change the order, the rows it's on, Choose artwork, Delete. */
function CollectionMore(props: {
  collection: Collection;
  libraryName: string;
  ordering: boolean;
  onOrder: () => void;
  onNote: (note: CollectionNote | null) => void;
  onDeleted: () => void;
}) {
  const { collection } = props;
  const { t } = useTranslation("collections");
  const [open, setOpen] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const manage = useCollectionManage({
    collection,
    libraryName: props.libraryName,
    open,
    trigger,
    onNote: props.onNote,
    onDeleted: () => props.onDeleted(),
  });
  const tool = toolName(collection, t);
  const close = () => {
    setOpen(false);
    trigger.current?.focus();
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
        label={t("more.for", { name: collection.title })}
        title={t("more.title")}
        menuClassName="more-menu"
      >
        {manage.items({
          close: () => setOpen(false),
          pinned: close,
          order: orderable(collection) && !props.ordering && (
            <button
              type="button"
              onClick={() => {
                close();
                props.onOrder();
              }}
            >
              <Icon name="grip" />
              <span>
                {t("more.order")}
                <small>{tool ? t("more.toolPutsBack", { name: tool }) : t("more.orderHint")}</small>
              </span>
            </button>
          ),
        })}
      </MenuButton>
      {manage.dialogs}
    </div>
  );
}
