// One account, for administrators (specs/accounts.md): its profiles, how
// it signs in, Home network, where it's signed in, and disabling and
// deleting, each saying what goes with it. An account holding an
// administrator is managed only by the owner; nobody disables or deletes
// their own account, or the owner's.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useRef, useState, type FormEvent } from "react";
import { Trans, useTranslation } from "react-i18next";
import { Link, useNavigate } from "react-router";
import { api, call, Failure, type Me } from "../api";
import { browserOf, type Account, type Profile } from "../account/data";
import { useHeldOpen } from "../account/parts";
import { Face } from "../signin/Face";
import { useNextRow } from "../focusNearby";
import { andList, date, when } from "../format";
import { PlaceLine, PlacesCredit } from "../places";
import { TailscaleFact } from "./TailscaleFact";
import { AreaHead, asError, aboutFields, fieldError, Section, useFlash, useSay } from "../settings/common";
import { ageOf, clampTo, limitsQuery, ratingsQuery } from "../limits/data";
import { librariesQuery } from "../shell/Shell";
import {
  AskFirst,
  Badge,
  Button,
  CheckRow,
  cx,
  Dialog,
  DialogFoot,
  DialogSave,
  Field,
  Icon,
  Notice,
  Problem,
  Skeleton,
  Switch,
} from "../ui";
import {
  accountsQuery,
  accountLinksQuery,
  accountSessionsQuery,
  isOwner,
  mainOf,
  mayManage,
  nameOf,
  newPassword,
  oneAccountQuery,
  ownerName,
  seesSessions,
} from "./data";
import { AddProfileDialog, DisabledPill, RolePill, SubLine } from "./parts";
import { providerQuery, type Link as SignInLink } from "../sso/data";
import { SignOutToo } from "../sso/parts";
import { signInSettingsQuery } from "../twoStep/data";

export function AccountPage({ me, id }: { me: Me; id: string }) {
  const { t } = useTranslation(["users", "common", "limits"]);
  const account = useQuery(oneAccountQuery(id));
  const flash = useFlash();
  const back = { to: "/settings/users", label: t("back") };
  if (account.error instanceof Failure && [400, 404].includes(account.error.status)) return <Nobody />;
  if (!account.data) {
    return (
      <div className="flex flex-col gap-section" aria-busy={account.isPending || undefined}>
        <AreaHead area="users" title={t("title")} back={back} />
        {account.error ? (
          <Problem error={account.error} retry={() => void account.refetch()} />
        ) : (
          <Skeleton className="h-96 w-full max-w-[44rem]" />
        )}
      </div>
    );
  }
  return <Page me={me} account={account.data} flash={flash} />;
}

/** An account or profile that isn't here: deleted, or never was. */
export function Nobody() {
  const { t } = useTranslation(["users", "common", "limits"]);
  return (
    <div className="flex flex-col gap-section">
      <AreaHead
        area="users"
        title={t("nobody")}
        line={t("nobodyLine")}
        back={{ to: "/settings/users", label: t("back") }}
      />
    </div>
  );
}

