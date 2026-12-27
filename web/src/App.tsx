import { AddressOffer } from "./address/Offer";
import { Notifications } from "./shell/Attention";
import { keepEmailLink, verifyPath } from "./account/emailLink";
// The web client (specs/web.md): first-start setup and signing in, then
// the shell (DESIGN.md#the-shell) around Home, the libraries, a work's
// page and search; the player covers the whole window.
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Suspense, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Navigate, Outlet, Route, Routes, useLocation, useNavigate, useOutletContext, useParams } from "react-router";
import { codeFrom, rememberCode } from "./account/quickConnectLink";
import { pageAt, pages, useFetchAhead } from "./ahead";
import { usesServerTransport, type Me } from "./api";
import { ConfirmAdmin } from "./confirm/ConfirmAdmin";
import { PendingShelf } from "./browse";
import { HomePage } from "./home";
import { currentLanguage, i18n, shownLanguage, useLanguage, withWords, type Language } from "./i18n";
import { onDemand } from "./onDemand";
import { DownloadedRoute } from "./downloads/DownloadedRoute";
import { isPlayer, LiveRoute, PlayerLayer, PlayerRoute } from "./player/layer";
import { openedFor, useSentTo } from "./player/whose";
import { RemoteLink } from "./remote/RemoteLink";
import { ResumeSetup } from "./setup/progress";
import { Shell } from "./shell";
import { DroppedRead } from "./shell/Dropped";
import { Events } from "./shell/events";
import { useTvFocus, useTvMode } from "./shell/tv";
import { useBeforeProfile, useProfileLook } from "./shell/look";
import { endedState, meQuery, setupQuery, signedOut } from "./signin/session";
import { codesFirst, codesMayBeLost } from "./twoStep/data";
import { inUseHere, useOpenedFromNudges } from "./downloads/collector";
import { LoadBoundary, Logo, Problem, Spinner } from "./ui";

const LibraryPage = onDemand(pages.library, (m) => m.LibraryPage);
const BoxSetPage = onDemand(pages.boxSets, (m) => m.BoxSetPage);
const EditBoxSetPage = onDemand(pages.boxSets, (m) => m.EditBoxSetPage);
const CollectionPage = onDemand(pages.collection, (m) => m.CollectionPage);
const EditCollectionPage = onDemand(pages.editor, (m) => m.EditCollectionPage);
const EditPlaylistPage = onDemand(pages.editor, (m) => m.EditPlaylistPage);
const NewCollectionPage = onDemand(pages.editor, (m) => m.NewCollectionPage);
const NewPlaylistPage = onDemand(pages.editor, (m) => m.NewPlaylistPage);
const PlaylistPage = onDemand(pages.playlists, (m) => m.PlaylistPage);
const PlaylistsPage = onDemand(pages.playlists, (m) => m.PlaylistsPage);
const HomeRowsPage = onDemand(pages.rows, (m) => m.HomeRowsPage);
const LibraryRowsPage = onDemand(pages.rows, (m) => m.LibraryRowsPage);
const MyListPage = onDemand(pages.myList, (m) => m.MyListPage);
const DownloadsPage = onDemand(pages.downloads, (m) => m.DownloadsPage);
const PersonPage = onDemand(pages.person, (m) => m.PersonPage);
const SearchPage = onDemand(pages.search, (m) => m.SearchPage);
const NotHerePage = onDemand(pages.notHere, (m) => m.NotHerePage);
const DiscoverGone = onDemand(pages.requests, (m) => m.DiscoverGone);
const RequestsPage = onDemand(pages.requests, (m) => m.RequestsPage);
const WorkPage = onDemand(pages.work, (m) => m.WorkPage);
const CastPage = onDemand(pages.cast, (m) => m.CastPage);
const ProfilePinPage = onDemand(pages.profiles, (m) => m.ProfilePinPage);
const WhoIsWatchingPage = onDemand(pages.profiles, (m) => m.WhoIsWatchingPage);
const SignInPage = onDemand(
  () => withWords(import("./signin/SignInPage"), ["signin", "backups"]),
  (m) => m.SignInPage,
);
const ChoosePasswordPage = onDemand(
  () => withWords(import("./signin/ChoosePassword"), ["signin", "setup"]),
  (m) => m.ChoosePasswordPage,
);
const TwoStepSetUpPage = onDemand(
  () => withWords(import("./twoStep/SetUp"), ["signin"]),
  (m) => m.TwoStepSetUpPage,
);
const AwayCheckPage = onDemand(
  () => withWords(import("./address/AwayCheckPage"), ["signin"]),
  (m) => m.AwayCheckPage,
);
const SettingsPage = onDemand(pages.settings, (m) => m.default);
const ActivityPage = onDemand(pages.activity, (m) => m.default);
const AccountPage = onDemand(pages.account, (m) => m.default);
const LivePage = onDemand(pages.live, (m) => m.default);

