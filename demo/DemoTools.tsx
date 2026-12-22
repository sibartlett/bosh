import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { Dialog, Icon, Menu, menuItemClass } from "../web/src/ui";
import artwork from "./artwork.json";
import { missingMovie } from "./requests";
import films from "./media.json";

const credits = [...films, ...artwork];

export function DemoTools({ restart, moving }: { restart: () => void; moving: () => boolean }) {
  const client = useQueryClient();
  useEffect(() => {
    // The demo has no server event stream. Refresh only the views that can change on a timer.
    let active = true;
    const timer = setInterval(() => {
      if (document.hidden) return;
      const next = moving();
      if (next || active)
        void client.invalidateQueries({
          predicate: ({ queryKey: [area, part] }) =>
            (area === "requests" && (part === "list" || part === "wanted")) ||
            (area === "downloads" && part === "list") ||
            (area === "activity" && part === "downloads") ||
            area === "notifications" ||
            (area === "work" && part === missingMovie),
        });
      active = next;
    }, 2000);
    return () => clearInterval(timer);
  }, [client, moving]);
  const [open, setOpen] = useState(false);
  const [showingCredits, setShowingCredits] = useState(false);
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
            className={menuItemClass}
            onClick={() => {
              setOpen(false);
              setShowingCredits(true);
            }}
          >
            <Icon name="info" className="size-5 shrink-0 text-muted" />
            Media credits
          </button>
          <button type="button" className={menuItemClass} onClick={restart}>
            <Icon name="refresh" className="size-5 shrink-0 text-muted" />
            Reset demo
          </button>
        </div>
      </Menu>
      <Dialog
        open={showingCredits}
        onClose={() => {
          setShowingCredits(false);
          trigger.current?.focus();
        }}
        title="Media credits"
        closeButton
      >
        <div className="demo-credits">
          <p>
            Most videos are re-encoded, and most artwork is resized or cropped. Agent 327 uses Blender’s published video
            and artwork files as supplied.
          </p>
          <p>Age ratings are illustrative demo metadata.</p>
          <ul>
            {credits.map((credit) => (
              <li key={credit.source + credit.title}>
                <a href={credit.source}>{credit.title}</a> by {credit.credit}.{" "}
                <a href={credit.licenseUrl}>{credit.license}</a>
              </li>
            ))}
          </ul>
        </div>
      </Dialog>
    </div>
  );
}
