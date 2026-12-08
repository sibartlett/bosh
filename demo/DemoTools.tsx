import { useRef, useState } from "react";
import { Icon, Menu, menuItemClass } from "../web/src/ui";

export function DemoTools({ showCredits, restart }: { showCredits: () => void; restart: () => void }) {
  const [open, setOpen] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  return (
    <div className="demo-tools">
      <button
        ref={trigger}
        type="button"
        className="demo-tools-trigger"
        aria-label="Demo controls"
        aria-expanded={open}
        aria-haspopup="dialog"
        onClick={() => setOpen(!open)}
      >
        <span className="demo-tools-label">
          <Icon name="ticket" className="demo-tools-icon" />
          Demo
          <Icon name="down" className="demo-tools-chevron" />
        </span>
      </button>
      <Menu
        label="Demo controls"
        title="Demo"
        open={open}
        onClose={() => setOpen(false)}
        trigger={trigger}
        className="demo-tools-menu"
      >
        <div data-tv="panel" className="flex flex-col gap-1">
          <a href="/" className={menuItemClass} data-autofocus>
            <Icon name="home" className="size-5 shrink-0 text-muted" />
            Bosh homepage
          </a>
          <button
            type="button"
            id="show-credits"
            className={menuItemClass}
            onClick={() => {
              setOpen(false);
              trigger.current?.focus();
              showCredits();
            }}
          >
            <Icon name="info" className="size-5 shrink-0 text-muted" />
            Media credits
          </button>
          <button type="button" id="reset-demo" className={menuItemClass} onClick={restart}>
            <Icon name="refresh" className="size-5 shrink-0 text-muted" />
            Reset demo
          </button>
        </div>
      </Menu>
    </div>
  );
}
