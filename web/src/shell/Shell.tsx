// The shell (DESIGN.md#the-shell, specs/web.md#shape): the sidebar with
// Home and the profile's libraries, Settings at its foot; the top bar with
// search and the user menu, the server bar under it; on phones, a bottom
// bar with Home, Libraries, My List, Downloads and Live TV. The same on every page; the page
// goes in `main`. The shell holds the event stream for the pages in it.
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type FocusEvent,
  type PointerEvent,
  type ReactNode,
  type TransitionEvent,
} from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";
import { Link, matchPath, NavLink, useLocation, useMatch } from "react-router";
import { api, call, Failure, isAdmin, usesServerTransport, type Library, type Me } from "../api";
import { locale } from "../i18n";
import { initialsOf } from "../initial";
import {
  BrandIcon,
  Icon,
  kindIcon,
  Logo,
  Menu,
  menuItemClass,
  PHONE,
  prefersStill,
  ServerBar,
  useMediaQuery,
} from "../ui";
import { keepClearOfBars } from "./clearOfBars";
import { lineupInterval, stopLookingForLineup } from "./liveEntry";
import { playingQuery } from "./playing";
import { Dropped } from "./Dropped";
import { useScrollPlace } from "./scrollPlace";
import { CheckConnection, GoOffline } from "../offline/reach";
import { loadAhead, useIdleAhead } from "../ahead";
import { useServerReach } from "./serverReach";
import { isSidebarKey, shortWindow, toggleSidebar, useSidebarCollapsed } from "./sidebar";
import { keepSidebarFocus, onTv } from "./tv";
import { libraryHome } from "../libraryHome";
import { useAccess, useCollects } from "../downloads/access";
import { cantKeep } from "../downloads/device";
import { startCollecting } from "../downloads/collector";
import { keepSubscribed } from "../downloads/push";
import { requestsListed, useRequestOptions } from "../requests/data";
import "./sidebar.css";
import { searchFieldId, TopBar } from "./TopBar";

export const librariesQuery = { queryKey: ["libraries"], queryFn: () => call(api.GET("/api/v1/libraries")) };

export const homeQuery = { queryKey: ["home"], queryFn: () => call(api.GET("/api/v1/home")) };

// Start both reads before the top bar's checks take the available connections.
// HomePage shares them, including any kept answers.
function HomeStart({ prepare }: { prepare: boolean }) {
  const home = useQuery(homeQuery);
  const libraries = useQuery(librariesQuery);
  useIdleAhead(
    "downloads",
    prepare && (home.isLoadingError || libraries.isLoadingError || (!home.isPending && !libraries.isPending)),
  );
  return null;
}

/** The library a work's page is in, as the page says once it knows, with its setter. */
const PageLibrary = createContext<[string | null, (library: string | null) => void]>([null, () => undefined]);

/** Says which library the page is in, for the sidebar and the switcher, while it's open. */
export function useSetCurrentLibrary(library: string | null) {
  const [, set] = useContext(PageLibrary);
  useEffect(() => {
    set(library);
    return () => set(null);
  }, [library, set]);
}

/** The library the page is in: the one open, or the one whose work is shown. */
export function useCurrentLibrary(): string | null {
  return useLibraryCurrent().id;
}

/**
 * The library the page is in, and how a link to it is current: the page
 * itself ("page"), or the library a work's page belongs to ("true").
 */
function useLibraryCurrent(): { id: string | null; current: (id: string) => "page" | "true" | undefined } {
  // A library's own page, or one of its sections (Recommended, Collections, its rows).
  const exact = useMatch("/libraries/:id")?.params.id;
  const section = useMatch("/libraries/:id/*")?.params.id;
  const library = exact ?? section;
  const [ofPage] = useContext(PageLibrary);
  const id = library ?? ofPage;
  return { id, current: (of) => (of !== id ? undefined : library ? "page" : "true") };
}

/** Whether the shell was shown since the page loaded. */
let shellShown = false;

