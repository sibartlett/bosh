// An account's Tailscale link, under "Signing in" on its page in Settings →
// Users (mockups/web/sign-on.js, accountFacts): the Tailscale user it's
// linked to, which an administrator who manages it can unlink (a lost
// phone's), with or without signing out the browsers it signed in. Your
// own is unlinked in Account → Sign-in, as your own password is changed.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type ReactNode } from "react";
import { Link } from "react-router";
import { Trans, useTranslation } from "react-i18next";
import { api, call, Failure } from "../api";
import { ownSignInQuery, type Account } from "../account/data";
import { UnlinkAsk } from "../account/parts";
import { useSay } from "../settings/common";
import { asError, Button, mono, Problem } from "../ui";
import { accountLinksQuery, nameOf, tailscaleSettingsQuery } from "./data";

export function TailscaleFact(props: { account: Account; manage: boolean; own: boolean; ownMain: boolean }) {
  return props.own ? <OwnFact ownMain={props.ownMain} /> : <TheirFact {...props} />;
}

/** Your own account's link, as Account → Sign-in has it: only the main profile reads it there. */
function OwnFact({ ownMain }: { ownMain: boolean }) {
  const { t } = useTranslation("users");
  const settings = useQuery(tailscaleSettingsQuery);
  const own = useQuery({ ...ownSignInQuery, enabled: ownMain });
  const link = own.data?.links.find((l) => l.kind === "tailscale");
  if (!own.data || (!link && !settings.data?.enabled)) return null;
  return (
    <Fact
      linked={link?.name}
      action={
        <Link to="/account/sign-in" className="tap-room font-semibold text-primary-strong">
          {t("tailscaleFact.own")}
        </Link>
      }
    />
  );
}

/** A fact's term and what it says: linked to whom, or not. */
function Fact(props: { linked?: string; action?: ReactNode; problem?: ReactNode; children?: ReactNode }) {
  const { linked, action, problem, children } = props;
  const { t } = useTranslation("users");
  return (
    <div className="contents">
      <dt className="text-ink-soft">{t("tailscale.title")}</dt>
      <dd className="flex flex-wrap items-center gap-x-3 gap-y-1">
        {problem ??
          (linked ? (
            <>
              <span>
                <Trans t={t} i18nKey="tailscaleFact.linkedTo" values={{ login: linked }} components={{ mono }} />
              </span>
              {action}
            </>
          ) : (
            t("tailscaleFact.notLinked")
          ))}
        {children}
      </dd>
    </div>
  );
}

function TheirFact({ account, manage }: { account: Account; manage: boolean }) {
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
  // Another administrator's links are the owner's to read: nothing is said;
  // nor while Tailscale sign-in has never been turned on.
  if (links.error instanceof Failure && links.error.reason === "owner_only") return null;
  if (links.error && settings.data?.provider) {
    return <Fact problem={<Problem error={asError(links.error)} retry={() => void links.refetch()} />} />;
  }
  // Shown while signing in with Tailscale is on, or the account is still linked.
  if (!links.data || (!link && !settings.data?.enabled)) return null;
  return (
    <Fact
      linked={link?.name}
      action={
        link &&
        manage &&
        !account.disabled && (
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
        )
      }
    >
      {asking && link && (
        <UnlinkAsk
          title={t("tailscaleFact.unlinkTitle")}
          confirm={t("tailscaleFact.unlinkConfirm")}
          busy={unlink.isPending && t("tailscaleFact.unlinking")}
          error={unlink.error}
          sessions={link.sessions}
          signOut={{
            label: t("tailscaleFact.signOut", { count: link.sessions }),
            hint: t("tailscaleFact.otherwise", { name }),
          }}
          onConfirm={(signOut) => unlink.mutate({ provider: link.provider, signOut })}
          onCancel={() => setAsking(false)}
        >
          <p>{t("tailscaleFact.unlinkBody", { name })}</p>
        </UnlinkAsk>
      )}
    </Fact>
  );
}