// Setup loads on demand: it's seen once.
const SetupPage = onDemand(
  () => withWords(import("./setup/SetupPage"), ["signin", "work", "setup", "backups", "settings", "movingIn"]),
  (m) => m.default,
);

// An invitation is opened once, too.
const InvitePage = onDemand(
  () => withWords(import("./signin/InvitePage"), ["signin", "setup"]),
  (m) => m.default,
);

export function App() {
  useAnswersFollowLanguage();
  useTvFocus();
  // Drawn again when a controller turns TV mode on: pages read it as they draw.
  useTvMode();
  // Open a push destination even when the app is already running.
  useOpenedFromNudges();
  return (
    <SharedEvents>
      <Pages />
      {/* Beside the pages, so what plays carries on from page to page. */}
      <PlayerLayer />
      <DroppedRead />
      {/* This browser as a player and a remote of the account, on every page. */}
      {usesServerTransport() && <RemoteLink />}
      {/* The password again, for any administration request refused until it's confirmed. */}
      <ConfirmAdmin />
    </SharedEvents>
  );
}

/**
 * Words the server sends come in the language asked for (`Accept-Language`):
 * a change of language asks for every answer again, so they follow it
 * (specs/web.md#languages). What's shown stays until each answer comes.
 */
function useAnswersFollowLanguage() {
  const client = useQueryClient();
  useEffect(() => {
    let was = i18n.language;
    const changed = (now: string) => {
      if (now === was) return;
      was = now;
      void client.invalidateQueries();
    };
    i18n.on("languageChanged", changed);
    return () => i18n.off("languageChanged", changed);
  }, [client]);
}

/**
 * Another profile has the page: the player closed (`nowWatching`), and its
 * page with nothing playing is blank, or would start what the last one
 * watched as this one. Home instead, in its place, before the page is
 * drawn. The last one's is the address drawn, and the one it was sent to.
 */
function usePlayerLeftOnSwitch(profile: string | undefined) {
  const navigate = useNavigate();
  const { key, pathname } = useLocation();
  const sentTo = useSentTo();
  const was = useRef(profile);
  useLayoutEffect(() => {
    if (!profile || profile === was.current) return;
    const last = was.current;
    was.current = profile;
    if (last === undefined) return;
    const sent = sentTo();
    for (const at of [{ key, pathname }, sent]) if (isPlayer(at.pathname)) openedFor(at.key, last);
    if (isPlayer(sent.pathname)) void navigate("/", { replace: true });
  }, [profile, key, pathname, sentTo, navigate]);
}

/** The pages before a profile is chosen, or with no one signed in: no event stream there. */
const noStream = /^\/(sign-in|setup|invite|profiles|away-check)(\/|$)/;

/**
 * One event stream for the shell's pages and the player alike (specs/web.md#shape),
 * held above both, so moving between them never drops it and an event sent
 * meanwhile isn't missed. Open while someone is signed in, as the profile
 * the pages ask who's signed in for; a switch of profile opens it afresh.
 */
