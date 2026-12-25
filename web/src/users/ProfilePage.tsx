// One profile, for administrators: its role (making an administrator is
// the owner's alone, and a profile can't be one while its main profile is
// a member), handing over ownership (with the password), its PIN, its
// limits beside What … sees, and deleting it. A member's page is in the
// limits editor's three tabs (Sees, Can do, Profile, where the role, PIN
// and deleting are); one without limits is a single page.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useLayoutEffect, useRef, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { Navigate, useNavigate } from "react-router";
import { andList } from "../format";
import { api, call, Failure, type Me } from "../api";
import type { Account, Profile, Role } from "../account/data";
import { useHeldOpen } from "../account/parts";
import { LimitsEditor } from "../limits/LimitsEditor";
import { LimitsLayout, SeesPanel } from "../limits/SeesPanel";
import { LimitsTabs, tabOf, type LimitsTab } from "../limits/tabs";
import { AreaHead, asError, Section, useFlash, useSay } from "../settings/common";
import {
  AskFirst,
  Button,
  Dialog,
  DialogFoot,
  Field,
  Notice,
  Problem,
  Segmented,
  Skeleton,
  useErrorFocus,
} from "../ui";
import { accountsQuery, isOwner, mainOf, mayManage, nameOf, oneAccountQuery, ownerName } from "./data";
import { Nobody } from "./AccountPage";
import { RolePill, SubLine } from "./parts";
import { meQuery } from "../signin/session";
import { codeProblem, lockedWords, ownTwoStepQuery, sendable, useCodeNowNeeded, useLockedFor } from "../twoStep/data";
import { passkeyProblem, SecondStepPart, usePasskeyStep, type PasskeyAnswer } from "../twoStep/ProveStep";

export function ProfilePage({
  me,
  account: accountId,
  profile: profileId,
  tab: slug,
}: {
  me: Me;
  account: string;
  profile: string;
  /** The tab's part of the address, none for Sees. */
  tab?: string;
}) {
  const { t } = useTranslation(["users", "common"]);
  const account = useQuery(oneAccountQuery(accountId));
  const flash = useFlash();
  if (account.error instanceof Failure && [400, 404].includes(account.error.status)) return <Nobody />;
  if (!account.data) {
    return (
      <div className="flex flex-col gap-section" aria-busy={account.isPending || undefined}>
        <AreaHead area="users" title={t("title")} back={{ to: `/settings/users/a/${accountId}`, label: t("back") }} />
        {account.error ? (
          <Problem error={account.error} retry={() => void account.refetch()} />
        ) : (
          <Skeleton className="h-96 w-full" />
        )}
      </div>
    );
  }
  const profile = account.data.profiles.find((p) => p.id === profileId);
  // Just added, and the account not fetched again yet: wait for it.
  if (!profile && account.isFetching) return <Skeleton className="h-96 w-full" />;
  if (!profile) return <Nobody />;
  const base = `/settings/users/a/${accountId}/${profileId}`;
  const tab = tabOf(slug);
  // An unknown tab, or one of a profile without limits: its own address.
  if (!tab || (tab !== "sees" && profile.role !== "member")) return <Navigate to={base} replace />;
  return <Page me={me} account={account.data} profile={profile} flash={flash} tab={tab} base={base} />;
}

