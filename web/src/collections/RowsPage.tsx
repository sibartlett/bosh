// Rows on Home and a library's home (DESIGN.md#collections-and-playlists;
// administrators), arranged in place: reached from "Arrange Home’s rows"
// at Home's foot and "Arrange the rows on Movies’ home" at Recommended's.
// The rows that follow each person (Continue Watching, Because you
// watched, Coming soon, My List, Live TV now) come first with a lock; then each collection's row with its cover,
// its name, its library and kind, Move up, Move down and Take off. Add a
// row puts one last. Each change saves on its own, "Saved" beside it.
import { useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link, useParams } from "react-router";
import { isAdmin, type Me } from "../api";
import { itemsOf, showAhead } from "../queries";
import { sentAfter } from "../askedAs";
import { count } from "../format";
import { NothingHere } from "../nothingHere";
import { librariesQuery, useSetCurrentLibrary } from "../shell";
import { Icon, NamesLine, Problem, Skeleton, Stale, usePageTitle } from "../ui";
import { CollectionCover, worksWord } from "./covers";
import {
  libraryCollectionsQuery,
  putRows,
  refreshCollections,
  rowsQuery,
  whileSavingRows,
  type Collection,
  type Place,
} from "./data";
import { useSay } from "./say";
import "./collections.css";

export function HomeRowsPage({ me }: { me: Me }) {
  if (!isAdmin(me)) return <NothingHere />;
  return <Rows place="home" />;
}

export function LibraryRowsPage({ me }: { me: Me }) {
  const { id = "" } = useParams();
  if (!isAdmin(me)) return <NothingHere />;
  return <Rows key={id} place="library" library={id} />;
}