function Page({ me, account, flash }: { me: Me; account: Account; flash: string | null }) {
  const { t } = useTranslation(["users", "common", "limits"]);
  const main = mainOf(account);
  const name = nameOf(account);
  const owners = useQuery(accountsQuery);
  const owner = ownerName(owners.data) ?? t("theOwner");
  const manage = mayManage(me, account);
  const ownersAccount = main?.role === "owner";
  const own = account.id === me.account.id;
  // The owner's and administrators' sessions are the owner's alone to see (#156).
  const seen = seesSessions(me, account);
  const [adding, setAdding] = useState(false);
  return (
    <div className="flex flex-col gap-section">
      <div className="flex flex-col gap-3">
        <AreaHead area="users" title={name} back={{ to: "/settings/users", label: t("back") }} />
        <SubLine>
          {main && <RolePill role={main.role} always />}
          {account.disabled && <DisabledPill />}
          <span>
            {t("account.signsInAs")} <span className="font-mono">{account.name}</span>
            {" · "}
            {t("account.since", {
              when: date(new Date(account.created), { month: "long", day: "numeric", year: "numeric" }),
            })}
            {!account.disabled &&
              seen &&
              ` · ${account.last_seen ? t("account.seen", { when: when(account.last_seen) }) : t("account.neverSeen")}`}
          </span>
        </SubLine>
      </div>
      {flash && <Notice tone="good" title={flash} className="max-w-[44rem]" />}
      {!manage && (
        <Notice
          tone="trouble"
          icon="lock"
          title={t("account.ownerManages", { owner })}
          className="max-w-[44rem]"
          live={false}
        />
      )}
      {account.disabled && <DisabledNotice account={account} manage={manage} />}
      <Section id="account-profiles" title={t("account.profiles")}>
        <ul className="flex flex-col gap-1">
          {account.profiles.map((profile) => (
            <li key={profile.id}>
              <ProfileRow account={account} profile={profile} />
            </li>
          ))}
        </ul>
        {!account.disabled && manage && (
          <Button icon="plus" kind="quiet" className="self-start" onClick={() => setAdding(true)}>
            {t("account.addProfile")}
          </Button>
        )}
      </Section>
      <SigningIn account={account} manage={manage} own={own} ownMain={me.profile.main} />
      <HomePart account={account} manage={manage} />
      {!account.disabled &&
        (seen ? (
          <Sessions account={account} manage={manage} own={own} ownMain={me.profile.main} />
        ) : (
          <Section id="account-sessions" title={t("sessions.title")}>
            <p className="text-base text-muted">{t("sessions.ownerOnly", { owner, name })}</p>
          </Section>
        ))}
      <Danger account={account} manage={manage} own={own} ownersAccount={ownersAccount} viewerOwner={isOwner(me)} />
      {adding && <AddProfileDialog account={account} onClose={() => setAdding(false)} />}
    </div>
  );
}

/** A profile's row: its role, a PIN, and its limits in a few words. */
function ProfileRow({ account, profile }: { account: Account; profile: Profile }) {
  const { t } = useTranslation(["users", "common", "limits"]);
  const facts = [t(`common:roles.${profile.role}`)];
  if (profile.has_pin) facts.push(t("account.pin"));
  return (
    <Link
      to={`/settings/users/a/${account.id}/${profile.id}`}
      className="group flex min-h-16 items-center gap-3.5 rounded-md px-3 py-2.5 text-ink no-underline hover:bg-sunken"
    >
      <Face id={profile.id} name={profile.name} picture={profile.picture} className="size-11 text-[19px]" />
      <span className="flex min-w-0 flex-col gap-0.5">
        <span className="flex min-w-0 items-center gap-2">
          <strong className="truncate text-left text-md font-medium" dir="auto">
            {profile.name}
          </strong>
          {profile.main && <Badge className="shrink-0">{t("account.mainProfile")}</Badge>}
        </span>
        <small className="text-sm text-muted">
          {facts.join(" · ")}
          {profile.role === "member" ? (
            <ShortLimits profile={profile.id} />
          ) : (
            ` · ${profile.role === "owner" ? t("account.ownerDoes") : t("account.adminDoes")}`
          )}
        </small>
      </span>
      <Icon name="right" className="ml-auto size-5 shrink-0 text-faint group-hover:text-ink" />
    </Link>
  );
}

