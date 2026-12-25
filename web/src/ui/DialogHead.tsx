// A dialog's title, with its close button if it has one there. On a TV it
// stays in view while the rest scrolls under it (DESIGN.md#menus-and-dialogs;
// shell/tv.css). Elsewhere it scrolls away with the rest.
import type { ReactNode } from "react";
import { cx } from "./cx";

/** The `ref` of what stays: its dialog is told how tall it is, so what takes focus stops clear of it. */
export function keepHead(head: HTMLElement | null) {
  const dialog = head?.closest("dialog");
  if (!head || !dialog || typeof ResizeObserver === "undefined") return;
  dialog.dataset.keptHead = "";
  // A long name takes several lines, and a step of a dialog can change its title.
  const sized = new ResizeObserver(() => dialog.style.setProperty("--dialog-head", `${head.offsetHeight}px`));
  sized.observe(head, { box: "border-box" });
  return () => sized.disconnect();
}

/** Where the padding round it isn't `Dialog`'s, its style says what it is (`--dialog-pad-top` and the rest, tv.css). */
export function DialogHead(props: { className?: string; children: ReactNode }) {
  return (
    <div ref={keepHead} className={cx("dialog-head", props.className)}>
      {props.children}
    </div>
  );
}
