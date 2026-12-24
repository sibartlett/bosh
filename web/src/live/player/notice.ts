import { useEffect, useState } from "react";

/** A notice in the corner stays this long. */
const NOTICE_FOR_MS = 8000;

/** What the notice in the player's corner says, until it has been up a while; null for none. */
export function useNotice(): [string | null, (notice: string | null) => void] {
  const [notice, setNotice] = useState<string | null>(null);
  useEffect(() => {
    if (!notice) return;
    const gone = setTimeout(() => setNotice(null), NOTICE_FOR_MS);
    return () => clearTimeout(gone);
  }, [notice]);
  return [notice, setNotice];
}
