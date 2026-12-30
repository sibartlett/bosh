// Menus (DESIGN.md#menus-and-dialogs): popovers by their trigger on
// `raised`, sheets from the bottom on phones, headed with their name and
// Done there, since they cover their own button. Escape closes the
// innermost one and gives focus back to its trigger; a press outside
// closes it without doing anything else.
import { createContext, useContext, useEffect, useRef, type ReactNode, type RefObject } from "react";
import { useTranslation } from "react-i18next";
import { cx } from "./cx";
import { drawnScale, remote, topOfPage } from "./focusable";
import { giveBack, lastOpened, markOpened } from "./modal";

/**
 * The click the press under way makes does nothing, wherever it lands, not
 * even for what hears clicks at the document first (a page asking before
 * it's left). It's waited for until shortly after the press ends (a touch's
 * click comes a little later than a mouse's), until a touch turns into a
 * scroll, or for `longest` milliseconds.
 */
export function swallowClick(longest?: number) {
  const swallow = (click: MouseEvent) => {
    click.preventDefault();
    click.stopPropagation();
    stop();
  };
  window.addEventListener("click", swallow, { capture: true, once: true });
  const stop = () => {
    clearTimeout(longestOver);
    clearTimeout(clickOver);
    window.removeEventListener("click", swallow, { capture: true });
    document.removeEventListener("pointerup", ended);
    document.removeEventListener("pointercancel", stop);
  };
  let clickOver: ReturnType<typeof setTimeout> | undefined;
  const ended = (up: PointerEvent) => {
    clickOver = setTimeout(stop, up.pointerType === "mouse" ? 0 : 400);
  };
  document.addEventListener("pointerup", ended, { once: true });
  document.addEventListener("pointercancel", stop, { once: true });
  const longestOver = longest === undefined ? undefined : setTimeout(stop, longest);
}

/** Calls `close` on Escape or a press outside `inside`'s elements, while `open`. */
export function useDismiss(open: boolean, inside: RefObject<HTMLElement | null>[], close: (escape: boolean) => void) {
  const latest = useRef(close);
  latest.current = close;
  const refs = useRef(inside);
  refs.current = inside;
  useEffect(() => {
    if (!open) return;
    // The last opened over the page: a dialog over the menu (a question
    // something in it asked) has the key and the press to itself.
    const last = () => lastOpened("dialog[open], [data-menu]");
    const key = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented || last() !== refs.current[0]?.current) return;
      event.preventDefault();
      // Held too long, it's still one press: a step back, not the menu closed after it.
      if (!event.repeat) latest.current(true);
    };
    const press = (event: PointerEvent) => {
      const target = event.target as Node | null;
      if (last() instanceof HTMLDialogElement) return;
      if (target && refs.current.some((ref) => ref.current?.contains(target))) return;
      latest.current(false);
      // The press only closes the menu.
      swallowClick(1000);
    };
    document.addEventListener("keydown", key);
    document.addEventListener("pointerdown", press);
    return () => {
      document.removeEventListener("keydown", key);
      document.removeEventListener("pointerdown", press);
    };
  }, [open]);
}

/** Whether an element is drawn (not inside something hidden, such as phones' Done on a wide screen). */
function drawn(element: HTMLElement): boolean {
  return typeof element.checkVisibility === "function" ? element.checkVisibility() : true;
}

/** Where focus starts in a menu: what asks for it, the chosen choice, else the first thing to press. */
const starts = [
  "[data-autofocus]",
  "input:checked",
  "[aria-checked=true]",
  "[aria-current]:not([aria-current=false])",
  "a[href], button:not(:disabled), input:not(:disabled), select, textarea",
];

/**
 * With a remote or a controller: brings a menu into sight whole, below the
 * top bar and any bar held under it, which shell/tv.css sizes it to fit.
 */
export function showMenu(menu: HTMLElement) {
  const scale = drawnScale(menu);
  // A bar's own menu reckons from that bar alone.
  const own = menu.closest("[data-tv=bar]");
  const bottom = own ? Math.max(0, own.getBoundingClientRect().bottom) : topOfPage();
  const room = `${Math.round(bottom / scale)}px`;
  if (menu.style.getPropertyValue("--bars") !== room) menu.style.setProperty("--bars", room);
  // One that hangs past the end of a short page: the page is that long while it's
  // open, so there's page under the menu and the sidebar beside it to their ends.
  const shell = menu.closest<HTMLElement>(".shell");
  const clear = parseFloat(getComputedStyle(menu).scrollMarginBottom) || 0;
  const past = shell ? menu.getBoundingClientRect().bottom + clear * scale - shell.getBoundingClientRect().bottom : 0;
  if (shell && past > 0) shell.style.minHeight = `${Math.ceil(shell.offsetHeight + past / scale)}px`;
  menu.scrollIntoView?.({ block: "nearest", inline: "nearest" });
}

/** The open menu's step back, where something in it is a step in. */
const StepBack = createContext<RefObject<(() => void) | null> | null>(null);

/**
 * While `back` is given, Escape (a TV's Back too) goes back a step in the
 * menu this is drawn in, wherever focus is, rather than closing the menu.
 */
export function useStepBack(back: (() => void) | null) {
  const step = useContext(StepBack);
  useEffect(() => {
    if (!step) return;
    step.current = back;
    return () => {
      step.current = null;
    };
  });
}

