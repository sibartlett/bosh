// What Settings → Users' pages share: the area's tabs, the role, two-step
// and disabled pills (DESIGN.md#the-account-list), and adding a profile
// to an account, which starts at its main profile's limits and opens the
// new profile's page to narrow them.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link, NavLink, useNavigate } from "react-router";
import { api, call } from "../api";
import type { Account, Role } from "../account/data";
import { useHeldOpen } from "../account/parts";
import { count } from "../format";
import { aboutFields, AreaHead, asError, fieldError } from "../settings/common";
import { Badge, Button, cx, Dialog, DialogCancel, Field, Icon, Problem } from "../ui";
import { useActiveTab } from "../ui/useActiveTab";
import { invitationsQuery, mainOf, nameOf } from "./data";

/** Accounts, Invitations (with how many wait), Sign-in and home. */
export function UsersTabs() {
  const { t } = useTranslation("users");
  const invitations = useQuery(invitationsQuery);
  const waiting = invitations.data?.filter((i) => i.state === "waiting").length ?? 0;
  const tabs = [
    { to: "/settings/users", label: t("tabs.accounts") },
    { to: "/settings/users/invitations", label: t("tabs.invitations"), count: waiting },
    { to: "/settings/users/home", label: t("homeNetwork") },
    { to: "/settings/users/sign-in", label: t("tabs.signIn") },
  ];
  // On a phone the row scrolls sideways: the current tab is kept in sight.
  const nav = useActiveTab();
  return (
    <nav ref={nav} aria-label={t("tabs.label")} className="tabs flex flex-wrap gap-1 border-b border-line">
      {tabs.map((tab) => (
        <NavLink
          key={tab.to}
          to={tab.to}
          end
          className={({ isActive }) =>
            cx(
              "-mb-px inline-flex min-h-11 items-center gap-2 border-b-2 px-3 text-md no-underline",
              isActive
                ? "border-primary font-semibold text-primary-strong"
                : "border-transparent text-ink-soft hover:text-ink",
            )
          }
        >
          {tab.label}
          {tab.count ? (
            <Badge tone="state">
              <span aria-hidden="true">{count(tab.count)}</span>
              <span className="sr-only">{t("tabs.waiting", { count: tab.count })}</span>
            </Badge>
          ) : null}
        </NavLink>
      ))}
    </nav>
  );
}

/** A tab of Settings → Users with only its own sections: the area's heading, the tabs, then them. */
export function UsersTabPage({
  children,
  notice,
  guide,
}: {
  children: ReactNode;
  notice?: ReactNode;
  guide?: "sign-in";
}) {
  return (
    <div className="flex flex-col gap-section">
      <AreaHead area="users" guide={guide} />
      {notice}
      <div className="flex flex-col gap-6 [&>section:nth-child(2)]:border-t-0 [&>section:nth-child(2)]:pt-0">
        {/* The tabs' own rule stands for the first section's. */}
        <UsersTabs />
        {children}
      </div>
    </div>
  );
}

/** Owner or Administrator; members have none. */
export function RolePill({ role, always }: { role: Role; always?: boolean }) {
  const { t } = useTranslation("common");
  if (role === "member" && !always) return null;
  return (
    <span
      className={cx(
        "inline-flex items-center rounded-full px-2 py-0.5 text-2xs leading-4 font-bold",
        role === "owner"
          ? "bg-tint text-primary-strong"
          : role === "administrator"
            ? "bg-tint-soft text-primary-strong"
            : "bg-well text-ink-soft",
      )}
    >
      {t(`roles.${role}`)}
    </span>
  );
}

export function TwoStepPill() {
  const { t } = useTranslation("users");
  return (
    <span className="inline-flex items-center gap-1 rounded-full border border-line px-2 py-0.5 text-2xs leading-4 font-bold text-ink-soft">
      <Icon name="lock" className="size-3" />
      {t("twoStep")}
    </span>
  );
}

export function DisabledPill() {
  const { t } = useTranslation("users");
  return <Badge tone="away">{t("disabled")}</Badge>;
}

/** "Home network", with a house: never "home" alone, which is the product's first page. */
export function HomeNetwork() {
  const { t } = useTranslation("users");
  return (
    <span className="inline-flex items-center gap-1 whitespace-nowrap">
      <Icon name="home" className="size-3.5" />
      {t("homeNetwork")}
    </span>
  );
}

/** A heading's line for one account or profile: pills and quiet facts. */
export function SubLine({ children }: { children: ReactNode }) {
  return <p className="flex flex-wrap items-center gap-x-2 gap-y-1 text-base text-ink-soft">{children}</p>;
}

/**
 * Adding a profile to an account (DESIGN.md#the-account-list): it starts
 * at the main profile's limits, and the dialog says so; under an
 * administrator that's every library and rating, so it says to narrow
 * them on the next page, which it opens.
 */
export function AddProfileDialog({ account, onClose }: { account: Account; onClose: () => void }) {
  const { t } = useTranslation("users");
  const client = useQueryClient();
  const navigate = useNavigate();
  const [name, setName] = useState("");
  const [problem, setProblem] = useState<string | undefined>();
  const main = mainOf(account);
  const owner = nameOf(account);
  const add = useMutation({
    mutationFn: (value: string) =>
      call(api.POST("/api/v1/accounts/{id}/profiles", { params: { path: { id: account.id } }, body: { name: value } })),
    onSuccess: async (profile) => {
      // Its page opens knowing it, not from what was cached.
      await client.invalidateQueries({ queryKey: ["accounts"] });
      navigate(`/settings/users/a/${account.id}/${profile.id}`, {
        state: { flash: t("addProfile.added", { name: profile.name }) },
      });
    },
  });
  const held = useHeldOpen(add.isPending, onClose);
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const value = name.trim();
    if (!value) {
      setProblem(t("addProfile.nameNeeded"));
      const input = event.currentTarget.querySelector("input");
      requestAnimationFrame(() => input?.focus());
      return;
    }
    setProblem(undefined);
    add.mutate(value);
  };
  return (
    <Dialog
      key={held.key}
      open
      onClose={held.onClose}
      title={t("addProfile.title", { name: owner })}
      editor={{ saving: add.isPending }}
    >
      <div className="flex flex-col gap-2 text-base text-ink-soft">
        <p>
          {t("addProfile.line", { name: owner })}{" "}
          {main?.role === "member"
            ? t("addProfile.limitsMember", { name: owner })
            : t("addProfile.limitsAdmin", { name: owner })}
        </p>
        <p>
          {t("addProfile.orInvite")}{" "}
          <Link to="/settings/users/invitations/new" className="font-semibold text-primary-strong">
            {t("addProfile.invite")}
          </Link>
        </p>
      </div>
      <form noValidate onSubmit={submit} className="flex flex-col gap-4">
        <Field
          label={t("addProfile.name")}
          autoComplete="off"
          maxLength={64}
          autoFocus
          value={name}
          error={problem ?? fieldError(add.error, "name")}
          onChange={(event) => setName(event.target.value)}
        />
        {add.error && !aboutFields(add.error) && <Problem error={asError(add.error)} />}
        <div className="flex flex-wrap justify-end gap-3">
          <DialogCancel kind="quiet">{t("cancel")}</DialogCancel>
          <Button type="submit" kind="primary" busy={add.isPending && t("addProfile.adding")}>
            {t("addProfile.confirm")}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}
