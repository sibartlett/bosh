// The web client (specs/web.md): first-start setup and signing in, then
// the shell (DESIGN.md#the-shell) around Home, the libraries, a work's
// page and search; the player covers the whole window.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { lazy, Suspense, useEffect, useState, type ReactNode } from "react";
import {
  Navigate,
  Outlet,
  Route,
  Routes,
  useLocation,
  useNavigate,
  useOutletContext,
  useSearchParams,
} from "react-router";
import { api, call, Failure, type Me } from "./api";
import { HomePage } from "./home";
import { LibraryPage } from "./library";
import { SearchPage } from "./search";
import { Shell } from "./shell";
import { WorkPage } from "./work";
import { Button, Field, fieldsOf, LoadBoundary, Logo, Problem, Spinner } from "./ui";

// Settings load on demand (DESIGN.md#mapping-to-the-stack).
const SettingsPage = lazy(() => import("./settings/SettingsPage"));

// The player loads on demand (specs/web.md#performance): hls.js is large.
const PlayerPage = lazy(() =>
  import("./Player").then((m) => ({ default: m.PlayerPage })),
);

const setupQuery = {
  queryKey: ["setup"],
  queryFn: () => call(api.GET("/api/v1/auth/setup")),
};
const meQuery = {
  queryKey: ["me"],
  queryFn: () => call(api.GET("/api/v1/me")),
  retry: false,
};

export function App() {
  return (
    <Routes>
      <Route path="/setup" element={<SetupPage />} />
      <Route path="/sign-in" element={<SignInPage />} />
      <Route
        path="/play/:work"
        element={
          <SignedIn>
            {() => (
              <main className="player">
                <Loaded>
                  <PlayerPage />
                </Loaded>
              </main>
            )}
          </SignedIn>
        }
      />
      {/* One shell for every page in it, kept as pages change. */}
      <Route element={<InShell />}>
        <Route
          path="/"
          element={<WithMe>{(me) => <HomePage me={me} />}</WithMe>}
        />
        <Route
          path="/libraries/:id"
          element={<WithMe>{(me) => <LibraryPage me={me} />}</WithMe>}
        />
        <Route path="/works/:id" element={<WorkPage />} />
        <Route
          path="/search"
          element={<WithMe>{(me) => <SearchPage me={me} />}</WithMe>}
        />
        <Route
          path="/settings/*"
          element={
            <WithMe>{(me) => <Settings me={me} />}</WithMe>
          }
        />
      </Route>
      <Route path="*" element={<Navigate to="/" replace />} />
    </Routes>
  );
}

/**
 * Settings, loaded on demand. A failure shown for one area is left behind
 * on moving to another: the boundary starts afresh at each address.
 */
function Settings({ me }: { me: Me }) {
  const { pathname } = useLocation();
  return (
    <LoadBoundary key={pathname} what="Settings">
      <Suspense fallback={<Spinner />}>
        <SettingsPage me={me} />
      </Suspense>
    </LoadBoundary>
  );
}

/** The shell around the page the address names, once someone is signed in. */
function InShell() {
  return (
    <SignedIn>
      {(me) => (
        <Shell me={me}>
          <Outlet context={me} />
        </Shell>
      )}
    </SignedIn>
  );
}

/** A page in the shell, given who's signed in. */
function WithMe({ children }: { children: (me: Me) => ReactNode }) {
  return children(useOutletContext<Me>());
}

