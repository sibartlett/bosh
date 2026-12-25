import { useMutation, useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { meQuery } from "./signin/session";
import { api, call, type Me } from "./api";
import { noteIfMovedOn, savedBeforeSwitching } from "./askedAs";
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

/** What the server last said of a profile's choices, for a change it refuses to go back to. */
const said = new WeakMap<QueryClient, { owner: string | undefined; prefs: Preferences | undefined }>();

export function usePreferences(enabled = true) {
  const client = useQueryClient();
  const prefs = useQuery({ ...choices, enabled });
  const current = () => client.getQueryData<Me>(meQuery.queryKey)?.profile.id;
  const profile = current();
  const [error, setError] = useState<Error | null>(null);
  const mutationKey = ["save-notice-settings"];
  const alone = () => client.isMutating({ mutationKey }) === 1;
  const save = useMutation({
    mutationKey,
    // One change after another, each made to what the server has now, not to
    // what this page read: another device may have changed the rest since.
    scope: { id: "notice-settings" },
    // Offline too it fails, and is put back: a change waiting for the network goes with the page.
    networkMode: "always",
    mutationFn: (edit: (prefs: Preferences) => Preferences) => {
      let reading = true;
      const change = async () => {
        const before = await choices.queryFn().finally(() => noteIfMovedOn(profile));
        // The next profile's, if it was switched meanwhile.
        if (!profile || profile !== current()) return null;
        said.set(client, { owner: profile, prefs: before });
        reading = false;
        return call(api.PUT("/api/v1/notifications/settings", { body: edit(before) }));
      };
      return savedBeforeSwitching(change(), () => reading, profile);
    },
    // Shown at once, and put back if it isn't saved. An error stays until the next change, whatever else is saved.
    onMutate: (edit) => {
      setError(null);
      if (!profile || profile !== current()) return undefined;
      void client.cancelQueries({ queryKey: choices.queryKey });
      const shown = client.getQueryData<Preferences>(choices.queryKey);
      if (alone() || said.get(client)?.owner !== profile) said.set(client, { owner: profile, prefs: shown });
      if (shown) client.setQueryData(choices.queryKey, edit(shown));
      return profile;
    },
    onSuccess: (data, _, owner) => {
      if (data && owner && owner === current()) said.set(client, { owner, prefs: data });
    },
    onError: (failed, _, owner) => {
      if (owner && owner === current()) setError(failed);
    },
    onSettled: (_, __, ___, owner) => {
      // Those still waiting are shown already.
      const last = said.get(client);
      if (!alone() || !owner || owner !== current() || last?.owner !== owner || !last.prefs) return;
      void client.cancelQueries({ queryKey: choices.queryKey });
      client.setQueryData(choices.queryKey, last.prefs);
    },
  });
  function change(kind: string, channel: keyof components["schemas"]["Channels"], on: boolean, saved?: () => void) {
    // A browser permission prompt can outlast the page or the profile.
    if (!profile || profile !== current()) return noteIfMovedOn(profile);
    // A promise of its own: a callback given to `mutate` is dropped by the next change.
    save
      .mutateAsync((prefs) => {
        const channels = prefs.kinds[kind];
        return channels ? { ...prefs, kinds: { ...prefs.kinds, [kind]: { ...channels, [channel]: on } } } : prefs;
      })
      .then(
        (data) => {
          if (data) saved?.();
        },
        () => undefined,
      );
  }
  return { prefs, save, error, change };
}