/** Forgets the shell was shown, as a newly loaded page would: for tests. */
export function forgetShellShown() {
  shellShown = false;
  stopLookingForLineup();
}

// Editors, account and administration pages keep the reading-width cap.
const browsingPaths = [
  "/",
  "/my-list",
  "/search",
  "/not-here/*",
  "/requests/*",
  "/libraries/:id",
  "/libraries/:id/recommended",
  "/libraries/:id/collections",
  "/collections/:id",
  "/playlists",
  "/playlists/:id",
  "/works/*",
  "/people/*",
  "/live/*",
];

export function Shell({ me, children }: { me: Me; children: ReactNode }) {
  const pageLibrary = useState<string | null>(null);
  const libraries = useQuery(librariesQuery);
  const live = useLiveEntry();
  // Requests, for a profile that may make them, or has some it made while it could.
  const options = useRequestOptions();
  const requests = requestsListed(options);
  // Downloads, where this device keeps them: in the navigation, and
  // collected while Bosh is open (downloads/collector.ts), even where the
  // profile may no longer download: its check-in says what to remove.
  const access = useAccess();
  const downloads = access.page;
  const collects = useCollects(access);
  useEffect(() => (collects ? startCollecting(me) : undefined), [collects, me.account.id, me.profile.id]);
  // Collecting sends the push subscription again as it starts. Where
  // nothing's collected, the profile has its other notifications by it.
  // Where only the worker is missing, it may be here in a moment, and collecting with it.
  const quietly = !collects && (access.keeps === true || (access.keeps === false && cantKeep() !== null));
  useEffect(() => {
    if (quietly) void keepSubscribed(false);
  }, [quietly, me.account.id, me.profile.id]);
  const client = useQueryClient();
  // A session that ends meanwhile: asking who's signed in again leads to
  // the sign-in page.
  useEffect(
    () =>
      client.getQueryCache().subscribe((event) => {
        if (event.type !== "updated" || event.action.type !== "error" || event.query.queryKey[0] === "me") return;
        const error = event.action.error;
        if (error instanceof Failure && error.status === 401) void client.invalidateQueries({ queryKey: ["me"] });
      }),
    [client],
  );
  const main = useRef<HTMLElement>(null);
  const { pathname, search, hash, key } = useLocation();
  const browsing = !matchPath("/playlists/new", pathname) && browsingPaths.some((path) => matchPath(path, pathname));
  const directional =
    browsing || ["/libraries/:id/box-sets", "/box-sets/:id", "/downloads/*"].some((path) => matchPath(path, pathname));
  // After a route change, the new page starts at its top, and focus goes
  // to it (DESIGN.md#focus-and-keyboard); Back and Forward go back to
  // where it was, the same page's other entries too (a library before and
  // after its filters). The page the browser loaded keeps the browser's,
  // or, as it's reloaded, where it was; the shell coming back from the
  // player is a change.
  const goBack = useScrollPlace();
  const shown = useRef<{ pathname: string; search: string; hash: string; key: string } | null>(null);
  useEffect(() => {
    const was = shown.current;
    // StrictMode runs the effect twice on mount.
    if (was?.key === key) return;
    shown.current = { pathname, search, hash, key };
    if (!was && !shellShown) {
      shellShown = true;
      goBack(true);
      return;
    }
    // Only the fragment changed (Skip to content): where it points is the browser's.
    if (was?.pathname === pathname && was.search === search && was.hash !== hash) return;
    // The same page, another address (a filter chosen): it stays where it is.
    if (was?.pathname === pathname) {
      goBack();
      return;
    }
    const restoring = goBack();
    if (!restoring) window.scrollTo(0, 0);
    if (!restoring && keepSidebarFocus()) return;
    // Typing in search changes the page as it goes: the field keeps focus.
    if (document.activeElement?.id === searchFieldId) return;
    main.current?.focus({ preventScroll: true });
  }, [pathname, search, hash, key, goBack]);
  // Another profile on the same page: what had focus went with the last one's.
  const profile = useRef(me.profile.id);
  useEffect(() => {
    if (profile.current === me.profile.id) return;
    profile.current = me.profile.id;
    if (document.activeElement === document.body) main.current?.focus({ preventScroll: true });
  }, [me.profile.id]);
  useEffect(keepClearOfBars, []);
  // `/` goes to search from anywhere but a field.
  useEffect(() => {
    const key = (event: KeyboardEvent) => {
      if (event.key !== "/" || event.ctrlKey || event.metaKey || event.altKey) return;
      const target = event.target as HTMLElement | null;
      if (target?.closest("input, textarea, select, [contenteditable=true]")) return;
      const field = document.getElementById(searchFieldId);
      if (!field) return;
      event.preventDefault();
      field.focus();
    };
    document.addEventListener("keydown", key);
    return () => document.removeEventListener("keydown", key);
  }, []);
  const collapsed = useSidebarCollapsed();
  const [moving, setMoving] = useState(false);
  const movingEnds = useRef<ReturnType<typeof setTimeout>>(undefined);
  const settled = useCallback(() => {
    clearTimeout(movingEnds.current);
    setMoving(false);
  }, []);
  // The control and `[`: the column eases to its new width, except under
  // reduced motion. Done when its transition ends, or a little after it
  // should have, whichever comes first.
  const toggle = useCallback(() => {
    // A short window keeps to the icons: nothing moves.
    if (shortWindow()) return;
    clearTimeout(movingEnds.current);
    const still = prefersStill();
    setMoving(!still);
    if (!still) movingEnds.current = setTimeout(settled, 400);
    toggleSidebar();
  }, [settled]);
  useEffect(() => () => clearTimeout(movingEnds.current), []);
  useEffect(() => {
    const key = (event: KeyboardEvent) => {
      if (!isSidebarKey(event)) return;
      event.preventDefault();
      toggle();
    };
    document.addEventListener("keydown", key);
    return () => document.removeEventListener("keydown", key);
  }, [toggle]);
  const reach = useServerReach();
  const goOffline = useContext(GoOffline);
  const checking = !!goOffline && !matchPath("/settings/backups/*", pathname);
  const home = pathname === "/";
  // Have Downloads ready to switch to in place. The worker may not have it:
  // the first one doesn't control the tab that installed it, and after an
  // update the old build's still does. On Home, wait until the page shows.
  const prepare = checking && collects;
  useEffect(() => {
    if (prepare && !home) loadAhead("downloads");
  }, [prepare, home]);
  const { t } = useTranslation("shell");
  // Those the profile hides stay out of the way here; search and links still reach them.
  const items = (libraries.data?.items ?? []).filter((library) => !library.hidden);
  return (
    <PageLibrary.Provider value={pageLibrary}>
      {home && <HomeStart prepare={prepare} />}
      {/* It goes only where Downloads has something to show: elsewhere the server bar says it, over what's on screen. */}
      {checking && (
        <CheckConnection profile={me.profile.id} goOffline={collects ? goOffline : undefined} lost={reach.lose} />
      )}
      <div
        className="shell min-h-window wide:grid"
        data-rail={collapsed ? "collapsed" : undefined}
        data-rail-moving={moving ? "" : undefined}
        onTransitionEnd={(event: TransitionEvent) => {
          if (event.target === event.currentTarget && event.propertyName === "grid-template-columns") settled();
        }}
      >
        <a
          href="#content"
          className="sr-only z-50 rounded-full bg-primary px-4 py-2 font-semibold text-on-night focus:not-sr-only focus:fixed focus:top-3 focus:left-3"
        >
          {t("skipToContent")}
        </a>
        <Sidebar
          libraries={items}
          live={live}
          requests={requests}
          downloads={downloads}
          admin={isAdmin(me)}
          collapsed={collapsed}
          moving={moving}
          onToggle={toggle}
        />
        <div className="flex min-w-0 flex-col">
          <TopBar me={me} />
          {/* Always in the page, so what fills it is heard. */}
          <div role="status" data-tv="bar" className="sticky top-[52px] z-10 wide:top-[60px]">
            {reach.state && (
              <ServerBar
                state={reach.state}
                retrying={reach.retrying}
                onRetry={reach.retry}
                onReload={() => window.location.reload()}
                onLater={reach.later}
              />
            )}
          </div>
          <main
            id="content"
            data-browse={directional ? "" : undefined}
            ref={main}
            tabIndex={-1}
            className={`mx-auto w-full flex-1 px-gutter pt-4 pb-section focus:outline-none max-wide:pb-28 ${browsing ? "" : "max-w-[1480px]"}`}
          >
            <Dropped />
            {children}
          </main>
        </div>
        <BottomBar libraries={items} live={live} requests={requests} downloads={downloads} />
      </div>
    </PageLibrary.Provider>
  );
}

