// Settings → Other apps (specs/web.md#administration): the Jellyfin apps'
// Quick Connect, on or off. Answering apps looking for servers, Jellyfin's
// own port, profiles on the apps' sign-in screen and the Plex-compatible API
// come later.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { api, call } from "../api";
import { Problem, Skeleton, Switch } from "../ui";
import { AreaHead, asError, LaterNote, Section, useSay } from "./common";

export const otherAppsQuery = {
  queryKey: ["settings", "other-apps"],
  queryFn: () => call(api.GET("/api/v1/other-apps/settings")),
};

export function OtherAppsArea() {
  const { t } = useTranslation("settings");
  const settings = useQuery(otherAppsQuery);
  const client = useQueryClient();
  const say = useSay();
  const [saved, setSaved] = useState(false);
  const save = useMutation({
    mutationFn: (quick_connect: boolean) => call(api.PATCH("/api/v1/other-apps/settings", { body: { quick_connect } })),
    onMutate: () => setSaved(false),
    onSuccess: (answer) => {
      client.setQueryData(otherAppsQuery.queryKey, answer);
      setSaved(true);
      say(answer.quick_connect ? t("otherApps.quickConnectOn") : t("otherApps.quickConnectOff"));
    },
  });
  return (
    <div className="flex flex-col gap-section" aria-busy={settings.isPending || undefined}>
      <AreaHead area="other-apps" line={t("otherApps.line")} />
      {settings.error && <Problem error={settings.error} retry={() => void settings.refetch()} />}
      {settings.isPending && <Skeleton className="h-32 w-full max-w-[44rem]" />}
      {settings.data && (
        <Section id="jellyfin-apps" title={t("otherApps.jellyfin")} saved={saved && !save.isPending}>
          <Switch
            label={t("otherApps.quickConnectLabel")}
            checked={save.isPending ? (save.variables ?? settings.data.quick_connect) : settings.data.quick_connect}
            disabled={save.isPending}
            hint={settings.data.quick_connect ? t("otherApps.quickConnectOnHint") : t("otherApps.quickConnectOffHint")}
            onChange={(on) => save.mutate(on)}
          />
          {save.error != null && <Problem error={asError(save.error)} />}
        </Section>
      )}
      <LaterNote>{t("otherApps.later")}</LaterNote>
    </div>
  );
}
