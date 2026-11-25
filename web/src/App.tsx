// A thin web client: first-start setup, signing in and out, searching, and
// the libraries with their works and posters, which administrators can add
// and scan, and play. Just enough to prove the path from the generated client to a
// signed-in page; the real client replaces it after the design pass
// (specs/web.md).
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useState, type FormEvent, type ReactNode } from "react";
import { Link, Navigate, Route, Routes, useNavigate, useSearchParams } from "react-router";
import { api, call, Failure, type Me, type WorkSummary } from "./api";
import { PlayerPage } from "./Player";

const setupQuery = { queryKey: ["setup"], queryFn: () => call(api.GET("/api/v1/auth/setup")) };
const meQuery = { queryKey: ["me"], queryFn: () => call(api.GET("/api/v1/me")), retry: false };

export function App() {
  return (
    <main>
      <Routes>
        <Route path="/setup" element={<SetupPage />} />
        <Route path="/sign-in" element={<SignInPage />} />
        <Route path="/" element={<SignedIn>{(me) => <LibrariesPage me={me} />}</SignedIn>} />
        <Route path="/play/:work" element={<SignedIn>{() => <PlayerPage />}</SignedIn>} />
        <Route path="*" element={<Navigate to="/" replace />} />
      </Routes>
    </main>
  );
}

/** Its children once someone is signed in; else setup or sign-in. */
function SignedIn({ children }: { children: (me: Me) => ReactNode }) {
  const setup = useQuery(setupQuery);
  const me = useQuery({ ...meQuery, enabled: setup.data?.needed === false });
  if (setup.error) return <Problem error={setup.error} />;
  if (setup.data?.needed) return <Navigate to="/setup" replace />;
  if (signedOut(me.error)) return <Navigate to="/sign-in" replace />;
  if (me.error) return <Problem error={me.error} />;
  if (!me.data) return <p aria-busy="true">Loading…</p>;
  return children(me.data);
}

function Problem({ error }: { error: Error }) {
  return <p role="alert">{error.message}</p>;
}

/** A labelled field, with the server's word on it when it failed. */
function Field(props: {
  label: string;
  name: string;
  type?: string;
  autoComplete: string;
  optional?: boolean;
  defaultValue?: string;
  error?: string;
}) {
  const id = useId();
  return (
    <p>
      <label htmlFor={id}>{props.label}</label>
      <input
        id={id}
        name={props.name}
        type={props.type ?? "text"}
        autoComplete={props.autoComplete}
        required={!props.optional}
        defaultValue={props.defaultValue}
        aria-invalid={props.error ? true : undefined}
        aria-describedby={props.error ? `${id}-error` : undefined}
      />
      {props.error && <small id={`${id}-error`}>{props.error}</small>}
    </p>
  );
}

/** Sends a form's fields, then goes home signed in. */
function useSignIn(send: (fields: Record<string, string>) => Promise<Me>) {
  const client = useQueryClient();
  const navigate = useNavigate();
  return useMutation({
    mutationFn: send,
    onSuccess: (me) => {
      client.setQueryData(["setup"], { needed: false });
      client.setQueryData(["me"], me);
      navigate("/", { replace: true });
    },
  });
}

function fieldsOf(event: FormEvent<HTMLFormElement>): Record<string, string> {
  event.preventDefault();
  return Object.fromEntries([...new FormData(event.currentTarget)].map(([k, v]) => [k, String(v)]));
}

/** Whether `error` says the session is over (or there's none). */
function signedOut(error: unknown): boolean {
  return error instanceof Failure && error.status === 401;
}

function SignInPage() {
  const setup = useQuery(setupQuery);
  const signIn = useSignIn((f) => call(api.POST("/api/v1/auth/sign-in", { body: { name: f.name ?? "", password: f.password ?? "" } })));
  // Until the first account is made, there's no one to sign in as.
  if (setup.data?.needed) return <Navigate to="/setup" replace />;
  return (
    <form onSubmit={(e) => signIn.mutate(fieldsOf(e))}>
      <h1>Sign in to Bosh</h1>
      {signIn.error && <Problem error={signIn.error} />}
      <fieldset disabled={signIn.isPending}>
        <Field label="Sign-in name" name="name" autoComplete="username" />
        <Field label="Password" name="password" type="password" autoComplete="current-password" />
        <button type="submit">{signIn.isPending ? "Signing in…" : "Sign in"}</button>
      </fieldset>
      <p>Forgot your password? Ask the server's owner.</p>
    </form>
  );
}

