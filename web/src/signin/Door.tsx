// The doorway (DESIGN.md#the-shell, "Sign-in and setup";
// mockups/web/signin.html): the pages before the shell. The sidebar's
// place holds the logo, and setup's steps under it; the panel sits in the
// rest; Light or dark at the sidebar's foot on setup. On phones the sidebar
// becomes a band at the top. Sign-in lays its card over the whole window,
// on the server's art.
import { Children, createContext, useContext, useEffect, useId, useRef, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link, useLocation } from "react-router";
import { HeaderActions } from "../shell/headerActions";
import { useBeforeProfile } from "../shell/look";
import { applyTheme, themes, useTheme } from "../shell/theme";
import { BareButton, cx, Icon, Logo, offLook } from "../ui";
import "./door.css";

/** A `Door` with `art`: its panels are sign-in's card, over the night. */
const OnArt = createContext(false);

export function Door(props: {
  children: ReactNode;
  /** What goes under the logo: setup's steps. */
  side?: ReactNode;
  /** Light or dark at the sidebar's foot (setup; sign-in follows the system). */
  appearance?: boolean;
  /** Sign-in's card over the whole window, on the server's art when enabled. */
  art?: boolean;
  /** Setup's steps start level with the step list, so the title stays put. */
  steps?: boolean;
  /** The end of setup, under its light. */
  arrival?: boolean;
  /** Which screen it shows, where that changes without the address (the code, then the account). */
  screen?: string;
}) {
  const headerActions = useContext(HeaderActions);
  const onArt = props.art === true;
  const main = useMoveFocus(props.screen);
  // Before a profile is chosen, or as one signs in: Bosh's own look, its green logo.
  useBeforeProfile();
  // The sidebar and the panel start at row 1: Light or dark has a definite
  // cell (row 2) and is placed first, so without it they'd be pushed below.
  return (
    <div
      className={cx(
        "isolate min-h-window wide:grid wide:grid-cols-[clamp(170px,17vw,245px)_minmax(0,1fr)] wide:grid-rows-[1fr_auto]",
        onArt && "door-on-art",
      )}
    >
      {onArt && <div className="door-art" aria-hidden="true" />}
      <aside
        aria-label="Bosh"
        className={cx(
          "flex flex-col gap-6 wide:col-start-1 wide:row-span-2 wide:row-start-1 wide:px-4 wide:pt-8 wide:pb-4",
          "max-wide:flex-row max-wide:flex-wrap max-wide:items-center max-wide:justify-between max-wide:gap-x-4 max-wide:gap-y-2 max-wide:px-gutter max-wide:py-4",
          onArt ? "relative z-[1] bg-transparent" : "border-line bg-sunken max-wide:border-b wide:border-r",
        )}
      >
        <div className="wide:px-3">
          <Logo label="Bosh" className="h-auto w-[100px] wide:w-[150px]" />
        </div>
        {props.side}
        {headerActions}
      </aside>
      <main
        id="content"
        ref={main}
        tabIndex={-1}
        className={cx(
          "focus:outline-none wide:row-span-2 wide:row-start-1 wide:grid wide:px-[clamp(16px,7vw,112px)] wide:py-section",
          "max-wide:px-gutter max-wide:pt-8 max-wide:pb-10",
          onArt ? "wide:col-span-full" : "wide:col-start-2",
          props.steps ? "wide:content-start wide:pt-20" : "wide:content-center",
          props.arrival && "door-arrival",
          onArt && "max-wide:grid max-wide:min-h-[calc(100dvh-5rem)] max-wide:content-center",
        )}
      >
        <OnArt value={onArt}>{props.children}</OnArt>
      </main>
      {props.appearance && (
        <div className="door-foot z-[1] p-4 max-wide:border-t max-wide:border-line max-wide:px-gutter max-wide:pb-8 wide:col-start-1 wide:row-start-2">
          <Appearance />
        </div>
      )}
    </div>
  );
}

/** Whether a doorway screen was shown since the page loaded. */
let doorShown = false;

/** Forgets a doorway screen was shown, as a newly loaded page would: for tests. */
export function forgetDoorShown() {
  doorShown = false;
}

/**
 * As the screen changes, focus goes to the new screen's title, so it's
 * heard (DESIGN.md#focus-and-keyboard): a new address, a new screen at the
 * same one, or a doorway page opened from another (setup's end, after its
 * last step). The first screen since the page loaded keeps the browser's
 * focus, or the field a screen puts it in.
 */