function SharedEvents({ children }: { children: ReactNode }) {
  // Only read here: the pages ask who's signed in.
  const me = useQuery({ ...meQuery, enabled: false });
  const { pathname } = useLocation();
  usePlayerLeftOnSwitch(me.data?.profile.id);
  // Not while a password an administrator set waits to be changed, or two-step sign-in to be set up
  // where it's required: the server refuses the rest until then.
  const waits = me.data?.account.password_change_needed === true || me.data?.account.two_step_setup_needed === true;
  const profile = noStream.test(pathname) || signedOut(me.error) || waits ? undefined : me.data?.profile.id;
  return <Events profile={profile}>{children}</Events>;
}

function BeforeShell({ children }: { children: ReactNode }) {
  const { t } = useTranslation("shell");
  const { pathname } = useLocation();
  return (
    <LoadBoundary at={pathname} what={t("loads.page")}>
      <Suspense fallback={<Starting />}>{children}</Suspense>
    </LoadBoundary>
  );
}

function Pages() {
  const { t } = useTranslation("shell");
  return (
    <Routes>
      <Route
        path="/setup/*"
        element={
          <LoadBoundary what={t("loads.setup")}>
            <Suspense fallback={<Starting />}>
              <SetupPage />
            </Suspense>
          </LoadBoundary>
        }
      />
      <Route
        path="/sign-in"
        element={
          <SignedOut>
            <BeforeShell>
              <SignInPage />
            </BeforeShell>
          </SignedOut>
        }
      />
      <Route
        path="/invite/:code?"
        element={
          <LoadBoundary what={t("loads.invite")}>
            <Suspense fallback={<Starting />}>
              <SignedOut>
                <InvitePage />
              </SignedOut>
            </Suspense>
          </LoadBoundary>
        }
      />
      {/* The check from away, on a phone: nobody signs in (address/AwayCheckPage). */}
      <Route
        path="/away-check"
        element={
          <BeforeShell>
            <AwayCheckPage />
          </BeforeShell>
        }
      />
      {/* Quick Connect's address with the code filled in: kept through signing in. */}
      <Route path="/quick-connect/:code?" element={<QuickConnectLink />} />
      {/* Who's watching?, and a profile's PIN: signed in, before the shell. */}
      <Route
        path="/profiles"
        element={
          <SignedIn beforeProfile>
            {() => (
              <BeforeShell>
                <WhoIsWatchingPage />
              </BeforeShell>
            )}
          </SignedIn>
        }
      />
      <Route
        path="/profiles/:id"
        element={
          <SignedIn beforeProfile>
            {() => (
              <BeforeShell>
                <ProfilePinPage />
              </BeforeShell>
            )}
          </SignedIn>
        }
      />
      {/* The player over the whole page, out of the shell; it hears the
          events of the stream held above both: who stopped it, a channel
          ended, seek previews made. */}
      <Route path="/play/:work" element={<SignedIn>{(me) => <PlayerRoute profile={me.profile.id} />}</SignedIn>} />
      {/* A download kept here, played: Play while Bosh can't be reached or away from home, or its ▾. */}
      <Route
        path="/play/:work/downloaded"
        element={<SignedIn>{(me) => <DownloadedRoute key={me.profile.id} profile={me.profile.id} />}</SignedIn>}
      />
      <Route
        path="/live/watch/:channel"
        element={<SignedIn>{(me) => <LiveRoute profile={me.profile.id} />}</SignedIn>}
      />
      {/* One shell for every page in it, kept as pages change. */}
      <Route element={<InShell />}>
        <Route path="/" element={<WithMe>{(me) => <HomePage me={me} />}</WithMe>} />
        <Route path="/notifications/:filter?" element={<WithMe>{(me) => <Notifications me={me} />}</WithMe>} />
        <Route path="/my-list" element={<MyListPage />} />
        <Route path="/downloads/*" element={<DownloadsPage />} />
        <Route path="/libraries/:id" element={<WithMe>{(me) => <LibraryPage me={me} />}</WithMe>} />
        {/* A library's sections, its collections and playlists (DESIGN.md#collections-and-playlists). */}
        <Route
          path="/libraries/:id/recommended"
          element={<WithMe>{(me) => <LibraryPage me={me} section="recommended" />}</WithMe>}
        />
        <Route
          path="/libraries/:id/collections"
          element={<WithMe>{(me) => <LibraryPage me={me} section="collections" />}</WithMe>}
        />
        <Route
          path="/libraries/:id/collections/new"
          element={<WithMe>{(me) => <NewCollectionPage me={me} />}</WithMe>}
        />
        <Route path="/libraries/:id/rows" element={<WithMe>{(me) => <LibraryRowsPage me={me} />}</WithMe>} />
        <Route
          path="/libraries/:id/box-sets"
          element={<WithMe>{(me) => <LibraryPage me={me} section="box-sets" />}</WithMe>}
        />
        <Route path="/box-sets/:id" element={<WithMe>{(me) => <BoxSetPage me={me} />}</WithMe>} />
        <Route path="/box-sets/:id/edit" element={<WithMe>{(me) => <EditBoxSetPage me={me} />}</WithMe>} />
        <Route path="/collections/:id" element={<WithMe>{(me) => <CollectionPage me={me} />}</WithMe>} />
        <Route path="/collections/:id/edit" element={<WithMe>{(me) => <EditCollectionPage me={me} />}</WithMe>} />
        <Route path="/rows/home" element={<WithMe>{(me) => <HomeRowsPage me={me} />}</WithMe>} />
        <Route path="/playlists" element={<WithMe>{(me) => <PlaylistsPage me={me} />}</WithMe>} />
        <Route path="/playlists/new" element={<WithMe>{(me) => <NewPlaylistPage me={me} />}</WithMe>} />
        <Route path="/playlists/:id" element={<WithMe>{(me) => <PlaylistPage me={me} />}</WithMe>} />
        <Route path="/playlists/:id/edit" element={<WithMe>{(me) => <EditPlaylistPage me={me} />}</WithMe>} />
        <Route path="/works/:id" element={<WorkPage />} />
        {/* Cast & crew's See all, a page of its own, so Back from a person returns to it. */}
        <Route path="/works/:id/cast" element={<CastPage />} />
        {/* A show on a season, or with an episode's row open: /works/{show}/season-5/episode-4. */}
        <Route path="/works/:id/:season" element={<WorkPage />} />
        <Route path="/works/:id/:season/:episode" element={<WorkPage />} />
        <Route path="/people/:id" element={<PersonPage />} />
        <Route path="/people/:id/:role" element={<PersonPage />} />
        <Route path="/search" element={<WithMe>{(me) => <SearchPage me={me} />}</WithMe>} />
        <Route path="/not-here/:kind/:tmdb" element={<NotHerePage />} />
        <Route path="/requests/*" element={<WithMe>{(me) => <RequestsPage me={me} />}</WithMe>} />
        <Route path="/discover" element={<DiscoverGone />} />
        <Route path="/account/*" element={<WithMe>{(me) => <Account me={me} />}</WithMe>} />
        <Route path="/activity/*" element={<WithMe>{(me) => <Activity me={me} />}</WithMe>} />
        <Route path="/live" element={<WithMe>{(me) => <Live me={me} />}</WithMe>} />
        {/* The channel grid: the guide's sections as cards, for zapping. */}
        <Route path="/live/channels" element={<WithMe>{(me) => <Live me={me} />}</WithMe>} />
        {/* Recordings: coming up, recorded and the rules, for a profile that records. */}
        <Route path="/live/recordings/*" element={<WithMe>{(me) => <Live me={me} />}</WithMe>} />
        <Route path="/settings/*" element={<WithMe>{(me) => <Settings me={me} />}</WithMe>} />
      </Route>
      <Route path="*" element={<Navigate to="/" replace />} />
    </Routes>
  );
}
/** `/quick-connect/482913`: the code kept for Account → Quick Connect, which takes it once signed in. */
function QuickConnectLink() {
  const { code } = useParams();
  const digits = codeFrom(code);
  if (digits) rememberCode(digits);
  return <Navigate to="/account/quick-connect" replace />;
}

