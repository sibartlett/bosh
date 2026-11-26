// The keyboard shortcuts, listed with `?` (DESIGN.md#focus-and-keyboard): a
// dialog over the player that keeps the focus on its Close, and gives it
// back to where it was when it closes.
import { Fragment, useEffect, useRef } from "react";
import { PIcon } from "./icons";
import { KEYS } from "./keys";

export function Help({ onClose }: { onClose: () => void }) {
  const close = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    const before = document.activeElement as HTMLElement | null;
    close.current?.focus();
    return () => before?.focus?.({ preventScroll: true });
  }, []);
  return (
    <div className="p-help" role="dialog" aria-modal="true" aria-labelledby="p-help-title">
      <div className="p-help-card">
        <div className="p-view-head">
          <h3 id="p-help-title">Keyboard shortcuts</h3>
          <button
            ref={close}
            type="button"
            className="p-button"
            aria-label="Close keyboard shortcuts"
            onClick={onClose}
            onKeyDown={(event) => {
              // The only thing to focus in here.
              if (event.key === "Tab") event.preventDefault();
            }}
          >
            <PIcon name="close" />
          </button>
        </div>
        <dl className="p-keys">
          {KEYS.map(([keys, between, what]) => (
            <div key={what}>
              <dt>
                {keys.map((key, i) => (
                  <Fragment key={key}>
                    {i > 0 && (between ? ` ${between} ` : "+")}
                    <kbd>{key}</kbd>
                  </Fragment>
                ))}
              </dt>
              <dd>{what}</dd>
            </div>
          ))}
        </dl>
      </div>
    </div>
  );
}
