// Drawn icons (DESIGN.md#icons-and-the-brand): 24px paths on a 24 grid,
// stroked in the text's color, never a text character. Decorative: a
// button with only an icon takes its name from `aria-label`.
import { cx } from "./cx";

const paths = {
  screens: "M8 6V3h13v11h-3M3 8h13v11H3zM7 22h5",
  home: "M4 10.5 12 4l8 6.5V20h-5v-6h-6v6H4z",
  // Bosh's address: a globe.
  globe:
    "M12 3a9 9 0 1 0 0 18a9 9 0 1 0 0-18 M3.5 9h17 M3.5 15h17 M12 3c2.6 2.6 3.6 5.6 3.6 9s-1 6.4-3.6 9 M12 3C9.4 5.6 8.4 8.6 8.4 12s1 6.4 3.6 9",
  // My List: a bookmark.
  myList: "M7 4h10v16l-5-4-5 4z",
  // Away from home: a map pin.
  pin: "M12 20.5s-6.5-5.6-6.5-11a6.5 6.5 0 0 1 13 0c0 5.4-6.5 11-6.5 11z M12 11.5a2 2 0 1 0 0-4 2 2 0 0 0 0 4z",
  movie: "M3 5h18v14H3z M7 5v14 M17 5v14 M3 9h4 M3 15h4 M17 9h4 M17 15h4",
  tv: "M3 7h18v13H3z M8 2l4 5 4-5",
  music: "M9 18V5l11-2v13 M9 18a3 3 0 1 1-6 0 3 3 0 0 1 6 0z M20 16a3 3 0 1 1-6 0 3 3 0 0 1 6 0z",
  book: "M5 4h11a3 3 0 0 1 3 3v13H8a3 3 0 0 1-3-3z M5 17a3 3 0 0 1 3-3h11",
  podcast: "M12 13a2 2 0 1 0 0-4 2 2 0 0 0 0 4z M12 13v8 M7.8 15.5a6 6 0 1 1 8.4 0 M5 18.4a10 10 0 1 1 14 0",
  video: "M3 6h13v12H3z M16 10l5-3v10l-5-3",
  settings:
    "M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z M15 12a3 3 0 1 1-6 0 3 3 0 0 1 6 0z",
  search: "M15.5 15.5 21 21 M18 10.5a7.5 7.5 0 1 1-15 0 7.5 7.5 0 0 1 15 0",
  lock: "M6.5 10.5h11v9h-11z M8.5 10.5V8a3.5 3.5 0 0 1 7 0v2.5",
  // A reverse proxy: two boxes, joined.
  proxy: "M3.5 7.5h6v9h-6z M14.5 7.5h6v9h-6z M9.5 12h5",
  erase: "M9 5h11v14H9l-6-7z M12 9.5l5 5 M17 9.5l-5 5",
  clock: "M12 7.5V12l3 2 M20.5 12a8.5 8.5 0 1 1-17 0 8.5 8.5 0 0 1 17 0",
  close: "M6.5 6.5l11 11M17.5 6.5l-11 11",
  trash: "M4 7h16 M9 7V4h6v3 M6 7l1 13h10l1-13",
  minus: "M5 12h14",
  plus: "M12 5v14M5 12h14",
  offline:
    "M3 3l18 18 M8.5 16.5a5 5 0 0 1 7 0 M5 12.9a10 10 0 0 1 5.2-2.7 M13.8 10.2A10 10 0 0 1 19 12.9 M2 9.3a15 15 0 0 1 4.2-2.6 M10.6 5.6A15 15 0 0 1 22 9.3 M12 20h.01",
  refresh: "M20 11a8 8 0 0 0-14.3-4.3L4 8 M4 4v4h4 M4 13a8 8 0 0 0 14.3 4.3L20 16 M20 20v-4h-4",
  check: "M5 12.5l4.5 4.5L19 7.5",
  down: "M7 10l5 5 5-5",
  up: "m7 14 5-5 5 5",
  left: "M14.5 6l-6 6 6 6",
  right: "M9.5 6l6 6-6 6",
  sliders: "M4 7h10M18 7h2M4 17h4M12 17h8M14 5v4M8 15v4",
  restart: "M4 12a8 8 0 1 0 2.3-5.6 M4 4v4h4",
  sun: "M12 8a4 4 0 1 0 0 8a4 4 0 0 0 0-8zM12 2.5v2M12 19.5v2M2.5 12h2M19.5 12h2M5.3 5.3l1.4 1.4M17.3 17.3l1.4 1.4M5.3 18.7l1.4-1.4M17.3 6.7l1.4-1.4",
  moon: "M19.5 14.5A8 8 0 1 1 9.5 4.5a6.5 6.5 0 0 0 10 10z",
  system: "M3.5 5h17v11h-17zM8.5 20h7M12 16v4",
  libraries: "M4 7V4h13 M7 10V7h13 M10 10h12v11H10z",
  folder:
    "M3 6.5A1.5 1.5 0 0 1 4.5 5H9l2 2.5h8.5A1.5 1.5 0 0 1 21 9v9.5a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 18.5z",
  disk: "M4 5h16v14H4z M4 14h16 M8 16.5h.01",
  alert: "M12 3 2.5 20h19z M12 10v4 M12 17h.01",
  info: "M12 3a9 9 0 1 0 0 18a9 9 0 0 0 0-18zM12 11v5.5M12 7.6v.1",
  skip: "M5 12h10M12 8l4 4-4 4M19 6v12",
  copy: "M9 9h11v11H9zM5 15H4V4h11v1",
  // Printing recovery codes.
  printer: "M7 9V4h10v5M7 17H4.5V9h15v8H17M7 14h10v6H7z",
  upload: "M12 15V4 M7.5 8.5 12 4l4.5 4.5 M4 15v5h16v-5",
  // A backup's keys, and what keeps the server safe.
  key: "M11 15.5a3.5 3.5 0 1 1-7 0 3.5 3.5 0 0 1 7 0z M10 13 20 3 M16 7l2.5 2.5 M18.5 4.5 21 7",
  shield: "M12 3l7.5 3v5.5c0 4.5-3.2 8.2-7.5 9.5-4.3-1.3-7.5-5-7.5-9.5V6z",
  // A passkey: a key, its bow and two teeth.
  passkey: "M7.5 8a4 4 0 1 0 0 8a4 4 0 0 0 0-8zM11.5 12H21M18 12v3.5M15 12v2.5",
  external: "M14 5h5v5M19 5l-8 8M17 14v5H5V7h5",
  processor: "M5 5h14v14H5zM9 9h6v6H9z",
  more: "M5 12h.01M12 12h.01M19 12h.01",
  // Casting and remote control: a screen with waves, and a phone.
  cast: "M3 12V5h18v5M3 16a5 5 0 0 1 5 5M3 20v1h1M7 12a10 10 0 0 1 5 9 M16.5 12h3a1.5 1.5 0 0 1 1.5 1.5v6a1.5 1.5 0 0 1-1.5 1.5h-3a1.5 1.5 0 0 1-1.5-1.5v-6a1.5 1.5 0 0 1 1.5-1.5z",
  computer: "M4 4h16v12H4z M4 16l-2 4h20l-2-4",
  phone: "M7 2.5h10v19H7z M11 18h2",
  play: "M8 5.5v13l10.5-6.5z",
  pause: "M8.5 5.5v13M15.5 5.5v13",
  stop: "M7 7h10v10H7z",
  match: "M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1 M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1",
  pencil: "M4 20h4L19 9l-4-4L4 16z M13.5 6.5l4 4",
  image: "M3.5 5h17v14h-17z M3.5 16l5-5 4 4 3-3 5 5 M15.5 9.5h.01",
  scan: "M19.5 12a7.5 7.5 0 1 1-2.2-5.3 M19.5 4.5v4.6h-4.6",
  // Accounts and profiles: people for those watching, an eye shut for hidden.
  users:
    "M9 11a3.5 3.5 0 1 0 0-7 3.5 3.5 0 0 0 0 7z M2.5 20c.6-3.6 3.2-5.5 6.5-5.5s5.9 1.9 6.5 5.5 M16 4.3a3.5 3.5 0 0 1 0 6.4 M18 14.8c1.9.7 3.1 2.4 3.5 5.2",
  hidden:
    "M3.5 3.5l17 17 M10.4 6.1A9 9 0 0 1 12 6c5 0 8.5 4 9.5 6-.5 1-1.4 2.3-2.7 3.4 M6.7 7.7C4.7 9 3.2 10.8 2.5 12c1 2 4.5 6 9.5 6 1.5 0 2.9-.4 4.1-.9 M9.9 9.9a3 3 0 0 0 4.2 4.2",
  // A play gone by: a clock turned back, for Activity's History.
  // Activity: a trace of what the server is doing.
  activity: "M3 12h4l3-8 4 16 3-8h4",
  history: "M4.5 12a7.5 7.5 0 1 0 2.2-5.3 M4.5 4.5v4.6h4.6 M12 8v4l3 2",
  // Bosh's ticket mark, drawn as a line: a work a scan has just let in.
  ticket:
    "M3 6h18v3.75a2.25 2.25 0 0 0 0 4.5V18H3v-3.75a2.25 2.25 0 0 0 0-4.5z M12 7.5c-.375 2.625-1.5 3.75-4.125 4.5 2.625.375 3.75 1.875 4.125 4.5.75-2.625 1.875-4.125 4.125-4.5-2.25-.75-3.375-1.875-4.125-4.5z",
  // Live TV's: a broadcast mast, for Live TV and a tuner.
  antenna: "M12 21V11 M8.5 7.5a5 5 0 0 1 7 0 M5.6 4.6a9 9 0 0 1 12.8 0 M12 11h.01 M8 21h8",
  // An IPTV subscription: a screen with a play mark.
  iptv: "M3 6h18v12H3z M7 21h10 M12 18v3 M8 10l3 2-3 2z",
  // A playlist: lines and a play mark.
  playlist: "M4 6h12 M4 11h12 M4 16h7 M15 14.5v6l5-3z",
  // A channel's star (Favorites), and a group's pin.
  star: "M12 3.8l2.5 5.2 5.6.7-4.1 3.9 1 5.6L12 16.5l-5 2.7 1-5.6-4.1-3.9 5.6-.7z",
  pushpin: "M9 3.5h6l-.8 6.2 3.3 3.3H6.5l3.3-3.3z M12 13v7.5",
  // A guide: a grid of rows and a column.
  guide: "M3.5 5h17v14h-17z M3.5 9.5h17 M9 9.5V19",
  // Live TV's Record: a ring, as on a remote's red button (the colour is the mark's, not the icon's).
  record: "M12 7a5 5 0 1 0 0 10 5 5 0 0 0 0-10z",
  // A series: one card in front of another.
  series: "M4 7h11v11H4z M8 4h12v12",
  // A rule's priority, raised.
  priority: "M12 4v16 M6 10l6-6 6 6",
  merge: "M6 4v5a5 5 0 0 0 5 5h7 M15 11l3 3-3 3 M6 20v-4",
  split: "M6 4v16 M6 12h6a6 6 0 0 0 6-6V4 M15 7l3-3 3 3",
  // Kept apart: a cross between two ends.
  apart: "M7 7l10 10 M17 7 7 17 M4 12h3 M17 12h3",
  eye: "M2.5 12s3.5-6.5 9.5-6.5 9.5 6.5 9.5 6.5-3.5 6.5-9.5 6.5S2.5 12 2.5 12z M12 9.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5z",
  // The sidebar's control: a panel with a chevron the way it will go.
  sidebarCollapse:
    "M5.5 4h13A2.5 2.5 0 0 1 21 6.5v11a2.5 2.5 0 0 1-2.5 2.5h-13A2.5 2.5 0 0 1 3 17.5v-11A2.5 2.5 0 0 1 5.5 4z M9 4v16 M15.5 9.5 13 12l2.5 2.5",
  sidebarExpand:
    "M5.5 4h13A2.5 2.5 0 0 1 21 6.5v11a2.5 2.5 0 0 1-2.5 2.5h-13A2.5 2.5 0 0 1 3 17.5v-11A2.5 2.5 0 0 1 5.5 4z M9 4v16 M13 9.5l2.5 2.5-2.5 2.5",
  // Shuffle: two crossing paths.
  shuffle:
    "M4 7h3c4 0 6 10 10 10h3 M4 17h3c1.6 0 2.8-1.6 4-3.6 M13 9.6C14.2 8.1 15.4 7 17 7h3 M17.5 4.5 20 7l-2.5 2.5 M17.5 14.5 20 17l-2.5 2.5",
  // One person: made for whoever is looking.
  person: "M12 12a4 4 0 1 0 0-8 4 4 0 0 0 0 8z M4.5 20.5a7.5 7.5 0 0 1 15 0",
  // A rule: a funnel.
  rule: "M4 5h16l-6 7v6l-4 2v-8z",
  // A handle to drag by.
  grip: "M9 6h.01M15 6h.01M9 12h.01M15 12h.01M9 18h.01M15 18h.01",
  // Moving in: an arrow to a wall.
  move: "M4 12h12 M12 7l5 5-5 5 M20 5v14",
  // Collections: a stack.
  stack: "M4 8h16v12H4z M6.5 5h11 M9 2.5h6",
  // Watched: a tick in a circle left open.
  played: "M5 12.5l4.5 4.5L19 7.5 M20.5 12a8.5 8.5 0 1 1-17 0",
  // A backup: an archive box.
  archive: "M3.5 4.5h17v4h-17z M5 8.5v11h14v-11 M10 12h4",
  tag: "M3.5 12.5V4h8.5l8.5 8.5-8.5 8.5z M8 8h.01",
  undo: "M9 14.5 4.5 10 9 5.5 M4.5 10h10a5 5 0 0 1 0 10H11",
  // Logging more: an arrow up.
  raise: "M12 19.5v-15 M6.5 10l5.5-5.5 5.5 5.5",
  // Tailscale: three devices joined through a fourth.
  tailnet:
    "M12 3.5a2 2 0 1 0 0 4a2 2 0 0 0 0-4z M5.5 16.5a2 2 0 1 0 0 4a2 2 0 0 0 0-4z M18.5 16.5a2 2 0 1 0 0 4a2 2 0 0 0 0-4z M12 7.5v4.5 M12 12l-5 4.8 M12 12l5 4.8",
  // Signing in through a provider: into a door.
  enter: "M14 4h5v16h-5 M3 12h11 M10 8l4 4-4 4",
  link: "M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1 M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1",
  list: "M8 6h12 M8 12h12 M8 18h12 M4 6h.01 M4 12h.01 M4 18h.01",
  // Downloads (DESIGN.md#downloads): an arrow onto a line.
  download: "M12 4v11 M7 10.5l5 5 5-5 M5 20h14",
  // On a device: a phone with a check, never the plain check Watched uses.
  downloaded: "M8 3h8a1 1 0 0 1 1 1v16a1 1 0 0 1-1 1H8a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1z M9.5 11l2 2 3.5-4 M11 18h2",
  // A device a download waits for.
  device: "M8 3h8a1 1 0 0 1 1 1v16a1 1 0 0 1-1 1H8a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1z M11 18h2",
  // Try again.
  again: "M20 11a8 8 0 1 0-2.3 5.7 M20 4v7h-7",
  // Short of room: two drives.
  room: "M4 5h16v6H4z M4 13h16v6H4z M7.5 8h.01 M7.5 16h.01",
  bell: "M6 16v-5a6 6 0 0 1 12 0v5l2 2H4z M10 20.5a2 2 0 0 0 4 0",
  online: "M2 8.5a15 15 0 0 1 20 0 M5 12a10 10 0 0 1 14 0 M8.5 15.5a5 5 0 0 1 7 0 M12 19h.01",
  // A TV's screen on two feet: where this TV's browser can't keep downloads.
  screen:
    "M3.5 5.5h17a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1h-17a1 1 0 0 1-1-1v-10a1 1 0 0 1 1-1z M7 21l1.5-3.5 M17 21l-1.5-3.5",
  // A browser's window.
  browser:
    "M4 4.5h16a1 1 0 0 1 1 1v13a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1v-13a1 1 0 0 1 1-1z M3 9h18 M6 6.8h.01 M8.5 6.8h.01",
  // Safari's Share (a box with an arrow out of it) and Add to Home Screen (a square with a plus), as Safari draws them.
  share:
    "M12 3.5v11 M8.5 7L12 3.5 15.5 7 M8 10.5H6.5a1 1 0 0 0-1 1V20a1 1 0 0 0 1 1h11a1 1 0 0 0 1-1v-8.5a1 1 0 0 0-1-1H16",
  addSquare: "M6 4h12a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2z M12 8.5v7 M8.5 12h7",
  // Requests (DESIGN.md#requests): Request's circle-plus, a
  // title on its way (an arrow into a frame), and the Requests page.
  request: "M12 3a9 9 0 1 0 0 18a9 9 0 1 0 0-18 M12 8v8 M8 12h8",
  arrive: "M3 12h11 M10 8l4 4-4 4 M14 4h6v16h-6",
  requests: "M5 4h14v16H5z M9 9h6 M9 13h6 M9 17h3",
} as const;

export type IconName = keyof typeof paths;

/** The icon of a library's kind. */
export function kindIcon(kind: string): IconName {
  const icons: Record<string, IconName> = {
    movies: "movie",
    shows: "tv",
    music: "music",
    audiobooks: "book",
    podcasts: "podcast",
    videos: "video",
  };
  return icons[kind] ?? "libraries";
}

/** A drawn icon, in the text's color, 18px unless `className` sizes it. */
export function Icon({ name, className }: { name: IconName; className?: string }) {
  return (
    <svg
      className={cx(
        "icon shrink-0 fill-none stroke-current stroke-[1.6] [stroke-linecap:round] [stroke-linejoin:round]",
        className,
      )}
      viewBox="0 0 24 24"
      aria-hidden="true"
      focusable="false"
    >
      <path d={paths[name]} />
    </svg>
  );
}