/** A sidebar entry's look: the offline app's sidebar draws its one entry the same. */
export const navItem =
  "flex min-h-11 items-center gap-3 rounded-md px-3 text-base text-ink-soft no-underline hover:bg-well hover:text-ink [&[aria-current]]:bg-tint [&[aria-current]]:font-semibold [&[aria-current]]:text-primary-strong";

/**
 * Whether Live TV is in the sidebar and the phones' tab bar (liveEntry.ts). No
 * provider answers no groups, a server without Live TV 503, and a profile
 * Live TV is off for 403. Asked as the profile, so it never asks to confirm
 * administration.
 */
function useLiveEntry(): boolean {
  const groups = useQuery({
    queryKey: ["live", "groups"],
    queryFn: () => call(api.GET("/api/v1/live/groups")),
    retry: false,
    staleTime: 60_000,
    refetchInterval: (query) => lineupInterval(query.state.data?.items.length, query.state.status === "error"),
  });
  return (groups.data?.items.length ?? 0) > 0;
}

/** What a sidebar label shows: an icon's name, beside it. */
type Tip = { name: string; key: boolean; top: number; left?: number; right?: number };

function Sidebar(props: {
  libraries: Library[];
  live: boolean;
  requests: boolean;
  downloads: boolean;
  admin: boolean;
  collapsed: boolean;
  moving: boolean;
  onToggle: () => void;
}) {
  const { libraries, live, requests, downloads, admin, collapsed, moving, onToggle } = props;
  // What the server is doing is an administrator's to watch.
  // Not on phones, where the sidebar isn't drawn.
  const onPhone = useMediaQuery(PHONE);
  const playing = useQuery({ ...playingQuery, enabled: admin && !onPhone }).data ?? 0;
  const { t } = useTranslation("shell");
  const tv = onTv();
  const badges = badgesOf(libraries);
  const { rail, toggle, tip, handlers } = useRailTips(collapsed, moving);
  // The open logo always leaves the room a classic scrollbar takes
  // (Windows), so it's one size whether the sidebar scrolls or not: a long
  // name that wraps only once the column is still can start it (#292, #491).
  useLayoutEffect(() => {
    // Neither draws the column that opens.
    if (collapsed || onPhone || tv) return;
    rail.current?.style.setProperty("--rail-scrollbar", `${scrollbarWidth()}px`);
  }, [rail, collapsed, onPhone, tv]);
  return (
    <aside
      ref={rail}
      id="sidebar"
      data-tv="rail"
      aria-label={t("sidebar.name")}
      className="rail sticky top-0 hidden h-dvh flex-col gap-6 overflow-y-auto bg-sunken px-3 py-5 wide:flex"
      {...handlers}
      onMouseDownCapture={(event) => {
        // Keep the expanded rail under the pointer until the click in WebKit.
        if (
          tv &&
          event.button === 0 &&
          event.target instanceof Element &&
          event.target.closest(".rail-nav a, .rail-foot a")
        )
          event.preventDefault();
      }}
      onClickCapture={(event) => {
        // WebKit can activate a link without focusing it.
        if (tv && event.target instanceof Element)
          event.target.closest<HTMLElement>(".rail-nav a, .rail-foot a")?.focus({ preventScroll: true });
      }}
    >
      <div className="rail-head">
        <Link to="/" aria-label={t("boshHome")} className="rail-brand">
          <Logo />
          <BrandIcon />
        </Link>
        {!tv && (
          <button
            ref={toggle}
            type="button"
            className="rail-toggle"
            aria-label={collapsed ? t("sidebar.expand") : t("sidebar.collapse")}
            aria-controls="sidebar"
            aria-expanded={!collapsed}
            aria-keyshortcuts="["
            onClick={onToggle}
          >
            <Icon name={collapsed ? "sidebarExpand" : "sidebarCollapse"} className="size-5" />
          </button>
        )}
      </div>
      <nav aria-label={t("mainNavigation")} className="rail-nav flex flex-col gap-1">
        <NavLink to="/" end className={navItem}>
          <Icon name="home" className="size-5" />
          <span className="rail-name">{t("home")}</span>
        </NavLink>
        <NavLink to="/my-list" className={navItem}>
          <Icon name="myList" className="size-5" />
          <span className="rail-name">{t("myList")}</span>
        </NavLink>
        {downloads && (
          <DownloadsLink className={navItem}>
            <Icon name="download" className="size-5" />
            <span className="rail-name">{t("downloads")}</span>
          </DownloadsLink>
        )}
        <NavLink to="/playlists" className={navItem}>
          <Icon name="playlist" className="size-5" />
          <span className="rail-name">{t("playlists")}</span>
        </NavLink>
        {live && (
          <NavLink to="/live" className={navItem}>
            <Icon name="antenna" className="size-5" />
            <span className="rail-name">{t("liveTv")}</span>
          </NavLink>
        )}
        {requests && (
          <NavLink to="/requests" className={navItem}>
            <Icon name="requests" className="size-5" />
            <span className="rail-name">{t("requests")}</span>
          </NavLink>
        )}
        {libraries.length > 0 && <p className="rail-label mt-4 mb-1 px-3 text-sm text-muted">{t("libraries")}</p>}
        {libraries.map((library) => (
          <LibraryLink key={library.id} library={library} badge={badges.get(library.id)} />
        ))}
      </nav>
      <div className="rail-foot flex flex-col gap-1">
        {admin && (
          <NavLink to="/activity" className={navItem}>
            <span className="relative flex">
              <Icon name="activity" className="size-5" />
              {playing > 0 && <span className="rail-dot" />}
            </span>
            <span className="rail-name">{t("activity")}</span>
            {playing > 0 && (
              <span className="rail-name rail-count text-xs font-normal text-muted">
                {t("activityPlaying", { count: playing })}
              </span>
            )}
          </NavLink>
        )}
        <NavLink to="/settings" className={navItem}>
          <Icon name="settings" className="size-5" />
          <span className="rail-name">{t("settings")}</span>
        </NavLink>
      </div>
      {tip &&
        createPortal(
          <div
            className="rail-tip"
            aria-hidden="true"
            data-side={tip.right !== undefined ? "start" : undefined}
            style={{ top: tip.top, left: tip.left, right: tip.right }}
          >
            <span dir="auto">{tip.name}</span>
            {tip.key && <kbd>[</kbd>}
          </div>,
          document.body,
        )}
    </aside>
  );
}

/** Whether focus came by keyboard, so a label goes with it. */
function focusVisible(el: Element): boolean {
  try {
    return el.matches(":focus-visible");
  } catch {
    return false;
  }
}

/** Whether a label put away is keyboard focus's, which stays away until focus moves. */
function heldByFocus(el: HTMLElement | null): boolean {
  return !!el && el === document.activeElement && focusVisible(el);
}

/**
 * Labels beside the toggle and collapsed destinations: on hover after a
 * moment, then at once moving from one icon to the next; at once on
 * keyboard focus. Escape puts one away until the pointer leaves that icon.
 * The label follows its icon as the sidebar scrolls, and goes when the
 * icon is out of sight.
 */
function useRailTips(collapsed: boolean, moving: boolean) {
  const rail = useRef<HTMLElement>(null);
  const toggle = useRef<HTMLButtonElement>(null);
  const [tip, setTip] = useState<Tip | null>(null);
  const tipFor = useRef<HTMLElement | null>(null);
  const showing = useRef(false);
  const dismissed = useRef<HTMLElement | null>(null);
  const wait = useRef<ReturnType<typeof setTimeout>>(undefined);
  const waitingFor = useRef<HTMLElement | null>(null);
  /** The last pointer's kind: a touch leaves `:hover` behind on what it tapped. */
  const pointer = useRef("mouse");
  const { pathname } = useLocation();

  const wants = useCallback(
    (el: Element | null): el is HTMLElement =>
      !onTv() &&
      el instanceof HTMLElement &&
      !!rail.current?.contains(el) &&
      (el === toggle.current || (collapsed && el.matches("a[href]"))),
    [collapsed],
  );
  const stopWaiting = useCallback(() => {
    clearTimeout(wait.current);
    waitingFor.current = null;
  }, []);
  /** Where a label sits: beside the sidebar's edge, whichever side the page has it. */
  const placed = useCallback((el: HTMLElement): Pick<Tip, "top" | "left" | "right"> | null => {
    const box = rail.current?.getBoundingClientRect();
    if (!box) return null;
    const r = el.getBoundingClientRect();
    const top = r.top + r.height / 2;
    if (getComputedStyle(rail.current!).direction === "rtl")
      return { top, right: document.documentElement.clientWidth - box.left + 8 };
    return { top, left: box.right + 8 };
  }, []);
  const show = useCallback(
    (el: HTMLElement) => {
      stopWaiting();
      const name = (el.querySelector(".rail-name")?.textContent || el.getAttribute("aria-label") || "").trim();
      const at = placed(el);
      if (!name || !at) return;
      tipFor.current = el;
      showing.current = true;
      setTip({ name, key: el === toggle.current, ...at });
    },
    [placed, stopWaiting],
  );
  const hide = useCallback(() => {
    stopWaiting();
    tipFor.current = null;
    setTip(null);
  }, [stopWaiting]);
  /** The label keyboard focus wants, if any; else none. */
  const rest = useCallback(() => {
    const el = document.activeElement;
    if (wants(el) && focusVisible(el) && el !== dismissed.current) show(el);
    else hide();
  }, [wants, show, hide]);
  /** A label for `el` under the pointer: after a moment, or at once while one shows. */
  const hover = useCallback(
    (el: HTMLElement) => {
      if (el === tipFor.current || el === waitingFor.current) return;
      if (showing.current) return show(el);
      stopWaiting();
      waitingFor.current = el;
      wait.current = setTimeout(() => {
        waitingFor.current = null;
        if (wants(el) && el !== dismissed.current) show(el);
      }, 350);
    },
    [wants, show, stopWaiting],
  );

  // Collapsing, opening or moving: away while it moves; once it's still,
  // keyboard focus in the sidebar gets its label if it wants one now, or
  // else the icon the pointer rests on, after a moment.
  useEffect(() => {
    showing.current = false;
    if (moving) return hide();
    rest();
    if (tipFor.current) return;
    const under = pointer.current === "mouse" ? rail.current?.querySelector(":is(a[href], button):hover") : null;
    if (wants(under ?? null)) hover(under as HTMLElement);
  }, [moving, wants, rest, hover, hide]);
  useEffect(() => {
    showing.current = false;
    hide();
  }, [pathname, hide]);
  useEffect(() => () => clearTimeout(wait.current), []);
  // Leaving the sidebar, as the browser says it (it doesn't bubble).
  useEffect(() => {
    const aside = rail.current;
    const left = () => {
      showing.current = false;
      // Put away on hover, it can show again; put away from keyboard focus,
      // it stays away until focus moves.
      if (!heldByFocus(dismissed.current)) dismissed.current = null;
      rest();
    };
    aside?.addEventListener("pointerleave", left);
    return () => aside?.removeEventListener("pointerleave", left);
  }, [rest]);
  const tipShown = tip !== null;
  useEffect(() => {
    if (!tipShown) return;
    const escape = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || !tipFor.current) return;
      dismissed.current = tipFor.current;
      showing.current = false;
      rest();
    };
    const follow = () => {
      const el = tipFor.current;
      if (!el) return;
      const r = el.getBoundingClientRect();
      // Out of the list's sight, for one of its icons: the list scrolls on its own.
      const box = (el.closest(".rail-nav") ?? rail.current)?.getBoundingClientRect();
      const at = placed(el);
      if (!wants(el) || !box || !at || r.bottom <= box.top || r.top >= box.bottom) return hide();
      setTip((now) =>
        !now || (now.top === at.top && now.left === at.left && now.right === at.right) ? now : { ...now, ...at },
      );
    };
    document.addEventListener("keydown", escape);
    addEventListener("scroll", follow, true);
    addEventListener("resize", follow);
    return () => {
      document.removeEventListener("keydown", escape);
      removeEventListener("scroll", follow, true);
      removeEventListener("resize", follow);
    };
  }, [tipShown, wants, hide, rest, placed]);

  const handlers = {
    onPointerDown: (event: PointerEvent) => {
      pointer.current = event.pointerType;
    },
    onPointerOver: (event: PointerEvent) => {
      pointer.current = event.pointerType;
      if (event.pointerType === "touch") return;
      const el = (event.target as Element).closest("a[href], button");
      if (el !== waitingFor.current) stopWaiting();
      if (el !== dismissed.current && !heldByFocus(dismissed.current)) dismissed.current = null;
      if (wants(el) && el !== dismissed.current) return hover(el);
      // Between the icons, or on one put away: the hover's label goes,
      // keyboard focus keeps its own.
      if (!(tipFor.current && tipFor.current === document.activeElement && focusVisible(tipFor.current))) rest();
    },
    onFocus: (event: FocusEvent) => {
      const el = (event.target as Element).closest("a[href], button");
      if (wants(el) && focusVisible(el)) show(el);
      else hide();
    },
    onBlur: (event: FocusEvent) => {
      if (event.target === dismissed.current && !dismissed.current.matches(":hover")) dismissed.current = null;
      if (!rail.current?.contains(event.relatedTarget as Node | null)) {
        hide();
        showing.current = false;
      }
    },
  };
  return { rail, toggle, tip, handlers };
}

