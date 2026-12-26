// Acting on a download, or on several of a season's, from the Download
// control's menu and what it asks (Control.tsx).
import { useIsMutating, useMutation, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { movedOnFrom, noteIfMovedOn, profileNow, savedBeforeSwitching } from "../askedAs";
import { announce } from "../ui";
import type { Download } from "./data";

/**
 * Acting on a row: busy meanwhile, the menu closed and what happened said
 * once done, the problem kept if not; said, where the row has gone since.
 */
export function useAct(onClose: () => void) {
  const client = useQueryClient();
  const shown = useRef(false);
  useEffect(() => {
    shown.current = true;
    return () => {
      shown.current = false;
    };
  }, []);
  const [problem, setProblem] = useState<Error | null>(null);
  const [busy, setBusy] = useState(false);
  const act = async <T>(what: () => Promise<T>, said: string | ((done: T) => string)) => {
    setBusy(true);
    setProblem(null);
    const by = profileNow();
    try {
      const done = await what();
      // Closed first: the list refreshed under an open menu would draw the chooser for a moment.
      onClose();
      if (!movedOnFrom(by)) announce(typeof said === "string" ? said : said(done));
      await client.invalidateQueries({ queryKey: ["downloads"] });
    } catch (error) {
      setProblem(error as Error);
      if (!shown.current && !movedOnFrom(by)) announce((error as Error).message);
    } finally {
      setBusy(false);
    }
  };
  return { problem, busy, act };
}

/** What's done with each of several downloads. */
interface Each {
  of: Download[];
  what: (d: Download) => Promise<unknown>;
}

/** Each by itself, as on the Downloads page: one refused stays as it was, and why is said, the others going on. */
async function inOrder(client: QueryClient, { of, what }: Each): Promise<void> {
  const by = profileNow();
  const refused: unknown[] = [];
  let left = of.length;
  const all = async () => {
    for (const d of of) {
      if (movedOnFrom(by)) return noteIfMovedOn(by);
      left -= 1;
      await what(d).catch((error: unknown) => refused.push(error));
    }
    if (refused.length) throw refused[0];
  };
  try {
    await savedBeforeSwitching(all(), () => left > 0, by);
  } catch (error) {
    // Those that went through show.
    if (!movedOnFrom(by)) await client.invalidateQueries({ queryKey: ["downloads"] });
    throw error;
  }
}

/**
 * Doing one thing with several of a season's downloads on `device` (the
 * season by its first episode, `work`), and whether any is still under
 * way, wherever it was begun.
 */
export function useEach(device: string, work: string) {
  const client = useQueryClient();
  const mutationKey = ["season-downloads", device, work];
  const doing = useMutation({ mutationKey, networkMode: "always", mutationFn: (each: Each) => inOrder(client, each) });
  return {
    each: (of: Download[], what: Each["what"]) => doing.mutateAsync({ of, what }),
    underWay: useIsMutating({ mutationKey }) > 0,
  };
}
