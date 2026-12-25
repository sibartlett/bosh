// Backing out of a dialog that edits (DESIGN.md#saving-in-a-dialog):
// Cancel, Escape, the close button, Back (a TV remote's, and the browser's:
// shell/dialogHistory.ts) and a click outside close it at once when nothing
// changed, and otherwise ask "Discard changes?" first, in a small dialog
// over it with Keep editing focused. A link in it asks the same way, then
// goes where it goes. While it saves it can't be closed. Closing the tab
// asks as the browser does. One piece, for the shared Dialog and for the dialogs drawn apart
// from it (a recording rule's).
import { createContext, use, useEffect, useId, useRef, useState, type RefObject } from "react";
import { useTranslation } from "react-i18next";
import { noteIfMovedOn, profileNow } from "../askedAs";
import { closeModal, isOwn, lastOpened, showModal } from "./modal";

/** A link being clicked again, once leaving by it has been asked about. */
let passing: HTMLAnchorElement | null = null;

/** The link that an ordinary click in `event` leaves this page by, if any; one that opens elsewhere doesn't leave it. */
export function linkLeaving(event: MouseEvent): HTMLAnchorElement | null {
  if (event.defaultPrevented || event.button !== 0) return null;
  if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return null;
  const link = (event.target as Element | null)?.closest?.("a[href]");
  if (!(link instanceof HTMLAnchorElement) || link === passing) return null;
  if (link.hasAttribute("download") || (link.target && link.target !== "_self")) return null;
  return new URL(link.href, location.href).origin === location.origin ? link : null;
}

/** Clicks `link` again, and goes as it would have. */
export function followLink(link: HTMLAnchorElement) {
  passing = link;
  try {
    link.click();
  } finally {
    passing = null;
  }
}

export type BackOutOptions = {
  /** Something has changed since it opened. */
  dirty: boolean;
  /** Saving: it can't be closed. */
  saving?: boolean;
  /** Closes it, writing nothing. */
  onClose: () => void;
};

/**
 * Changes not saved (`unsaved`) go with the page when another tab switches
 * profile, which can't ask first: said after. Not of those being saved as
 * it was switched, though what saves them hears no more.
 */
export function useDroppedOnSwitch(unsaved: boolean) {
  /** Whose they are, from when they were first unsaved. */
  const whose = useRef<string | null>(null);
  if (!unsaved) whose.current = null;
  else whose.current ??= profileNow();
  useEffect(() => () => noteIfMovedOn(whose.current), []);
}

/** The dialogs open with changes not saved, or being saved. */
const unsaved = new Set<RefObject<HTMLDialogElement | null>>();

/** Set where what's drawn over a player stays as that goes (player/over.tsx), while `useOutlives` says so. */
export const Outlives = createContext<RefObject<boolean> | null>(null);

/** Drawn over a player, this stays while `holds`, whatever plays next. Whether it's drawn there. */
export function useOutlives(holds: boolean): boolean {
  const outlives = use(Outlives);
  useEffect(() => {
    if (!holds || !outlives) return;
    outlives.current = true;
    return () => void (outlives.current = false);
  }, [holds, outlives]);
  return !!outlives;
}

/**
 * Whether a dialog open over the page has changes not saved, or being
 * saved, that would go with the page: whoever isn't there to be asked
 * leaves the page as it is (player/unpressed.ts).
 */
export const dialogUnsaved = () => unsaved.size > 0;

/**
 * The back-out rules for `dialog` while it's `open`: what Cancel and the
 * close button call (`backOut`), the handlers its `<dialog>` takes, and
 * the question, drawn while it's asked.
 */
