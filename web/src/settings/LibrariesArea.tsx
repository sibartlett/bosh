// Settings → Libraries, whole for phase 1a: the libraries in their shared
// order, each with its scan as it runs and its folders (how each finds
// changes, its last scan and files, and what's offline, with Check again
// and Forget), and Scan now; adding one; and a library's
// page, where its name, language and country save as they change, folders
// are added (a supported library is scanned at once) or taken away, and the
// library removed.
// Taking a folder away and removing a library ask first; nothing on disk
// is ever touched.
import { useMutation, useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useLayoutEffect, useState, type FormEvent, type ReactNode } from "react";
import { useOpened } from "../ui/useOpened";
import { Trans, useTranslation } from "react-i18next";
import { Link, useNavigate } from "react-router";
import { api, call, Failure, type Library } from "../api";
import { count, scanLeft, when } from "../format";
import { libraryQuery } from "../folders";
import { awaitedKey } from "../queries";
import { refreshForgotten } from "../forgetFiles";
import { i18n, t as translate } from "../i18n";
import { useScanStatus } from "../scanStatus";
import type { components } from "../schema";
import { scanKinds } from "../scanKinds";
import { librariesQuery, useLocationScansEnded, useScans } from "../shell";
import {
  AskFirst,
  Badge,
  Button,
  buttonClass,
  cx,
  EmptyState,
  Field,
  FolderPicker,
  Icon,
  IconButton,
  kindIcon,
  Notice,
  Problem,
  Skeleton,
} from "../ui";
import { focusable } from "../ui/focusable";
import { aboutFields, AreaHead, asError, Choose, fieldError, Section, useEdited, useFlash, useSay } from "./common";
import { countryChoices, followsServer, languageChoices, ownLanguageName, serversChoice } from "./places";
import { LibraryTabs } from "./attention";
import { LibraryBackground, PreviewsLine } from "./BackgroundWork";
import { serverSettingsQuery } from "./ServerArea";
import { countryName } from "../names";

type Detail = components["schemas"]["LibraryDetailInfo"];
type Folder = components["schemas"]["LocationInfo"];

export { libraryQuery };

/**
 * The shared order, as administrators keep it here: the order people see
 * libraries in until a profile sets its own, whatever order the
 * administrator's own profile keeps (`GET /libraries` lists theirs). Under
 * `librariesQuery`'s key, so whatever reads the libraries again reads it too.
 */
export const sharedOrderQuery = {
  queryKey: [...librariesQuery.queryKey, "order"],
  queryFn: () => call(api.GET("/api/v1/libraries/order")),
};

/** The kinds of library, named by `common:libraryKinds`. */
const kinds = ["movies", "shows", "music", "audiobooks", "podcasts", "videos"] as const;

function kindLabel(kind: string): string {
  const key = `common:libraryKinds.${kind}`;
  return i18n.exists(key) ? translate(key as `common:libraryKinds.${(typeof kinds)[number]}`) : kind;
}

export function LibrariesArea() {
  const { t } = useTranslation("settings");
  const client = useQueryClient();
  const say = useSay();
  const flash = useFlash();
  const libraries = useQuery(sharedOrderQuery);
  const items = libraries.data?.items ?? [];
  const details = useQueries({ queries: items.map((l) => libraryQuery(l.id)) });
  const [orderSaved, setOrderSaved] = useState(false);
  const order = useMutation({
    scope: { id: "library-order" },
    mutationFn: (ids: string[]) => call(api.PUT("/api/v1/libraries/order", { body: { libraries: ids } })),
    onMutate: async (ids) => {
      // Moved at once; put back if the server says no.
      setOrderSaved(false);
      await client.cancelQueries({ queryKey: sharedOrderQuery.queryKey });
      const before = client.getQueryData(sharedOrderQuery.queryKey);
      const moved = ids.map((id) => items.find((l) => l.id === id)).filter((l): l is Library => Boolean(l));
      client.setQueryData(sharedOrderQuery.queryKey, { ...libraries.data, items: moved });
      return { before };
    },
    onError: (_error, _ids, context) => {
      // Put back, then read again: a list out of date is why it may have failed.
      client.setQueryData(sharedOrderQuery.queryKey, context?.before);
      void client.invalidateQueries({ queryKey: sharedOrderQuery.queryKey });
    },
    onSuccess: (answer) => {
      // The answer is the administrator's own list, for the rest of the app;
      // the shared order is what was sent, read again to be sure.
      client.setQueryData(librariesQuery.queryKey, answer);
      void client.invalidateQueries({ queryKey: sharedOrderQuery.queryKey });
      setOrderSaved(true);
      say(t("libraries.orderSaid"));
    },
  });
  const move = (index: number, by: number) => {
    const ids = items.map((l) => l.id);
    const [moved] = ids.splice(index, 1);
    if (moved === undefined) return;
    ids.splice(index + by, 0, moved);
    order.mutate(ids);
  };

  return (
    <div className="flex flex-col gap-section" aria-busy={libraries.isPending || undefined}>
      <AreaHead
        area="libraries"
        action={
          <Link className={buttonClass("primary")} to="/settings/libraries/new">
            <Icon name="plus" className="size-5" />
            {t("libraries.add")}
          </Link>
        }
      />
      <LibraryTabs />
      {items.length > 0 && <PreviewsLine />}
      {flash && <Notice tone="good" title={flash} />}
      {libraries.error && <Problem error={libraries.error} retry={() => void libraries.refetch()} />}
      {order.error && <Problem error={asError(order.error)} />}
      {libraries.isPending && <Skeleton className="h-40 w-full max-w-[52rem]" />}
      {libraries.data && items.length === 0 && (
        <EmptyState icon="libraries" title={t("libraries.none")}>
          {t("libraries.noneMore")}
        </EmptyState>
      )}
      {items.length > 0 && (
        <div className="flex max-w-[52rem] flex-col gap-stack">
          <p className="flex flex-wrap items-center gap-2 text-base text-ink-soft">
            {t("libraries.order")}
            {orderSaved && (
              <span className="inline-flex items-center gap-1 text-sm text-primary-strong" aria-hidden="true">
                <Icon name="check" className="size-4" />
                {t("libraries.orderSaved")}
              </span>
            )}
          </p>
          <ol className="flex flex-col gap-stack">
            {items.map((library, n) => (
              <LibraryCard
                key={library.id}
                library={library}
                canScan={scanKinds(libraries.data).includes(library.kind)}
                detail={details[n]?.data}
                first={n === 0}
                last={n === items.length - 1}
                moving={order.isPending}
                onMove={(by) => move(n, by)}
              />
            ))}
          </ol>
        </div>
      )}
    </div>
  );
}

