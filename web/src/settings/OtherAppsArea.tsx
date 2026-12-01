// Settings → Other apps (specs/web.md#administration): the Jellyfin apps'
// Quick Connect, and answering apps looking for servers on the network
// (specs/jellyfin.md#discovery), each on or off. Jellyfin's own port,
// profiles on the apps' sign-in screen and the Plex-compatible API come
// later.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { api, call } from "../api";
import type { components } from "../schema";
import { Notice, Problem, Skeleton, Switch } from "../ui";
import { AreaHead, asError, LaterNote, Section, useSay } from "./common";

type Settings = components["schemas"]["OtherAppsSettings"];
type Change = components["schemas"]["OtherAppsSettingsChange"];

/**
 * How soon to ask again: each second while discovery catches up with its
 * switch, each half minute while another program has the port (the server
 * tries it each minute), else not.
 */
export function askAgainIn(data: Settings | undefined): number | false {
  const state = data?.discovery_state;
  if (!data || !state || state === "not_on_ipv4") return false;
  if (state === "starting") return 1000;
  if (!data.discovery) return state === "off" ? false : 1000;
  if (state === "off") return 1000;
  return state === "port_taken" || state === "failed" ? 30_000 : false;
}

export const otherAppsQuery = {
  queryKey: ["settings", "other-apps"],
  queryFn: () => call(api.GET("/api/v1/other-apps/settings")),
};

export function OtherAppsArea() {
  const { t } = useTranslation("settings");
  // Each second while discovery catches up, for half a minute from when it
  // began or the last change: past that, it's stuck (its setting can't be
  // read), and asked each half minute. Called often, so it only notes
  // when catching up began.
  const quickSince = useRef<number | null>(null);
  const settings = useQuery({
    ...otherAppsQuery,
    refetchInterval: (query) => {
      const wait = askAgainIn(query.state.data);
      if (wait !== 1000) {
        quickSince.current = null;
        return wait;
      }
      quickSince.current ??= Date.now();
      return Date.now() - quickSince.current > 30_000 ? 30_000 : wait;
    },
  });
  const client = useQueryClient();
  const say = useSay();
  const [saved, setSaved] = useState(false);
  const save = useMutation({
    mutationFn: (change: Change) => call(api.PATCH("/api/v1/other-apps/settings", { body: change })),
    // An ask under way began before the change: its answer mustn't land
    // after the change's.
    onMutate: async () => {
      setSaved(false);
      quickSince.current = null;
      await client.cancelQueries({ queryKey: otherAppsQuery.queryKey });
    },
    onSuccess: async (answer, change) => {
      // And one that began while it was saved.
      await client.cancelQueries({ queryKey: otherAppsQuery.queryKey });
      client.setQueryData(otherAppsQuery.queryKey, answer);
      setSaved(true);
      if (change.quick_connect != null)
        say(answer.quick_connect ? t("otherApps.quickConnectOn") : t("otherApps.quickConnectOff"));
      if (change.discovery != null) say(answer.discovery ? t("otherApps.discoveryOn") : t("otherApps.discoveryOff"));
    },
    onError: () => void client.invalidateQueries({ queryKey: otherAppsQuery.queryKey }),
  });
  const data = settings.data;
  const shown = (key: "quick_connect" | "discovery") =>
    (save.isPending && save.variables?.[key] != null ? save.variables[key] : data?.[key]) ?? false;
  return (
    <div className="flex flex-col gap-section" aria-busy={settings.isPending || undefined}>
      <AreaHead area="other-apps" line={t("otherApps.line")} />
      {settings.error && <Problem error={settings.error} retry={() => void settings.refetch()} />}
      {settings.isPending && <Skeleton className="h-32 w-full max-w-[44rem]" />}
      {data && (
        <Section id="jellyfin-apps" title={t("otherApps.jellyfin")} saved={saved && !save.isPending}>
          <Switch
            label={t("otherApps.quickConnectLabel")}
            checked={shown("quick_connect")}
            disabled={save.isPending}
            hint={data.quick_connect ? t("otherApps.quickConnectOnHint") : t("otherApps.quickConnectOffHint")}
            onChange={(on) => save.mutate({ quick_connect: on })}
          />
          <Switch
            label={t("otherApps.discoveryLabel")}
            checked={shown("discovery")}
            disabled={save.isPending}
            hint={data.discovery ? t("otherApps.discoveryOnHint") : t("otherApps.discoveryOffHint")}
            onChange={(on) => save.mutate({ discovery: on })}
          />
          {data.discovery && <DiscoveryNotice state={data.discovery_state} />}
          {save.error != null && <Problem error={asError(save.error)} />}
        </Section>
      )}
      <LaterNote>{t("otherApps.later")}</LaterNote>
    </div>
  );
}

/** Why apps can't find the server, while discovery is on but not answering. */
function DiscoveryNotice({ state }: { state: Settings["discovery_state"] }) {
  const { t } = useTranslation("settings");
  if (state === "port_taken") {
    return (
      // A warning, as Activity's low disk space: Bosh works on without it.
      <Notice tone="trouble" icon="alert" title={t("otherApps.portTakenTitle")} className="max-w-[44rem]">
        {t("otherApps.portTakenMore")}
      </Notice>
    );
  }
  if (state === "failed") {
    return (
      <Notice tone="problem" title={t("otherApps.discoveryFailedTitle")} className="max-w-[44rem]">
        {t("otherApps.discoveryFailedMore")}
      </Notice>
    );
  }
  if (state === "not_on_ipv4") {
    return (
      <Notice tone="trouble" title={t("otherApps.notOnIpv4Title")} className="max-w-[44rem]">
        {t("otherApps.notOnIpv4More")}
      </Notice>
    );
  }
  return null;
}
