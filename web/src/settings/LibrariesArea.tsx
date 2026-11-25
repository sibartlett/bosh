// Settings → Libraries, whole for phase 1a: the libraries in their shared
// order, each with its folders and Scan now; adding one; and a library's
// page, where its name, language and country save as they change, folders
// are added (a movie library's scanned at once) or taken away, and the
// library removed.
// Taking a folder away and removing a library ask first; nothing on disk
// is ever touched.
import { useMutation, useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent, type ReactNode } from "react";
import { Link, useNavigate } from "react-router";
import { api, call, Failure, type Library } from "../api";
import type { components } from "../schema";
import { librariesQuery } from "../shell";
import { Badge, Button, buttonClass, EmptyState, Field, FolderPicker, Icon, IconButton, kindIcon, Notice, Problem, Skeleton } from "../ui";
import { aboutFields, AreaHead, AskFirst, asError, Choose, fieldError, Section, useEdited, useFlash, useSay } from "./common";
import { countryChoices, countryName, followsServer, languageChoices, languageName, withServers } from "./places";
import { serverSettingsQuery } from "./ServerArea";

type Detail = components["schemas"]["LibraryDetailInfo"];

export function libraryQuery(id: string) {
  return {
    queryKey: ["settings", "library", id],
    queryFn: () => call(api.GET("/api/v1/libraries/{id}", { params: { path: { id } } })),
  };
}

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
            <Button kind="secondary" icon="refresh" busy={scan.isPending && "Starting…"} onClick={() => scan.mutate()}>
              {scan.isSuccess ? "Scan started" : "Scan now"}
            </Button>
          )}
          <Link className={buttonClass("quiet")} to={`/settings/libraries/${library.id}`} aria-label={`Edit ${library.name}`}>
            Edit
          </Link>
        </div>
      </div>
      {scan.error && <Problem error={scan.error} />}
      {folders.length > 0 && (
        <ul aria-label={`${library.name}'s folders`} className="flex flex-col gap-1">
          {folders.map((folder) => (
            <FolderRow key={folder.id} root={folder.root} reachable={folder.reachable} />
          ))}
        </ul>
      )}
    </li>
  );
}

function FolderRow({ root, reachable, children }: { root: string; reachable?: boolean; children?: ReactNode }) {
  return (
    <li className="flex min-h-11 flex-wrap items-center gap-3 rounded-sm bg-sunken px-3 py-1">
      <Icon name="libraries" className="size-5 text-muted" />
      <span className="min-w-0 flex-1 font-mono text-sm break-all">{root}</span>
      {reachable !== undefined && <Badge tone={reachable ? "state" : "danger"}>{reachable ? "Online" : "Offline"}</Badge>}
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