/** " · Kids Movies · Up to 9 · 1 label hidden" */
function ShortLimits({ profile }: { profile: string }) {
  const { t } = useTranslation(["users", "common", "limits"]);
  const limits = useQuery(limitsQuery(profile));
  const ratings = useQuery(ratingsQuery);
  const libraries = useQuery(librariesQuery);
  if (!limits.data || !ratings.data) return null;
  // What applies: its own limits within its main profile's.
  const within = limits.data.within?.limits;
  const now = limits.data.month;
  const own = within ? clampTo(limits.data.limits, within, ratings.data.items, now) : limits.data.limits;
  // A deleted library's id counts for nothing.
  const known = libraries.data?.items.map((l) => l.id);
  const count = own.libraries?.filter((l) => !known || known.includes(l)).length ?? 0;
  const age = ageOf(own.age, ratings.data.items, now);
  const parts = [
    own.libraries === null ? t("short.everyLibrary") : t("short.libraries", { count }),
    age === null
      ? t("short.anyRating")
      : own.age?.how === "rating"
        ? t("short.upTo", { limit: own.age.rating })
        : own.age?.how === "birthday"
          ? t("short.growing", { age })
          : t("short.upTo", { limit: String(age) }),
  ];
  if (own.hidden.length) parts.push(t("short.hidden", { count: own.hidden.length }));
  return <>{` · ${parts.join(" · ")}`}</>;
}

function DisabledNotice({ account, manage }: { account: Account; manage: boolean }) {
  const { t } = useTranslation(["users", "common", "limits"]);
  const client = useQueryClient();
  const say = useSay();
  const name = nameOf(account);
  const enable = useMutation({
    mutationFn: () =>
      call(api.PATCH("/api/v1/accounts/{id}", { params: { path: { id: account.id } }, body: { disabled: false } })),
    onSuccess: (answer) => {
      client.setQueryData(oneAccountQuery(account.id).queryKey, answer);
      void client.invalidateQueries({ queryKey: ["accounts"] });
      say(t("disable.enabled", { name }));
    },
  });
  return (
    <Notice
      tone="trouble"
      icon="pause"
      live={false}
      title={t("disable.since", { when: when(account.disabled) })}
      className="max-w-[44rem]"
      action={
        manage && (
          <Button kind="secondary" busy={enable.isPending && t("disable.enabling")} onClick={() => enable.mutate()}>
            {t("disable.enable")}
          </Button>
        )
      }
    >
      <p>{t("disable.cantSignIn", { name })}</p>
      {enable.error && <Problem error={asError(enable.error)} />}
    </Notice>
  );
}