/** Settings, loaded on demand. */
function Settings({ me }: { me: Me }) {
  const { pathname } = useLocation();
  const { t } = useTranslation("shell");
  return (
    <LoadBoundary at={pathname} what={t("loads.settings")}>
      <Suspense fallback={<Spinner />}>
        <SettingsPage me={me} />
      </Suspense>
    </LoadBoundary>
  );
}
/** Live TV, loaded on demand. */
function Live({ me }: { me: Me }) {
  const { pathname } = useLocation();
  const { t } = useTranslation("shell");
  return (
    <LoadBoundary at={pathname} what={t("loads.live")}>
      <Suspense fallback={<Spinner />}>
        <LivePage me={me} />
      </Suspense>
    </LoadBoundary>
  );
}
/**
 * Activity, loaded on demand. A failure shown for one tab is left behind
 * on moving to another: the boundary starts afresh at each address.
 */
function Activity({ me }: { me: Me }) {
  const { pathname } = useLocation();
  const { t } = useTranslation("shell");
  return (
    <LoadBoundary key={pathname} what={t("loads.activity")}>
      <Suspense fallback={<Spinner />}>
        <ActivityPage me={me} />
      </Suspense>
    </LoadBoundary>
  );
}
/** Account, loaded on demand. */
function Account({ me }: { me: Me }) {
  const { pathname } = useLocation();
  const { t } = useTranslation("shell");
  return (
    <LoadBoundary at={pathname} what={t("loads.account")}>
      <Suspense fallback={<Spinner />}>
        <AccountPage me={me} />
      </Suspense>
    </LoadBoundary>
  );
}
/** The shell around the page the address names, once someone is signed in. */
function InShell() {
  // Titles and pages pointed at or focused, fetched a moment ahead.
  useFetchAhead();
  const { pathname } = useLocation();
  const { t } = useTranslation("shell");
  return (
    <SignedIn>
      {(me) => (
        <>
          <Shell me={me}>
            {/* By profile: what a page held for one isn't there for the next once switched. */}
            <LoadBoundary key={me.profile.id} at={pathname} what={t("loads.page")}>
              {/* Leave the old page at once, even if Back comes before the new page loads.
                  Keep the same boundary for changes within a page, such as library filters. */}
              <Suspense key={pageAt(pathname)} fallback={<PendingShelf />}>
                <Outlet context={me} />
              </Suspense>
            </LoadBoundary>
          </Shell>
          <AddressOffer me={me} />
        </>
      )}
    </SignedIn>
  );
}
/** A page in the shell, given who's signed in. */
function WithMe({ children }: { children: (me: Me) => ReactNode }) {
  return children(useOutletContext<Me>());
}

