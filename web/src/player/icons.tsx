// The player's own drawn icons (mockups/web/player.js), 24px on a 24 grid
// and stroked like the shared ones (ui/Icon); play and pause are filled.
// Decorative: each button takes its name from its label.

const paths = {
  play: "M8 5.6v12.8a.6.6 0 0 0 .9.5l10.2-6.4a.6.6 0 0 0 0-1L8.9 5.1a.6.6 0 0 0-.9.5z",
  pause: "M7.5 5h2.5v14H7.5zM14 5h2.5v14H14z",
  back10:
    "M12 4a8 8 0 1 1-8 8M12 4l2.6-2.4M12 4l2.6 2.4M9.4 10.3l1.5-1v6M15.2 9.3c.9 0 1.5 1.3 1.5 2.9s-.6 2.9-1.5 2.9-1.5-1.3-1.5-2.9.6-2.9 1.5-2.9z",
  fwd10:
    "M12 4a8 8 0 1 0 8 8M12 4L9.4 1.6M12 4L9.4 6.4M9.4 10.3l1.5-1v6M15.2 9.3c.9 0 1.5 1.3 1.5 2.9s-.6 2.9-1.5 2.9-1.5-1.3-1.5-2.9.6-2.9 1.5-2.9z",
  next: "M18 5v14M6 5.8v12.4L15.5 12z",
  volume: "M4 9.5h3.5L12 5.5v13l-4.5-4H4z M15.5 9a4 4 0 0 1 0 6 M18 6.5a7.5 7.5 0 0 1 0 11",
  muted: "M4 9.5h3.5L12 5.5v13l-4.5-4H4z M16 9.5l5 5M21 9.5l-5 5",
  full: "M4 9V4h5M15 4h5v5M20 15v5h-5M9 20H4v-5",
  unfull: "M9 4v5H4M20 9h-5V4M15 20v-5h5M4 15h5v5",
  pip: "M3 5h18v14H3z M12.5 12h6v5h-6z",
  subtitles: "M3.5 5.5h17v13h-17z M7 11h4M13.5 11h3.5M7 14.5h7M16.5 14.5h.5",
  gear: "M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z M12 9a3 3 0 1 0 0 6a3 3 0 0 0 0-6z",
  close: "M6 6l12 12M18 6L6 18",
  minimize: "M6 9l6 6 6-6",
  expand: "M14 4h6v6M20 4l-7 7M10 20H4v-6M4 20l7-7",
  keyboard: "M3 6.5h18v11H3z M7 10h.5M10.5 10h.5M14 10h.5M17 10h.5M7 13.5h.5M17 13.5h.5M9.5 13.5h5",
  info: "M12 3.5a8.5 8.5 0 1 0 0 17a8.5 8.5 0 0 0 0-17z M12 11v5.5M12 7.8v.2",
  right: "M9.5 6l6 6-6 6",
  left: "M14.5 6l-6 6 6 6",
  check: "M5 12.5l4.5 4.5L19 7.5",
  skip: "M4.5 6.5v11l7-5.5zM12.5 6.5v11l7-5.5z",
  alert: "M12 3.8L2.8 19.5h18.4z M12 9.8v4.6M12 17v.1",
  search: "M15.5 15.5 21 21 M18 10.5a7.5 7.5 0 1 1-15 0 7.5 7.5 0 0 1 15 0",
  offline:
    "M2 8.5a15 15 0 0 1 4.2-2.6 M10 5.1A15 15 0 0 1 22 8.5 M5 12a10 10 0 0 1 3.2-2 M15.6 10.3A10 10 0 0 1 19 12 M8.5 15.5a5 5 0 0 1 6.2-.7 M12 19h.01 M3 3l18 18",
  retry: "M20 12a8 8 0 1 1-2.4-5.7M20 4v5h-5",
  restart: "M4 12a8 8 0 1 0 2.4-5.7M4 4v5h5",
  minus: "M6 12h12",
  plus: "M12 6v12M6 12h12",
  // Live TV's (DESIGN.md#live-tv): channel up and down, back to live, a feed changing, the guide.
  chUp: "M7 14l5-5 5 5 M5 19h14",
  chDown: "M7 10l5 5 5-5 M5 5h14",
  toLive: "M5 6l7 6-7 6z M13 6l7 6-7 6z",
  swap: "M4 8h13l-3-3 M20 16H7l3 3",
  guide: "M3.5 5h17v14h-17z M3.5 9.5h17 M9 9.5V19",
  record: "M12 7a5 5 0 1 0 0 10 5 5 0 0 0 0-10z",
  series: "M4 7h11v11H4z M8 4h12v12",
  movie: "M3 5h18v14H3z M7 5v14 M17 5v14 M3 9h4 M3 15h4 M17 9h4 M17 15h4",
  // Casting a channel: the cast mark, Stop on the device (a square), and the places it plays.
  cast: "M3 9V5h18v14h-7M3 13a8 8 0 0 1 8 8M3 17a4 4 0 0 1 4 4M3 21h.1",
  stop: "M7 7h10v10H7z",
  computer: "M4 4h16v12H4z M4 16l-2 4h20l-2-4",
  phone: "M7 2.5h10v19H7z M11 18h2",
  tv: "M3 7h18v13H3z M8 2l4 5 4-5",
};

export type PlayerIconName = keyof typeof paths;

const filled = new Set<PlayerIconName>(["play", "pause", "toLive"]);

export function PIcon({ name, className }: { name: PlayerIconName; className?: string }) {
  return (
    <svg
      className={["p-icon", filled.has(name) && "p-filled", className].filter(Boolean).join(" ")}
      viewBox="0 0 24 24"
      aria-hidden="true"
      focusable="false"
    >
      <path d={paths[name]} />
    </svg>
  );
}