/** `ownMain`: the viewer is their account's main profile, whose Account pages hold its password and sessions. */
function SigningIn({
  account,
  manage,
  own,
  ownMain,
}: {
  account: Account;
  manage: boolean;
  own: boolean;
  ownMain: boolean;
}) {
  const { t } = useTranslation(["users", "common", "limits", "signin"]);
  const [setting, setSetting] = useState(false);
  const provider = useQuery({ ...providerQuery, enabled: manage });
  const links = useQuery({ ...accountLinksQuery(account.id), enabled: manage && Boolean(provider.data) });
  const providerName = provider.data?.name ?? "";
  const link = links.data?.find((l) => l.provider === provider.data?.id);
  // What signs in an account with no password, when it's known that the provider does.
  const through = account.password === false && link && provider.data?.enabled ? providerName : undefined;
  return (
    <Section id="account-signing-in" title={t("signing.title")}>
      <dl className="grid gap-x-6 gap-y-3 text-base sm:grid-cols-[12rem_1fr]">
        <dt className="text-ink-soft">{t("signing.name")}</dt>
        <dd className="font-mono">{account.name}</dd>
        <dt className="text-ink-soft">{t("signing.twoStep")}</dt>
        <dd className="flex flex-wrap items-center gap-x-3 gap-y-1">
          <TwoStepFact account={account} manage={manage} own={own} through={through} />
        </dd>
        <dt className="text-ink-soft">{t("signing.password")}</dt>
        <dd className="flex flex-col items-start gap-1">
          {account.password_change_needed && <span className="text-sm text-muted">{t("signing.changeNeeded")}</span>}
          {account.password === false && (
            <span className="text-ink-soft">
              {through ? t("signIn.links.none", { provider: through }) : t("signIn.links.noneAtAll")}
            </span>
          )}
          {own ? (
            // Your own password is changed with the old one, in Account, by the main profile.
            ownMain && (
              <Link to="/account/sign-in" className="tap-room">
                {t("signing.own")}
              </Link>
            )
          ) : (
            <Button kind="secondary" onClick={() => setSetting(true)} disabled={!manage || Boolean(account.disabled)}>
              {account.password === false ? t("signIn.links.setFirst") : t("signing.setNew")}
            </Button>
          )}
        </dd>
        {provider.data && (
          <>
            <dt className="text-ink-soft">{providerName}</dt>
            <dd className="flex flex-wrap items-center gap-x-3 gap-y-1">
              {links.error ? (
                // The owner's own links are theirs alone to read: nothing to say.
                links.error instanceof Failure && links.error.reason === "owner_only" ? null : (
                  <Problem error={asError(links.error)} retry={() => void links.refetch()} />
                )
              ) : links.isPending ? (
                <Skeleton className="h-6 w-40" />
              ) : link ? (
                <>
                  <span>
                    <Trans
                      t={t}
                      i18nKey="signIn.links.linkedAs"
                      values={{ name: link.name }}
                      components={{ mono: <span className="font-mono" /> }}
                    />
                  </span>
                  {own
                    ? ownMain && (
                        <Link to="/account/sign-in" className="tap-room">
                          {t("tailscaleFact.own")}
                        </Link>
                      )
                    : !account.disabled &&
                      link.can_unlink && <UnlinkFor account={account} link={link} providerName={providerName} />}
                </>
              ) : (
                t("signIn.links.notLinked")
              )}
            </dd>
          </>
        )}
        <TailscaleFact account={account} manage={manage} own={own} ownMain={ownMain} />
      </dl>
      {setting && (
        <NewPassword
          account={account}
          first={account.password === false}
          through={through}
          onClose={() => setSetting(false)}
        />
      )}
    </Section>
  );
}

/**
 * Two-step sign-in, on or off; through the provider, its own. On, an
 * administrator who manages the account turns it off for someone who's
 * lost their phone and recovery codes, signing them out everywhere.
 */
function TwoStepFact(props: { account: Account; manage: boolean; own: boolean; through?: string }) {
  const { t } = useTranslation(["users", "signin"]);
  const client = useQueryClient();
  const say = useSay();
  const { account } = props;
  const name = nameOf(account);
  const required = account.two_step_required;
  const [asking, setAsking] = useState(false);
  // Their passkeys stay unless this is ticked: a lost phone needn't mean a lost laptop.
  const [removePasskeys, setRemovePasskeys] = useState(false);
  const off = useMutation({
    mutationFn: (remove: boolean) =>
      call(
        api.POST("/api/v1/accounts/{id}/two-step/off", {
          params: { path: { id: account.id } },
          body: { remove_passkeys: remove },
        }),
      ),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: ["accounts"] });
      void client.invalidateQueries({ queryKey: signInSettingsQuery.queryKey });
      say(t("signing.twoStepOffSaid", { name }));
      setAsking(false);
    },
  });
  if (props.through) return <>{t("signing.twoStepProvider", { provider: props.through })}</>;
  const passkeys = account.passkeys;
  if (!account.two_step)
    return (
      <>
        {passkeys > 0
          ? t("signing.twoStepOffPasskeys", { count: passkeys })
          : required
            ? t("signing.twoStepOffRequired")
            : t("signing.twoStepOff")}
      </>
    );
  return (
    <>
      <span className="inline-flex items-center gap-1.5">
        <Icon name="check" className="size-4 stroke-[2.2] text-accent" />
        {!account.two_step_app
          ? t("signing.twoStepOnPasskeys", { count: passkeys })
          : passkeys > 0
            ? t("signing.twoStepOnBoth", { count: passkeys })
            : t("signing.twoStepOnApp")}
      </span>
      {props.manage && !props.own && !account.disabled && (
        <Button
          kind="quiet-danger"
          className="min-h-9 px-3"
          aria-label={t("signing.turnOffLabel", { name })}
          onClick={() => {
            setRemovePasskeys(false);
            setAsking(true);
          }}
        >
          {t("signing.turnOff")}
        </Button>
      )}
      {asking && (
        <AskFirst
          title={t("signing.turnOffTitle", { name })}
          confirm={t("signing.turnItOff")}
          busy={off.isPending && t("signing.turningOff")}
          error={off.error}
          onConfirm={() => off.mutate(removePasskeys)}
          onCancel={() => setAsking(false)}
        >
          <p>
            {t(account.two_step_app ? "signing.lostPhone" : "signing.lostDevices", { name })}{" "}
            {required
              ? t(passkeys > 0 ? "signing.turnOffLineRequiredPasskeys" : "signing.turnOffLineRequired", { name })
              : t("signing.turnOffLine", { name })}
          </p>
          {/* Required, kept passkeys would meet it again: they go too. */}
          {passkeys > 0 && !required && (
            <CheckRow
              className="mt-4"
              label={t("signing.alsoRemove", { count: passkeys })}
              hint={t("signing.alsoRemoveHint")}
              checked={removePasskeys}
              off={off.isPending}
              onChange={setRemovePasskeys}
            />
          )}
        </AskFirst>
      )}
    </>
  );
}