function Page({
  me,
  account,
  profile,
  flash,
  tab,
  base,
}: {
  me: Me;
  account: Account;
  profile: Profile;
  flash: string | null;
  tab: LimitsTab;
  base: string;
}) {
  const { t } = useTranslation(["users", "common"]);
  const main = mainOf(account);
  const holder = nameOf(account);
  const manage = mayManage(me, account);
  // Made a member here, the page is drawn again in tabs, on Sees, without the choice that had
  // focus: the tab takes it, unless focus has gone elsewhere since.
  const tabs = useRef<HTMLDivElement>(null);
  const madeMember = useRef(false);
  const member = profile.role === "member";
  useLayoutEffect(() => {
    if (!member || !madeMember.current) return;
    madeMember.current = false;
    if (document.activeElement && document.activeElement !== document.body) return;
    // At the top, as arriving on a tab is.
    window.scrollTo(0, 0);
    tabs.current?.querySelector<HTMLElement>("[aria-current=page]")?.focus({ preventScroll: true });
  }, [member]);
  const head = (
    <div className="flex flex-col gap-3">
      <AreaHead
        area="users"
        guide={member && tab !== "profile" ? tab : "users"}
        title={profile.name}
        back={{
          to: `/settings/users/a/${account.id}`,
          label: profile.main ? t("profile.backOwn", { name: holder }) : t("profile.back", { name: holder }),
        }}
      />
      <SubLine>
        <RolePill role={profile.role} always />
        <span>
          {profile.main ? t("profile.mainOf", { name: holder }) : t("profile.aProfileOf", { name: holder })} (
          <span className="font-mono">{account.name}</span>)
        </span>
      </SubLine>
    </div>
  );
  const parts = (
    <>
      <RolePart
        me={me}
        account={account}
        profile={profile}
        main={main}
        onMember={() => {
          madeMember.current = true;
        }}
      />
      <PinPart profile={profile} holder={main?.name ?? holder} manage={manage} />
    </>
  );
  const danger = profile.main || !manage ? null : <DeletePart account={account} profile={profile} />;
  if (!member) {
    return (
      <div className="flex flex-col gap-section">
        {head}
        {flash && <Notice tone="good" title={flash} className="max-w-[44rem]" />}
        {parts}
        {profile.role === "administrator" && (
          <Notice
            tone="trouble"
            icon="info"
            live={false}
            title={t("profile.adminNoLimits", { name: profile.name })}
            className="max-w-[44rem]"
          />
        )}
        {danger}
      </div>
    );
  }
  return (
    <div className="flex flex-col gap-section">
      <div className="flex flex-col gap-6">
        {head}
        <div ref={tabs}>
          <LimitsTabs base={base} name={profile.name} />
        </div>
      </div>
      {flash && <Notice tone="good" title={flash} className="max-w-[44rem]" />}
      <LimitsLayout
        tab={tab}
        main={
          tab === "profile" ? (
            <>
              {parts}
              {danger}
            </>
          ) : (
            <LimitsEditor profile={profile.id} name={profile.name} admin tab={tab} />
          )
        }
        panel={<SeesPanel profile={profile.id} name={profile.name} base={base} tab={tab} admin />}
      />
    </div>
  );
}

