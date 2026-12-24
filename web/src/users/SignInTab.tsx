// Settings → Users → Sign-in (specs/accounts.md#single-sign-on; mockups/web/sign-on.js):
// two-step sign-in (twoStep/SettingsSections), where passkeys belong
// (passkeys/Settings), the provider's sections
// (sso/SettingsSignIn), password sign-in while a provider is set up, then signing in with
// Tailscale (tailscaleSection), as Bosh reaches the `tailscaled` on the
// server's computer: its tailnet, the server's address on it, how many
// accounts are linked, and the owner's switch; or, where Bosh can't reach
// it, how to connect it, and Check again.
import { useQuery, useQueryClient } from "@tanstack/react-query";
import type { ReactNode } from "react";
import { Trans, useTranslation } from "react-i18next";
import { api, call, type Me } from "../api";
import { count } from "../format";
import { asError, Section, useFlash, useSaving } from "../settings/common";
import { strandedQuery } from "../sso/data";
import { ProviderSections } from "../sso/SettingsSignIn";
import { signInOptionsQuery, signInSettingsQuery } from "../twoStep/data";
import { PasskeysSettings } from "../passkeys/Settings";
import { PasswordSettings, TwoStepSettings } from "../twoStep/SettingsSections";
import { Badge, Button, Icon, mono, Notice, Problem, Skeleton, Switch } from "../ui";
import { isOwner, tailscaleSettingsQuery } from "./data";
import { UsersTabPage } from "./parts";

export function SignInTab({ me }: { me: Me }) {
  // Back from the provider's form, what it saved: its own words are given to the live region too.
  const flash = useFlash();
  return (
    <UsersTabPage guide="sign-in" notice={flash && <Notice tone="good" title={flash} live={false} />}>
      <TwoStepSettings me={me} />
      <PasskeysSettings me={me} />
      <ProviderSections me={me} />
      <PasswordSettings me={me} />
      <TailscaleSection owner={isOwner(me)} />
    </UsersTabPage>
  );
}

function TailscaleSection({ owner }: { owner: boolean }) {
  const { t } = useTranslation("users");
  const client = useQueryClient();
  const settings = useQuery(tailscaleSettingsQuery);
  // Who the single sign-on provider is the only way in for depends on whether Tailscale works.
  const whoItLetsIn = () => void client.invalidateQueries({ queryKey: strandedQuery.queryKey });
  const change = useSaving({
    mutationFn: (enabled: boolean) => call(api.PATCH("/api/v1/sign-in/providers/tailscale", { body: { enabled } })),
    said: (answer) => {
      client.setQueryData(tailscaleSettingsQuery.queryKey, answer);
      // Turned off, password sign-in may be on again for someone who signed in only with it.
      void client.invalidateQueries({ queryKey: signInSettingsQuery.queryKey });
      void client.invalidateQueries({ queryKey: signInOptionsQuery.queryKey });
      whoItLetsIn();
      return answer.enabled ? t("tailscale.onSaid") : t("tailscale.offSaid");
    },
  });
  const now = settings.data;
  const toggle = now && (
    <Switch
      label={t("tailscale.switch")}
      hint={change.error ? asError(change.error).message : t("tailscale.switchHint")}
      checked={change.isPending ? Boolean(change.variables) : now.enabled}
      disabled={!owner || change.isPending}
      onChange={(enabled) => change.mutate(enabled)}
    />
  );
  let body: ReactNode;
  if (!now) {
    body = settings.error ? (
      <Problem error={asError(settings.error)} retry={() => void settings.refetch()} />
    ) : (
      <Skeleton className="h-32 w-full" />
    );
  } else if (!now.reachable) {
    body = (
      <>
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
                values={{ socket: "/var/run/tailscale" }}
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
                onClick={() => {
                  void settings.refetch();
                  whoItLetsIn();
                }}
              >
                {t("tailscale.checkAgain")}
              </Button>
            )}
          </div>
        </details>
        {/* Left on while Tailscale can't be reached, it can still be turned
            off, and the switch stays where it was once it is. */}
        {(now.enabled || change.status !== "idle") && toggle}
      </>
    );
  } else {
    body = (
      <>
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
        {now.moved && (
          <Notice tone="caution" title={t("tailscale.moved")}>
            {t("tailscale.movedBody")}
          </Notice>
        )}
        {toggle}
      </>
    );
  }
  const badge =
    now?.reachable &&
    (now.enabled && !now.moved ? <Badge tone="ok">{t("tailscale.on")}</Badge> : <Badge>{t("tailscale.off")}</Badge>);
  return (
    <Section id="users-tailscale" title={t("tailscale.title")} saved={change.saved} badge={badge || undefined}>
      {body}
    </Section>
  );
}
