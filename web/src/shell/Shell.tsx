// The shell (DESIGN.md#the-shell, specs/web.md#shape): the sidebar with
// Home and the profile's libraries, Settings at its foot; the top bar with
// search and the user menu, the server bar under it; on phones, a bottom
// bar with Home and the library switcher. The same on every page; the page
// goes in `main`. The shell holds the event stream for the pages in it.
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { createContext, useContext, useEffect, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link, NavLink, useLocation, useMatch } from "react-router";
import { api, call, Failure, type Library, type Me } from "../api";
import { BrandIcon, cx, Icon, kindIcon, Logo, Menu, menuItemClass, ServerBar } from "../ui";
import { Events } from "./events";
import { useServerReach } from "./serverReach";
import { searchFieldId, TopBar } from "./TopBar";

export const librariesQuery = { queryKey: ["libraries"], queryFn: () => call(api.GET("/api/v1/libraries")) };

/** Whether the profile administers the server. */
export function isAdmin(me: Me): boolean {
  return me.profile.role !== "member";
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
  const library = useMatch("/libraries/:id")?.params.id;
  const [ofPage] = useContext(PageLibrary);
  const id = library ?? ofPage;
  return { id, current: (of) => (of !== id ? undefined : library ? "page" : "true") };
}

/** Whether the shell was shown since the page loaded. */
let shellShown = false;

/** Forgets the shell was shown, as a newly loaded page would: for tests. */
export function forgetShellShown() {
  shellShown = false;
}

export function Shell({ me, children }: { me: Me; children: ReactNode }) {
  const pageLibrary = useState<string | null>(null);
  const libraries = useQuery(librariesQuery);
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
  const { pathname } = useLocation();
  // After a route change, the new page starts at its top, and focus goes
  // to it (DESIGN.md#focus-and-keyboard). The page the browser loaded (or
  // reloaded) keeps the browser's; the shell coming back from the player
  // is a change.
  const shown = useRef<string | null>(null);
  useEffect(() => {
    const mounting = shown.current === null;
    // StrictMode runs the effect twice on mount.
    if (shown.current === pathname) return;
    shown.current = pathname;
    if (mounting && !shellShown) {
      shellShown = true;
      return;
    }
    window.scrollTo(0, 0);
    // Typing in search changes the page as it goes: the field keeps focus.
    if (document.activeElement?.id === searchFieldId) return;
    main.current?.focus({ preventScroll: true });
  }, [pathname]);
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
  const reach = useServerReach();
  const { t } = useTranslation("shell");
  // Those the profile hides stay out of the way here; search and links still reach them.
  const items = (libraries.data?.items ?? []).filter((library) => !library.hidden);
  return (
    <PageLibrary.Provider value={pageLibrary}>
      <Events profile={me.profile.id}>
        <div className="min-h-dvh wide:grid wide:grid-cols-[clamp(170px,17vw,245px)_minmax(0,1fr)]">
          <a
            href="#content"
            className="sr-only z-50 rounded-full bg-primary px-4 py-2 font-semibold text-on-night focus:not-sr-only focus:fixed focus:top-3 focus:left-3"
          >
            {t("skipToContent")}
          </a>
          <Sidebar libraries={items} admin={isAdmin(me)} />
          <div className="flex min-w-0 flex-col">
            <TopBar me={me} />
            {/* Always in the page, so what fills it is heard. */}
            <div role="status" className="sticky top-[52px] z-10 wide:top-[60px]">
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
              ref={main}
              tabIndex={-1}
              className="mx-auto w-full max-w-[1480px] flex-1 px-gutter pt-4 pb-section focus:outline-none max-wide:pb-28"
            >
              {children}
            </main>
          </div>
          <BottomBar libraries={items} admin={isAdmin(me)} />
        </div>
      </Events>
    </PageLibrary.Provider>
  );
}

const navItem =
  "flex min-h-11 items-center gap-3 rounded-md px-3 text-base text-ink-soft no-underline hover:bg-well hover:text-ink [&[aria-current]]:bg-tint [&[aria-current]]:font-semibold [&[aria-current]]:text-primary-strong";

/**
 * Whether Live TV is in the sidebar (DESIGN.md#live-tv): for a profile that
 * may watch, once there's a lineup to show it; and for an administrator
 * while there's none, as the entry that leads to setting it up ("No
 * provider"). Asked as the profile, so it never asks to confirm
 * administration; a profile Live TV is off for is answered 403.
 */