function RolePart({
  me,
  account,
  profile,
  main,
  onMember,
}: {
  me: Me;
  account: Account;
  profile: Profile;
  main: Profile | undefined;
  /** An administrator was made a member: the page is about to change under it. */
  onMember: () => void;
}) {
  const { t } = useTranslation(["users", "common"]);
  const client = useQueryClient();
  const say = useSay();
  const accounts = useQuery(accountsQuery);
  const owner = ownerName(accounts.data) ?? t("theOwner");
  const [asking, setAsking] = useState<"admin" | "member" | null>(null);
  const [saved, setSaved] = useState(false);
  const may = isOwner(me) && profile.role !== "owner";
  // A main profile made a member takes its account's other administrators with it.
  const others = profile.main
    ? account.profiles.filter((p) => p.id !== profile.id && p.role === "administrator").map((p) => p.name)
    : [];
  // Narrow, never widen: not an administrator over a main profile that isn't one.
  const noAdmin = !profile.main && main?.role === "member" && profile.role !== "administrator";
  const change = useMutation({
    mutationFn: (role: Role) =>
      call(api.PUT("/api/v1/profiles/{id}/role", { params: { path: { id: profile.id } }, body: { role } })),
    onSuccess: (_, role) => {
      if (role === "member") onMember();
      void client.invalidateQueries({ queryKey: ["accounts"] });
      void client.invalidateQueries({ queryKey: ["limits", profile.id] });
      setAsking(null);
      setSaved(true);
      say(
        role === "administrator"
          ? t("role.madeAdmin", { name: profile.name })
          : t("role.madeMember", { name: profile.name }),
      );
    },
  });
  if (profile.role === "owner") {
    return (
      <Section id="profile-role" title={t("role.title")}>
        <p className="text-base text-ink-soft">{t("role.owner", { name: profile.name })}</p>
      </Section>
    );
  }
  const hint = !may
    ? t("role.ownerOnly", { owner })
    : noAdmin
      ? t("role.noAdmin", { name: profile.name, main: main?.name ?? "" })
      : profile.role === "administrator"
        ? t("role.adminLine")
        : t("role.memberLine");
  return (
    <Section id="profile-role" title={t("role.title")} saved={saved && !change.isPending}>
      <Segmented<Role>
        legend={t("role.legend", { name: profile.name })}
        value={profile.role}
        onChange={(role) => {
          setSaved(false);
          if (role === "administrator") setAsking("admin");
          else if (others.length) setAsking("member");
          else change.mutate("member");
        }}
        choices={[
          { value: "member", label: t("common:roles.member"), disabled: !may },
          { value: "administrator", label: t("common:roles.administrator"), disabled: !may || noAdmin },
        ]}
      />
      <p className="text-sm text-muted">{hint}</p>
      {change.error && !asking && <Problem error={asError(change.error)} />}
      {profile.role === "administrator" && profile.main && isOwner(me) && account.id !== me.account.id && (
        <HandOver profile={profile} />
      )}
      {asking === "member" && (
        <AskFirst
          kind="primary"
          title={t("role.demoteTitle", { name: profile.name })}
          confirm={t("role.demoteConfirm", { count: others.length + 1 })}
          busy={change.isPending && t("role.making")}
          error={change.error}
          onConfirm={() => change.mutate("member")}
          onCancel={() => {
            change.reset();
            setAsking(null);
          }}
        >
          <p>{t("role.demoteBody", { name: profile.name, others: andList(others), count: others.length })}</p>
        </AskFirst>
      )}
      {asking === "admin" && (
        <AskFirst
          kind="primary"
          title={t("role.askTitle", { name: profile.name })}
          confirm={t("role.askConfirm")}
          busy={change.isPending && t("role.making")}
          error={change.error}
          onConfirm={() => change.mutate("administrator")}
          onCancel={() => {
            change.reset();
            setAsking(null);
          }}
        >
          <p>{t("role.askBody", { name: profile.name })}</p>
          <p>
            {profile.main
              ? t("role.askConfirmMain", { main: main?.name ?? "" })
              : t("role.askConfirmOther", { main: main?.name ?? "" })}
          </p>
        </AskFirst>
      )}
    </Section>
  );
}