export function useBackOut(dialog: RefObject<HTMLDialogElement | null>, open: boolean, options: BackOutOptions) {
  const [asking, setAsking] = useState(false);
  // The link that asked, for Discard to follow.
  const leavingBy = useRef<HTMLAnchorElement | null>(null);
  // The latest options, for the listeners added once.
  const now = useRef(options);
  now.current = options;
  useDroppedOnSwitch(open && options.dirty && !options.saving);
  const holds = open && (options.dirty || !!options.saving);
  const overPlayer = useOutlives(holds);
  useEffect(() => {
    if (!holds || overPlayer) return;
    unsaved.add(dialog);
    return () => void unsaved.delete(dialog);
  }, [holds, dialog, overPlayer]);
  const askingNow = useRef(asking);
  askingNow.current = asking;

  const backOut = () => {
    const { dirty, saving, onClose } = now.current;
    if (saving || askingNow.current) return;
    leavingBy.current = null;
    if (!dirty) {
      onClose();
      return;
    }
    setAsking(true);
  };

  // Escape, caught on keydown before the browser's cancel: a second
  // Escape's cancel can't be prevented in Chrome, so it would close the
  // dialog without asking. A held Escape, or one that ends composing
  // text, is ignored.
  useEffect(() => {
    if (!open) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented) return;
      const element = dialog.current;
      if (!element || lastOpened("dialog[open]") !== element) return;
      const { dirty, saving } = now.current;
      const composing = event.isComposing || event.keyCode === 229;
      if (composing || saving || (dirty && event.repeat)) {
        event.preventDefault();
        return;
      }
      if (!dirty) return;
      event.preventDefault();
      backOut();
    };
    document.addEventListener("keydown", onKey, true);
    return () => document.removeEventListener("keydown", onKey, true);
  }, [open]);

  // A link in it, stopped before the router's own handler or the link's
  // hears the click. While it saves, a link can't take it away either.
  useEffect(() => {
    const element = dialog.current;
    if (!open || !element) return;
    const onClick = (event: MouseEvent) => {
      const { dirty, saving } = now.current;
      if (!dirty && !saving) return;
      const link = linkLeaving(event);
      if (!link) return;
      event.preventDefault();
      event.stopPropagation();
      backOut();
      leavingBy.current = link;
    };
    element.addEventListener("click", onClick, true);
    return () => element.removeEventListener("click", onClick, true);
  }, [open]);

  // Closing or reloading the tab asks as the browser does.
  useEffect(() => {
    if (!open || !options.dirty) return;
    const onLeave = (event: BeforeUnloadEvent) => {
      event.preventDefault();
      // Older TV browsers ask only with this set.
      event.returnValue = "";
    };
    addEventListener("beforeunload", onLeave);
    return () => removeEventListener("beforeunload", onLeave);
  }, [open, options.dirty]);

  // Closed, the question goes with it.
  useEffect(() => {
    if (!open) setAsking(false);
  }, [open]);

  // A click outside: pressed and let go outside, so a drag that starts in
  // a field and ends outside doesn't count.
  const downOutside = useRef(false);
  const outside = (event: { clientX: number; clientY: number }) => {
    const r = dialog.current?.getBoundingClientRect();
    if (!r) return false;
    return event.clientX < r.left || event.clientX > r.right || event.clientY < r.top || event.clientY > r.bottom;
  };
  const handlers = {
    // Escape the keydown didn't take, and Back (navigation/menus.ts sends cancel).
    onCancel: (event: React.SyntheticEvent) => {
      if (!isOwn(event)) return;
      event.preventDefault();
      backOut();
    },
    onPointerDown: (event: React.PointerEvent<HTMLDialogElement>) => {
      downOutside.current = event.target === dialog.current && outside(event);
    },
    onClick: (event: React.MouseEvent<HTMLDialogElement>) => {
      const wasOutside = downOutside.current;
      downOutside.current = false;
      if (event.target !== dialog.current || !wasOutside || !outside(event)) return;
      backOut();
    },
  };

  // Focus goes back where it was as the question closes (modal.ts).
  const keep = () => setAsking(false);
  const discard = () => {
    setAsking(false);
    if (leavingBy.current) followLink(leavingBy.current);
    now.current.onClose();
  };
  return { backOut, asking, keep, discard, handlers };
}

/**
 * Whether the controls in `dialog` have changed since it opened, for a
 * form that keeps its values in its controls. A control's value is
 * taken when it first shows, and taken again until it's used (a value
 * filled in once something loads isn't a change); radios count by their
 * group.
 */
