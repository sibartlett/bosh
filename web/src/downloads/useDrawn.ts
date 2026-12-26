// Whether a control's fewer words are the ones drawn, so that its name can
// start with them: it can be asked for by what's read on it (WCAG 2.5.3).
import { useLayoutEffect, useState, type RefObject } from "react";

/**
 * Whether CSS draws what `ref` holds: read again as the button it's in
 * changes width, as the words do (a new text size), and as its `text` does.
 */
export function useDrawn(ref: RefObject<HTMLElement | null>, text: string | undefined): boolean {
  const [drawn, setDrawn] = useState(false);
  useLayoutEffect(() => {
    const element = ref.current;
    const button = element?.closest("button");
    const read = () => setDrawn(!!element && element.offsetWidth > 0);
    read();
    if (!button || typeof ResizeObserver === "undefined") return;
    const watch = new ResizeObserver(read);
    watch.observe(button);
    watch.observe(element!.parentElement!);
    return () => watch.disconnect();
  }, [ref, text]);
  return drawn;
}