function LibraryCard(props: {
  canScan: boolean;
  library: Library;
  detail?: Detail;
  first: boolean;
  last: boolean;
  moving: boolean;
  onMove: (by: number) => void;
}) {
  const { t } = useTranslation("settings");
  const { library, detail } = props;
  const say = useSay();
  const scans = useScans(library.id);
  const scanning = scans.running > 0;
  const scan = useMutation({
    mutationFn: () => call(api.POST("/api/v1/libraries/{id}/scan", { params: { path: { id: library.id } } })),
    onSuccess: () => say(t("libraries.scanningSaid", { name: library.name })),
  });
  // A folder's scan joining or leaving the queue is asked for again as
  // the event stream says so (`scan_queued`, shell/events.tsx).
  const folders = detail?.locations ?? [];
  return (
    <li className="flex flex-col gap-3 rounded-lg border border-line bg-raised p-4">
      <div className="flex flex-wrap items-center gap-3">
        <div className="flex min-w-0 basis-full items-center gap-3 sm:flex-1">
          <span className="grid size-10 shrink-0 place-items-center rounded-full bg-tint-soft text-primary-soft">
            <Icon name={kindIcon(library.kind)} className="size-5" />
          </span>
          <div className="min-w-0 flex-1">
            <h2 className="font-display text-subheading wrap-anywhere">{library.name}</h2>
            <p className="text-sm text-muted">
              {kindLabel(library.kind)}
              {detail && ` · ${t("libraries.folderCount", { count: folders.length, shown: count(folders.length) })}`}
            </p>
          </div>
        </div>
        <div role="group" aria-label={t("libraries.place", { name: library.name })} className="flex gap-1">
          <IconButton
            icon="up"
            label={t("libraries.moveUp", { name: library.name })}
            disabled={props.first || props.moving}
            onClick={() => props.onMove(-1)}
          />
          <IconButton
            icon="down"
            label={t("libraries.moveDown", { name: library.name })}
            disabled={props.last || props.moving}
            onClick={() => props.onMove(1)}
          />
        </div>
        <div className="flex flex-wrap gap-2">
          {props.canScan && (
            <Button
              kind="secondary"
              icon="refresh"
              busy={scan.isPending && t("libraries.starting")}
              disabled={scanning}
              onClick={() => scan.mutate()}
            >
              {scanning
                ? t("libraries.scanning")
                : scan.isSuccess
                  ? t("libraries.scanStarted")
                  : t("libraries.scanNow")}
            </Button>
          )}
          <Link
            className={buttonClass("quiet")}
            to={`/settings/libraries/${library.id}`}
            aria-label={t("libraries.editNamed", { name: library.name })}
          >
            {t("libraries.edit")}
          </Link>
        </div>
      </div>
      {scan.error && <Problem error={scan.error} />}
      {props.canScan && detail && <LibraryScan library={library} folders={folders} />}
      {folders.length > 0 && (
        <ul aria-label={t("libraries.foldersOf", { name: library.name })} className="flex flex-col gap-1">
          {folders.map((folder) => (
            <LocationRow key={folder.id} library={library} folder={folder} />
          ))}
        </ul>
      )}
    </li>
  );
}