function useMoveFocus(screen: string | undefined) {
  const main = useRef<HTMLElement>(null);
  const { pathname } = useLocation();
  const shown = useRef<string | null>(null);
  const at = `${pathname}#${screen ?? ""}`;
  useEffect(() => {
    const mounting = shown.current === null;
    // StrictMode runs the effect twice on mount.
    if (shown.current === at) return;
    shown.current = at;
    if (mounting && !doorShown) {
      doorShown = true;
      return;
    }
    window.scrollTo?.(0, 0);
    // A screen that put focus in itself (a field in error) keeps it there.
    const focused = document.activeElement;
    if (focused && focused !== main.current && main.current?.contains(focused)) return;
    const title = main.current?.querySelector<HTMLElement>("h1");
    (title ?? main.current)?.focus({ preventScroll: true });
  }, [at]);
  return main;
}

/** Light or dark: the system's, or light or dark pinned in this browser. */
function Appearance() {
  const theme = useTheme();
  const name = useId();
  const { t } = useTranslation(["signin", "common"]);
  return (
    <fieldset className="min-w-0 border-0 p-0 max-wide:max-w-[20rem] wide:max-w-none">
      <legend className="mx-3 mb-1.5 p-0 text-xs font-medium text-muted max-wide:mx-0">{t("lightOrDark")}</legend>
      <div className="door-theme flex gap-0.5 rounded-md bg-well p-1">
        {themes.map(([value, icon]) => (
          <label
            key={value}
            className={cx(
              "flex min-h-8 min-w-0 flex-1 basis-0 cursor-pointer items-center justify-center gap-1.5 rounded-sm px-1.5 py-1 text-xs font-medium",
              "has-[:focus-visible]:outline-3 has-[:focus-visible]:outline-offset-1 has-[:focus-visible]:outline-focus",
              theme === value
                ? "border border-line-control bg-raised text-primary-strong shadow-xs"
                : "text-ink-soft hover:text-ink",
            )}
          >
            <input
              type="radio"
              name={name}
              value={value}
              checked={theme === value}
              className="sr-only"
              onChange={() => {
                applyTheme(value);
              }}
            />
            <Icon name={icon} className="size-4" />
            {t(`common:themes.${value}`)}
          </label>
        ))}
      </div>
    </fieldset>
  );
}

/** A screen's panel: 28rem, or wider for wide forms; entering as it shows. Over art, sign-in's card. */
export function Panel(props: { children: ReactNode; width?: "narrow" | "wide" | "wider"; className?: string }) {
  const card = useContext(OnArt);
  const width = { narrow: "max-w-[28rem]", wide: "max-w-[34rem]", wider: "max-w-[38rem]" }[props.width ?? "narrow"];
  return (
    <div
      className={cx(
        "door-enter w-full",
        width,
        card && "justify-self-center rounded-lg bg-paper p-[clamp(24px,4vw,40px)] shadow-lg",
        props.className,
      )}
    >
      {props.children}
    </div>
  );
}

/** A screen's title, which focus moves to as the screen changes. */
export function Title({ children, className }: { children: ReactNode; className?: string }) {
  return (
    <h1
      tabIndex={-1}
      className={cx("font-display text-heading [overflow-wrap:anywhere] focus:outline-none", className)}
    >
      {children}
    </h1>
  );
}

/** The line under a title. */
export function Lede({ children, className }: { children: ReactNode; className?: string }) {
  return <p className={cx("mt-3 text-lg [text-wrap:pretty] text-ink-soft", className)}>{children}</p>;
}

/**
 * The ways in above a form (Tailscale's), and "or" between them and it;
 * nothing without any. With no form under them (password sign-in off),
 * no "or".
 */
export function Ways({ children, or = true }: { children: ReactNode; or?: boolean }) {
  const { t } = useTranslation("signin");
  if (Children.toArray(children).length === 0) return null;
  if (!or) return <div className="mt-5 grid gap-3">{children}</div>;
  return (
    <>
      <div className="mt-5 grid gap-3">{children}</div>
      <p className="mt-6 flex items-center gap-3 text-sm text-muted before:h-px before:flex-1 before:bg-line after:h-px after:flex-1 after:bg-line">
        {t("or")}
      </p>
    </>
  );
}

/** The way back under a panel: a link, or a button where it's back to this same address, off while it `waits`. */
export function BackTo({
  to,
  onClick,
  waits,
  children,
}: {
  to?: string;
  onClick?: () => void;
  waits?: boolean;
  children: ReactNode;
}) {
  const look =
    "tap-room mt-8 inline-flex cursor-pointer items-center gap-1.5 text-base font-medium text-primary-strong no-underline hover:underline";
  const inner = (
    <>
      <Icon name="left" className="size-5" />
      {children}
    </>
  );
  return to ? (
    <Link to={to} className={look}>
      {inner}
    </Link>
  ) : (
    <BareButton className={cx(look, offLook)} disabled={waits} onClick={onClick}>
      {inner}
    </BareButton>
  );
}
