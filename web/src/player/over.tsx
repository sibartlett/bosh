// What's opened over a player and can outlive it: a recording rule with
// changes not saved, or "Stop recording?", over Live TV, whose player goes
// when another device's Play puts a film in its place (unpressed.ts). Drawn
// beside the player rather than in it, it stays over what plays next.
import { useQuery } from "@tanstack/react-query";
import { createContext, use, useEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import { lost } from "../focusNearby";
import { showPlayerControls } from "../navigation/player";
import { meQuery } from "../signin/session";
import { Outlives } from "../ui/backOut";

type Drawn = { over: ReactNode; setOver: (over: ReactNode) => void; stays: RefObject<boolean> };
const Over = createContext<Drawn>({ over: null, setOver: () => {}, stays: { current: false } });

/** What the player draws over itself, and what draws it, until it's given null. Unless it says it stays (`useOutlives`), it goes with whoever drew it. */
export function useOverPlayer() {
  const { over, setOver, stays } = use(Over);
  useEffect(
    () => () => {
      if (!stays.current) setOver(null);
    },
    [stays, setOver],
  );
  return [over, setOver] as const;
}

/** Once what's going has gone, focus that went with it is given to the player's own controls, or the page's content with the player closed. */
export function focusPlayerIfLost() {
  requestAnimationFrame(() => {
    if (lost()) showPlayerControls(true);
    if (lost()) document.getElementById("content")?.focus({ preventScroll: true });
  });
}

/** The player in `children`, and what it draws over itself. */
export function OverPlayer({ children }: { children: ReactNode }) {
  // Only read here: the pages ask who's signed in.
  const profile = useQuery({ ...meQuery, enabled: false }).data?.profile.id;
  const [over, setOver] = useState<ReactNode>(null);
  const stays = useRef(false);
  // It's the profile's.
  useEffect(() => () => setOver(null), [profile]);
  // Closed over another player than the one it was opened from, which had what to give focus back to.
  const shown = over !== null;
  useEffect(() => {
    if (!shown) return;
    return focusPlayerIfLost;
  }, [shown]);
  return (
    <Over value={{ over, setOver, stays }}>
      {children}
      <Outlives value={stays}>{over}</Outlives>
    </Over>
  );
}
