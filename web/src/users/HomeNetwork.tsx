// Settings → Users → Home network: which accounts live with the server,
// for all accounts at once; their profiles cast to the home network's TVs.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { api, call, type Me } from "../api";
import type { Account } from "../account/data";
import { Face } from "../signin/Face";
import { AreaHead, asError, Section, useSay } from "../settings/common";
import { Problem, Skeleton, Switch } from "../ui";
import { accountsQuery, mainOf, mayManage, nameOf, rank } from "./data";
import { UsersTabs } from "./parts";

export function HomeNetwork({ me }: { me: Me }) {
  return (
    <div className="flex flex-col gap-section">
      <AreaHead area="users" />
      <div className="flex flex-col gap-6 [&>section:nth-child(2)]:border-t-0 [&>section:nth-child(2)]:pt-0">
        {/* The tabs' own rule stands for the first section's. */}
        <UsersTabs />
        <HomeAccounts me={me} />
      </div>
    </div>
  );
}

function HomeAccounts({ me }: { me: Me }) {
  const { t } = useTranslation("users");
  const accounts = useQuery(accountsQuery);
  const [saved, setSaved] = useState(false);
  const list = (accounts.data ?? [])
    .filter((a) => !a.disabled)
    .sort((a, b) => rank(a) - rank(b) || nameOf(a).localeCompare(nameOf(b)));
  return (
    <Section id="users-home" title={t("homeNetwork")} saved={saved}>
      <p className="text-base text-ink-soft">{t("homeTab.homeLine")}</p>
      {accounts.error && !accounts.data && <Problem error={accounts.error} retry={() => void accounts.refetch()} />}
      {accounts.isPending && <Skeleton className="h-32 w-full" />}
      <ul className="flex flex-col">
        {list.map((account) => (
          <li key={account.id} className="border-b border-line py-2 last:border-b-0">
            <HomeRow
              account={account}
              manage={mayManage(me, account)}
              onSaved={() => setSaved(true)}
              onSaving={() => setSaved(false)}
            />
          </li>
        ))}
      </ul>
    </Section>
  );
}

function HomeRow({
  account,
  manage,
  onSaved,
  onSaving,
}: {
  account: Account;
  manage: boolean;
  onSaved: () => void;
  onSaving: () => void;
}) {
  const { t } = useTranslation("users");
  const client = useQueryClient();
  const say = useSay();
  const main = mainOf(account);
  const name = nameOf(account);
  const owners = main?.role === "owner";
  const change = useMutation({
    mutationFn: (home: boolean) =>
      call(api.PATCH("/api/v1/accounts/{id}", { params: { path: { id: account.id } }, body: { home } })),
    onSuccess: (answer) => {
      // The list holds the answer at once, so the switch doesn't flip back while it's fetched.
      client.setQueryData<Account[]>(accountsQuery.queryKey, (was) =>
        was?.map((a) => (a.id === answer.id ? answer : a)),
      );
      void client.invalidateQueries({ queryKey: ["accounts"] });
      onSaved();
      say(answer.home ? t("home.onSaid", { name }) : t("home.offSaid", { name }));
    },
  });
  return (
    <div className="flex items-center gap-3">
      {main && (
        <Face
          id={main.id}
          name={main.name}
          picture={main.picture}
          className="size-[30px] text-[13px] ring-2 ring-paper"
        />
      )}
      <Switch
        className="flex-1"
        label={owners ? t("homeTab.ownerAlways", { name }) : name}
        name={t("homeTab.homeNamed", { name })}
        checked={change.isPending ? Boolean(change.variables) : account.home}
        disabled={owners || !manage || change.isPending}
        hint={change.error ? asError(change.error).message : undefined}
        onChange={(on) => {
          onSaving();
          change.mutate(on);
        }}
      />
    </div>
  );
}
