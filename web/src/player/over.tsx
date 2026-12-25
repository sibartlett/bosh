// What's opened over a player and, with changes not saved, outlives it: a
// recording rule being changed over Live TV, whose player goes when another
// device's Play puts a film in its place (unpressed.ts). Drawn beside the
// player rather than in it, it stays, with what was changed, over what
// plays next.
import { useQuery } from "@tanstack/react-query";
import { createContext, use, useEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import { lost } from "../focusNearby";
import { showPlayerControls } from "../navigation/player";
import { meQuery } from "../signin/session";
import { Outlives } from "../ui/backOut";

type Drawn = { over: ReactNode; setOver: (over: ReactNode) => void; changed: RefObject<boolean> };
const Over = createContext<Drawn>({ over: null, setOver: () => {}, changed: { current: false } });

/** What the player draws over itself, and what draws it, until it's given null. With nothing changed in it, it goes with whoever drew it. */
export function useOverPlayer() {
  const { over, setOver, changed } = use(Over);
  useEffect(
    () => () => {
      if (!changed.current) setOver(null);
    },
    [changed, setOver],
  );
  return [over, setOver] as const;
}

/** The player in `children`, and what it draws over itself. */
export function OverPlayer({ children }: { children: ReactNode }) {
  // Only read here: the pages ask who's signed in.
  const profile = useQuery({ ...meQuery, enabled: false }).data?.profile.id;
  const [over, setOver] = useState<ReactNode>(null);
  const changed = useRef(false);
  // It's the profile's.
  useEffect(() => () => setOver(null), [profile]);
  // Closed over another player than the one it was opened from, which had what to give focus back to.
  const shown = over !== null;
  useEffect(() => {
    if (!shown) return;
    return () => void requestAnimationFrame(() => lost() && showPlayerControls(true));
  }, [shown]);
  return (
    <Over value={{ over, setOver, changed }}>
      {children}
      <Outlives value={changed}>{over}</Outlives>
    </Over>
  );
}