function useLiveEntry(admin: boolean): boolean {
  const groups = useQuery({
    queryKey: ["live", "groups"],
    queryFn: () => call(api.GET("/api/v1/live/groups")),
    retry: false,
    staleTime: 60_000,
  });
  return groups.data !== undefined && (admin || groups.data.items.length > 0);
}

function Sidebar({ libraries, admin }: { libraries: Library[]; admin: boolean }) {
  const { t } = useTranslation("shell");
  const live = useLiveEntry(admin);
  return (
    <aside
      data-tv="rail"
      aria-label={t("destinations")}
      className="sticky top-0 hidden h-dvh flex-col gap-6 overflow-y-auto bg-sunken px-3 py-5 wide:flex"
    >
      <Link to="/" aria-label={t("boshHome")} className="px-3">
        <Logo />
      </Link>
      <nav aria-label={t("mainNavigation")} className="flex flex-col gap-1">
        <NavLink to="/" end className={navItem}>
          <Icon name="home" className="size-5" />
          {t("home")}
        </NavLink>
        {libraries.length > 0 && <p className="mt-4 mb-1 px-3 text-sm text-muted">{t("libraries")}</p>}
        {libraries.map((library) => (
          <LibraryLink key={library.id} library={library} />
        ))}
        {live && (
          <NavLink to="/live" className={cx(navItem, "mt-4")}>
            <Icon name="antenna" className="size-5" />
            {t("liveTv")}
          </NavLink>
        )}
      </nav>
      <NavLink to="/settings" className={cx(navItem, "mt-auto")}>
        <Icon name="settings" className="size-5" />
        {t("settings")}
      </NavLink>
    </aside>
  );
}

/** A library in the sidebar: current on its page, and on its works' pages. */
function LibraryLink({ library }: { library: Library }) {
  const { current } = useLibraryCurrent();
  return (
    <Link to={`/libraries/${library.id}`} aria-current={current(library.id)} className={navItem}>
      <Icon name={kindIcon(library.kind)} className="size-5" />
      <span className="truncate">{library.name}</span>
    </Link>
  );
}

/**
 * On phones (to 680px), the sidebar becomes a bar at the foot: Home, and
 * the library switcher naming the current library.
 */
function BottomBar({ libraries, admin }: { libraries: Library[]; admin: boolean }) {
  const live = useLiveEntry(admin);
  const [open, setOpen] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const { pathname } = useLocation();
  useEffect(() => setOpen(false), [pathname]);
  const { id: currentId, current } = useLibraryCurrent();
  const { t } = useTranslation("shell");
  const name = libraries.find((l) => l.id === currentId)?.name ?? t("libraries");
  return (
    <nav
      aria-label={t("mainNavigationPhones")}
      className="fixed inset-x-0 bottom-0 z-30 has-[[role=dialog]]:z-40 flex items-center gap-2 border-t border-line bg-paper px-gutter pt-2 pb-[max(8px,env(safe-area-inset-bottom))] wide:hidden"
    >
      <NavLink to="/" end className={navItem}>
        <BrandIcon className="size-6" />
        {t("home")}
      </NavLink>
      <div className="relative ml-auto">
        <button
          ref={trigger}
          type="button"
          aria-expanded={open}
          onClick={() => setOpen(!open)}
          className="flex min-h-11 cursor-pointer items-center gap-2 rounded-full bg-well px-4 text-base font-semibold text-ink"
        >
          <span className="max-w-[45vw] truncate">{name}</span>
          <Icon name="up" className="size-5" />
        </button>
        <Menu label={t("libraries")} title={t("libraries")} open={open} onClose={() => setOpen(false)} trigger={trigger}>
          {libraries.length === 0 && <p className="px-3 py-2 text-muted">{t("noLibraries")}</p>}
          {libraries.map((library) => (
            <Link
              key={library.id}
              to={`/libraries/${library.id}`}
              aria-current={current(library.id)}
              className={menuItemClass}
            >
              <Icon name={kindIcon(library.kind)} className="size-5" />
              {library.name}
            </Link>
          ))}
          {live && (
            <Link to="/live" aria-current={pathname.startsWith("/live") ? "page" : undefined} className={menuItemClass}>
              <Icon name="antenna" className="size-5" />
              {t("liveTv")}
            </Link>
          )}
        </Menu>
      </div>
    </nav>
  );
}