/**
 * Its children once someone is signed in; else setup or sign-in.
 * `beforeProfile`: a page where a profile is chosen ("Who's watching?"),
 * Bosh's own look from the start, while it waits too (#243).
 */
function SignedIn({ children, beforeProfile = false }: { children: (me: Me) => ReactNode; beforeProfile?: boolean }) {
  const location = useLocation();
  const setup = useQuery(setupQuery);
  const me = useQuery({ ...meQuery, enabled: setup.data?.needed === false });
  // Their profile's language, before anything of theirs is drawn; once
  // drawn, a change redraws the page in place rather than starting it
  // over. Another profile waits for its own.
  const shown = useLanguage(me.data ? languageOf(me.data) : undefined);
  // Their theme, fonts and text size, over the last profile's that the
  // theme script drew from this browser (shell/look.ts).
  useBeforeProfile(beforeProfile);
  useProfileLook(me.data?.profile.id, me.data?.profile.appearance);
  const drawn = useRef<string | null>(null);
  if (shown && me.data) drawn.current = me.data.profile.id;
  // Required two-step set up, its recovery codes stay until they're kept,
  // though `me`, read again, no longer asks for it.
  const [keepingCodes, setKeepingCodes] = useState(false);
  // The password chosen, or sent and not answered, its page stays until it has gone in
  // ("Who's watching?" first, where there's a choice), though `me`, read again, no longer asks for it.
  const [choosing, setChoosing] = useState(false);
  // Only when nothing is known yet: a failure later leaves the page as it
  // is (in the shell, the server bar says when the server is out of reach).
  if (setup.error && !setup.data)
    return (
      <Outside>
        <Problem error={setup.error} retry={() => void setup.refetch()} />
      </Outside>
    );
  if (setup.data?.needed || setup.data?.keys_needed) return <Navigate to="/setup" replace />;
  if (
    location.pathname === verifyPath &&
    (signedOut(me.error) ||
      me.data?.account.password_change_needed ||
      me.data?.account.two_step_setup_needed ||
      me.data?.account.recovery_codes_due ||
      (me.data && codesMayBeLost(me.data)))
  )
    keepEmailLink(location.hash);
  // A session that ended while in use says so on the sign-in page.
  if (signedOut(me.error)) return <Navigate to="/sign-in" replace state={endedState(me)} />;
  if (me.error && !me.data)
    return (
      <Outside>
        <Problem error={me.error} retry={() => void me.refetch()} />
      </Outside>
    );
  if (!me.data || !(shown || drawn.current === me.data.profile.id)) return <Starting />;
  // A password an administrator set: the person's own first (the server
  // refuses the rest until then).
  if (me.data.account.password_change_needed || choosing)
    return (
      <BeforeShell>
        <ChoosePasswordPage me={me.data} onStay={setChoosing} />
      </BeforeShell>
    );
  // Then two-step sign-in, where the server requires it and the account has no second step.
  // Or, where passkeys met Require, the recovery codes it made for them, once (the main profile's to see).
  if (me.data.account.two_step_setup_needed || keepingCodes || codesFirst(me.data))
    return (
      <BeforeShell>
        <TwoStepSetUpPage me={me.data} onCodes={setKeepingCodes} />
      </BeforeShell>
    );
  return (
    <ResumeSetup me={me.data} starting={<Starting />}>
      {!beforeProfile && <InUse me={me.data} />}
      {children(me.data)}
    </ResumeSetup>
  );
}

