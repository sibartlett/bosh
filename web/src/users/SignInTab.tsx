// Settings → Users → Sign-in (specs/accounts.md#tailscale; mockups/web/sign-on.js,
// tailscaleSection): signing in with Tailscale, as Bosh reaches the
// `tailscaled` on the server's computer: its tailnet, the server's address
// on it, how many accounts are linked, and the owner's switch; or, where
// Bosh can't reach it, how to connect it, and Check again.
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Trans, useTranslation } from "react-i18next";
import { api, call, type Me } from "../api";
import { count } from "../format";
import { AreaHead, asError, Section, useSaving } from "../settings/common";
import { Badge, Button, Icon, Problem, Skeleton, Switch } from "../ui";
import { isOwner } from "./data";
import { UsersTabs } from "./parts";

export const tailscaleSettingsQuery = {
  queryKey: ["sign-in", "tailscale"],
  queryFn: () => call(api.GET("/api/v1/sign-in/providers/tailscale")),
};

export function SignInTab({ me }: { me: Me }) {
  return (
    <div className="flex flex-col gap-section">
      <AreaHead area="users" />
      <div className="flex flex-col gap-6 [&>section:nth-child(2)]:border-t-0 [&>section:nth-child(2)]:pt-0">
        {/* The tabs' own rule stands for the first section's. */}
        <UsersTabs />
        <TailscaleSection owner={isOwner(me)} />
      </div>
    </div>
  );
}

const mono = <span className="font-mono [overflow-wrap:anywhere]" />;

function TailscaleSection({ owner }: { owner: boolean }) {
  const { t } = useTranslation("users");
  const client = useQueryClient();
  const settings = useQuery(tailscaleSettingsQuery);
  const change = useSaving({
    mutationFn: (enabled: boolean) => call(api.PATCH("/api/v1/sign-in/providers/tailscale", { body: { enabled } })),
    said: (answer) => {
      client.setQueryData(tailscaleSettingsQuery.queryKey, answer);
      return answer.enabled ? t("tailscale.onSaid") : t("tailscale.offSaid");
    },
  });
  const now = settings.data;
  if (!now) {
    return (
      <Section id="users-tailscale" title={t("tailscale.title")}>
        {settings.error ? (
          <Problem error={asError(settings.error)} retry={() => void settings.refetch()} />
        ) : (
          <Skeleton className="h-32 w-full" />
        )}
      </Section>
    );
  }
  if (!now.reachable) {
    return (
      <Section id="users-tailscale" title={t("tailscale.title")}>
        <p className="text-base text-ink-soft">{t("tailscale.unreachable")}</p>
        <details className="group rounded-md bg-sunken px-4 py-3">
          <summary className="flex min-h-8 cursor-pointer list-none items-center gap-2 font-semibold text-ink [&::-webkit-details-marker]:hidden">
            {t("tailscale.how")}
            <Icon name="down" className="size-4 transition-transform group-open:rotate-180" />
          </summary>
          <div className="mt-2 flex flex-col items-start gap-3 text-base text-ink-soft">
            <p>
              <Trans
                t={t}
                i18nKey="tailscale.howBody"
                values={{ socket: "/var/run/tailscale/tailscaled.sock" }}
                components={{ mono }}
              />
            </p>
            {now.socket && (
              <p>
                <Trans t={t} i18nKey="tailscale.looksAt" values={{ socket: now.socket }} components={{ mono }} />
              </p>
            )}
            {owner && (
              <Button
                kind="secondary"
                busy={settings.isFetching && t("tailscale.checking")}
                onClick={() => void settings.refetch()}
              >
                {t("tailscale.checkAgain")}
              </Button>
            )}
          </div>
        </details>
      </Section>
    );
  }
  const on = change.isPending ? Boolean(change.variables) : now.enabled;
  return (
    <Section
      id="users-tailscale"
      title={t("tailscale.title")}
      saved={change.saved}
      badge={now.enabled ? <Badge tone="ok">{t("tailscale.on")}</Badge> : <Badge>{t("tailscale.off")}</Badge>}
    >
      <dl className="grid gap-x-6 gap-y-3 text-base sm:grid-cols-[12rem_1fr]">
        {now.tailnet && (
          <>
            <dt className="text-ink-soft">{t("tailscale.tailnet")}</dt>
            <dd className="[overflow-wrap:anywhere]">{now.tailnet}</dd>
          </>
        )}
        {now.address && (
          <>
            <dt className="text-ink-soft">{t("tailscale.address")}</dt>
            <dd className="font-mono [overflow-wrap:anywhere]">{now.address}</dd>
          </>
        )}
        {now.enabled && (
          <>
            <dt className="text-ink-soft">{t("tailscale.linked")}</dt>
            <dd>{t("tailscale.accounts", { count: now.linked, n: count(now.linked) })}</dd>
          </>
        )}
      </dl>
      <Switch
        label={t("tailscale.switch")}
        hint={change.error ? asError(change.error).message : t("tailscale.switchHint")}
        checked={on}
        disabled={!owner || change.isPending}
        onChange={(enabled) => change.mutate(enabled)}
      />
    </Section>
  );
}
