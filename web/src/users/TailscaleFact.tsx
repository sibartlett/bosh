// An account's Tailscale link, under "Signing in" on its page in Settings →
// Users (mockups/web/sign-on.js, accountFacts): the Tailscale user it's
// linked to, which an administrator who manages it can unlink (a lost
// phone's), with or without signing out the browsers it signed in.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useId, useState } from "react";
import { Trans, useTranslation } from "react-i18next";
import { api, call } from "../api";
import type { Account } from "../account/data";
import { useSay } from "../settings/common";
import { AskFirst, Button } from "../ui";
import { nameOf } from "./data";
import { tailscaleSettingsQuery } from "./SignInTab";

export function TailscaleFact({ account, manage, own }: { account: Account; manage: boolean; own: boolean }) {
  const { t } = useTranslation("users");
  const client = useQueryClient();
  const say = useSay();
  const settings = useQuery(tailscaleSettingsQuery);
  const linksKey = ["accounts", account.id, "links"];
  const links = useQuery({
    queryKey: linksKey,
    queryFn: () => call(api.GET("/api/v1/accounts/{id}/links", { params: { path: { id: account.id } } })),
  });
  const [asking, setAsking] = useState(false);
  const [out, setOut] = useState(false);
  const outHint = useId();
  const name = nameOf(account);
  const link = links.data?.find((l) => l.kind === "tailscale");
  const unlink = useMutation({
    mutationFn: (provider: string) =>
      call(
        api.DELETE("/api/v1/accounts/{id}/links/{provider}", {
          params: { path: { id: account.id, provider }, query: { sign_out: out } },
        }),
      ),
    onSuccess: (answer) => {
      setAsking(false);
      say(
        answer.signed_out > 0
          ? t("tailscaleFact.unlinkedOut", { name, count: answer.signed_out })
          : t("tailscaleFact.unlinked", { name }),
      );
      void client.invalidateQueries({ queryKey: linksKey });
      void client.invalidateQueries({ queryKey: tailscaleSettingsQuery.queryKey });
    },
  });
  // Shown while signing in with Tailscale is on, or the account is still linked.
  if (!link && !settings.data?.enabled) return null;
  return (
    <div className="contents">
      <dt className="text-ink-soft">{t("tailscale.title")}</dt>
      <dd className="flex flex-wrap items-center gap-x-3 gap-y-1">
        {link ? (
          <>
            <span>
              <Trans
                t={t}
                i18nKey="tailscaleFact.linkedTo"
                values={{ login: link.name }}
                components={{ mono: <span className="font-mono [overflow-wrap:anywhere]" /> }}
              />
            </span>
            {manage && !account.disabled && (
              <Button
                kind="quiet"
                aria-label={t("tailscaleFact.unlinkFrom", { login: link.name, name })}
                onClick={() => {
                  setOut(false);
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
          <AskFirst
            title={t("tailscaleFact.unlinkTitle")}
            confirm={t("tailscaleFact.unlinkConfirm")}
            kind="primary"
            busy={unlink.isPending && t("tailscaleFact.unlinking")}
            error={unlink.error}
            onConfirm={() => unlink.mutate(link.provider)}
            onCancel={() => setAsking(false)}
          >
            <p>{t("tailscaleFact.unlinkBody", { name })}</p>
            {link.sessions > 0 && (
              <label className="mt-4 flex cursor-pointer items-start gap-3 rounded-md bg-sunken px-4 py-3.5">
                <input
                  type="checkbox"
                  checked={out}
                  onChange={(event) => setOut(event.target.checked)}
                  aria-describedby={outHint}
                  className="mt-0.5 size-5 shrink-0 accent-primary"
                />
                <span className="flex flex-col gap-0.5">
                  <strong className="font-medium">
                    {own
                      ? t("tailscaleFact.signOutOwn", { count: link.sessions })
                      : t("tailscaleFact.signOut", { count: link.sessions })}
                  </strong>
                  <small id={outHint} className="text-sm leading-snug text-ink-soft">
                    {own ? t("tailscaleFact.thisOneStays") : t("tailscaleFact.otherwise", { name })}
                  </small>
                </span>
              </label>
            )}
          </AskFirst>
        )}
      </dd>
    </div>
  );
}
