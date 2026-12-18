// Account → Profiles, for the account's main profile: everyone watching
// on it, adding one (which starts at the main profile's limits, and the
// dialog says so), and one profile's page: its name, its PIN (the main
// profile is never asked for it), its limits within the main profile's
// own, beside What … sees (DESIGN.md#the-limits-editor), and removing it:
// in the limits editor's three tabs (Sees, Can do, and Profile, with the
// name, PIN and removing), or one page for an administrator's profile,
// which has no limits.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { Link, Navigate, useNavigate } from "react-router";
import { api, call, Failure, isAdmin, type Me } from "../api";
import { aboutFields, asError, fieldError, Section, useEdited, useFlash, useSay } from "../settings/common";
import { AskFirst, Button, Dialog, DialogCancel, Field, Icon, Notice, Problem, Skeleton } from "../ui";
import { accountQuery, profileQuery, roleName, type Profile } from "./data";
import { Face } from "../signin/Face";
import { AccountHead, useHeldOpen } from "./parts";
import { PinPart } from "./PinPart";
import { useProfileChange } from "./ProfileArea";
import { LimitsEditor } from "../limits/LimitsEditor";
import { LimitsLayout, SeesPanel } from "../limits/SeesPanel";
import { LimitsTabs, tabOf, type LimitsTab } from "../limits/tabs";

export function ProfilesArea({ me }: { me: Me }) {
  const { t } = useTranslation("account");
  const account = useQuery(accountQuery);
  const flash = useFlash();
  const [adding, setAdding] = useState(false);
  const admin = isAdmin(me);
  return (
    <div className="flex flex-col gap-6" aria-busy={account.isPending || undefined}>
      <AccountHead title={t("areas.profiles.name")} line={t("profiles.line")} />
      {flash && <Notice tone="good" title={flash} className="max-w-[44rem]" />}
      {account.error && !account.data && <Problem error={account.error} retry={() => void account.refetch()} />}
      {account.isPending && <Skeleton className="h-48 w-full max-w-[44rem]" />}
      {account.data && (
        <div className="flex flex-col items-start gap-3">
          <ul className="flex w-full max-w-[44rem] flex-col gap-1">
            {account.data.profiles.map((profile) => (
              <li key={profile.id}>
                <Row profile={profile} />
              </li>
            ))}
          </ul>
          <Button icon="plus" onClick={() => setAdding(true)}>
            {t("profiles.add")}
          </Button>
          {/* The mock's "4 of 50." waits for the account's answer to say how many it may have. */}
          <p className="text-sm text-muted">{admin ? t("profiles.narrowHere") : t("profiles.eachWithin")}</p>
        </div>
      )}
      {adding && <AddProfile admin={admin} onClose={() => setAdding(false)} />}
    </div>
  );
}

function Row({ profile }: { profile: Profile }) {
  const { t } = useTranslation("account");
  const role = roleName(profile.role);
  const text = (
    <span className="flex min-w-0 flex-col gap-0.5">
      <strong className="truncate text-md font-medium">{profile.name}</strong>
      <small className="text-sm text-muted">
        {profile.main ? t("profiles.you") : profile.has_pin ? t("profiles.withPin", { role }) : role}
      </small>
    </span>
  );
  if (profile.main) {
    return (
      <div className="flex min-h-16 items-center gap-3.5 rounded-md bg-sunken px-3 py-2.5">
        <Face id={profile.id} name={profile.name} picture={profile.picture} className="size-11 text-[19px]" />
        {text}
      </div>
    );
  }
  return (
    <Link
      to={`/account/profiles/${profile.id}`}
      className="group flex min-h-16 items-center gap-3.5 rounded-md px-3 py-2.5 text-ink no-underline hover:bg-sunken"
    >
      <Face id={profile.id} name={profile.name} picture={profile.picture} className="size-11 text-[19px]" />
      {text}
      <Icon name="right" className="ml-auto size-5 shrink-0 text-faint group-hover:text-ink" />
    </Link>
  );
}

