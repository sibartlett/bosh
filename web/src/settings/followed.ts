import { useQuery, useQueryClient, type QueryKey } from "@tanstack/react-query";
import { useEffect } from "react";

type Read<T> = { queryKey: QueryKey; queryFn: () => Promise<T> };

/**
 * Keeps a page's `read` as new as `polled`, the same answer asked again and
 * again in the background: a query of its own, whose refusal never opens
 * the prompt to confirm administration, nor answers the page's read, which
 * does ask.
 */
export function useFollowed<T>(read: Read<T>, polled: Read<T>) {
  const client = useQueryClient();
  const { dataUpdatedAt: shown } = useQuery({ ...read, enabled: false });
  const { data: newer, dataUpdatedAt: at } = useQuery({ ...polled, enabled: false });
  const { queryKey } = read;
  useEffect(() => {
    if (newer && at > shown) client.setQueryData<T>(queryKey, newer, { updatedAt: at });
  }, [client, queryKey, newer, at, shown]);
}
