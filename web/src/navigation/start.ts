// Where a page starts with a remote, a controller or the desktop's arrows:
// what it marks, so no page is named here.
// - `data-page-start` on a control (a heading, where a page is read from its
//   top): the page starts there. A page can mark several: the first that can
//   take focus is it. A tab counts only while it's the current one.
// - `data-start-at="name"` on something shown for now (Home's first scan):
//   while it shows, the page starts on `data-page-start="name"` instead.
// - `data-start-row` on the row a start sits in, brought into sight with it.
const starts = "[data-page-start]:not(nav a:not([aria-current]))";

/** The control `main` marks as its start, of those `available`; none for its first control. */
export function markedStart(main: Element, available: (el: HTMLElement) => boolean): HTMLElement | undefined {
  const all = [...main.querySelectorAll<HTMLElement>(starts)];
  const at = all.length ? main.querySelector<HTMLElement>("[data-start-at]")?.dataset.startAt : undefined;
  return (at && all.find((el) => el.dataset.pageStart === at && available(el))) || all.find(available);
}

/** The row a page's start sits in, if it marks one. */
export const startRow = (el: Element) => el.closest("[data-start-row]");