/** An administrator unlinks a provider account that's gone; never an account's only way in. */
function UnlinkFor({ account, link, providerName }: { account: Account; link: SignInLink; providerName: string }) {
  const { t } = useTranslation(["users", "common", "limits"]);
  const client = useQueryClient();
  const say = useSay();
  const name = nameOf(account);
  const [asking, setAsking] = useState(false);
  const [signOut, setSignOut] = useState(false);
  const unlink = useMutation({
    mutationFn: () =>
      call(
        api.DELETE("/api/v1/accounts/{id}/links/{provider}", {
          params: { path: { id: account.id, provider: link.provider }, query: { sign_out: signOut } },
        }),
      ),
    onSuccess: (answer) => {
      void client.invalidateQueries({ queryKey: ["accounts"] });
      void client.invalidateQueries({ queryKey: ["sso"] });
      say(
        answer.signed_out
          ? t("signIn.links.unlinkedOut", { name, count: answer.signed_out })
          : t("signIn.links.unlinked", { name }),
      );
      setAsking(false);
    },
  });
  return (
    <>
      <Button
        kind="quiet"
        className="min-h-9 px-3 text-sm"
        aria-label={t("signIn.links.unlinkLabel", { provider: providerName, name })}
        onClick={() => {
          setSignOut(false);
          setAsking(true);
        }}
      >
        {t("signIn.links.unlink")}
      </Button>
      {asking && (
        <AskFirst
          title={t("signIn.links.unlinkTitle", { provider: providerName })}
          confirm={t("signIn.links.unlinkConfirm")}
          kind="primary"
          busy={unlink.isPending && t("signIn.links.unlinking")}
          error={unlink.error}
          onConfirm={() => unlink.mutate()}
          onCancel={() => setAsking(false)}
        >
          <p>{t("signIn.links.unlinkLine", { name })}</p>
          <SignOutToo
            count={link.sessions}
            name={name}
            checked={signOut}
            off={unlink.isPending}
            onChange={setSignOut}
          />
        </AskFirst>
      )}
    </>
  );
}

