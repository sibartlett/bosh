import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { meQuery } from "./signin/session";
import { api, call, type Me } from "./api";
import type { components } from "./schema";

export type Preferences = components["schemas"]["Preferences"];
export const choices = {
  queryKey: ["notice-settings"],
  queryFn: () => call(api.GET("/api/v1/notifications/settings")),
};
export function usePreferences(enabled = true) {
  const client = useQueryClient();
  const prefs = useQuery({ ...choices, enabled });
  const current = () => client.getQueryData<Me>(meQuery.queryKey)?.profile.id;
  const profile = current();
  const save = useMutation({
    mutationFn: (body: Preferences) => call(api.PUT("/api/v1/notifications/settings", { body })),
    onMutate: () => profile,
    onSuccess: (data, _, owner) => {
      if (!owner || owner !== current()) return;
      void client.cancelQueries({ queryKey: choices.queryKey });
      client.setQueryData(choices.queryKey, data);
    },
  });
  function change(kind: string, channel: keyof components["schemas"]["Channels"], on: boolean, saved?: () => void) {
    // A browser permission prompt can outlast the page or the profile.
    if (!profile || profile !== current()) return;
    const data = client.getQueryData<Preferences>(choices.queryKey);
    const channels = data?.kinds[kind];
    if (data && channels)
      save.mutate(
        { ...data, kinds: { ...data.kinds, [kind]: { ...channels, [channel]: on } } },
        { onSuccess: () => saved?.() },
      );
  }
  return { prefs, save, change };
}