function SetupPage() {
  const client = useQueryClient();
  // The link in the server's log carries the code (`/setup?code=…`); it's
  // taken out of the address bar, so it isn't left on screen or copied on.
  const [search, setSearch] = useSearchParams();
  const [code, setCode] = useState<string | null>(() => search.get("code")?.trim() || null);
  useEffect(() => {
    if (!search.has("code")) return;
    const rest = new URLSearchParams(search);
    rest.delete("code");
    setSearch(rest, { replace: true });
  }, [search, setSearch]);
  const setUp = useSignIn((f) =>
    call(
      api.POST("/api/v1/auth/setup", {
        body: { code: code ?? "", name: f.name ?? "", password: f.password ?? "", profile_name: f.profile_name || null },
      }),
    ),
  );
  const wrongCode = setUp.error instanceof Failure && (setUp.error.status === 403 || setUp.error.status === 429);
  const fields = setUp.error instanceof Failure ? setUp.error.fields : {};
  // Someone else finished setting up first: sign in instead.
  const done = setUp.error instanceof Failure && setUp.error.status === 409;
  useEffect(() => {
    if (done) client.setQueryData(["setup"], { needed: false });
  }, [client, done]);
  if (done) return <Navigate to="/sign-in" replace />;

  if (code === null || wrongCode) {
    return (
      <form onSubmit={(e) => { setUp.reset(); setCode(fieldsOf(e).code ?? ""); }}>
        <h1>Set up Bosh</h1>
        <p>Step 1 of 2: the setup code.</p>
        {wrongCode && setUp.error && <Problem error={setUp.error} />}
        <p>
          The server printed a setup link in its log when it started, with a code like{" "}
          <code>ABCD-EFGH-JKLM</code>: open the link, or type the code here. In Docker,{" "}
          <code>docker logs bosh</code> shows it; as a service, its log file; started by hand, the terminal.
        </p>
        <Field label="Setup code" name="code" autoComplete="off" defaultValue={code ?? undefined} />
        <button type="submit">Next</button>
      </form>
    );
  }
  return (
    <form onSubmit={(e) => setUp.mutate(fieldsOf(e))}>
      <h1>Set up Bosh</h1>
      <p>Step 2 of 2: your account, the server's owner.</p>
      {setUp.error && !Object.keys(fields).length && <Problem error={setUp.error} />}
      <fieldset disabled={setUp.isPending}>
        <Field label="Sign-in name" name="name" autoComplete="username" error={fields.name} />
        <Field label="Password" name="password" type="password" autoComplete="new-password" error={fields.password} />
        <p>At least 8 characters, not your sign-in name, and not a common password.</p>
        <Field
          label="Profile name (optional)"
          name="profile_name"
          autoComplete="nickname"
          optional
          error={fields.profile_name}
        />
        <button type="submit">{setUp.isPending ? "Setting up…" : "Set up"}</button>
      </fieldset>
    </form>
  );
}

function LibrariesPage({ me }: { me: Me }) {
  const client = useQueryClient();
  const navigate = useNavigate();
  const libraries = useQuery({ queryKey: ["libraries"], queryFn: () => call(api.GET("/api/v1/libraries")) });
  // A session that ended meanwhile: asking who's signed in again leads to
  // the sign-in page.
  const ended = signedOut(libraries.error);
  useEffect(() => {
    if (ended) void client.invalidateQueries({ queryKey: ["me"] });
  }, [client, ended]);
  const signOut = useMutation({
    mutationFn: () => call(api.POST("/api/v1/auth/sign-out")),
    onSuccess: () => {
      client.clear();
      navigate("/sign-in", { replace: true });
    },
  });
  return (
    <>
      <header>
        <p>
          Signed in as {me.profile.name}{" "}
          <button type="button" onClick={() => signOut.mutate()} disabled={signOut.isPending}>
            Sign out
          </button>
        </p>
        {signOut.error && <Problem error={signOut.error} />}
        <SearchBox />
      </header>
      <h1>Libraries</h1>
      {libraries.error && !ended && <Problem error={libraries.error} />}
      {libraries.data &&
        (libraries.data.items.length === 0 ? (
          <p>No libraries yet.</p>
        ) : (
          <ul>
            {libraries.data.items.map((library) => (
              <Library key={library.id} library={library} admin={me.profile.role !== "member"} />
            ))}
          </ul>
        ))}
      {me.profile.role !== "member" && <AddLibrary />}
    </>
  );
}