function NewPassword({
  account,
  first,
  through,
  onClose,
}: {
  account: Account;
  /** It has none yet. */
  first: boolean;
  /** The provider it signs in with. */
  through?: string;
  onClose: () => void;
}) {
  const { t } = useTranslation(["users", "common", "limits"]);
  const client = useQueryClient();
  const say = useSay();
  const name = nameOf(account);
  const [password, setPassword] = useState(newPassword);
  const set = useMutation({
    mutationFn: () =>
      call(api.POST("/api/v1/accounts/{id}/password", { params: { path: { id: account.id } }, body: { password } })),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: ["accounts"] });
      say(first ? t("password.firstSet", { name }) : t("password.set", { name }));
      onClose();
    },
  });
  const held = useHeldOpen(set.isPending, onClose);
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    set.mutate();
  };
  return (
    <Dialog
      key={held.key}
      open
      onClose={held.onClose}
      editor={{ saving: set.isPending }}
      title={first ? t("password.firstTitle", { name }) : t("password.title", { name })}
      description={
        through
          ? t("password.firstLede", { name, provider: through })
          : t(first ? "password.firstLedeAlone" : "password.lede", { name })
      }
    >
      <form noValidate onSubmit={submit} className="flex flex-col gap-4">
        <Field
          label={t("password.field")}
          hint={t("password.hint")}
          autoComplete="off"
          autoFocus
          className="[&_input]:font-mono"
          value={password}
          error={fieldError(set.error, "password")}
          onChange={(event) => setPassword(event.target.value)}
        />
        {set.error && !aboutFields(set.error) && <Problem error={asError(set.error)} />}
        <DialogFoot cancel={t("cancel")}>
          {/* It opens with one made up, which can be set as it is. */}
          <DialogSave ready busy={set.isPending && t("password.setting")}>
            {t("password.confirm")}
          </DialogSave>
        </DialogFoot>
      </form>
    </Dialog>
  );
}

/** Home network: an account's, never a profile's; the owner's always is. */
function HomePart({ account, manage }: { account: Account; manage: boolean }) {
  const { t } = useTranslation(["users", "common", "limits"]);
  const client = useQueryClient();
  const say = useSay();
  const [saved, setSaved] = useState(false);
  const owners = mainOf(account)?.role === "owner";
  const change = useMutation({
    mutationFn: (home: boolean) =>
      call(api.PATCH("/api/v1/accounts/{id}", { params: { path: { id: account.id } }, body: { home } })),
    onSuccess: (answer) => {
      client.setQueryData(oneAccountQuery(account.id).queryKey, answer);
      void client.invalidateQueries({ queryKey: ["accounts"] });
      setSaved(true);
      say(answer.home ? t("home.onSaid", { name: nameOf(account) }) : t("home.offSaid", { name: nameOf(account) }));
    },
  });
  return (
    <Section id="account-home" title={t("home.title")} saved={saved && !change.isPending}>
      <Switch
        label={t("home.lives")}
        checked={change.isPending ? Boolean(change.variables) : account.home}
        disabled={owners || !manage || change.isPending}
        className="text-pretty"
        hint={owners ? t("home.ownerAlways") : t("home.line")}
        onChange={(on) => {
          setSaved(false);
          change.mutate(on);
        }}
      />
      {change.error && <Problem error={asError(change.error)} />}
    </Section>
  );
}

