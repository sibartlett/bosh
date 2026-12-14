// A controller cannot operate the browser's native popup. Show the same
// choices in a modal and commit only on OK, so Back leaves the field alone.
import { closeModal, showModal } from "../ui/modal";

export function openTvSelect(select: HTMLSelectElement) {
  const choices = Array.from(select.options).filter(
    (option) => !option.matches(":disabled, [hidden], optgroup[hidden] *, optgroup:disabled *"),
  );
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
      if (option.selected || !select.contains(option) || option.matches(":disabled")) return;
      select.selectedIndex = option.index;
      select.dispatchEvent(new Event("input", { bubbles: true }));
      select.dispatchEvent(new Event("change", { bubbles: true }));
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
