// Settings → Libraries, whole for phase 1a: the libraries in their shared
// order, each with its scan as it runs and its folders (how each finds
// changes, its last scan and files, and what's offline, with Check again
// and Forget), and Scan now; adding one; and a library's
// page, where its name, language and country save as they change, folders
// are added (a movie library's scanned at once) or taken away, and the
// library removed.
// Taking a folder away and removing a library ask first; nothing on disk
// is ever touched.
import { useMutation, useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState, type FormEvent, type ReactNode } from "react";
import { Link, useNavigate } from "react-router";
import { api, call, Failure, type Library } from "../api";
import { count, scanLeft, when } from "../format";
import { libraryQuery } from "../folders";
import { useScanStatus } from "../scanStatus";
import type { components } from "../schema";
import { librariesQuery, useLocationScansEnded, useScans } from "../shell";
import { Badge, Button, buttonClass, cx, EmptyState, Field, FolderPicker, Icon, IconButton, kindIcon, Notice, Problem, Skeleton } from "../ui";
import { aboutFields, AreaHead, AskFirst, asError, Choose, fieldError, Section, useEdited, useFlash, useSay } from "./common";
import { countryChoices, countryName, followsServer, languageChoices, languageName, withServers } from "./places";
import { LibraryTabs } from "./attention";
import { serverSettingsQuery } from "./ServerArea";

type Detail = components["schemas"]["LibraryDetailInfo"];
type Folder = components["schemas"]["LocationInfo"];

export { libraryQuery };

const kinds: { kind: string; label: string }[] = [
  { kind: "movies", label: "Movies" },
  { kind: "shows", label: "TV shows" },
  { kind: "music", label: "Music" },
  { kind: "audiobooks", label: "Audiobooks" },
  { kind: "podcasts", label: "Podcasts" },
  { kind: "videos", label: "Home videos" },
];

/** Only movie libraries are read for now (specs/scanning.md). */
export function scanned(kind: string): boolean {
  return kind === "movies";
}

function kindLabel(kind: string): string {
  return kinds.find((k) => k.kind === kind)?.label ?? kind;
}

