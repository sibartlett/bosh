import { useMutation, useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { meQuery } from "./signin/session";
import { api, call, type Me } from "./api";
import { pushAnswer, pushBlocked, usePushHere } from "./downloads/push";
import type { components } from "./schema";

export type Preferences = components["schemas"]["Preferences"];
export const choices = {
  queryKey: ["notice-settings"],
  queryFn: () => call(api.GET("/api/v1/notifications/settings")),
};
/** The profile's own email, ntfy and Discord, connected or not. */
export const destinations = {
  queryKey: ["destinations"],
  queryFn: () => call(api.GET("/api/v1/notifications/destinations")),
};

/**
 * Where news of episodes goes: somewhere (`on`), only to devices that allow
 * push, which this browser isn't one of (`push`), or nowhere (`off`). A
 * ticked box for a service that isn't connected delivers nothing.
 */
export type Alerts = "on" | "push" | "off";
type Channels = components["schemas"]["Channels"];
type Service = components["schemas"]["ServiceView"];

export function alertsFor(channels: Channels | undefined, services: Service[] | undefined, pushHere: boolean): Alerts {
  // Not known yet: as they start.
  if (!channels || channels.bosh || (channels.push && pushHere)) return "on";
  const connected = (["email", "ntfy", "discord"] as const).some(
    (name) =>
      channels[name] && (services?.some((view) => view.service === name && view.connected && !view.paused) ?? true),
  );
  return connected ? "on" : channels.push ? "push" : "off";
}

export function useEpisodeAlerts(): Alerts {
  const channels = useQuery(choices).data?.kinds.new_episodes;
  const services = useQuery(destinations).data;
  return alertsFor(channels, services, usePushHere());
}

/** The same, asked once for a message. */
export async function episodeAlerts(client: QueryClient): Promise<Alerts> {
  const [prefs, services] = await Promise.all([client.fetchQuery(choices), client.fetchQuery(destinations)]);
  return alertsFor(prefs.kinds.new_episodes, services, pushAnswer() === "on" && !pushBlocked());
}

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