export function useFormChanged(dialog: RefObject<HTMLDialogElement | null>, open: boolean): boolean {
  const [dirty, setDirty] = useState(false);
  useEffect(() => {
    const element = dialog.current;
    setDirty(false);
    if (!open || !element) return;
    const first = new Map<string | Element, string>();
    const used = new Set<string | Element>();
    const keyOf = (c: HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement) =>
      c instanceof HTMLInputElement && c.type === "radio" && c.name ? `radio:${c.name}` : c;
    const valueOf = (c: HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement): string => {
      if (c instanceof HTMLInputElement) {
        if (c.type === "radio") {
          const group = element.querySelectorAll<HTMLInputElement>(`input[type=radio]`);
          return [...group].find((r) => r.name === c.name && r.checked)?.value ?? "";
        }
        if (c.type === "checkbox") return String(c.checked);
        if (c.type === "file") return String(c.files?.length ?? 0);
      }
      if (c instanceof HTMLSelectElement && c.multiple) return [...c.selectedOptions].map((o) => o.value).join("\n");
      return c.value;
    };
    const controls = () => [...element.querySelectorAll<HTMLInputElement>("input, select, textarea")];
    // Values not yet used are taken again: a value set as the form loads.
    const take = () => {
      for (const c of controls()) {
        const key = keyOf(c);
        if (!used.has(key)) first.set(key, valueOf(c));
      }
    };
    const measure = () => {
      take();
      setDirty(controls().some((c) => used.has(keyOf(c)) && first.get(keyOf(c)) !== valueOf(c)));
    };
    take();
    // Once the page's own effects have set what they set on opening.
    const settled = requestAnimationFrame(take);
    // Before a control is used, its value is taken once more.
    const onFocus = (event: FocusEvent) => {
      const c = event.target;
      if (
        (c instanceof HTMLInputElement || c instanceof HTMLSelectElement || c instanceof HTMLTextAreaElement) &&
        !used.has(keyOf(c))
      )
        first.set(keyOf(c), valueOf(c));
    };
    let frame = 0;
    const onInput = (event: Event) => {
      const c = event.target;
      if (c instanceof HTMLInputElement || c instanceof HTMLSelectElement || c instanceof HTMLTextAreaElement) {
        const key = keyOf(c);
        // Not seen before (it showed and changed in one go): its value
        // now is all there is to go by, so it counts once it changes again.
        if (!first.has(key)) first.set(key, valueOf(c));
        used.add(key);
      }
      // At once, and again once the page has drawn what was typed (a
      // field that drops letters, say).
      measure();
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(measure);
    };
    element.addEventListener("focusin", onFocus);
    element.addEventListener("input", onInput, true);
    element.addEventListener("change", onInput, true);
    return () => {
      cancelAnimationFrame(frame);
      cancelAnimationFrame(settled);
      element.removeEventListener("focusin", onFocus);
      element.removeEventListener("input", onInput, true);
      element.removeEventListener("change", onInput, true);
    };
  }, [open]);
  return dirty;
}

/** The question: Discard changes?, over the dialog. */
export function DiscardQuestion(props: { open: boolean; body?: string; onKeep: () => void; onDiscard: () => void }) {
  const { t } = useTranslation("ui");
  // Its own: an editor over an editor draws two.
  const id = useId();
  const element = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const ask = element.current;
    if (!ask) return;
    if (props.open && !ask.open) {
      showModal(ask);
      // Keep editing has focus.
      ask.querySelector<HTMLElement>("[data-keep]")?.focus();
    } else if (!props.open && ask.open) closeModal(ask);
  }, [props.open]);
  return (
    <dialog
      ref={element}
      aria-labelledby={`${id}-title`}
      aria-describedby={`${id}-body`}
      // Escape and Back on the question return to the dialog.
      onCancel={(event) => {
        event.preventDefault();
        props.onKeep();
      }}
      onClose={(event) => {
        if (props.open && !event.currentTarget.open) props.onKeep();
      }}
      className="m-auto w-[min(27.5rem,calc(100vw-24px))] rounded-lg border border-line bg-raised p-6 text-ink shadow-lg backdrop:bg-night/50"
    >
      {props.open && (
        <div className="flex flex-col gap-4">
          <h2 id={`${id}-title`} className="font-display text-heading">
            {t("discard.title")}
          </h2>
          <p id={`${id}-body`} className="text-base text-ink-soft">
            {props.body ?? t("discard.body")}
          </p>
          <div className="flex flex-wrap justify-end gap-3">
            <button
              type="button"
              data-keep
              onClick={props.onKeep}
              className="inline-flex min-h-11 cursor-pointer items-center justify-center rounded-md px-2 text-sm font-semibold text-ink-soft transition-colors duration-150 hover:text-ink"
            >
              {t("discard.keep")}
            </button>
            <button
              type="button"
              onClick={props.onDiscard}
              className="inline-flex min-h-11 cursor-pointer items-center justify-center rounded-md border border-danger px-4 text-sm font-semibold text-danger transition-colors duration-150 hover:bg-danger-soft"
            >
              {t("discard.discard")}
            </button>
          </div>
        </div>
      )}
    </dialog>
  );
}

let saying: ReturnType<typeof setTimeout> | undefined;

/** The region gone, and nothing still to say: for tests. */
export function forgetAnnounced() {
  clearTimeout(saying);
  document.getElementById("announce")?.remove();
}

/**
 * Says `words` politely, from a region outside every dialog: what a
 * dialog's Save did, heard once the dialog has closed. What's said while
 * one is open goes `within` it: the page behind isn't heard.
 */
export function announce(words: string, within: Element = document.body) {
  let region = document.getElementById("announce");
  if (!region) {
    region = document.createElement("p");
    region.id = "announce";
    region.className = "sr-only";
    region.setAttribute("role", "status");
    region.setAttribute("aria-live", "polite");
  }
  if (region.parentElement !== within) within.append(region);
  const to = region;
  // Emptied first, so the same words twice are said twice; set a moment
  // later, so a region just made is heard.
  to.textContent = "";
  clearTimeout(saying);
  saying = setTimeout(() => {
    to.textContent = words;
  }, 50);
}
