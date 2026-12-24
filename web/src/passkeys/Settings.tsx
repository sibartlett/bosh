// Settings → Users → Sign-in → Passkeys (DESIGN.md#signing-in-safely,
// "Passkeys"; specs/accounts.md#passkeys): which address passkeys belong
// to, the owner's to choose, with how many were made at it. Until the
// server has an away address (SEC5), the choice is the address Settings is
// open at, where passkeys can work there. Choosing another asks first, as
// those made at the old name stop working.
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { api, type Me } from "../api";
import { asError, callWithReason, Section, useSaving } from "../settings/common";
import { strandedQuery } from "../sso/data";
import { signInOptionsQuery, signInSettingsQuery, type SignInSettings } from "../twoStep/data";
import { AskFirst, Choice, Problem, Skeleton } from "../ui";
import { isOwner, ownerName, accountsQuery } from "../users/data";
import { ownPasskeysQuery } from "./data";

/** This page's address, where passkeys can work at it: HTTPS at a domain name, or localhost. */
export function thisAddress(): { address: string; name: string } | null {
  const page = globalThis.location;
  if (!page) return null;
  const host = page.hostname.toLowerCase();
  const ip = /^\d{1,3}(\.\d{1,3}){3}$/.test(host) || host.includes(":") || host.startsWith("[");
  const secure =
    page.protocol === "https:" ? !ip && (host.includes(".") || host === "localhost") : host === "localhost";
  return secure ? { address: page.origin, name: host } : null;
}

export function PasskeysSettings({ me }: { me: Me }) {
  const { t } = useTranslation("users");
  const client = useQueryClient();
  const settings = useQuery(signInSettingsQuery);
  const accounts = useQuery(accountsQuery);
  const [asking, setAsking] = useState<{ address: string; name: string } | null>(null);
  const change = useSaving({
    mutationFn: (address: string) =>
      callWithReason(api.PATCH("/api/v1/sign-in/settings", { body: { passkeys_address: address } })),
    said: (answer: SignInSettings) => {
      client.setQueryData(signInSettingsQuery.queryKey, answer);
      void client.invalidateQueries({ queryKey: signInOptionsQuery.queryKey });
      void client.invalidateQueries({ queryKey: ownPasskeysQuery.queryKey });
      void client.invalidateQueries({ queryKey: ["me"] });
      void client.invalidateQueries({ queryKey: accountsQuery.queryKey });
      // Who the single sign-on provider is the only way in for: passkeys made elsewhere stopped working.
      void client.invalidateQueries({ queryKey: strandedQuery.queryKey });
      return t("passkeys.saved", { name: answer.passkeys?.name });
    },
  });
  const now = settings.data;
  if (!now)
    return (
      <Section id="users-passkeys" title={t("passkeys.title")}>
        {settings.error ? (
          <Problem error={asError(settings.error)} retry={() => void settings.refetch()} />
        ) : (
          <Skeleton className="h-24 w-full" />
        )}
      </Section>
    );
  const owner = isOwner(me);
  const here = thisAddress();
  const chosen = now.passkeys ?? null;
  const madeAt = (name: string) => now.passkeys_made_at.find((m) => m.name === name)?.count ?? 0;
  // The address chosen, and this one where it's another.
  const options = [...(chosen ? [chosen] : []), ...(here && here.address !== chosen?.address ? [here] : [])];
  const value = change.isPending ? (change.variables ?? "") : (chosen?.address ?? "");
  const choose = (address: string) => {
    const to = options.find((o) => o.address === address);
    if (!to || address === chosen?.address) return;
    // Nothing made yet, nothing stops: saved at once.
    if (!chosen || madeAt(chosen.name) === 0) change.mutate(address);
    else setAsking(to);
  };
  const ownersName = ownerName(accounts.data) ?? t("theOwner");
  return (
    <Section id="users-passkeys" title={t("passkeys.title")} saved={change.saved}>
      {options.length === 0 ? (
        <p className="max-w-[36rem] text-base [text-wrap:pretty] text-ink-soft">{t("passkeys.needHttps")}</p>
      ) : (
        <>
          <Choice
            legend={t("passkeys.belongTo")}
            value={value}
            disabled={!owner || change.isPending}
            describedBy="users-passkeys-hint"
            onChange={choose}
            options={options.map((o) => ({
              value: o.address,
              label: <span className="font-mono [overflow-wrap:anywhere]">{o.name}</span>,
              line: o.address === here?.address ? t("passkeys.thisAddress") : t("passkeys.chosenAddress"),
            }))}
          />
          <p id="users-passkeys-hint" className="max-w-[40rem] text-sm [text-wrap:pretty] text-muted">
            {chosen ? t("passkeys.hint", { count: madeAt(chosen.name), name: chosen.name }) : t("passkeys.hintNone")}
            {!here && ` ${t("passkeys.domainOnly")}`}
            {!owner && ` ${t("safety.ownerChanges", { owner: ownersName })}`}
          </p>
          {change.error && <Problem error={asError(change.error)} />}
        </>
      )}
      {asking && chosen && (
        <AskFirst
          title={t("passkeys.moveTitle", { name: asking.name })}
          confirm={t("passkeys.move")}
          onConfirm={() => {
            change.mutate(asking.address);
            setAsking(null);
          }}
          onCancel={() => setAsking(null)}
        >
          <p>{t("passkeys.moveBody", { count: madeAt(chosen.name), was: chosen.name, to: asking.name })}</p>
        </AskFirst>
      )}
    </Section>
  );
}
