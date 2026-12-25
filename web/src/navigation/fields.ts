import { across, forward as toward, type Handler } from "./direction";
import { stepParts } from "./dateParts";
import { shown } from "../ui/focusable";
// Keep the result only while its search page is mounted and the filter is unchanged.
const lastResult = new WeakMap<Element, { query: string; link: HTMLElement }>();
function searchResult() {
  const head = document.querySelector("main .search");
  const saved = head && lastResult.get(head);
  if (saved && saved.query === location.search && saved.link.isConnected && shown(saved.link)) return saved.link;
  return document.querySelector<HTMLElement>("main .search-kind a[href]");
}

export function rememberResult(previous: Element | null) {
  if (previous instanceof HTMLElement && previous.matches("main .search-kind a[href]")) {
    const head = document.querySelector("main .search");
    if (head) lastResult.set(head, { query: location.search, link: previous });
  }
}
export const search: Handler = ({ from, key }) => {
  if (key !== "ArrowDown" || !from.matches('[role="search"] input')) return;
  const result = searchResult();
  if (result && shown(result)) return result;
};

// Only an arrow that actually moved focus into a field can hand it back.
// Typing can change the search route while the same input stays focused.
let arrowField: HTMLInputElement | null = null;
export function rememberField(previous: Element | null) {
  const field = document.activeElement;
  if (!(field instanceof HTMLInputElement) || field === previous || field.selectionStart === null) return;
  arrowField = field;
  field.addEventListener(
    "blur",
    () => {
      arrowField = null;
    },
    { once: true },
  );
}

export function fieldExit(here: Element | null) {
  return (
    here instanceof HTMLInputElement &&
    here === arrowField &&
    here.selectionStart !== null &&
    here.selectionStart === here.selectionEnd &&
    !here.list &&
    !here.closest('[aria-expanded="true"], [role=combobox]')
  );
}

export function forgetField() {
  arrowField = null;
}

const parted = "input:is([type=date], [type=time], [type=datetime-local])";

// The date or time field whose arrows are for its parts, and what a controller's do to them.
let editing: { el: HTMLInputElement; step?: (key: string) => void } | null = null;

function stopEditing() {
  if (!editing) return;
  delete editing.el.dataset.part;
  editing = null;
}

/** The browser changing its own part ends a controller's edit, whose mark is on another. */
const browsersPart = (e: Event) => {
  if (editing?.step && !(e instanceof KeyboardEvent && e.key === "Enter")) stopEditing();
};

/**
 * OK on a date or a time: the arrows are for its parts until OK again, or
 * focus leaves. Until then they leave it, as they leave any other control:
 * the browser never says which part has focus, so no arrow could tell that
 * it had reached the last. A controller's do the same, but step the parts
 * here. Whether `el` is such a field.
 */
export function editParts(el: Element | null, repeat: boolean, pad: boolean) {
  if (!(el instanceof HTMLInputElement) || !el.matches(parted) || (pad && el.readOnly)) return false;
  if (repeat) return true;
  const start = editing?.el !== el;
  stopEditing();
  if (!start) return true;
  editing = { el, step: pad ? stepParts(el) : undefined };
  el.addEventListener("blur", stopEditing);
  // A click is on a part of the browser's own, and so is what's typed: only
  // the arrows a controller's part takes don't get here.
  for (const type of ["pointerdown", "keydown"] as const) el.addEventListener(type, browsersPart);
  return true;
}

/**
 * A date or a time has parts and no caret: its arrows are for them once OK
 * has started editing. The browser steps them, until a controller has: the
 * browser's own part isn't the one marked then, so a remote's go here too.
 */
export function editingTakes(el: Element, key: string, pad: boolean) {
  if (el !== editing?.el) return;
  if (!pad && !editing.step) return "native";
  (editing.step ??= stepParts(editing.el))(key);
  return "handled";
}

/** Selecting text with Shift: the arrow is the field's, even where the selection can go no further. */
export const selecting = (el: Element | null, e: KeyboardEvent) =>
  e.shiftKey && (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement) && el.selectionStart !== null;

// The text box the browser couldn't move the caret further in.
let stuck: Element | null = null;

/**
 * An arrow the browser has in a text box of several lines: on the first or
 * the last line, which only the browser knows once they wrap, the caret
 * stays where it is, and the arrow leaves.
 */
export function leaveWhenStuck(el: Element | null, key: string, leave: () => void) {
  if (!(el instanceof HTMLTextAreaElement) || across(key)) return;
  const { selectionStart, selectionEnd } = el;
  // Once the browser has done what it does with the key.
  setTimeout(() => {
    if (document.activeElement !== el || el.selectionStart !== selectionStart || el.selectionEnd !== selectionEnd)
      return;
    stuck = el;
    leave();
    stuck = null;
  });
}

// Keyboard input uses native editing. Synthetic controller events need
// an explicit caret move or selection collapse, including at either edge.
export function fieldOwns(el: Element, key: string, pad: boolean) {
  if (!(el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement)) return false;
  if (el.matches("input:is([type=radio],[type=checkbox],[type=range],[type=button],[type=submit])")) return false;
  if (!pad && el instanceof HTMLTextAreaElement && !across(key))
    return (
      el !== stuck &&
      !(el.selectionStart === el.selectionEnd && el.selectionEnd === (key === "ArrowUp" ? 0 : el.value.length))
    );
  if (!across(key)) return false;
  const start = el.selectionStart,
    end = el.selectionEnd;
  if (start === null || end === null) return false;
  const forward = toward(el, key);
  const caret = forward ? end : start;
  const next = start !== end ? caret : caret + (forward ? 1 : -1);
  if (next < 0 || next > el.value.length) return false;
  if (pad) el.setSelectionRange(next, next);
  return true;
}