export function Menu(props: {
  label: string;
  labelledBy?: string;
  open: boolean;
  onClose: () => void;
  trigger: RefObject<HTMLElement | null>;
  /** Where it sits by its trigger, which is inside a `relative` box. */
  className?: string;
  /** A sheet's heading, with Done, on phones. */
  title?: string;
  children: ReactNode;
}) {
  const { t } = useTranslation("ui");
  const panel = useRef<HTMLDivElement>(null);
  const step = useRef<(() => void) | null>(null);
  useDismiss(props.open, [panel, props.trigger], (escape) => {
    if (escape && step.current) return step.current();
    if (escape) giveBack([props.trigger.current]);
    props.onClose();
  });
  useEffect(() => {
    const menu = panel.current;
    if (!props.open || !menu) return;
    markOpened(menu);
    // With a remote or a controller, the menu comes into sight whole, below
    // the top bar, and focus then moves within it (shell/tv.ts).
    const moves = remote();
    for (const selector of starts) {
      const found = [...menu.querySelectorAll<HTMLElement>(selector)].find(drawn);
      found?.focus({ preventScroll: moves });
      if (found && document.activeElement === found) break;
    }
    // The page's own length back, however the menu came to be shown whole (shell/tv.ts too).
    const shell = menu.closest<HTMLElement>(".shell");
    const shorten = () => void shell?.style.removeProperty("min-height");
    if (!moves) return shorten;
    // The menu whole, then the focused choice within the menu's own scroll.
    const show = () => {
      showMenu(menu);
      const focused = document.activeElement;
      if (focused instanceof HTMLElement && menu.contains(focused))
        focused.scrollIntoView?.({ block: "nearest", inline: "nearest" });
    };
    show();
    // A menu that grows while open (another level, another view) is shown whole
    // again. So is one a bar comes down over (the server out of reach).
    let sized = false;
    const resized = () => {
      if (sized) show();
      sized = true;
    };
    const grown = typeof ResizeObserver === "undefined" ? undefined : new ResizeObserver(resized);
    for (const el of [menu, ...document.querySelectorAll("[data-tv=bar]")]) grown?.observe(el);
    return () => {
      grown?.disconnect();
      shorten();
    };
  }, [props.open]);
  if (!props.open) return null;
  return (
    <div
      ref={panel}
      data-tv="panel"
      data-menu
      role="dialog"
      aria-label={props.label}
      aria-labelledby={props.labelledBy}
      className={cx(
        "z-30 flex flex-col gap-1 border border-line bg-raised p-2 text-ink shadow-lg",
        // A popover by its trigger, kept inside the window…
        "wide:absolute wide:max-h-[calc(100dvh-80px)] wide:min-w-56 wide:overflow-y-auto wide:rounded-lg",
        // …and a sheet from the bottom on phones, over a dimmed page.
        "max-wide:fixed max-wide:inset-x-0 max-wide:bottom-0 max-wide:z-40 max-wide:max-h-[85dvh] max-wide:overflow-y-auto max-wide:rounded-t-lg max-wide:pb-[max(8px,env(safe-area-inset-bottom))] max-wide:shadow-[0_0_0_100vmax_color-mix(in_srgb,var(--color-night)_45%,transparent)]",
        props.className,
      )}
    >
      {props.title && (
        <div className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-3 border-b border-line px-2 pb-1 wide:hidden">
          <h2 className="min-w-0 text-base leading-tight font-semibold wrap-anywhere">{props.title}</h2>
          <button
            type="button"
            className="menu-done min-h-11 min-w-11 cursor-pointer rounded-md px-2 text-sm font-semibold text-primary-strong"
            onClick={() => {
              giveBack([props.trigger.current]);
              props.onClose();
            }}
          >
            {t("menu.done")}
          </button>
        </div>
      )}
      <StepBack value={step}>{props.children}</StepBack>
    </div>
  );
}

/**
 * A button that opens a menu by it (More, ⋯, Rate), and the menu: both go
 * in the caller's `relative` box, with whatever else sits there (the
 * dialogs the menu opens). The button closes its open menu, keeping focus.
 */
export function MenuButton(props: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** The button, for focus to come back to once a dialog its menu opened has closed. */
  trigger?: RefObject<HTMLButtonElement | null>;
  /** What the button shows. */
  button: ReactNode;
  buttonClassName?: string;
  /** The button's name, when it shows only an icon or a value. */
  buttonLabel?: string;
  buttonTitle?: string;
  /** The menu's name. */
  label: string;
  /** Its sheet's heading, with Done, on phones. */
  title?: string;
  /** Where the menu sits by the button, and its look. */
  menuClassName?: string;
  children: ReactNode;
}) {
  const own = useRef<HTMLButtonElement>(null);
  const trigger = props.trigger ?? own;
  return (
    <>
      <button
        ref={trigger}
        type="button"
        className={props.buttonClassName}
        aria-label={props.buttonLabel}
        title={props.buttonTitle}
        aria-expanded={props.open}
        aria-haspopup="dialog"
        onClick={() => {
          if (!props.open) return props.onOpenChange(true);
          giveBack([trigger.current]);
          props.onOpenChange(false);
        }}
      >
        {props.button}
      </button>
      <Menu
        label={props.label}
        title={props.title}
        open={props.open}
        onClose={() => props.onOpenChange(false)}
        trigger={trigger}
        className={props.menuClassName}
      >
        {props.children}
      </Menu>
    </>
  );
}

/** A row in a menu: a link or a button, `tint` where you are. */
export const menuItemClass =
  "flex min-h-11 w-full cursor-pointer items-center gap-3 rounded-sm px-3 text-left text-base text-ink no-underline hover:bg-well [&[aria-current]]:bg-tint [&[aria-current]]:text-primary-strong";