/** Notes the profile the page is drawn for, for the app opened offline. */
function InUse({ me }: { me: Me }) {
  useEffect(() => inUseHere(me), [me.account.id, me.profile.id]);
  return null;
}

/**
 * The language someone reads Bosh in, shown before the pages behind
 * sign-in draw (specs/web.md#languages): their own (their profile's, else
 * the server's) where Bosh has it, else the one they chose for that, else
 * the browser's.
 */
function languageOf(me: Me): Language {
  // Left out while it couldn't be read (its own, or the server's it
  // follows): the one shown stays, as the server's words follow that.
  const own = me.profile.language === null ? me.server?.language : me.profile.language;
  if (own === undefined) return currentLanguage();
  return shownLanguage(own, me.profile.interface_language);
}

/**
 * A page of no one signed in (sign-in, an invitation), in the browser's
 * language (mount.tsx): that of whoever was signed in goes as they sign
 * out. Setup keeps the one shown: the browser's at first, the owner's
 * when Bosh sends them back from its pages to finish it.
 */
function SignedOut({ children }: { children: ReactNode }) {
  return useLanguage(shownLanguage(null, null)) ? children : <Starting />;
}

/** The pages before signing in: the logo in its corner, the panel centered on the window. */
function Outside({ children }: { children: ReactNode }) {
  return (
    <div className="grid min-h-window grid-rows-[auto_1fr] gap-6 px-gutter py-6">
      <Logo label="Bosh" />
      <main className="w-full max-w-[28rem] self-center justify-self-center rounded-lg bg-raised p-6 shadow-md wide:p-8">
        {children}
      </main>
    </div>
  );
}

function Starting() {
  const { t } = useTranslation("shell");
  return (
    <p className="flex min-h-window items-center justify-center gap-3 text-muted" aria-busy="true">
      <Spinner />
      {t("loading")}
    </p>
  );
}
