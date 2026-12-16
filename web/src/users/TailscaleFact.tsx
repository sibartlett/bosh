// An account's Tailscale link, under "Signing in" on its page in Settings →
// Users (mockups/web/sign-on.js, accountFacts): the Tailscale user it's
// linked to, which an administrator who manages it can unlink (a lost
// phone's), with or without signing out the browsers it signed in.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Trans, useTranslation } from "react-i18next";
import { api, call } from "../api";
import type { Account } from "../account/data";
import { UnlinkAsk } from "../account/parts";
import { useSay } from "../settings/common";
import { Button, mono } from "../ui";
import { accountLinksQuery, nameOf, tailscaleSettingsQuery } from "./data";

export function TailscaleFact({ account, manage, own }: { account: Account; manage: boolean; own: boolean }) {
  const { t } = useTranslation("users");
  const client = useQueryClient();
  const say = useSay();
  const settings = useQuery(tailscaleSettingsQuery);
  const linksQuery = accountLinksQuery(account.id);
  const links = useQuery(linksQuery);
  const [asking, setAsking] = useState(false);
  const name = nameOf(account);
  const link = links.data?.find((l) => l.kind === "tailscale");
  const unlink = useMutation({
    mutationFn: ({ provider, signOut }: { provider: string; signOut: boolean }) =>
      call(
        api.DELETE("/api/v1/accounts/{id}/links/{provider}", {
          params: { path: { id: account.id, provider }, query: { sign_out: signOut } },
        }),
      ),
    onSuccess: (answer) => {
      setAsking(false);
      say(
        answer.signed_out > 0
          ? t("tailscaleFact.unlinkedOut", { name, count: answer.signed_out })
          : t("tailscaleFact.unlinked", { name }),
      );
      void client.invalidateQueries({ queryKey: linksQuery.queryKey });
      void client.invalidateQueries({ queryKey: tailscaleSettingsQuery.queryKey });
    },
  });
  // Shown while signing in with Tailscale is on, or the account is still linked.
  if (!link && !settings.data?.enabled) return null;
  const [signOut, signOutHint] = own
    ? [t("tailscaleFact.signOutOwn", { count: link?.sessions ?? 0 }), t("tailscaleFact.thisOneStays")]
    : [t("tailscaleFact.signOut", { count: link?.sessions ?? 0 }), t("tailscaleFact.otherwise", { name })];
  return (
    <div className="contents">
      <dt className="text-ink-soft">{t("tailscale.title")}</dt>
      <dd className="flex flex-wrap items-center gap-x-3 gap-y-1">
        {link ? (
          <>
            <span>
              <Trans t={t} i18nKey="tailscaleFact.linkedTo" values={{ login: link.name }} components={{ mono }} />
            </span>
            {manage && !account.disabled && (
              <Button
                kind="quiet"
                aria-label={t("tailscaleFact.unlinkFrom", { login: link.name, name })}
                onClick={() => {
                  unlink.reset();
                  setAsking(true);
                }}
              >
                {t("tailscaleFact.unlink")}
              </Button>
            )}
          </>
        ) : (
          t("tailscaleFact.notLinked")
        )}
        {asking && link && (
          <UnlinkAsk
            title={t("tailscaleFact.unlinkTitle")}
            confirm={t("tailscaleFact.unlinkConfirm")}
            busy={unlink.isPending && t("tailscaleFact.unlinking")}
            error={unlink.error}
            sessions={link.sessions}
            signOut={{ label: signOut, hint: signOutHint }}
            onConfirm={(signOut) => unlink.mutate({ provider: link.provider, signOut })}
            onCancel={() => setAsking(false)}
          >
            <p>{t("tailscaleFact.unlinkBody", { name })}</p>
          </UnlinkAsk>
        )}
      </dd>
    </div>
  );
}