/**
 * The libraries that share an icon, by id, each with the initials that tell
 * it from the others of that icon while the sidebar is closed to its icons.
 */
function badgesOf(libraries: Library[]): Map<string, string> {
  const badges = new Map<string, string>();
  for (const icon of new Set(libraries.map((library) => kindIcon(library.kind)))) {
    const sharing = libraries.filter((library) => kindIcon(library.kind) === icon);
    if (sharing.length < 2) continue;
    const initials = initialsOf(
      sharing.map((library) => library.name),
      locale(),
    );
    sharing.forEach((library, at) => badges.set(library.id, initials[at]!));
  }
  return badges;
}

/**
 * A library in the sidebar: current on its page, and on its works' pages.
 * With a `badge`, its icon is another's too, and the badge tells them apart
 * while the sidebar is collapsed.
 */
function LibraryLink({ library, badge }: { library: Library; badge?: string }) {
  const { current } = useLibraryCurrent();
  return (
    <Link to={libraryHome(library)} aria-current={current(library.id)} className={navItem}>
      <Icon name={kindIcon(library.kind)} className="size-5" />
      <span className="rail-name truncate text-left" dir="auto">
        {library.name}
      </span>
      {badge && (
        <span className="rail-initial" aria-hidden="true">
          {badge}
        </span>
      )}
    </Link>
  );
}