/** Handing ownership to another account's main profile that's an administrator, with the owner's password. */
function HandOver({ profile }: { profile: Profile }) {
  const { t } = useTranslation(["users", "common", "signin"]);
  const client = useQueryClient();
  const navigate = useNavigate();
  const [open, setOpen] = useState(false);
  const [password, setPassword] = useState("");
  const [problems, setProblems] = useState<{ password?: string; code?: string }>({});
  // With two-step on, the owner's second step too: the app's code, a
  // recovery code, or a passkey.
  const account = useQuery({ ...meQuery, enabled: false }).data?.account;
  const second = account?.two_step ?? false;
  const twoStep = useQuery({ ...ownTwoStepQuery, enabled: open && second });
  // Passkeys only, or the app stopped: a recovery code in place of the app's.
  // Still being read, the app's; not read, a recovery code (which works either way).
  const appWorks = twoStep.data ? !twoStep.data.stopped && twoStep.data.app_added != null : !twoStep.isError;
  const step = usePasskeyStep(account?.passkeys ?? false);
  const [code, setCode] = useState("");
  const codeField = useRef<HTMLInputElement>(null);
  const hand = useMutation({
    mutationFn: (passkey: PasskeyAnswer | null) =>
      call(
        api.POST("/api/v1/profiles/{id}/ownership", {
          params: { path: { id: profile.id } },
          body: { password, ...(passkey ? { passkey } : second ? { code: sendable(code) } : {}) },
        }),
      ),
    onError: (error) => {
      codeNowNeeded(error);
      const wrong = codeProblem(error, !appWorks) ?? passkeyProblem(error);
      if (wrong) {
        setCode("");
        setProblems({ code: wrong });
      } else if (error instanceof Failure && error.status === 422) setProblems({ password: error.message });
    },
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: ["accounts"] });
      void client.invalidateQueries({ queryKey: ["me"] });
      setOpen(false);
      navigate(`/settings/users/a/${profile.account}`, { state: { flash: t("hand.done", { name: profile.name }) } });
    },
  });
  const busy = hand.isPending || step.busy;
  const codeNowNeeded = useCodeNowNeeded(codeField, second, busy);
  const wait = useLockedFor(hand.error, hand.reset);
  // Without `reset`: a wait for too many wrong codes goes on.
  const [form, toError] = useErrorFocus({ error: hand.error, isPending: busy });
  // Closed, it forgets the password and what went wrong, and closes the browser's passkey window.
  const close = () => {
    setOpen(false);
    setPassword("");
    setCode("");
    setProblems({});
    step.clear();
    hand.reset();
  };
  const held = useHeldOpen(hand.isPending, close);
  /** What's missing before it's sent: the second step only when it's a code. */
  const missing = (withCode: boolean) => {
    const now = {
      password: password ? undefined : t("hand.passwordNeeded"),
      code:
        !withCode || !second || sendable(code)
          ? undefined
          : appWorks
            ? t("hand.codeNeeded")
            : t("signin:twoStep.enterRecovery"),
    };
    setProblems(now);
    if (!now.password && !now.code) return false;
    toError();
    return true;
  };
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    // Emptied and read-only for the wait, the code isn't what's missing.
    if (busy || missing(wait === null) || wait !== null) return;
    step.clear();
    hand.mutate(null);
  };
  const usePasskey = () => {
    if (busy || missing(false)) return;
    step.ask((passkey) => hand.mutate(passkey));
  };
  const other = hand.error && !(hand.error instanceof Failure && hand.error.status === 422) ? hand.error : null;
  return (
    <div className="flex flex-col items-start gap-2 rounded-md border border-line p-4">
      <p className="text-base text-ink-soft">
        <strong className="text-ink">{t("hand.title", { name: profile.name })}</strong>{" "}
        {t("hand.line", { name: profile.name })}
      </p>
      <Button kind="secondary" onClick={() => setOpen(true)}>
        {t("hand.open")}
      </Button>
      {open && (
        <Dialog
          key={held.key}
          open
          onClose={held.onClose}
          title={t("hand.ask", { name: profile.name })}
          description={t("hand.lede", { name: profile.name })}
        >
          <form ref={form} noValidate onSubmit={submit} className="flex flex-col gap-4">
            <Field
              label={t("hand.password")}
              type="password"
              autoComplete="current-password"
              autoFocus
              value={password}
              error={problems.password}
              onChange={(event) => {
                setPassword(event.target.value);
                setProblems((was) => ({ ...was, password: undefined }));
              }}
            />
            {second && (
              <SecondStepPart
                fieldRef={codeField}
                appWorks={appWorks}
                passkey={{ ...step, onUse: usePasskey }}
                value={code}
                error={problems.code}
                locked={wait !== null}
                busy={hand.isPending}
                onChange={(value) => {
                  setCode(value);
                  setProblems((was) => ({ ...was, code: undefined }));
                }}
              />
            )}
            {wait !== null ? (
              <Notice tone="problem" title={lockedWords(wait)} alert />
            ) : (
              other && <Problem error={asError(other)} />
            )}
            <DialogFoot cancel={t("cancel")} waits={hand.isPending}>
              <Button
                type="submit"
                kind="danger-fill"
                busy={hand.isPending && t("hand.handing")}
                aria-disabled={wait !== null || undefined}
              >
                {t("hand.confirm")}
              </Button>
            </DialogFoot>
          </form>
        </Dialog>
      )}
    </div>
  );
}