/** The stages a scan goes through (DESIGN.md#progress-and-status-bars); their names are `settings:libraries.stages`. */
const stages = ["found", "read", "grouped", "identified", "fetched"] as const;

/**
 * A library's scan on its card: while it runs, its stages with their
 * counts, the files ready and the time left once the pace is known; else
 * when it was last scanned.
 */
function LibraryScan({ library, folders }: { library: Library; folders: Folder[] }) {
  const { t } = useTranslation("settings");
  const status = useScanStatus(library.id);
  const data = status.data;
  if (!data?.scanning) {
    const last = folders
      .map((f) => f.last_scanned)
      .filter((time): time is string => Boolean(time))
      .sort()
      .at(-1);
    return (
      <p className="flex items-center gap-2 text-sm text-muted">
        <Icon name="clock" className="size-4" />
        {t("libraries.lastScanned", { when: when(last) })}
      </p>
    );
  }
  // Each stage's count, and what it's out of: done once it has them all.
  const counts: [number, number][] = [
    [data.found, data.listed ? data.found : Number.POSITIVE_INFINITY],
    [data.read, data.listed ? data.to_read : Number.POSITIVE_INFINITY],
    [data.grouped, data.listed ? data.found : Number.POSITIVE_INFINITY],
    [data.identified, data.files],
    [data.fetched, data.files],
  ];
  const now = counts.findIndex(([n, of]) => n < of);
  const heading = `scan-${library.id}`;
  return (
    <div role="group" aria-labelledby={heading} className="flex flex-col gap-3 rounded-md bg-sunken p-3">
      <p className="flex flex-wrap items-center justify-between gap-2">
        <strong id={heading} className="flex items-center gap-2 text-md font-semibold">
          <Icon name="refresh" className="scan-turning size-4 text-primary-soft" />
          {t("libraries.scanHeading")}
        </strong>
        <span className="text-sm text-ink-soft">{scanLeft(data.seconds_left)}</span>
      </p>
      <progress
        className="scan-bar w-full"
        max={Math.max(1, data.found)}
        value={data.listed ? data.grouped : 0}
        aria-label={t("libraries.scanBar", { name: library.name })}
      />
      <ol className="grid grid-cols-5 gap-2 max-wide:grid-cols-3">
        {stages.map((stage, n) => {
          const state = now === -1 || n < now ? "done" : n === now ? "now" : "later";
          return (
            <li
              key={stage}
              className={cx(
                "flex flex-col text-sm",
                state === "done" ? "text-ink" : state === "now" ? "font-semibold text-primary-strong" : "text-muted",
              )}
            >
              <span className="flex items-center gap-1">
                {state === "done" && <Icon name="check" className="size-3.5" />}
                {t(`libraries.stages.${stage}`)}
                {state === "now" && <span className="sr-only">{` ${t("libraries.now")}`}</span>}
              </span>
              <b className="font-display text-md tabular-nums">{count(counts[n]?.[0] ?? 0)}</b>
            </li>
          );
        })}
      </ol>
    </div>
  );
}

/**
 * A folder on a library's card: how it finds changes, its last scan and
 * files, and, offline, what that means, with Check again, and Forget for
 * files gone for good.
 */