export function LibrariesArea() {
  const client = useQueryClient();
  const say = useSay();
  const flash = useFlash();
  const libraries = useQuery(librariesQuery);
  const items = libraries.data?.items ?? [];
  const details = useQueries({ queries: items.map((l) => libraryQuery(l.id)) });
  const [orderSaved, setOrderSaved] = useState(false);
  const order = useMutation({
    scope: { id: "library-order" },
    mutationFn: (ids: string[]) => call(api.PUT("/api/v1/libraries/order", { body: { libraries: ids } })),
    onMutate: async (ids) => {
      // Moved at once; put back if the server says no.
      setOrderSaved(false);
      await client.cancelQueries({ queryKey: librariesQuery.queryKey });
      const before = client.getQueryData(librariesQuery.queryKey);
      const moved = ids.map((id) => items.find((l) => l.id === id)).filter((l): l is Library => Boolean(l));
      client.setQueryData(librariesQuery.queryKey, { items: moved });
      return { before };
    },
    onError: (_error, _ids, context) => {
      // Put back, then read again: a list out of date is why it may have failed.
      client.setQueryData(librariesQuery.queryKey, context?.before);
      void client.invalidateQueries({ queryKey: librariesQuery.queryKey });
    },
    onSuccess: (answer) => {
      client.setQueryData(librariesQuery.queryKey, answer);
      setOrderSaved(true);
      say("Order saved.");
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
            Add a library
          </Link>
        }
      />
      <LibraryTabs />
      {flash && <Notice tone="good" title={flash} />}
      {libraries.error && <Problem error={libraries.error} retry={() => void libraries.refetch()} />}
      {order.error && <Problem error={asError(order.error)} />}
      {libraries.isPending && <Skeleton className="h-40 w-full max-w-[52rem]" />}
      {libraries.data && items.length === 0 && (
        <EmptyState icon="libraries" title="No libraries yet">
          A library is a kind of media and the folders it's in. Bosh scans a movie library as soon as it's added.
        </EmptyState>
      )}
      {items.length > 0 && (
        <div className="flex max-w-[52rem] flex-col gap-stack">
          <p className="flex flex-wrap items-center gap-2 text-base text-ink-soft">
            People see libraries in this order. Use a library's arrows to move it.
            {orderSaved && (
              <span className="inline-flex items-center gap-1 text-sm text-primary-strong" aria-hidden="true">
                <Icon name="check" className="size-4" />
                Order saved
              </span>
            )}
          </p>
          <ol className="flex flex-col gap-stack">
            {items.map((library, n) => (
              <LibraryCard
                key={library.id}
                library={library}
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
  library: Library;
  detail?: Detail;
  first: boolean;
  last: boolean;
  moving: boolean;
  onMove: (by: number) => void;
}) {
  const { library, detail } = props;
  const say = useSay();
  const scanning = useScans(library.id).running > 0;
  const scan = useMutation({
    mutationFn: () => call(api.POST("/api/v1/libraries/{id}/scan", { params: { path: { id: library.id } } })),
    onSuccess: () => say(`Scanning ${library.name}.`),
  });
  const folders = detail?.locations ?? [];
  return (
    <li className="flex flex-col gap-3 rounded-lg border border-line bg-raised p-4">
      <div className="flex flex-wrap items-center gap-3">
        <span className="grid size-10 place-items-center rounded-full bg-tint-soft text-primary-soft">
          <Icon name={kindIcon(library.kind)} className="size-5" />
        </span>
        <div className="min-w-0 flex-1">
          <h2 className="font-display text-subheading">{library.name}</h2>
          <p className="text-sm text-muted">
            {kindLabel(library.kind)}
            {detail && ` · ${folders.length} ${folders.length === 1 ? "folder" : "folders"}`}
          </p>
        </div>
        <div role="group" aria-label={`${library.name}'s place`} className="flex gap-1">
          <IconButton
            icon="up"
            label={`Move ${library.name} up`}
            disabled={props.first || props.moving}
            onClick={() => props.onMove(-1)}
          />
          <IconButton
            icon="down"
            label={`Move ${library.name} down`}
            disabled={props.last || props.moving}
            onClick={() => props.onMove(1)}
          />
        </div>
        <div className="flex flex-wrap gap-2">
          {scanned(library.kind) && (
            <Button
              kind="secondary"
              icon="refresh"
              busy={scan.isPending && "Starting…"}
              disabled={scanning}
              onClick={() => scan.mutate()}
            >
              {scanning ? "Scanning…" : scan.isSuccess ? "Scan started" : "Scan now"}
            </Button>
          )}
          <Link className={buttonClass("quiet")} to={`/settings/libraries/${library.id}`} aria-label={`Edit ${library.name}`}>
            Edit
          </Link>
        </div>
      </div>
      {scan.error && <Problem error={scan.error} />}
      {scanned(library.kind) && detail && <LibraryScan library={library} folders={folders} />}
      {folders.length > 0 && (
        <ul aria-label={`${library.name}'s folders`} className="flex flex-col gap-1">
          {folders.map((folder) => (
            <LocationRow key={folder.id} library={library} folder={folder} />
          ))}
        </ul>
      )}
    </li>
  );
}

/** The stages a scan goes through (DESIGN.md#progress-and-status-bars). */
const stages = ["Found", "Read", "Grouped", "Identified", "Fetched"] as const;

/**
 * A library's scan on its card: while it runs, its stages with their
 * counts, the files ready and the time left once the pace is known; else
 * when it was last scanned.
 */
function LibraryScan({ library, folders }: { library: Library; folders: Folder[] }) {
  const status = useScanStatus(library.id);
  const data = status.data;
  if (!data?.scanning) {
    const last = folders.map((f) => f.last_scanned).filter((t): t is string => Boolean(t)).sort().at(-1);
    return (
      <p className="flex items-center gap-2 text-sm text-muted">
        <Icon name="clock" className="size-4" />
        Last scanned {when(last)}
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
          Scanning
        </strong>
        <span className="text-sm text-ink-soft">{scanLeft(data.seconds_left)}</span>
      </p>
      <progress
        className="scan-bar w-full"
        max={Math.max(1, data.found)}
        value={data.listed ? data.grouped : 0}
        aria-label={`${library.name} scan, files ready`}
      />
      <ol className="grid grid-cols-5 gap-2 max-wide:grid-cols-3">
        {stages.map((label, n) => {
          const state = now === -1 || n < now ? "done" : n === now ? "now" : "later";
          return (
            <li
              key={label}
              className={cx(
                "flex flex-col text-sm",
                state === "done" ? "text-ink" : state === "now" ? "font-semibold text-primary-strong" : "text-muted",
              )}
            >
              <span className="flex items-center gap-1">
                {state === "done" && <Icon name="check" className="size-3.5" />}
                {label}
                {state === "now" && <span className="sr-only"> (now)</span>}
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
  const client = useQueryClient();
  const say = useSay();
  const [forgetting, setForgetting] = useState(false);
  const finds = folder.watched ? "Watching for changes" : `Checks for changes every ${folder.walk_every_hours} hours`;
  const files = `${count(folder.files)} ${folder.files === 1 ? "file" : "files"}`;
  const path = { id: library.id, location: folder.id };
  const refresh = () => void client.invalidateQueries({ queryKey: libraryQuery(library.id).queryKey });
  const check = useMutation({
    mutationFn: () => call(api.POST("/api/v1/libraries/{id}/locations/{location}/scan", { params: { path } })),
    onSuccess: () => say(`Checking ${folder.root} again.`),
  });
  // Its scan's end, or the folder read again changed, and it can be
  // checked again (still offline, it says so again).
  const ended = useLocationScansEnded(folder.id);
  const { reset } = check;
  useEffect(() => reset(), [ended, folder, reset]);
  const forget = useMutation({
    mutationFn: () => call(api.POST("/api/v1/libraries/{id}/locations/{location}/forget", { params: { path } })),
    onSuccess: (answer) => {
      setForgetting(false);
      refresh();
      void client.invalidateQueries({ queryKey: ["home"] });
      say(`Forgot ${count(answer.files)} ${answer.files === 1 ? "file" : "files"}. The folder stays in ${library.name}.`);
    },
  });
  return (
    <li className="flex flex-col gap-2 rounded-sm bg-sunken px-3 py-2">
      <div className="flex min-h-9 flex-wrap items-center gap-3">
        <Icon name={folderIcon(folder.root)} className="size-5 text-muted" />
        <div className="flex min-w-0 flex-1 flex-col">
          <span className="font-mono text-sm break-all">{folder.root}</span>
          <span className="text-sm text-muted">
            {finds} · Last scanned {when(folder.last_scanned)} · {files}
          </span>
        </div>
        <Badge tone={folder.reachable ? "ok" : "away"}>{folder.reachable ? "Online" : "Offline"}</Badge>
      </div>
      {!folder.reachable && (
        <Notice
          tone="trouble"
          live={false}
          title={folder.offline_since ? `Offline since ${when(folder.offline_since)}.` : "Offline."}
          action={
            <div className="flex flex-wrap gap-2">
              <Button kind="secondary" icon="refresh" busy={check.isPending && "Asking…"} onClick={() => check.mutate()}>
                {check.isSuccess ? "Checking…" : "Check again"}
              </Button>
              {folder.files > 0 && (
                <Button kind="quiet" className="text-danger hover:text-danger" onClick={() => setForgetting(true)}>
                  The files are gone…
                </Button>
              )}
            </div>
          }
        >
          <p>
            Bosh can't read this folder. Its {files} show as unavailable, and nothing has been removed: when the folder comes
            back, they return as they were.
          </p>
          <p className="text-ink-soft">
            Check that the disk is on and the share is mounted. If the files are gone for good, say so and Bosh tidies up.
          </p>
          {check.error && <Problem error={asError(check.error)} />}
        </Notice>
      )}
      {forgetting && (
        <AskFirst
          title={`Forget the ${files} in ${library.name}?`}
          confirm={`Forget ${files}`}
          busy={forget.isPending && "Forgetting…"}
          error={forget.error}
          onConfirm={() => forget.mutate()}
          onCancel={() => {
            setForgetting(false);
            forget.reset();
          }}
        >
          <p>Nothing on disk is touched: Bosh only reads.</p>
          <p>
            The files Bosh knew in <span className="font-mono">{folder.root}</span> leave {library.name}, with the copies they
            are. Works with no copy left go from the library. The folder stays, and what's in it when it's back is scanned as
            new.
          </p>
        </AskFirst>
      )}
    </li>
  );
}

/** A folder's icon: a disk for one on a share, a folder for one on this computer (mockups/web/admin.js). */
function folderIcon(root: string): "disk" | "folder" {
  return /^(\/\/|\\\\)|^[a-z][a-z0-9+.-]*:\/\//i.test(root) ? "disk" : "folder";
}

function FolderRow({ root, reachable, children }: { root: string; reachable?: boolean; children?: ReactNode }) {
  return (
    <li className="flex min-h-11 flex-wrap items-center gap-3 rounded-sm bg-sunken px-3 py-1">
      <Icon name={folderIcon(root)} className="size-5 text-muted" />
      <span className="min-w-0 flex-1 font-mono text-sm break-all">{root}</span>
      {reachable !== undefined && <Badge tone={reachable ? "ok" : "away"}>{reachable ? "Online" : "Offline"}</Badge>}
      {children}
    </li>
  );
}

/** A library's page: `null` to add one. */
export function LibraryPage({ id }: { id: string | null }) {
  const detail = useQuery({ ...libraryQuery(id ?? ""), enabled: id !== null });
  const back = { to: "/settings/libraries", label: "Libraries" };
  if (id === null) {
    return (
      <div className="flex flex-col gap-section">
        <AreaHead
          area="libraries"
          title="Add a library"
          back={back}
          line="Choose what kind it is and the folders it reads. Bosh scans a movie library as soon as it's added; other kinds fill in a later version."
        />
        <NewLibrary />
      </div>
    );
  }
  if (detail.error instanceof Failure && detail.error.status === 404) {
    return (
      <div className="flex flex-col gap-section">
        <AreaHead area="libraries" title="No such library" back={back} line="That library isn't on this server any more." />
      </div>
    );
  }
  return (
    <div className="flex flex-col gap-section" aria-busy={detail.isPending || undefined}>
      <AreaHead
        area="libraries"
        title={detail.data?.name ?? "Library"}
        back={back}
        line={
          detail.data && !scanned(detail.data.kind)
            ? "Its name, language and folders. Bosh reads movie libraries for now; this one fills in a later version."
            : "Its name, language and folders. A folder added is scanned at once; one taken away takes its copies with it."
        }
      />
      {detail.error && <Problem error={detail.error} retry={() => void detail.refetch()} />}
      {detail.isPending && <Skeleton className="h-64 w-full max-w-[44rem]" />}
      {detail.data && <EditLibrary library={detail.data} />}
    </div>
  );
}

/**
 * Adding a library: Settings' page, and setup's Libraries step, which says
 * `onAdded` (instead of going back to the list) and `onCancel`.
 */
export function NewLibrary(props: { onAdded?: (added: Detail, said: string) => void; onCancel?: () => void } = {}) {
  const client = useQueryClient();
  const navigate = useNavigate();
  const server = useQuery(serverSettingsQuery);
  const [name, setName] = useState("");
  const [kind, setKind] = useState("movies");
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
      const flash = scanned(added.kind)
        ? `Added ${added.name}. Its first scan has started; works appear as they're found.`
        : `Added ${added.name}. Bosh reads movie libraries for now; this one fills in a later version.`;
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
  const nameError = tried && !name.trim() ? "Enter a name. People see it in their libraries." : fieldError(add.error, "name");
  const foldersError = tried && folders.length === 0 ? "Choose at least one folder." : fieldError(add.error, "locations");
  return (
    <form onSubmit={submit} noValidate aria-label="Add a library" className="flex max-w-[44rem] flex-col gap-5">
      <Field label="Name" value={name} maxLength={100} autoComplete="off" error={nameError} onChange={(e) => setName(e.target.value)} />
      <Choose
        label="Kind"
        value={kind}
        choices={kinds.map((k) => ({ value: k.kind, label: k.label }))}
        hint="A library's kind stays what it's made as."
        onChange={setKind}
      />
      {server.error && <Problem error={server.error} retry={() => void server.refetch()} />}
      {serverLanguage && serverCountry ? (
        <div className="flex flex-wrap gap-4">
          <Choose
            label="Language for titles and summaries"
            value={language ?? followsServer}
            choices={withServers(languageChoices(serverLanguage), languageName(serverLanguage))}
            error={fieldError(add.error, "language")}
            onChange={(chosen) => setLanguage(chosen || null)}
          />
          <Choose
            label="Country"
            value={country ?? followsServer}
            choices={withServers(countryChoices(serverCountry), countryName(serverCountry))}
            error={fieldError(add.error, "country")}
            onChange={(chosen) => setCountry(chosen || null)}
          />
        </div>
      ) : (
        !server.error && <Skeleton className="h-20 w-full" />
      )}
      <fieldset className="flex flex-col gap-3">
        <legend className="mb-2 text-sm font-semibold text-ink-soft">Folders</legend>
        {folders.length > 0 && (
          <ul className="flex flex-col gap-1">
            {folders.map((root) => (
              <FolderRow key={root} root={root}>
                <Button kind="quiet" onClick={() => setFolders(folders.filter((f) => f !== root))} aria-label={`Leave out ${root}`}>
                  Leave out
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
        <FolderPicker onChoose={(root) => setFolders((was) => (was.includes(root) ? was : [...was, root]))} />
      </fieldset>
      {add.error && !aboutFields(add.error) && <Problem error={asError(add.error)} />}
      <div className="flex flex-wrap gap-3">
        <Button type="submit" kind="primary" busy={add.isPending && "Adding…"}>
          Add library
        </Button>
        {props.onAdded ? (
          props.onCancel && (
            <Button kind="quiet" onClick={props.onCancel}>
              Cancel
            </Button>
          )
        ) : (
          <Link className={buttonClass("quiet")} to="/settings/libraries">
            Cancel
          </Link>
        )}
      </div>
    </form>
  );
}

function EditLibrary({ library }: { library: Detail }) {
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
  const [adding, setAdding] = useState(false);
  const [takingAway, setTakingAway] = useState<{ id: string; root: string } | null>(null);
  const [removing, setRemoving] = useState(false);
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
    ...changeOf("name", "Saved."),
    onMutate: (body: components["schemas"]["LibraryChangeRequest"]) => {
      setSaved((s) => ({ ...s, name: false }));
      setSending(body.name ?? undefined);
    },
    onSettled: () => setSending(undefined),
  });
  const place = useMutation(
    changeOf("place", scanned(library.kind) ? "Saved. Works waiting for a match are looked up again in the background." : "Saved."),
  );
  const addFolder = useMutation({
    onMutate: () => setSaved((s) => ({ ...s, folders: false })),
    mutationFn: (root: string) =>
      call(api.POST("/api/v1/libraries/{id}/locations", { params: { path: { id: library.id } }, body: { root } })),
    onSuccess: (added) => {
      setAdding(false);
      setSaved((s) => ({ ...s, folders: true }));
      refresh();
      say(scanned(library.kind) ? `Added ${added.root}. Scanning it now.` : `Added ${added.root}.`);
    },
  });
  const takeAway = useMutation({
    onMutate: () => setSaved((s) => ({ ...s, folders: false })),
    mutationFn: (location: string) =>
      call(api.DELETE("/api/v1/libraries/{id}/locations/{location}", { params: { path: { id: library.id, location } } })),
    onSuccess: () => {
      setTakingAway(null);
      setSaved((s) => ({ ...s, folders: true }));
      refresh();
      say("The folder is taken away. Its files on disk are untouched.");
    },
  });
  const remove = useMutation({
    mutationFn: () => call(api.DELETE("/api/v1/libraries/{id}", { params: { path: { id: library.id } } })),
    onSuccess: () => {
      // Gone from the list at once, then read again; its page isn't left in
      // history to come back to.
      client.setQueryData(librariesQuery.queryKey, (list: { items: Library[] } | undefined) =>
        list ? { ...list, items: list.items.filter((l) => l.id !== library.id) } : list,
      );
      client.removeQueries({ queryKey: key });
      void client.invalidateQueries({ queryKey: librariesQuery.queryKey });
      navigate("/settings/libraries", {
        replace: true,
        state: { flash: `Removed ${library.name}. Its files on disk are untouched.` },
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
  const nameError = empty ? "Enter a name. People see it in their libraries." : fieldError(rename.error, "name");
  const folders = library.locations ?? [];

  return (
    <>
      <Section id="library-name" title="Name and kind" saved={Boolean(saved.name) && !nameError}>
        <form onSubmit={saveName} noValidate className="flex flex-col gap-3">
          <Field
            label="Name"
            value={name}
            maxLength={100}
            autoComplete="off"
            error={nameError}
            hint={`${kindLabel(library.kind)}. A library's kind stays what it was made as.`}
            onChange={(event) => setName(event.target.value)}
            onBlur={() => saveName()}
          />
          {rename.error && !aboutFields(rename.error) && <Problem error={asError(rename.error)} />}
        </form>
      </Section>
      <Section id="library-place" title="Language and country" saved={Boolean(saved.place)}>
        <p className="text-base text-ink-soft">
          What its titles and summaries are fetched in, and the country for age ratings. Left on the server's, each
          follows the server's when that changes.
        </p>
        <div className="flex flex-wrap gap-4">
          <Choose
            label="Language for titles and summaries"
            value={library.language_follows ? followsServer : library.language}
            choices={withServers(languageChoices(library.language), serverLanguage && languageName(serverLanguage))}
            error={fieldError(place.error, "language")}
            onChange={(language) => place.mutate({ language: language || null })}
          />
          <Choose
            label="Country"
            value={library.country_follows ? followsServer : library.country}
            choices={withServers(countryChoices(library.country), serverCountry && countryName(serverCountry))}
            error={fieldError(place.error, "country")}
            onChange={(country) => place.mutate({ country: country || null })}
          />
        </div>
        {place.error && !aboutFields(place.error) && <Problem error={asError(place.error)} />}
      </Section>
      <Section id="library-folders" title="Folders" saved={saved.folders}>
        <ul aria-label="Folders" className="flex flex-col gap-1">
          {folders.map((folder) => (
            <FolderRow key={folder.id} root={folder.root} reachable={folder.reachable}>
              {folders.length > 1 && (
                <Button
                  kind="quiet"
                  className="text-danger hover:text-danger"
                  aria-label={`Take ${folder.root} away…`}
                  onClick={() => setTakingAway({ id: folder.id, root: folder.root })}
                >
                  Take away…
                </Button>
              )}
            </FolderRow>
          ))}
        </ul>
        {adding ? (
          <>
            <FolderPicker onChoose={(root) => addFolder.mutate(root)} busy={addFolder.isPending && "Adding…"} />
            {addFolder.error && <Problem error={asError(addFolder.error)} />}
            <Button
              kind="quiet"
              className="self-start"
              onClick={() => {
                setAdding(false);
                addFolder.reset();
              }}
            >
              Cancel
            </Button>
          </>
        ) : (
          <Button kind="secondary" icon="plus" className="self-start" onClick={() => setAdding(true)}>
            Add a folder
          </Button>
        )}
      </Section>
      <section aria-labelledby="library-remove" className="flex max-w-[44rem] flex-col gap-3 rounded-lg border border-danger p-4">
        <h2 id="library-remove" className="font-display text-subheading">
          Remove this library
        </h2>
        <p className="text-base text-ink-soft">
          Removes {library.name} and its works from Bosh. The files on disk stay as they are. Watch history and ratings
          for works in no other library go too.
        </p>
        <Button kind="danger" className="self-start" onClick={() => setRemoving(true)}>
          Remove {library.name}…
        </Button>
      </section>
      {takingAway && (
        <AskFirst
          title={`Take this folder away from ${library.name}?`}
          confirm="Take the folder away"
          busy={takeAway.isPending && "Taking it away…"}
          error={takeAway.error}
          onConfirm={() => takeAway.mutate(takingAway.id)}
          onCancel={() => {
            setTakingAway(null);
            takeAway.reset();
          }}
        >
          <p>Nothing on disk is touched: Bosh only reads.</p>
          <p>
            The files in <span className="font-mono">{takingAway.root}</span> leave {library.name}, with the copies they
            are. Works with no copy left go from the library.
          </p>
        </AskFirst>
      )}
      {removing && (
        <AskFirst
          title={`Remove ${library.name}?`}
          confirm="Remove the library"
          busy={remove.isPending && "Removing…"}
          error={remove.error}
          onConfirm={() => remove.mutate()}
          onCancel={() => {
            setRemoving(false);
            remove.reset();
          }}
        >
          <p>Nothing on disk is touched: Bosh only reads.</p>
          <p>{library.name} and its works leave Bosh. Watch history and ratings for works in no other library go too.</p>
        </AskFirst>
      )}
    </>
  );
}