/** The room a scrollbar takes from what it scrolls: none where it floats over it. */
function scrollbarWidth(): number {
  const probe = document.createElement("div");
  probe.style.cssText = "position:absolute;visibility:hidden;width:100px;height:100px;overflow:scroll";
  document.body.append(probe);
  const width = probe.offsetWidth - probe.clientWidth;
  probe.remove();
  return Math.max(0, width);
}

const tabItem =
  "grid min-h-[52px] cursor-pointer content-center justify-items-center gap-1 rounded-md px-1 py-1 text-center text-xs font-medium text-ink-soft no-underline hover:bg-well [&[aria-current]]:bg-tint [&[aria-current]]:text-primary-strong";

function DownloadsLink({ className, children }: { className: string; children: ReactNode }) {
  const current = useMatch("/downloads/*");
  const other = useMatch("/downloads/other");
  // The demo's page sends this on to Other devices: from there, that's no step to go back over.
  const again = (other && !usesServerTransport()) || undefined;
  return (
    <Link to="/downloads" replace={again} className={className} aria-current={current ? "page" : undefined}>
      {children}
    </Link>
  );
}

/** On phones, primary destinations are one tap away. Libraries opens its own picker. */
function BottomBar({
  libraries,
  live,
  requests,
  downloads,
}: {
  libraries: Library[];
  live: boolean;
  requests: boolean;
  downloads: boolean;
}) {
  const [open, setOpen] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const { pathname } = useLocation();
  useEffect(() => setOpen(false), [pathname]);
  const { id: currentId, current } = useLibraryCurrent();
  const { t } = useTranslation("shell");
  const playlists = pathname.startsWith("/playlists");
  return (
    <nav
      aria-label={t("mainNavigationPhones")}
      className="tabbar fixed inset-x-0 bottom-0 z-30 grid auto-cols-fr grid-flow-col gap-1 border-t border-line bg-sunken px-gutter pt-1 pb-[calc(4px+env(safe-area-inset-bottom))] has-[[role=dialog]]:z-40 wide:hidden"
    >
      <NavLink to="/" end className={tabItem}>
        <Icon name="home" className="size-5" />
        {t("home")}
      </NavLink>
      <button
        ref={trigger}
        type="button"
        aria-expanded={open}
        aria-current={
          playlists || pathname.startsWith("/requests") || libraries.some((library) => library.id === currentId)
            ? "location"
            : undefined
        }
        onClick={() => setOpen(!open)}
        className={`${tabItem} aria-expanded:bg-well`}
      >
        <Icon name="libraries" className="size-5" />
        {t("libraries")}
      </button>
      <NavLink to="/my-list" className={tabItem}>
        <Icon name="myList" className="size-5" />
        {t("myList")}
      </NavLink>
      {downloads && (
        <DownloadsLink className={tabItem}>
          <Icon name="download" className="size-5" />
          {t("downloads")}
        </DownloadsLink>
      )}
      {live && (
        <NavLink to="/live" className={tabItem}>
          <Icon name="antenna" className="size-5" />
          {t("liveTv")}
        </NavLink>
      )}
      <Menu
        label={t("libraries")}
        title={t("libraries")}
        open={open}
        onClose={() => setOpen(false)}
        trigger={trigger}
        className="library-picker"
      >
        {requests && (
          <Link
            to="/requests"
            aria-current={pathname.startsWith("/requests") ? "location" : undefined}
            className={menuItemClass}
            onClick={() => setOpen(false)}
          >
            <Icon name="requests" className="size-5" />
            {t("requests")}
          </Link>
        )}
        {libraries.length === 0 && <p className="px-3 py-2 text-muted">{t("noLibraries")}</p>}
        {libraries.map((library) => (
          <Link
            key={library.id}
            to={libraryHome(library)}
            aria-current={current(library.id)}
            className={menuItemClass}
            onClick={() => setOpen(false)}
          >
            <Icon name={kindIcon(library.kind)} className="size-5" />
            {library.name}
          </Link>
        ))}
        <Link
          to="/playlists"
          aria-current={playlists ? "location" : undefined}
          className={menuItemClass}
          onClick={() => setOpen(false)}
        >
          <Icon name="playlist" className="size-5" />
          {t("playlists")}
        </Link>
      </Menu>
    </nav>
  );
}