function LocationRow({ library, folder }: { library: Library; folder: Folder }) {
  const { t } = useTranslation("settings");
  const client = useQueryClient();
  const say = useSay();
  const missing = t("libraries.files", { count: folder.missing, shown: count(folder.missing) });
  const finds = folder.watched
    ? t("libraries.watching")
    : t("libraries.checksEvery", { count: folder.walk_every_hours });
  const files = t("libraries.files", { count: folder.files, shown: count(folder.files) });
  const path = { id: library.id, location: folder.id };
  const refresh = () => void client.invalidateQueries({ queryKey: libraryQuery(library.id).queryKey });
  const check = useMutation({
    mutationFn: () => call(api.POST("/api/v1/libraries/{id}/locations/{location}/scan", { params: { path } })),
    onSuccess: () => {
      say(t("libraries.checkingSaid", { root: folder.root }));
      refresh();
    },
  });
  // Its scan's end, or the folder read again changed, and it can be
  // checked again (still offline, it says so again), unless the server
  // says its scan is still queued or running: read again after the end,
  // or after `reset` when an end was missed.
  const ended = useLocationScansEnded(folder.id);
  const { reset } = check;
  useEffect(() => reset(), [ended, folder, reset]);
  const checking = check.isSuccess || folder.scan_queued;
  const offline = useForget({
    library,
    folder,
    title: t("libraries.forget.title", { count: folder.files, shown: count(folder.files), name: library.name }),
    files,
    none: folder.files === 0 || folder.reachable,
    more: "libraries.forget.more",
    forget: () => call(api.POST("/api/v1/libraries/{id}/locations/{location}/forget", { params: { path } })),
    said: (forgotten) => t("libraries.forgotSaid", { files: forgotten, name: library.name }),
  });
  const held = useForget({
    library,
    folder,
    title: t("libraries.held.forgetTitle", {
      count: folder.missing,
      shown: count(folder.missing),
      name: library.name,
    }),
    files: missing,
    none: folder.missing === 0,
    more: "libraries.held.more",
    forget: () => call(api.POST("/api/v1/libraries/{id}/locations/{location}/forget-missing", { params: { path } })),
    said: (forgotten) => t("libraries.held.said", { files: forgotten }),
  });
  return (
    <li className="flex flex-col gap-2 rounded-sm bg-sunken px-3 py-2">
      <div className="flex min-h-9 flex-wrap items-center gap-3">
        <Icon name={folderIcon(folder.root)} className="size-5 text-muted" />
        <div className="flex min-w-0 flex-1 flex-col">
          <span className="font-mono text-sm break-all">{folder.root}</span>
          <span className="text-sm text-muted">
            {t("libraries.folderLine", { finds, when: when(folder.last_scanned), files })}
          </span>
        </div>
        <Badge tone={folder.reachable ? "ok" : "away"}>
          {folder.reachable ? t("libraries.online") : t("libraries.offline")}
        </Badge>
      </div>
      {!folder.reachable && (
        <Notice
          tone="trouble"
          live={false}
          title={
            folder.offline_since
              ? t("libraries.offlineSince", { when: when(folder.offline_since) })
              : t("libraries.offlineTitle")
          }
          action={
            <div className="flex flex-wrap gap-2">
              <Button
                kind="secondary"
                icon="refresh"
                busy={check.isPending && t("libraries.asking")}
                onClick={() => check.mutate()}
              >
                {checking ? t("libraries.checking") : t("libraries.checkAgain")}
              </Button>
              {folder.files > 0 && (
                <Button kind="quiet" className="text-danger hover:text-danger" onClick={offline.ask}>
                  {t("libraries.gone")}
                </Button>
              )}
            </div>
          }
        >
          <p>{t("libraries.cantRead", { files })}</p>
          <p className="text-ink-soft">{t("libraries.checkDisk")}</p>
          {check.error && <Problem error={asError(check.error)} />}
        </Notice>
      )}
      {folder.reachable && folder.holding && folder.missing > 0 && (
        <Notice
          tone="trouble"
          live={false}
          title={t("libraries.held.title", { files: missing })}
          action={
            <Button kind="quiet" className="text-danger hover:text-danger" onClick={held.ask}>
              {t("libraries.gone")}
            </Button>
          }
        >
          <p>{t("libraries.held.body")}</p>
        </Notice>
      )}
      {held.dialog}
      {offline.dialog}
    </li>
  );
}

/**
 * While `asking` a question, remembers what's around the button that asked
 * it: if both go (the files or the folder went on another screen), focus
 * goes to the control that was nearest it (its row's, then its library's,
 * then the page's) rather than nowhere.
 */
function useFocusNearby(asking: boolean) {
  useLayoutEffect(() => {
    // The dialog, opened after this, takes focus from it.
    const opener = document.activeElement;
    const main = opener?.closest("main");
    if (!asking || !opener || !main) return;
    const controls = [...main.querySelectorAll<HTMLElement>(focusable)];
    const at = controls.indexOf(opener as HTMLElement);
    const nearest = [...controls.slice(at + 1), ...controls.slice(0, at).reverse()];
    const around: Element[] = [];
    for (let el = opener.parentElement; el && main.contains(el); el = el.parentElement) around.push(el);
    return () => {
      requestAnimationFrame(() => {
        const left = around
          .filter((part) => part.isConnected)
          // What's there now last, for a page drawn anew.
          .flatMap((part) => [
            ...nearest.filter((el) => part.contains(el)),
            ...part.querySelectorAll<HTMLElement>(focusable),
          ]);
        for (const el of left) {
          // The browser gave it back, or this did.
          if (document.activeElement && document.activeElement !== document.body) return;
          el.focus();
        }
      });
    };
  }, [asking]);
}

/**
 * Forgetting a folder's files, asked first: `ask` opens the question,
 * `dialog` is it while open. Forgotten, the folder and the titles that
 * had its files are read again, and `said` says it.
 */