function AddProfile({ admin, onClose }: { admin: boolean; onClose: () => void }) {
  const { t } = useTranslation("account");
  const client = useQueryClient();
  const navigate = useNavigate();
  const [name, setName] = useState("");
  const [problem, setProblem] = useState<string | undefined>();
  const add = useMutation({
    mutationFn: (value: string) => call(api.POST("/api/v1/account/profiles", { body: { name: value } })),
    onSuccess: (profile) => {
      void client.invalidateQueries({ queryKey: ["account"] });
      client.setQueryData(profileQuery(profile.id).queryKey, profile);
      navigate(`/account/profiles/${profile.id}`, {
        state: { flash: t("profiles.addedSaid", { name: profile.name }) },
      });
    },
  });
  const held = useHeldOpen(add.isPending, onClose);
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const value = name.trim();
    if (!value) {
      setProblem(t("profiles.addNameNeeded"));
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
      editor={{ saving: add.isPending }}
      title={t("profiles.add")}
      description={`${t("profiles.addLine")} ${admin ? t("profiles.addLimitsAdmin") : t("profiles.addLimitsMember")}`}
    >
      <form noValidate onSubmit={submit} className="flex flex-col gap-4">
        <Field
          label={t("profiles.addName")}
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
          <Button type="submit" kind="primary" busy={add.isPending && t("profiles.adding")}>
            {t("profiles.addConfirm")}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}

/** One of the account's other profiles, for its main profile. */
export function ProfileEdit({ me, id, tab: slug }: { me: Me; id: string; tab?: string }) {
  const { t } = useTranslation("account");
  const profile = useQuery(profileQuery(id));
  const flash = useFlash();
  const back = { to: "/account/profiles", label: t("profiles.back") };
  const base = `/account/profiles/${id}`;
  const tab = tabOf(slug);
  // An unknown tab, or one of a profile without limits: its own address.
  if (!tab || (tab !== "sees" && profile.data && profile.data.role !== "member")) return <Navigate to={base} replace />;
  // Not this account's, or the main profile itself (whose page is Profile): nobody here.
  const missing =
    (profile.error instanceof Failure && [400, 403, 404].includes(profile.error.status)) ||
    (profile.data && (profile.data.main || profile.data.account !== me.account.id));
  if (missing) {
    return (
      <div className="flex flex-col gap-section">
        <AccountHead title={t("profiles.notOnAccount")} line={t("profiles.notOnAccountLine")} back={back} />
      </div>
    );
  }
  return (
    <div className="flex flex-col gap-6" aria-busy={profile.isPending || undefined}>
      <AccountHead title={profile.data?.name ?? t("areas.profiles.name")} back={back} />
      {profile.data?.role === "member" && <LimitsTabs base={base} name={profile.data.name} />}
      {flash && <Notice tone="good" title={flash} className="max-w-[44rem]" />}
      {profile.error && !profile.data && <Problem error={profile.error} retry={() => void profile.refetch()} />}
      {profile.isPending && <Skeleton className="h-64 w-full max-w-[44rem]" />}
      {profile.data && <EditParts profile={profile.data} admin={isAdmin(me)} tab={tab} base={base} />}
    </div>
  );
}

function EditParts({ profile, admin, tab, base }: { profile: Profile; admin: boolean; tab: LimitsTab; base: string }) {
  const { t } = useTranslation("account");
  const say = useSay();
  const change = useProfileChange(profile.id);
  const [name, setName] = useEdited(profile.name, change.isPending ? change.variables?.change.name : undefined);
  const [saved, setSaved] = useState(false);
  const saveName = () => {
    const next = name.trim();
    // Against what's being saved, while it's sent; else what's saved.
    // And not again once it's been refused, until it's changed.
    if (next === (change.isPending ? (change.variables?.change.name ?? profile.name) : profile.name)) return;
    if (change.isError && next === change.variables?.change.name) return;
    if (!next) {
      setName(profile.name);
      say(t("profile.nameNeeded"));
      return;
    }
    setSaved(false);
    change.mutate(
      { change: { name: next }, said: t("profile.nameSaid") },
      {
        onSuccess: () => {
          setSaved(true);
          say(t("profile.nameSaid"));
        },
      },
    );
  };
  const parts = (
    <>
      <Section id="profile-name" title={t("profiles.nameTitle")} saved={saved && !change.isPending}>
        <div className="max-w-[26rem]">
          <Field
            label={t("profiles.profileName")}
            value={name}
            autoComplete="off"
            maxLength={64}
            hint={t("profiles.setsOwn", { name: profile.name })}
            error={fieldError(change.error, "name")}
            onChange={(event) => setName(event.target.value)}
            onBlur={saveName}
            onKeyDown={(event) => {
              if (event.key === "Enter") saveName();
            }}
          />
        </div>
        {change.error && !aboutFields(change.error) && <Problem error={asError(change.error)} />}
      </Section>
      <PinPart
        profile={profile}
        own={false}
        line={
          profile.has_pin ? t("profiles.pinHas", { name: profile.name }) : t("profiles.pinNone", { name: profile.name })
        }
      />
    </>
  );
  // An administrator's profile has no limits: it says so where they'd be.
  if (profile.role !== "member") {
    return (
      <>
        {parts}
        <Section id="profile-limits" title={t("profiles.limits")}>
          <Notice tone="trouble" icon="info" live={false} title={t("profiles.limitsAdmin", { name: profile.name })} />
        </Section>
        <Remove profile={profile} />
      </>
    );
  }
  return (
    <LimitsLayout
      tab={tab}
      main={
        tab === "profile" ? (
          <>
            {parts}
            <Remove profile={profile} />
          </>
        ) : (
          <LimitsEditor profile={profile.id} name={profile.name} admin={admin} tab={tab} />
        )
      }
      panel={<SeesPanel profile={profile.id} name={profile.name} base={base} tab={tab} admin={admin} />}
    />
  );
}

function Remove({ profile }: { profile: Profile }) {
  const { t } = useTranslation("account");
  const client = useQueryClient();
  const navigate = useNavigate();
  const [asking, setAsking] = useState(false);
  const remove = useMutation({
    mutationFn: () => call(api.DELETE("/api/v1/profiles/{id}", { params: { path: { id: profile.id } } })),
    onSuccess: () => {
      client.removeQueries({ queryKey: profileQuery(profile.id).queryKey });
      void client.invalidateQueries({ queryKey: ["account"] });
      navigate("/account/profiles", { state: { flash: t("profiles.removedSaid", { name: profile.name }) } });
    },
  });
  return (
    <section
      aria-labelledby="profile-removing"
      className="flex max-w-[44rem] flex-col items-start gap-3 border-t border-line pt-6"
    >
      <h2 id="profile-removing" className="font-display text-subheading">
        {t("profiles.removing")}
      </h2>
      <p className="text-base text-ink-soft">{t("profiles.removingLine", { name: profile.name })}</p>
      <Button kind="danger" onClick={() => setAsking(true)}>
        {t("profiles.remove", { name: profile.name })}
      </Button>
      {asking && (
        <AskFirst
          title={t("profiles.removeTitle", { name: profile.name })}
          confirm={t("profiles.removeConfirm", { name: profile.name })}
          busy={remove.isPending && t("profiles.removingNow")}
          error={remove.error}
          onConfirm={() => remove.mutate()}
          onCancel={() => {
            remove.reset();
            setAsking(false);
          }}
        >
          <p>{t("profiles.removeBody", { name: profile.name })}</p>
          <p>{t("profiles.cantUndo")}</p>
        </AskFirst>
      )}
    </section>
  );
}