function Sessions({
  account,
  manage,
  own,
  ownMain,
}: {
  account: Account;
  manage: boolean;
  own: boolean;
  ownMain: boolean;
}) {
  const { t } = useTranslation(["users", "common", "limits"]);
  const client = useQueryClient();
  const say = useSay();
  const sessions = useQuery(accountSessionsQuery(account.id));
  const [asking, setAsking] = useState(false);
  const name = nameOf(account);
  const end = useMutation({
    mutationFn: (session: string) =>
      call(api.DELETE("/api/v1/accounts/{id}/sessions/{session}", { params: { path: { id: account.id, session } } })),
    onMutate: (session) => leaving(session),
    onSuccess: (_, session) => {
      const ended = sessions.data?.find((s) => s.id === session);
      client.setQueryData<typeof sessions.data>(accountSessionsQuery(account.id).queryKey, (was) =>
        was?.filter((s) => s.id !== session),
      );
      say(t("sessions.ended", { device: ended ? browserOf(ended.user_agent).name : "" }));
    },
    // One that ended already, or anything else that changed: the list as it is now.
    onSettled: () => void client.invalidateQueries({ queryKey: accountSessionsQuery(account.id).queryKey }),
  });
  // Focus stays in the list.
  const list = useRef<HTMLUListElement>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  const leaving = useNextRow(end.isPending, list, "data-session", heading);
  const all = useMutation({
    mutationFn: () =>
      call(api.POST("/api/v1/accounts/{id}/sign-out-everywhere", { params: { path: { id: account.id } } })),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: accountSessionsQuery(account.id).queryKey });
      setAsking(false);
      say(t("sessions.allEnded", { name }));
    },
  });
  return (
    <Section id="account-sessions" title={t("sessions.title")} focus={{ heading }}>
      {sessions.error && !sessions.data && <Problem error={sessions.error} retry={() => void sessions.refetch()} />}
      {sessions.isPending && <Skeleton className="h-24 w-full" />}
      {sessions.data && sessions.data.length === 0 && (
        <p className="text-base text-muted">{t("sessions.none", { name })}</p>
      )}
      {sessions.data && sessions.data.length > 0 && (
        <>
          <ul ref={list} className="flex flex-col">
            {sessions.data.map((session) => {
              const device = browserOf(session.user_agent);
              return (
                <li
                  key={session.id}
                  data-session={session.id}
                  className="flex min-h-16 items-center gap-3 border-b border-line py-2 last:border-b-0"
                >
                  <Icon name={device.icon} className="size-6 text-ink-soft" />
                  <span className="flex min-w-0 flex-1 flex-col">
                    <strong className="font-medium">{device.name}</strong>
                    <small className="text-sm text-muted">
                      {session.address ? (
                        <>
                          <PlaceLine place={session.place} address={session.address} />
                          {" · "}
                        </>
                      ) : null}
                      {`${t("sessions.as", { profile: session.profile.name })} · ${t("sessions.lastUsed", { when: when(session.last_used) })}`}
                    </small>
                  </span>
                  {session.current ? (
                    <span className="text-sm text-muted">{t("sessions.thisBrowser")}</span>
                  ) : (
                    manage && (
                      <Button
                        kind="quiet"
                        onClick={() => end.mutate(session.id)}
                        disabled={end.isPending}
                        aria-label={t("sessions.endNamed", { device: device.name })}
                      >
                        {t("sessions.end")}
                      </Button>
                    )
                  )}
                </li>
              );
            })}
          </ul>
          {end.error && <Problem error={asError(end.error)} />}
          {own
            ? // Everywhere would include this browser: Account keeps it, for the main profile.
              ownMain && (
                <Link to="/account/sessions" className="self-start">
                  {t("sessions.own")}
                </Link>
              )
            : manage && (
                <Button kind="secondary" className="self-start" onClick={() => setAsking(true)}>
                  {t("sessions.all")}
                </Button>
              )}
          <PlacesCredit places={sessions.data.map((s) => s.place)} />
        </>
      )}
      {asking && (
        <AskFirst
          kind="primary"
          title={t("sessions.allTitle", { name })}
          confirm={t("sessions.all")}
          busy={all.isPending && t("sessions.ending")}
          error={all.error}
          onConfirm={() => all.mutate()}
          onCancel={() => {
            all.reset();
            setAsking(false);
          }}
        >
          <p>{t("sessions.allBody", { name })}</p>
        </AskFirst>
      )}
    </Section>
  );
}