function useForget(props: {
  library: Library;
  folder: Folder;
  title: string;
  /** The files that go: "120 files". */
  files: string;
  /** None are left to go: forgotten on another screen, or their folder is back. */
  none: boolean;
  /** The words for what becomes of them. */
  more: "libraries.forget.more" | "libraries.held.more";
  forget: () => Promise<{ files: number }>;
  said: (files: string) => string;
}): { ask: () => void; dialog: ReactNode } {
  const { t } = useTranslation("settings");
  const client = useQueryClient();
  const say = useSay();
  const [asking, setAsking] = useState(false);
  const { library, folder } = props;
  const forget = useMutation({
    mutationKey: awaitedKey(library.id),
    mutationFn: props.forget,
    onSuccess: (answer) => {
      setAsking(false);
      refreshForgotten(client);
      say(props.said(t("libraries.files", { count: answer.files, shown: count(answer.files) })));
    },
  });
  useFocusNearby(asking);
  // Nothing's left to ask about.
  if (asking && props.none && !forget.isPending) setAsking(false);
  const dialog = asking && (
    <AskFirst
      title={props.title}
      confirm={t("libraries.forget.confirm", { files: props.files })}
      busy={forget.isPending && t("libraries.forget.forgetting")}
      error={forget.error}
      onConfirm={() => forget.mutate()}
      onCancel={() => {
        setAsking(false);
        forget.reset();
      }}
    >
      <p>{t("libraries.onlyReads")}</p>
      <p>
        <Trans
          t={t}
          i18nKey={props.more}
          components={{ root: <span className="font-mono">{folder.root}</span>, name: <bdi>{library.name}</bdi> }}
        />
      </p>
    </AskFirst>
  );
  const ask = () => {
    // Not with what went wrong the last time.
    forget.reset();
    setAsking(true);
  };
  return { ask, dialog };
}

/** A folder's icon: a disk for one on a share, a folder for one on this computer (mockups/web/admin.js). */
function folderIcon(root: string): "disk" | "folder" {
  return /^(\/\/|\\\\)|^[a-z][a-z0-9+.-]*:\/\//i.test(root) ? "disk" : "folder";
}

function FolderRow({ root, reachable, children }: { root: string; reachable?: boolean; children?: ReactNode }) {
  const { t } = useTranslation("settings");
  return (
    <li className="flex min-h-11 flex-wrap items-center gap-3 rounded-sm bg-sunken px-3 py-1">
      <Icon name={folderIcon(root)} className="size-5 text-muted" />
      <span className="min-w-0 flex-1 font-mono text-sm break-all">{root}</span>
      {reachable !== undefined && (
        <Badge tone={reachable ? "ok" : "away"}>{reachable ? t("libraries.online") : t("libraries.offline")}</Badge>
      )}
      {children}
    </li>
  );
}

/** A library's page: `null` to add one. */
export function LibraryPage({ id }: { id: string | null }) {
  const { t } = useTranslation("settings");
  const detail = useQuery({ ...libraryQuery(id ?? ""), enabled: id !== null });
  const libraries = useQuery(librariesQuery);
  const canScan = detail.data && scanKinds(libraries.data).includes(detail.data.kind);
  const back = { to: "/settings/libraries", label: t("libraries.back") };
  if (id === null) {
    return (
      <div className="flex flex-col gap-section">
        <AreaHead area="libraries" guide="folders" title={t("libraries.add")} back={back} />
        {libraries.data ? (
          <NewLibrary choices={scanKinds(libraries.data)} />
        ) : libraries.error ? (
          <Problem error={libraries.error} retry={() => void libraries.refetch()} />
        ) : (
          <Skeleton className="h-40 w-full" />
        )}
      </div>
    );
  }
  if (detail.error instanceof Failure && detail.error.status === 404) {
    return (
      <div className="flex flex-col gap-section">
        <AreaHead area="libraries" title={t("libraries.noSuch")} back={back} line={t("libraries.noSuchLine")} />
      </div>
    );
  }
  return (
    <div className="flex flex-col gap-section" aria-busy={detail.isPending || undefined}>
      <AreaHead
        area="libraries"
        guide="folders"
        title={detail.data?.name ?? t("libraries.library")}
        back={back}
        line={detail.data && !canScan ? t("libraries.lineLater") : t("libraries.line")}
      />
      {detail.error && <Problem error={detail.error} retry={() => void detail.refetch()} />}
      {detail.isPending && <Skeleton className="h-64 w-full max-w-[44rem]" />}
      {detail.data && <EditLibrary library={detail.data} canScan={!!canScan} />}
    </div>
  );
}

/**
 * Adding a library: Settings' page, and setup's Libraries step, which says
 * `onAdded` (instead of going back to the list) and `onCancel`.
 */
