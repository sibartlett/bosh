// The queue's drawn icons (mockups/web/queue.js), 24px on a 24 grid and
// stroked in the text's color, as the shared ones are. Decorative: each
// button takes its name from its label.
const paths = {
  grip: "M9 6h.01M15 6h.01M9 12h.01M15 12h.01M9 18h.01M15 18h.01",
  up: "M6 15l6-6 6 6",
  down: "M6 9l6 6 6-6",
  remove: "M6.5 6.5l11 11M17.5 6.5l-11 11",
  shuffle:
    "M4 7h2.5c4.5 0 6.5 10 11 10H20M4 17h2.5c1.7 0 3-1.4 4-3.2M13.5 10.2c1-1.8 2.3-3.2 4-3.2H20M17.5 4.5 20 7l-2.5 2.5M17.5 14.5 20 17l-2.5 2.5",
  queue: "M4 6h12M4 11h12M4 16h6M14 13.5v7l6-3.5z",
  next: "M4 6h16M4 11h9M15 14l5 3-5 3z",
  last: "M4 6h16M4 11h16M4 16h9M18 14v6M15 17h6",
  back: "M14.5 6l-6 6 6 6",
  go: "M9.5 6l6 6-6 6",
  playlistAdd: "M4 6h12M4 11h12M4 16h7M17 13v7M13.5 16.5h7",
};

export type QueueIconName = keyof typeof paths;

export function QIcon({ name, className = "q-icon" }: { name: QueueIconName; className?: string }) {
  return (
    <svg className={className} viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <path d={paths[name]} />
    </svg>
  );
}
