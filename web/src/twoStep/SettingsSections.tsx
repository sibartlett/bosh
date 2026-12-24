// Settings → Users → Sign-in (DESIGN.md#signing-in-safely,
// mockups/web/sign-in-safety.js `settingsSections`, `passwordSection`):
// Two-step sign-in, with how many accounts with a password have a second
// step and Require it of everyone (asked first, naming who it signs out);
// and, after the provider's sections, while one is set up, Password
// sign-in, the owner's to turn off once everyone else has another way in.
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Fragment, useState, type ReactNode } from "react";
import { Trans, useTranslation } from "react-i18next";
import { Link } from "react-router";
import { api, type Me } from "../api";
import { andList } from "../format";
import { locale } from "../i18n";
import { asError, callWithReason, Section, useSaving } from "../settings/common";
import { providerQuery } from "../sso/data";
import { AskFirst, Badge, Button, Dialog, Problem, Skeleton, Switch } from "../ui";
import { accountsQuery, isOwner, ownerName } from "../users/data";
import { signInOptionsQuery, signInSettingsQuery, type SignInSettings } from "./data";
import { RecoveryCodes } from "./RecoveryCodes";

const linkClass = "font-medium text-primary-strong hover:underline";

/** A change to how people sign in: its answer kept at once, and what follows from it asked again. */
function useChange(said: (answer: SignInSettings) => string) {
  const client = useQueryClient();
  return useSaving({
    mutationFn: (body: { two_step_required?: boolean; password_sign_in?: boolean }) =>
      callWithReason(api.PATCH("/api/v1/sign-in/settings", { body })),
    said: (answer: SignInSettings) => {
      client.setQueryData(signInSettingsQuery.queryKey, answer);
      void client.invalidateQueries({ queryKey: accountsQuery.queryKey });
      void client.invalidateQueries({ queryKey: signInOptionsQuery.queryKey });
      return said(answer);
    },
  });
}

export function TwoStepSettings({ me }: { me: Me }) {
  const { t } = useTranslation(["users", "signin"]);
  const settings = useQuery(signInSettingsQuery);
  const accounts = useQuery(accountsQuery);
  // Asked once it can say whose passkeys become their second step, or that can't be read.
  const [asking, setAsking] = useState<"waiting" | "open" | null>(null);
  if (asking === "waiting" && (accounts.data || !accounts.isFetching)) setAsking("open");
  // Requiring it turned on this administrator's own, with their passkeys: their codes, shown once.
  const [codes, setCodes] = useState<string[] | null>(null);
  const change = useChange((answer) => {
    if (answer.recovery_codes?.length) setCodes(answer.recovery_codes);
    return answer.two_step_required ? t("safety.requiredSaid") : t("safety.notRequiredSaid");
  });
  const now = settings.data;
  if (!now)
    return (
      <Section id="users-two-step" title={t("safety.twoStep")}>
        {settings.error ? (
          <Problem error={asError(settings.error)} retry={() => void settings.refetch()} />
        ) : (
          <Skeleton className="h-28 w-full" />
        )}
      </Section>
    );
  const missing = now.without_second_step;
  const usingPasskeys = accounts.data?.filter((a) => a.password && !a.two_step && a.passkeys > 0).length ?? 0;
  // Requiring it starts with one's own: an administrator without a second step can't.
  const mine = me.account.second_step;
  const required = change.isPending ? Boolean(change.variables?.two_step_required) : now.two_step_required;
  const require = () => {
    setAsking(null);
    change.mutate({ two_step_required: true });
  };
  return (
    <Section
      id="users-two-step"
      title={t("safety.twoStep")}
      saved={change.saved}
      badge={now.two_step_required ? <Badge tone="ok">{t("safety.required")}</Badge> : undefined}
    >
      <dl className="grid gap-x-6 gap-y-3 text-base sm:grid-cols-[12rem_1fr]">
        <dt className="text-ink-soft">{t("safety.withSecond")}</dt>
        <dd className="flex flex-wrap items-baseline gap-x-3 gap-y-1">
          {t("safety.ofWithPassword", { count: now.with_password, n: now.with_second_step })}
          {missing.length > 0 && (
            <Link to="/settings/users" state={{ filter: "no-two-step" }} className={`tap-room ${linkClass}`}>
              {t("safety.seeWho")}
            </Link>
          )}
        </dd>
      </dl>
      <Switch
        label={t("safety.require")}
        checked={required}
        disabled={change.isPending || (!mine && !now.two_step_required)}
        hint={
          change.error ? (
            asError(change.error).message
          ) : mine || now.two_step_required ? (
            t("safety.requireHint")
          ) : (
            <Trans
              t={t}
              i18nKey="safety.yoursFirst"
              components={{ go: <Link to="/account/sign-in" className={`tap-line ${linkClass}`} /> }}
            />
          )
        }
        onChange={(on) => {
          if (!on) return change.mutate({ two_step_required: false });
          if (accounts.isError) void accounts.refetch();
          setAsking("waiting");
        }}
      />
      {asking === "open" && (
        <AskFirst
          title={t("safety.requireTitle")}
          confirm={t("safety.requireIt")}
          kind="primary"
          onConfirm={require}
          onCancel={() => setAsking(null)}
        >
          <p>
            {missing.length
              ? t("safety.signsOut", { count: missing.length, names: andList(missing.map((a) => a.name)) })
              : t("safety.nobodyOut")}
          </p>
          {usingPasskeys > 0 && <p className="mt-3">{t("safety.usePasskeys", { count: usingPasskeys })}</p>}
        </AskFirst>
      )}
      {codes && (
        <Dialog open onClose={() => setCodes(null)} title={t("safety.yourCodesTitle")}>
          <p className="text-base text-ink-soft">{t("safety.yourCodesLede")}</p>
          <RecoveryCodes
            codes={codes}
            done={
              <Button kind="primary" onClick={() => setCodes(null)}>
                {t("signin:twoStep.codes.kept")}
              </Button>
            }
          />
        </Dialog>
      )}
    </Section>
  );
}