export function NewLibrary(props: {
  choices: string[];
  folderHelp?: { label: string; content: ReactNode };
  onAdded?: (added: Detail, said: string) => void;
  onCancel?: () => void;
}) {
  const { t } = useTranslation("settings");
  const client = useQueryClient();
  const navigate = useNavigate();
  const server = useQuery(serverSettingsQuery);
  const [name, setName] = useState("");
  const { choices } = props;
  const [selected, setKind] = useState("");
  const kind = choices.includes(selected) ? selected : (choices[0] ?? "");
  const [language, setLanguage] = useState<string | null>(null);
  const [country, setCountry] = useState<string | null>(null);
  const [folders, setFolders] = useState<string[]>([]);
  const [tried, setTried] = useState(false);
  // Left on the server's, a language or country isn't sent, so the library
  // follows the server's when that changes; one chosen is set.
  const serverLanguage = server.data?.language;
  const serverCountry = server.data?.country;
  const add = useMutation({
    mutationFn: () =>
      call(
        api.POST("/api/v1/libraries", {
          body: {
            name: name.trim(),
            kind,
            ...(language ? { language } : {}),
            ...(country ? { country } : {}),
            locations: folders.map((root) => ({ root })),
          },
        }),
      ),
    onSuccess: (added) => {
      void client.invalidateQueries({ queryKey: librariesQuery.queryKey });
      const flash = t("libraries.addedScanning", { name: added.name });
      if (props.onAdded) return props.onAdded(added, flash);
      // The form isn't left in history to come back to.
      navigate("/settings/libraries", { replace: true, state: { flash } });
    },
  });
  const submit = (event: FormEvent) => {
    event.preventDefault();
    setTried(true);
    if (name.trim() && folders.length > 0 && serverLanguage && serverCountry && !add.isPending) add.mutate();
  };
  const nameError = tried && !name.trim() ? t("libraries.nameEmpty") : fieldError(add.error, "name");
  const [emptyRoot, setEmptyRoot] = useState(false);
  const foldersError = tried && folders.length === 0 ? t("libraries.foldersEmpty") : fieldError(add.error, "locations");
  const help = useOpened(emptyRoot || !!foldersError);
  if (!choices.length) return <p>{t("libraries.noKinds")}</p>;
  return (
    <form onSubmit={submit} noValidate aria-label={t("libraries.add")} className="flex max-w-[44rem] flex-col gap-5">
      <Field
        label={t("libraries.name")}
        value={name}
        maxLength={100}
        autoComplete="off"
        error={nameError}
        onChange={(e) => setName(e.target.value)}
      />
      <Choose
        label={t("libraries.kind")}
        value={kind}
        choices={choices.map((k) => ({ value: k, label: kindLabel(k) }))}
        hint={t("libraries.kindHint")}
        onChange={setKind}
      />
      {server.error && <Problem error={server.error} retry={() => void server.refetch()} />}
      {serverLanguage && serverCountry ? (
        <div className="flex flex-wrap gap-4">
          <Choose
            label={t("libraries.language")}
            value={language ?? followsServer}
            leading={[serversChoice(ownLanguageName(serverLanguage))]}
            choices={languageChoices(serverLanguage)}
            error={fieldError(add.error, "language")}
            onChange={(chosen) => setLanguage(chosen || null)}
          />
          <Choose
            label={t("libraries.country")}
            value={country ?? followsServer}
            leading={[serversChoice(countryName(serverCountry))]}
            choices={countryChoices(serverCountry)}
            error={fieldError(add.error, "country")}
            onChange={(chosen) => setCountry(chosen || null)}
          />
        </div>
      ) : (
        !server.error && <Skeleton className="h-20 w-full" />
      )}
      <fieldset className="flex flex-col gap-3">
        <legend className="mb-2 text-sm font-semibold text-ink-soft">{t("libraries.folders")}</legend>
        {folders.length > 0 && (
          <ul className="flex flex-col gap-1">
            {folders.map((root) => (
              <FolderRow key={root} root={root}>
                <Button
                  kind="quiet"
                  onClick={() => setFolders(folders.filter((f) => f !== root))}
                  aria-label={t("libraries.leaveOutNamed", { root })}
                >
                  {t("libraries.leaveOut")}
                </Button>
              </FolderRow>
            ))}
          </ul>
        )}
        {foldersError && (
          <p role="alert" className="flex items-start gap-1.5 text-sm text-danger">
            <Icon name="alert" className="mt-px size-4" />
            {foldersError}
          </p>
        )}
        <FolderPicker
          buttonLabel={props.onAdded ? undefined : t("libraries.addFolder")}
          label={t("libraries.addFolder")}
          onEmptyRoot={props.folderHelp && setEmptyRoot}
          onChoose={(root) => setFolders((was) => (was.includes(root) ? was : [...was, root]))}
        />
        {props.folderHelp && (
          <details {...help}>
            <summary className="cursor-pointer py-3 font-semibold pointer-coarse:min-h-[44px]">
              {props.folderHelp.label}
            </summary>
            {props.folderHelp.content}
          </details>
        )}
      </fieldset>
      {add.error && !aboutFields(add.error) && <Problem error={asError(add.error)} />}
      <div className="flex flex-wrap gap-3">
        <Button type="submit" kind="primary" busy={add.isPending && t("libraries.adding")}>
          {t("libraries.addLibrary")}
        </Button>
        {props.onAdded ? (
          props.onCancel && (
            <Button kind="quiet" onClick={props.onCancel}>
              {t("cancel")}
            </Button>
          )
        ) : (
          <Link className={buttonClass("quiet")} to="/settings/libraries">
            {t("cancel")}
          </Link>
        )}
      </div>
    </form>
  );
}

