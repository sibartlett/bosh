// What's opened over a player and outlives it: a recording rule being
// changed over Live TV, whose player goes when another device's Play puts a
// film in its place (unpressed.ts). Drawn beside the player rather than in
// it, it stays, with what was changed in it, over what plays next.
import { useQuery } from "@tanstack/react-query";
import { createContext, use, useEffect, useState, type ReactNode } from "react";
import { lost } from "../focusNearby";
import { showPlayerControls } from "../navigation/player";
import { meQuery } from "../signin/session";
import { Outlives } from "../ui/backOut";

const Over = createContext<readonly [ReactNode, (over: ReactNode) => void]>([null, () => {}]);

/** What's drawn over the player, and draws something there, until it's given null. */
export const useOverPlayer = () => use(Over);

/** The player in `children`, and what it draws over itself, which goes only with the profile it's for. */
export function OverPlayer({ children }: { children: ReactNode }) {
  // Only read here: the pages ask who's signed in.
  const profile = useQuery({ ...meQuery, enabled: false }).data?.profile.id;
  const drawn = useState<ReactNode>(null);
  const [over, setOver] = drawn;
  useEffect(() => () => setOver(null), [profile, setOver]);
  // Closed over another player than the one it was opened from, which had what to give focus back to.
  const shown = over !== null;
  useEffect(() => {
    if (!shown) return;
    return () => void requestAnimationFrame(() => lost() && showPlayerControls(true));
  }, [shown]);
  return (
    <Over value={drawn}>
      {children}
      <Outlives value>{over}</Outlives>
    </Over>
  );
}