/** A library, opened to show its works, which a scan fills in as it goes. */
function Library({ library, admin }: { library: { id: string; name: string; kind: string }; admin: boolean }) {
  const [open, setOpen] = useState(false);
  const works = useQuery({
    queryKey: ["works", library.id],
    queryFn: () =>
      call(api.GET("/api/v1/libraries/{id}/works", { params: { path: { id: library.id }, query: { limit: 200 } } })),
    enabled: open,
    refetchInterval: 5000,
  });
  const scan = useMutation({
    mutationFn: () => call(api.POST("/api/v1/libraries/{id}/scan", { params: { path: { id: library.id } } })),
  });
  return (
    <li>
      <button type="button" aria-expanded={open} onClick={() => setOpen(!open)}>
        {library.name} ({library.kind})
      </button>
      {open && (
        <>
          {admin && library.kind === "movies" && (
            <button type="button" onClick={() => scan.mutate()} disabled={scan.isPending}>
              Scan now
            </button>
          )}
          {scan.isSuccess && <span> Scan queued.</span>}
          {scan.error && <Problem error={scan.error} />}
          {works.error && <Problem error={works.error} />}
          {works.data &&
            (works.data.items.length === 0 ? (
              <p>Nothing here yet.</p>
            ) : (
              <>
                <p>
                  {works.data.total} {works.data.total === 1 ? "title" : "titles"}
                </p>
                <ul>
                  {works.data.items.map((work) => (
                    <WorkItem key={work.id} work={work} />
                  ))}
                </ul>
              </>
            ))}
        </>
      )}
    </li>
  );
}

/** A work in a list: its poster, its title and year, and a link to play it. */
function WorkItem({ work }: { work: WorkSummary }) {
  const title = work.year == null ? work.title : `${work.title} (${work.year})`;
  return (
    <li>
      {work.poster && (
        // The title beside it says what it is.
        <img
          className="poster"
          src={work.poster.address}
          alt=""
          loading="lazy"
          width={posterWidth}
          height={posterHeight(work.poster)}
        />
      )}
      {title}
      {work.available ? (
        <>
          {" "}
          <Link to={`/play/${work.id}`} state={{ title }} aria-label={`Play ${title}`}>
            Play
          </Link>
        </>
      ) : (
        " — unavailable"
      )}
    </li>
  );
}

/** How long typing pauses before a search is sent. */
const searchPause = 250;

/** A search box, with what it finds as the person types (specs/web.md#search). */
function SearchBox() {
  const [typed, setTyped] = useState("");
  const [query, setQuery] = useState("");
  useEffect(() => {
    const wait = setTimeout(() => setQuery(typed.trim()), searchPause);
    return () => clearTimeout(wait);
  }, [typed]);
  const found = useQuery({
    queryKey: ["search", query],
    queryFn: () => call(api.GET("/api/v1/search", { params: { query: { q: query } } })),
    enabled: query !== "",
  });
  return (
    <search>
      <p>
        <label htmlFor="search">Search</label>{" "}
        <input id="search" type="search" value={typed} onChange={(e) => setTyped(e.target.value)} autoComplete="off" maxLength={200} />
      </p>
      {query !== "" && found.error && <Problem error={found.error} />}
      {query !== "" && found.data && (
        <section aria-label="Titles found">
          {found.data.titles.length === 0 ? (
            <p>Nothing found for “{query}”.</p>
          ) : (
            <ul>
              {found.data.titles.map((work) => (
                <WorkItem key={work.id} work={work} />
              ))}
            </ul>
          )}
        </section>
      )}
    </search>
  );
}