function Danger(props: {
  account: Account;
  manage: boolean;
  own: boolean;
  ownersAccount: boolean;
  viewerOwner: boolean;
}) {
  const { t } = useTranslation(["users", "common", "limits"]);
  const client = useQueryClient();
  const navigate = useNavigate();
  const { account } = props;
  const name = nameOf(account);
  const [asking, setAsking] = useState<"disable" | "delete" | null>(null);
  const disable = useMutation({
    mutationFn: () =>
      call(api.PATCH("/api/v1/accounts/{id}", { params: { path: { id: account.id } }, body: { disabled: true } })),
    onSuccess: (answer) => {
      client.setQueryData(oneAccountQuery(account.id).queryKey, answer);
      void client.invalidateQueries({ queryKey: ["accounts"] });
      setAsking(null);
    },
  });
  const remove = useMutation({
    mutationFn: () => call(api.DELETE("/api/v1/accounts/{id}", { params: { path: { id: account.id } } })),
    onSuccess: async () => {
      client.removeQueries({ queryKey: oneAccountQuery(account.id).queryKey });
      // The list opens without it, not from what was cached.
      await client.invalidateQueries({ queryKey: accountsQuery.queryKey, exact: true });
      navigate("/settings/users", { state: { flash: t("delete.deleted", { name: account.name }) } });
    },
  });
  const profiles = account.profiles.map((p) => p.name);
  let body;
  if (props.ownersAccount)
    body = (
      <p className="text-base text-ink-soft">{props.viewerOwner ? t("danger.ownersYours") : t("danger.owners")}</p>
    );
  else if (props.own) body = <p className="text-base text-ink-soft">{t("danger.own")}</p>;
  else
    body = (
      <>
        {!account.disabled && (
          <>
            <p className="text-base text-ink-soft">{t("disable.line", { name })}</p>
            <Button
              kind="secondary"
              icon="pause"
              className="self-start"
              disabled={!props.manage}
              onClick={() => setAsking("disable")}
            >
              {t("disable.open")}
            </Button>
          </>
        )}
        <p className="text-base text-ink-soft">{t("delete.line", { count: profiles.length })}</p>
        <Button kind="danger" className="self-start" disabled={!props.manage} onClick={() => setAsking("delete")}>
          {t("delete.open")}
        </Button>
      </>
    );
  return (
    <section
      aria-labelledby="account-danger"
      className="flex max-w-[44rem] flex-col items-start gap-3 border-t border-line pt-6"
    >
      <h2 id="account-danger" className="font-display text-subheading">
        {t("danger.title")}
      </h2>
      {body}
      {asking === "disable" && (
        <AskFirst
          kind="primary"
          title={t("disable.title", { name })}
          confirm={t("disable.confirm")}
          busy={disable.isPending && t("disable.disabling")}
          error={disable.error}
          onConfirm={() => disable.mutate()}
          onCancel={() => {
            disable.reset();
            setAsking(null);
          }}
        >
          <p>{t("disable.body", { name })}</p>
          <p>{t("disable.kept")}</p>
        </AskFirst>
      )}
      {asking === "delete" && (
        <AskFirst
          title={t("delete.title", { name, signIn: account.name })}
          confirm={
            profiles.length > 1
              ? t("delete.confirmMany", { sign: account.name, count: profiles.length })
              : t("delete.confirm", { sign: account.name })
          }
          busy={remove.isPending && t("delete.deleting")}
          error={remove.error}
          onConfirm={() => remove.mutate()}
          onCancel={() => {
            remove.reset();
            setAsking(null);
          }}
        >
          <p>{t("delete.goes")}</p>
          <ul className={cx("ml-5 list-disc")}>
            <li>
              {profiles.length === 1
                ? t("delete.theProfile", { name })
                : t("delete.profiles", { count: profiles.length, names: andList(profiles) })}
            </li>
            <li>{t("delete.data")}</li>
            <li>{t("delete.signedIn")}</li>
          </ul>
          <p>{t("delete.stays")}</p>
          <p>{t("delete.cantUndo")}</p>
        </AskFirst>
      )}
    </section>
  );
}