/** Its children once someone is signed in; else setup or sign-in. */
function SignedIn({ children }: { children: (me: Me) => ReactNode }) {
  const setup = useQuery(setupQuery);
  const me = useQuery({ ...meQuery, enabled: setup.data?.needed === false });
  // Only when nothing is known yet: a failure later leaves the page as it
  // is (in the shell, the server bar says when the server is out of reach).
  if (setup.error && !setup.data)
    return (
      <Outside>
        <Problem error={setup.error} retry={() => void setup.refetch()} />
      </Outside>
    );
  if (setup.data?.needed) return <Navigate to="/setup" replace />;
  if (signedOut(me.error)) return <Navigate to="/sign-in" replace />;
  if (me.error && !me.data)
    return (
      <Outside>
        <Problem error={me.error} retry={() => void me.refetch()} />
      </Outside>
    );
  if (!me.data) {
    return (
      <p
        className="flex min-h-dvh items-center justify-center gap-3 text-muted"
        aria-busy="true"
      >
        <Spinner />
        Loading…
      </p>
    );
  }
  return children(me.data);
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

/** Whether `error` says the session is over (or there's none). */
function signedOut(error: unknown): boolean {
  return error instanceof Failure && error.status === 401;
}

const form = "flex flex-col gap-5";
const formTitle = "font-display text-heading";

function SignInPage() {
  const setup = useQuery(setupQuery);
  const signIn = useSignIn((f) =>
    call(
      api.POST("/api/v1/auth/sign-in", {
        body: { name: f.name ?? "", password: f.password ?? "" },
      }),
    ),
  );
  // Until the first account is made, there's no one to sign in as.
  if (setup.data?.needed) return <Navigate to="/setup" replace />;
  return (
    <Outside>
      <form className={form} onSubmit={(e) => signIn.mutate(fieldsOf(e))}>
        <h1 className={formTitle}>Sign in to Bosh</h1>
        {signIn.error && <Problem error={signIn.error} />}
        <fieldset disabled={signIn.isPending} className={form}>
          <Field label="Sign-in name" name="name" autoComplete="username" />
          <Field
            label="Password"
            name="password"
            type="password"
            autoComplete="current-password"
          />
          <Button
            type="submit"
            kind="primary"
            busy={signIn.isPending && "Signing in…"}
            className="max-wide:w-full"
          >
            Sign in
          </Button>
        </fieldset>
        <p className="text-sm text-muted">
          Forgot your password? Ask the server's owner.
        </p>
      </form>
    </Outside>
  );
}

function SetupPage() {
  const client = useQueryClient();
  // The link in the server's log carries the code (`/setup?code=…`); it's
  // taken out of the address bar, so it isn't left on screen or copied on.
  const [search, setSearch] = useSearchParams();
  const [code, setCode] = useState<string | null>(
    () => search.get("code")?.trim() || null,
  );
  useEffect(() => {
    if (!search.has("code")) return;
    const rest = new URLSearchParams(search);
    rest.delete("code");
    setSearch(rest, { replace: true });
  }, [search, setSearch]);
  const setUp = useSignIn((f) =>
    call(
      api.POST("/api/v1/auth/setup", {
        body: {
          code: code ?? "",
          name: f.name ?? "",
          password: f.password ?? "",
          profile_name: f.profile_name || null,
        },
      }),
    ),
  );
  const wrongCode =
    setUp.error instanceof Failure &&
    (setUp.error.status === 403 || setUp.error.status === 429);
  const fields = setUp.error instanceof Failure ? setUp.error.fields : {};
  // Someone else finished setting up first: sign in instead.
  const done = setUp.error instanceof Failure && setUp.error.status === 409;
  useEffect(() => {
    if (done) client.setQueryData(["setup"], { needed: false });
  }, [client, done]);
  if (done) return <Navigate to="/sign-in" replace />;

  if (code === null || wrongCode) {
    return (
      <Outside>
        <form
          className={form}
          onSubmit={(e) => {
            setUp.reset();
            setCode(fieldsOf(e).code ?? "");
          }}
        >
          <h1 className={formTitle}>Set up Bosh</h1>
          <p className="text-sm text-muted">Step 1 of 2: the setup code.</p>
          {wrongCode && setUp.error && <Problem error={setUp.error} />}
          <p>
            The server printed a setup link in its log when it started, with a
            code like <code className="font-mono">ABCD-EFGH-JKLM</code>: open
            the link, or type the code here. In Docker,{" "}
            <code className="font-mono">docker logs bosh</code> shows it; as a
            service, its log file; started by hand, the terminal.
          </p>
          <Field
            label="Setup code"
            name="code"
            autoComplete="off"
            defaultValue={code ?? undefined}
          />
          <Button type="submit" kind="primary" className="max-wide:w-full">
            Next
          </Button>
        </form>
      </Outside>
    );
  }
  return (
    <Outside>
      <form className={form} onSubmit={(e) => setUp.mutate(fieldsOf(e))}>
        <h1 className={formTitle}>Set up Bosh</h1>
        <p className="text-sm text-muted">
          Step 2 of 2: your account, the server's owner.
        </p>
        {setUp.error && !Object.keys(fields).length && (
          <Problem error={setUp.error} />
        )}
        <fieldset disabled={setUp.isPending} className={form}>
          <Field
            label="Sign-in name"
            name="name"
            autoComplete="username"
            error={fields.name}
          />
          <Field
            label="Password"
            name="password"
            type="password"
            autoComplete="new-password"
            error={fields.password}
            hint="At least 8 characters, not your sign-in name, and not a common password."
          />
          <Field
            label="Profile name (optional)"
            name="profile_name"
            autoComplete="nickname"
            required={false}
            error={fields.profile_name}
          />
          <Button
            type="submit"
            kind="primary"
            busy={setUp.isPending && "Setting up…"}
            className="max-wide:w-full"
          >
            Set up
          </Button>
        </fieldset>
      </form>
    </Outside>
  );
}

/** The pages before signing in: the logo in its corner, the panel centered on the window. */
function Outside({ children }: { children: ReactNode }) {
  return (
    <div className="grid min-h-dvh grid-rows-[auto_1fr] gap-6 px-gutter py-6">
      <Logo label="Bosh" />
      <main className="w-full max-w-[28rem] self-center justify-self-center rounded-lg bg-raised p-6 shadow-md wide:p-8">
        {children}
      </main>
    </div>
  );
}

/**
 * A part of the client loaded on demand: Starting… while it comes, and if
 * it can't (the server was updated, or went away), a way to load the page
 * again rather than a blank one.
 */
function Loaded({ children }: { children: ReactNode }) {
  return (
    <LoadBoundary what="The player">
      <Suspense
        fallback={
          <p className="flex items-center gap-3 text-muted" aria-busy="true">
            <Spinner />
            Starting…
          </p>
        }
      >
        {children}
      </Suspense>
    </LoadBoundary>
  );
}