function EditLibrary({ library, canScan }: { library: Detail; canScan: boolean }) {
  const { t } = useTranslation("settings");
  const client = useQueryClient();
  const navigate = useNavigate();
  const say = useSay();
  const [sending, setSending] = useState<string | undefined>(undefined);
  // The server's language and country, to name them beside a library's own:
  // a library that follows them has them already.
  const server = useQuery(serverSettingsQuery);
  const serverLanguage = library.language_follows ? library.language : server.data?.language;
  const serverCountry = library.country_follows ? library.country : server.data?.country;
  const [name, setName] = useEdited(library.name, sending);
  const [empty, setEmpty] = useState(false);
  const [saved, setSaved] = useState<{ name?: boolean; place?: boolean; folders?: boolean }>({});
  const [takingAway, setTakingAway] = useState<{ id: string; root: string } | null>(null);
  const [removing, setRemoving] = useState(false);
  useFocusNearby(takingAway !== null || removing);
  const key = libraryQuery(library.id).queryKey;
  const refresh = () => {
    void client.invalidateQueries({ queryKey: key });
    void client.invalidateQueries({ queryKey: librariesQuery.queryKey });
  };

  // The name, and the language and country, each with its own error and
  // "Saved"; one change at a time, in order.
  const changeOf = (part: "name" | "place", words: string) => ({
    scope: { id: `library-${library.id}` },
    mutationFn: (body: components["schemas"]["LibraryChangeRequest"]) =>
      call(api.PATCH("/api/v1/libraries/{id}", { params: { path: { id: library.id } }, body })),
    onMutate: () => setSaved((s) => ({ ...s, [part]: false })),
    onSuccess: (answer: Detail) => {
      client.setQueryData(key, answer);
      void client.invalidateQueries({ queryKey: librariesQuery.queryKey });
      setSaved((s) => ({ ...s, [part]: true }));
      say(words);
    },
  });
  const rename = useMutation({
    ...changeOf("name", t("libraries.saidSaved")),
    onMutate: (body: components["schemas"]["LibraryChangeRequest"]) => {
      setSaved((s) => ({ ...s, name: false }));
      setSending(body.name ?? undefined);
    },
    onSettled: () => setSending(undefined),
  });
  const place = useMutation(changeOf("place", canScan ? t("libraries.placeSaid") : t("libraries.saidSaved")));
  const addFolder = useMutation({
    onMutate: () => setSaved((s) => ({ ...s, folders: false })),
    mutationFn: (root: string) =>
      call(api.POST("/api/v1/libraries/{id}/locations", { params: { path: { id: library.id } }, body: { root } })),
    onSuccess: (added) => {
      setSaved((s) => ({ ...s, folders: true }));
      refresh();
      say(
        canScan
          ? t("libraries.folderAddedScanning", { root: added.root })
          : t("libraries.folderAdded", { root: added.root }),
      );
    },
  });
  const takeAway = useMutation({
    mutationKey: awaitedKey(library.id),
    onMutate: () => setSaved((s) => ({ ...s, folders: false })),
    mutationFn: (location: string) =>
      call(
        api.DELETE("/api/v1/libraries/{id}/locations/{location}", { params: { path: { id: library.id, location } } }),
      ),
    onSuccess: () => {
      setTakingAway(null);
      setSaved((s) => ({ ...s, folders: true }));
      refresh();
      say(t("libraries.takenAway"));
    },
  });
  // Taken away on another screen: there's nothing left to ask about.
  if (takingAway && !takeAway.isPending && !library.locations?.some((l) => l.id === takingAway.id)) setTakingAway(null);
  const remove = useMutation({
    mutationKey: awaitedKey(library.id),
    mutationFn: () => call(api.DELETE("/api/v1/libraries/{id}", { params: { path: { id: library.id } } })),
    onSuccess: () => {
      // Gone from the list at once, then read again; its page isn't left in
      // history to come back to.
      const without = (list: { items: Library[] } | undefined) =>
        list ? { ...list, items: list.items.filter((l) => l.id !== library.id) } : list;
      client.setQueryData(librariesQuery.queryKey, without);
      client.setQueryData(sharedOrderQuery.queryKey, without);
      client.removeQueries({ queryKey: key });
      void client.invalidateQueries({ queryKey: librariesQuery.queryKey });
      navigate("/settings/libraries", {
        replace: true,
        state: { flash: t("libraries.removed", { name: library.name }) },
      });
    },
  });

  const saveName = (event?: FormEvent) => {
    event?.preventDefault();
    const trimmed = name.trim();
    // What it will be: the name being sent, else the saved one. The same
    // again (Enter, then leaving the field) is sent once.
    if (trimmed === (rename.isPending ? rename.variables?.name : library.name)) {
      setEmpty(false);
      return;
    }
    setEmpty(!trimmed);
    if (trimmed) rename.mutate({ name: trimmed });
  };
  const nameError = empty ? t("libraries.nameEmpty") : fieldError(rename.error, "name");
  const folders = library.locations ?? [];

  return (
    <>
      <Section id="library-name" title={t("libraries.nameAndKind")} saved={Boolean(saved.name) && !nameError}>
        <form onSubmit={saveName} noValidate className="flex flex-col gap-3">
          <Field
            label={t("libraries.name")}
            value={name}
            maxLength={100}
            autoComplete="off"
            error={nameError}
            hint={t("libraries.kindStays", { kind: kindLabel(library.kind) })}
            onChange={(event) => setName(event.target.value)}
            onBlur={() => saveName()}
          />
          {rename.error && !aboutFields(rename.error) && <Problem error={asError(rename.error)} />}
        </form>
      </Section>
      <Section id="library-place" title={t("libraries.placeTitle")} saved={Boolean(saved.place)}>
        <p className="text-base text-ink-soft">{t("libraries.placeLine")}</p>
        <div className="flex flex-wrap gap-4">
          <Choose
            label={t("libraries.language")}
            value={library.language_follows ? followsServer : library.language}
            leading={[serversChoice(serverLanguage && ownLanguageName(serverLanguage))]}
            choices={languageChoices(library.language)}
            error={fieldError(place.error, "language")}
            onChange={(language) => place.mutate({ language: language || null })}
          />
          <Choose
            label={t("libraries.country")}
            value={library.country_follows ? followsServer : library.country}
            leading={[serversChoice(serverCountry && countryName(serverCountry))]}
            choices={countryChoices(library.country)}
            error={fieldError(place.error, "country")}
            onChange={(country) => place.mutate({ country: country || null })}
          />
        </div>
        {place.error && !aboutFields(place.error) && <Problem error={asError(place.error)} />}
      </Section>
      <Section id="library-folders" title={t("libraries.folders")} saved={saved.folders}>
        <ul aria-label={t("libraries.folders")} className="flex flex-col gap-1">
          {folders.map((folder) => (
            <FolderRow key={folder.id} root={folder.root} reachable={folder.reachable}>
              {folders.length > 1 && (
                <Button
                  kind="quiet"
                  className="text-danger hover:text-danger"
                  aria-label={t("libraries.takeAwayNamed", { root: folder.root })}
                  onClick={() => {
                    takeAway.reset();
                    setTakingAway({ id: folder.id, root: folder.root });
                  }}
                >
                  {t("libraries.takeAway")}
                </Button>
              )}
            </FolderRow>
          ))}
        </ul>
        <FolderPicker
          label={t("libraries.addFolder")}
          buttonLabel={t("libraries.addFolder")}
          onChoose={(root) => addFolder.mutate(root)}
          onCancel={() => addFolder.reset()}
          busy={addFolder.isPending && t("libraries.adding")}
        />
        {addFolder.error && <Problem error={asError(addFolder.error)} />}
      </Section>
      <LibraryBackground library={library} />
      <section
        aria-labelledby="library-remove"
        className="flex max-w-[44rem] flex-col gap-3 rounded-lg border border-danger p-4"
      >
        <h2 id="library-remove" className="font-display text-subheading">
          {t("libraries.remove.heading")}
        </h2>
        <p className="text-base text-ink-soft">{t("libraries.remove.line", { name: library.name })}</p>
        <Button kind="danger" className="self-start" onClick={() => setRemoving(true)}>
          {t("libraries.remove.button", { name: library.name })}
        </Button>
      </section>
      {takingAway && (
        <AskFirst
          title={t("libraries.takeAwayAsk.title", { name: library.name })}
          confirm={t("libraries.takeAwayAsk.confirm")}
          busy={takeAway.isPending && t("libraries.takeAwayAsk.busy")}
          error={takeAway.error}
          onConfirm={() => takeAway.mutate(takingAway.id)}
          onCancel={() => {
            setTakingAway(null);
            takeAway.reset();
          }}
        >
          <p>{t("libraries.onlyReads")}</p>
          <p>
            <Trans
              t={t}
              i18nKey="libraries.takeAwayAsk.more"
              components={{
                root: <span className="font-mono">{takingAway.root}</span>,
                name: <bdi>{library.name}</bdi>,
              }}
            />
          </p>
        </AskFirst>
      )}
      {removing && (
        <AskFirst
          title={t("libraries.remove.title", { name: library.name })}
          confirm={t("libraries.remove.confirm")}
          busy={remove.isPending && t("libraries.remove.busy")}
          error={remove.error}
          onConfirm={() => remove.mutate()}
          onCancel={() => {
            setRemoving(false);
            remove.reset();
          }}
        >
          <p>{t("libraries.onlyReads")}</p>
          <p>{t("libraries.remove.more", { name: library.name })}</p>
        </AskFirst>
      )}
    </>
  );
}
