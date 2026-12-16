import { across, forward as toward, type Handler } from "./direction";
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

const parted = "input:is([type=date], [type=time], [type=datetime-local], [type=month], [type=week])";

// Keyboard input uses native editing. Synthetic controller events need
// an explicit caret move or selection collapse, including at either edge.
export function fieldOwns(el: Element, key: string, pad: boolean) {
  if (!(el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement)) return false;
  if (el.matches("input:is([type=radio],[type=checkbox],[type=range],[type=button],[type=submit])")) return false;
  if (!pad && el instanceof HTMLTextAreaElement) return true;
  if (!across(key)) return false;
  const start = el.selectionStart,
    end = el.selectionEnd;
  // A date or a time has parts and no caret: a remote's Right moves through
  // them and Left leaves, as before. A number has none and gives up both.
  if (start === null || end === null) return !pad && key === "ArrowRight" && el.matches(parted) && !!el.value;
  const forward = toward(el, key);
  const caret = forward ? end : start;
  const next = start !== end ? caret : caret + (forward ? 1 : -1);
  if (next < 0 || next > el.value.length) return false;
  if (pad) el.setSelectionRange(next, next);
  return true;
}