/** A PIN is set by the profile or its main profile; an administrator only takes one off. */
function PinPart({ profile, holder, manage }: { profile: Profile; holder: string; manage: boolean }) {
  const { t } = useTranslation(["users", "common"]);
  const client = useQueryClient();
  const say = useSay();
  const [asking, setAsking] = useState(false);
  const clear = useMutation({
    mutationFn: () => call(api.DELETE("/api/v1/profiles/{id}/pin", { params: { path: { id: profile.id } } })),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: ["accounts"] });
      setAsking(false);
      say(t("pin.removed", { name: profile.name }));
    },
  });
  const line = profile.has_pin
    ? profile.main
      ? t("pin.hasMain", { name: profile.name })
      : t("pin.has", { name: profile.name, main: holder })
    : t("pin.none", { name: holder, profile: profile.name });
  return (
    <Section id="profile-pin" title={t("pin.title")}>
      <p className="text-base text-ink-soft">
        {line} {profile.main ? "" : t("pin.whoSets", { name: profile.name, main: holder })}
      </p>
      {profile.has_pin && manage && (
        <Button kind="secondary" className="self-start" onClick={() => setAsking(true)}>
          {t("pin.remove")}
        </Button>
      )}
      {asking && (
        <AskFirst
          kind="primary"
          title={t("pin.askTitle", { name: profile.name })}
          confirm={t("pin.askConfirm")}
          busy={clear.isPending && t("pin.removing")}
          error={clear.error}
          onConfirm={() => clear.mutate()}
          onCancel={() => {
            clear.reset();
            setAsking(false);
          }}
        >
          <p>
            {profile.main
              ? t("pin.askBodyMain", { name: profile.name })
              : t("pin.askBody", { name: profile.name, main: holder })}
          </p>
        </AskFirst>
      )}
    </Section>
  );
}

function DeletePart({ account, profile }: { account: Account; profile: Profile }) {
  const { t } = useTranslation(["users", "common"]);
  const client = useQueryClient();
  const navigate = useNavigate();
  const [asking, setAsking] = useState(false);
  const holder = nameOf(account);
  const remove = useMutation({
    mutationFn: () => call(api.DELETE("/api/v1/profiles/{id}", { params: { path: { id: profile.id } } })),
    onSuccess: async () => {
      // The account page opens with the profile gone, not from what was cached.
      await client.invalidateQueries({ queryKey: ["accounts"] });
      client.removeQueries({ queryKey: ["limits", profile.id] });
      navigate(`/settings/users/a/${account.id}`, {
        state: { flash: t("deleteProfile.deleted", { name: profile.name }) },
      });
    },
  });
  return (
    <section
      aria-labelledby="profile-danger"
      className="flex max-w-[44rem] flex-col items-start gap-3 border-t border-line pt-6"
    >
      <h2 id="profile-danger" className="font-display text-subheading">
        {t("deleteProfile.title")}
      </h2>
      <p className="text-base text-ink-soft">{t("deleteProfile.line", { name: profile.name })}</p>
      <Button kind="danger" onClick={() => setAsking(true)}>
        {t("deleteProfile.open", { name: profile.name })}
      </Button>
      {asking && (
        <AskFirst
          title={t("deleteProfile.ask", { name: profile.name })}
          confirm={t("deleteProfile.confirm", { name: profile.name })}
          busy={remove.isPending && t("deleteProfile.deleting")}
          error={remove.error}
          onConfirm={() => remove.mutate()}
          onCancel={() => {
            remove.reset();
            setAsking(false);
          }}
        >
          <p>{t("deleteProfile.body", { name: profile.name, holder })}</p>
          <p>{t("delete.cantUndo")}</p>
        </AskFirst>
      )}
    </section>
  );
}