/** How wide a poster is shown in a list. */
const posterWidth = 92;

/** A poster's height at {@link posterWidth}, as tall as its picture is for its width; 2:3 when its size isn't known. */
function posterHeight(poster: { width?: number | null; height?: number | null }): number {
  if (!poster.width || !poster.height) return Math.round(posterWidth * 1.5);
  return Math.round((posterWidth * poster.height) / poster.width);
}

const kinds = [
  ["movies", "Movies"],
  ["shows", "TV shows"],
  ["music", "Music"],
  ["audiobooks", "Audiobooks"],
  ["podcasts", "Podcasts"],
  ["videos", "Home videos"],
] as const;

/** A name, a kind and a folder on the server's computer, chosen by browsing it. */
function AddLibrary() {
  const client = useQueryClient();
  const [open, setOpen] = useState(false);
  const [folder, setFolder] = useState<string | null>(null);
  const add = useMutation({
    mutationFn: (fields: Record<string, string>) =>
      call(
        api.POST("/api/v1/libraries", {
          body: { name: fields.name ?? "", kind: fields.kind ?? "movies", locations: [{ root: folder ?? "" }] },
        }),
      ),
    onSuccess: () => {
      setOpen(false);
      setFolder(null);
      void client.invalidateQueries({ queryKey: ["libraries"] });
    },
  });
  if (!open) {
    return (
      <p>
        <button type="button" onClick={() => setOpen(true)}>
          Add a library
        </button>
      </p>
    );
  }
  const fields = add.error instanceof Failure ? add.error.fields : {};
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    add.mutate(fieldsOf(event));
  };
  return (
    <form onSubmit={submit} aria-label="Add a library">
      <h2>Add a library</h2>
      <fieldset disabled={add.isPending}>
        <Field label="Name" name="name" autoComplete="off" error={fields.name} />
        <p>
          <label htmlFor="library-kind">Kind</label>
          <select id="library-kind" name="kind" defaultValue="movies">
            {kinds.map(([kind, label]) => (
              <option key={kind} value={kind}>
                {label}
              </option>
            ))}
          </select>
        </p>
        <Folders chosen={folder} onChoose={setFolder} />
        {fields.locations && <small role="alert">{fields.locations}</small>}
        {add.error && !(add.error instanceof Failure && Object.keys(add.error.fields).length > 0) && (
          <Problem error={add.error} />
        )}
        <p>
          <button type="submit" disabled={!folder}>
            Add
          </button>{" "}
          <button
            type="button"
            onClick={() => {
              setOpen(false);
              setFolder(null);
              add.reset();
            }}
          >
            Cancel
          </button>
        </p>
      </fieldset>
    </form>
  );
}

/** The server's folders, one level at a time, to choose one from. */
function Folders({ chosen, onChoose }: { chosen: string | null; onChoose: (path: string) => void }) {
  const [path, setPath] = useState<string | undefined>(undefined);
  const folders = useQuery({
    queryKey: ["folders", path ?? ""],
    queryFn: () => call(api.GET("/api/v1/folders", { params: { query: path === undefined ? {} : { path } } })),
  });
  return (
    <section aria-label="Folder">
      <p>
        Folder: <strong>{chosen ?? "none chosen yet"}</strong>
      </p>
      <p>
        Looking in {folders.data?.path ?? "the top"}{" "}
        {folders.data?.path && (
          <button type="button" onClick={() => onChoose(folders.data?.path ?? "")}>
            Use this folder
          </button>
        )}
      </p>
      {folders.error && <Problem error={folders.error} />}
      <ul>
        {folders.data && folders.data.path !== null && (
          <li>
            <button type="button" onClick={() => setPath(folders.data?.parent ?? undefined)}>
              Up
            </button>
          </li>
        )}
        {folders.data?.items.map((folder) => (
          <li key={folder.path}>
            <button type="button" onClick={() => setPath(folder.path)}>
              {folder.name}
            </button>
          </li>
        ))}
      </ul>
      {folders.data?.more && <p>There are more folders than are shown here.</p>}
    </section>
  );
}