function Rows({ place, library }: { place: Place; library?: string }) {
  const { t } = useTranslation("collections");
  const client = useQueryClient();
  const libraries = useQuery(librariesQuery);
  useSetCurrentLibrary(library ?? null);
  const rows = useQuery(rowsQuery(place, library));
  // What may be added: the library's collections, or every library's for Home.
  const shown = (libraries.data?.items ?? []).filter((l) =>
    library ? l.id === library : l.kind === "movies" || l.kind === "shows",
  );
  const lists = useQueries({ queries: shown.map((l) => libraryCollectionsQuery(l.id)) });
  const [status, setStatus] = useState<"saving" | "saved" | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const [adding, setAdding] = useState("");
  const { say, live } = useSay();
  const root = useRef<HTMLOListElement>(null);
  const libraryInfo = libraries.data?.items.find((l) => l.id === library);
  const title = place === "home" ? t("rows.homeTitle") : t("rows.libraryTitle", { name: libraryInfo?.name ?? "" });
  // The library's name in the title once it's known.
  usePageTitle(place === "home" || libraryInfo ? title : undefined);
  // Each change shows at once and is sent in turn: one at a time, in
  // order, the newest answer kept; one refused reads the rows again.
  const sending = useRef<Promise<unknown>>(Promise.resolve());
  const latest = useRef(0);
  if (library && libraries.data && !libraryInfo) return <NothingHere />;
  const order = rows.data?.items ?? [];
  const every = lists.flatMap((q) => q.data?.items ?? []);
  const rest = every.filter((c) => !order.some((r) => r.id === c.id)).sort((a, b) => a.title.localeCompare(b.title));
  const libraryName = (c: Collection) => libraries.data?.items.find((l) => l.id === c.library)?.name ?? "";
  const libraryKind = (c: Collection) => libraries.data?.items.find((l) => l.id === c.library)?.kind;

  const save = (next: Collection[], focus?: string, words?: string) => {
    const ticket = ++latest.current;
    setStatus("saving");
    setFailed(null);
    const answered = showAhead(client, rowsQuery(place, library).queryKey, itemsOf<Collection>(), () => next);
    if (focus) requestAnimationFrame(() => root.current?.querySelector<HTMLElement>(focus)?.focus());
    if (words) say(words);
    const put = sentAfter(sending.current, () =>
      putRows(
        place,
        library,
        next.map((c) => c.id),
      ),
    );
    sending.current = whileSavingRows(
      sending.current.then(async () => {
        try {
          const answer = await put;
          answered(true);
          if (ticket !== latest.current) return;
          client.setQueryData(rowsQuery(place, library).queryKey, answer);
          void refreshCollections(client);
          setStatus("saved");
        } catch (error) {
          answered(false);
          // A newer change, sent after, says what the rows are now.
          if (ticket !== latest.current) return;
          setStatus(null);
          setFailed((error as Error).message);
          void client.invalidateQueries({ queryKey: rowsQuery(place, library).queryKey });
        }
      }),
    );
  };
  const move = (at: number, by: number) => {
    const to = at + by;
    if (to < 0 || to >= order.length) return;
    const next = [...order];
    const [row] = next.splice(at, 1);
    if (!row) return;
    next.splice(to, 0, row);
    save(
      next,
      `[data-row="${row.id}"] [data-o="${by < 0 ? "up" : "down"}"]`,
      t("ordered.moved", { at: count(to + 1), of: count(next.length) }),
    );
  };
  const takeOff = (at: number) => {
    const next = order.filter((_, i) => i !== at);
    const after = next[at] ?? next[at - 1];
    save(next, after ? `[data-row="${after.id}"] [data-o="up"]` : undefined);
  };

  const back =
    place === "home"
      ? { to: "/", label: t("rows.backHome") }
      : { to: `/libraries/${library}/recommended`, label: t("rows.backLibrary", { name: libraryInfo?.name ?? "" }) };
  const locked =
    place === "home"
      ? [
          t("rows.continueWatching"),
          t("rows.becauseYouWatched"),
          t("rows.comingSoon"),
          t("rows.myList"),
          t("rows.liveNow"),
        ]
      : [t("rows.continueWatching")];
  return (
    <div className="rows-page">
      {live}
      <Link className="cl-back" to={back.to}>
        <Icon name="left" />
        {back.label}
      </Link>
      <h1>
        <bdi>{title}</bdi>
      </h1>
      <p className="lede">
        {t("rows.lede")} {t("rows.ownLede")}
      </p>
      <Stale className="mb-4" error={rows.isRefetchError ? rows.error : null} retry={() => void rows.refetch()} />
      {failed && (
        <p className="pick-err" role="alert">
          {failed}
        </p>
      )}
      {rows.error && !rows.data ? (
        <Problem error={rows.error} retry={() => void rows.refetch()} />
      ) : !rows.data ? (
        <div aria-busy="true" className="rows-list">
          {[0, 1, 2].map((n) => (
            <Skeleton key={n} className="rows-bone" />
          ))}
        </div>
      ) : (
        <>
          <ul className="rows-list">
            {locked.map((name) => (
              <li key={name} className="rows-row is-locked">
                <span className="rows-lock" aria-hidden="true">
                  <Icon name="lock" />
                </span>
                <span className="rows-text">
                  <strong>{name}</strong>
                  <small>{t("rows.eachOwn")}</small>
                </span>
              </li>
            ))}
          </ul>
          {order.length === 0 ? (
            <p className="rows-none">{t("rows.none")}</p>
          ) : (
            <ol ref={root} className="rows-list" aria-label={title}>
              {order.map((row, at) => (
                <li key={row.id} className="rows-row" data-row={row.id}>
                  <span className="rows-art">
                    <CollectionCover collection={row} libraryKind={libraryKind(row)} />
                  </span>
                  <span className="rows-text">
                    <Link to={`/collections/${row.id}`}>
                      <strong>
                        <bdi>{row.title}</bdi>
                      </strong>
                    </Link>
                    <small>
                      <NamesLine
                        text={t("rows.line", {
                          library: libraryName(row),
                          kind: worksWord(libraryKind(row), row.count),
                        })}
                        names={[libraryName(row)]}
                        wraps
                      />
                    </small>
                  </span>
                  <span className="rows-ctl">
                    <button
                      type="button"
                      className="rows-btn"
                      data-o="up"
                      aria-label={t("rows.moveUp", { name: row.title })}
                      title={t("ordered.moveUpShort")}
                      aria-disabled={at === 0 || undefined}
                      onClick={() => move(at, -1)}
                    >
                      <Icon name="up" />
                    </button>
                    <button
                      type="button"
                      className="rows-btn"
                      data-o="down"
                      aria-label={t("rows.moveDown", { name: row.title })}
                      title={t("ordered.moveDownShort")}
                      aria-disabled={at === order.length - 1 || undefined}
                      onClick={() => move(at, 1)}
                    >
                      <Icon name="down" />
                    </button>
                    <button
                      type="button"
                      className="rows-take"
                      aria-label={t("rows.takeOff", { name: row.title })}
                      onClick={() => takeOff(at)}
                    >
                      {t("rows.takeOffShort")}
                    </button>
                  </span>
                </li>
              ))}
            </ol>
          )}
          <div className="rows-add">
            <label htmlFor="rows-add">{t("rows.add")}</label>
            <select
              id="rows-add"
              value={adding}
              disabled={rest.length === 0}
              onChange={(event) => {
                const picked = rest.find((c) => c.id === event.target.value);
                setAdding("");
                if (picked) save([...order, picked], `[data-row="${picked.id}"] [data-o="up"]`);
              }}
            >
              <option value="">{rest.length ? t("rows.addChoose") : t("rows.nothingToAdd")}</option>
              {rest.map((c) => (
                <option key={c.id} value={c.id}>
                  {place === "home" ? `${c.title} · ${libraryName(c)}` : c.title}
                </option>
              ))}
            </select>
            <span className="rows-status" role="status">
              {status === "saving" ? t("rows.saving") : status === "saved" ? t("rows.saved") : ""}
            </span>
          </div>
        </>
      )}
    </div>
  );
}
