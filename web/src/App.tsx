// The web client (specs/web.md): first-start setup and signing in, then
// the shell (DESIGN.md#the-shell) around Home, the libraries, a work's
// page and search; the player covers the whole window.
import { useQuery } from "@tanstack/react-query";
import { lazy, Suspense, type ReactNode } from "react";
import { Navigate, Outlet, Route, Routes, useLocation, useOutletContext } from "react-router";
import type { Me } from "./api";
import { HomePage } from "./home";
import { LibraryPage } from "./library";
import { SearchPage } from "./search";
import { ResumeSetup } from "./setup/progress";
import { Shell } from "./shell";
import { meQuery, setupQuery, signedOut } from "./signin/session";
import { SignInPage } from "./signin/SignInPage";
import { WorkPage } from "./work";
import { LoadBoundary, Logo, Problem, Spinner } from "./ui";

// Settings load on demand (DESIGN.md#mapping-to-the-stack).
const SettingsPage = lazy(() => import("./settings/SettingsPage"));

// The player loads on demand (specs/web.md#performance): hls.js is large.
const PlayerPage = lazy(() =>
  import("./Player").then((m) => ({ default: m.PlayerPage })),
);

// Setup loads on demand: it's seen once.
const SetupPage = lazy(() => import("./setup/SetupPage"));

export function App() {
  return (
    <Routes>
      <Route
        path="/setup/*"
        element={
          <Suspense fallback={<Starting />}>
            <SetupPage />
          </Suspense>
        }
      />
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
  // A session that ended while in use says so on the sign-in page.
  if (signedOut(me.error))
    return <Navigate to="/sign-in" replace state={me.data ? { signedOut: endedBecause(me.error) } : undefined} />;
  if (me.error && !me.data)
    return (
      <Outside>
        <Problem error={me.error} retry={() => void me.refetch()} />
      </Outside>
    );
  if (!me.data) return <Starting />;
  return <ResumeSetup me={me.data}>{children(me.data)}</ResumeSetup>;
}

/** Why the session ended, as the server says (`details.reason`), if it says. */
function endedBecause(error: unknown): string | true {
  return (error as { reason?: string }).reason ?? true;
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

function Starting() {
  return (
    <p className="flex min-h-dvh items-center justify-center gap-3 text-muted" aria-busy="true">
      <Spinner />
      Loading…
    </p>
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