/** Password sign-in, while a provider is set up: after the provider's sections, which it depends on. */
export function PasswordSettings({ me }: { me: Me }) {
  const { t } = useTranslation("users");
  const settings = useQuery(signInSettingsQuery);
  const provider = useQuery(providerQuery);
  const accounts = useQuery(accountsQuery);
  const [asking, setAsking] = useState(false);
  const name = provider.data?.name;
  const change = useChange((answer) =>
    answer.password_sign_in ? t("safety.passwordsOnSaid") : t("safety.passwordsOffSaid", { provider: name }),
  );
  const now = settings.data;
  // Nothing to turn off without a provider, unless it's off already.
  if (!now || !name) return null;
  const owner = isOwner(me);
  const ownersName = ownerName(accounts.data) ?? t("theOwner");
  const blocked = now.password_only;
  const on = change.isPending ? change.variables?.password_sign_in !== false : now.password_sign_in;
  const held = now.password_sign_in && (blocked.length > 0 || !now.provider_on);
  const hint = !now.provider_on ? (
    t("safety.providerFirst", { provider: name })
  ) : now.password_sign_in && blocked.length ? (
    <Trans
      t={t}
      i18nKey="safety.passwordOnly"
      count={blocked.length}
      values={{ provider: name }}
      components={{ names: <NameLinks accounts={blocked} /> }}
    />
  ) : (
    t(owner ? "safety.whenOffYours" : "safety.whenOff", { provider: name, owner: ownersName })
  );
  const turnOff = () => {
    setAsking(false);
    change.mutate({ password_sign_in: false });
  };
  return (
    <Section
      id="users-passwords"
      title={t("safety.passwords")}
      saved={change.saved}
      badge={now.password_sign_in ? undefined : <Badge>{t("safety.off")}</Badge>}
    >
      <Switch
        label={t("safety.passwordSwitch")}
        checked={on}
        disabled={!owner || change.isPending || held}
        hint={
          change.error ? (
            asError(change.error).message
          ) : (
            <>
              {hint}
              {!owner && ` ${t("safety.ownerChanges", { owner: ownersName })}`}
            </>
          )
        }
        onChange={(next) => (next ? change.mutate({ password_sign_in: true }) : setAsking(true))}
      />
      {asking && (
        <AskFirst
          title={t("safety.offTitle")}
          confirm={t("safety.turnItOff")}
          kind="primary"
          onConfirm={turnOff}
          onCancel={() => setAsking(false)}
        >
          <p>{t("safety.offBody", { provider: name })}</p>
          <p className="mt-3">{t("safety.offHome", { provider: name })}</p>
        </AskFirst>
      )}
    </Section>
  );
}

/** "Jo, Sam and Ana", each a link to the account's page; what Trans gives it as children is ignored. */
function NameLinks({ accounts }: { accounts: { id: string; name: string }[]; children?: ReactNode }) {
  const parts = new Intl.ListFormat([locale()], { type: "conjunction" }).formatToParts(accounts.map((a) => a.id));
  return (
    <>
      {parts.map((part, n) =>
        part.type === "element" ? (
          <Link key={part.value} to={`/settings/users/a/${part.value}`} className={`tap-line ${linkClass}`}>
            {accounts.find((a) => a.id === part.value)?.name}
          </Link>
        ) : (
          <Fragment key={n}>{part.value}</Fragment>
        ),
      )}
    </>
  );
}
