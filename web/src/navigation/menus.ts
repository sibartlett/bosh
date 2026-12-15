// A controller cannot operate the browser's native popup. Show the same
// choices in a modal and commit only on OK, so Back leaves the field alone.
import { closeModal, showModal } from "../ui/modal";
const unavailable = ":disabled, [hidden], optgroup[hidden] *, optgroup:disabled *";

export function activeMenu() {
  return [...document.querySelectorAll("dialog[open], [role=dialog]")].pop();
}

export function dismissMenu(escape: () => void) {
  const open = activeMenu();
  if (!open) return false;
  if (open instanceof HTMLDialogElement) {
    if (open.dispatchEvent(new Event("cancel", { cancelable: true }))) closeModal(open);
  } else escape();
  return true;
}

export function selectKey(here: Element | null, e: KeyboardEvent) {
  if (here instanceof HTMLSelectElement && !here.multiple && here.size <= 1) {
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      e.stopImmediatePropagation();
      if (!e.repeat) openTvSelect(here);
      return true;
    }
    // At an edge, do not let a direction change the closed field by default.
    if (e.key.startsWith("Arrow")) e.preventDefault();
  }
  const menu = here?.closest(".tv-select");
  if (!menu || !e.key.startsWith("Arrow")) return false;
  e.preventDefault();
  e.stopImmediatePropagation();
  if (e.key === "ArrowUp" || e.key === "ArrowDown") {
    const options = [...menu.querySelectorAll("button")];
    const at = options.findIndex((button) => button === here);
    options[at + (e.key === "ArrowDown" ? 1 : -1)]?.focus();
  }
  return true;
}

export function adjustSelect(el: HTMLSelectElement, step: number) {
  let i = el.selectedIndex + step;
  while (el.options[i]?.matches(unavailable)) i += step;
  if (!el.options[i]) return false;
  el.selectedIndex = i;
  commit(el);
  return true;
}

/** React hears a value set from code only through both events. */
export function commit(el: Element) {
  el.dispatchEvent(new Event("input", { bubbles: true }));
  el.dispatchEvent(new Event("change", { bubbles: true }));
}

function openTvSelect(select: HTMLSelectElement) {
  const choices = Array.from(select.options).filter((option) => !option.matches(unavailable));
  if (!choices.length) return;
  const dialog = document.createElement("dialog");
  dialog.className = "tv-select";
  const label = select.labels?.[0]?.cloneNode(true) as HTMLElement | undefined;
  label?.querySelector("select")?.remove();
  const title = select.getAttribute("aria-label") || label?.textContent?.trim();
  if (title) {
    const heading = document.createElement("h2");
    heading.textContent = title;
    dialog.append(heading);
    dialog.setAttribute("aria-label", title);
  }
  const close = () => {
    closeModal(dialog);
    dialog.remove();
    select.focus({ preventScroll: true });
  };
  const buttons = choices.map((option) => {
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = option.label;
    if (option.selected) button.setAttribute("aria-current", "true");
    button.onclick = () => {
      close();
      if (option.selected || !select.isConnected || !select.contains(option) || option.matches(unavailable)) return;
      select.selectedIndex = option.index;
      commit(select);
    };
    dialog.append(button);
    return button;
  });
  dialog.oncancel = (event) => {
    event.preventDefault();
    close();
  };
  dialog.onclick = (event) => {
    if (event.target === dialog) close();
  };
  document.body.append(dialog);
  showModal(dialog);
  (buttons.find((button) => button.hasAttribute("aria-current")) ?? buttons[0])?.focus();
}
