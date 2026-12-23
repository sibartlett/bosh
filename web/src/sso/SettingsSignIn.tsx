// Settings → Users → Sign-in (DESIGN.md#single-sign-on): the one OpenID
// Connect provider, with how it's answering, a try of a sign-in, and its
// choices: accounts at a first sign-in, the administrators' group and
// signing out there too. The owner's alone to change; other administrators
// read it. Tailscale's section (users/SignInTab) is under it.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { Trans, useTranslation } from "react-i18next";
import { Link } from "react-router";
import { api, call, Failure, type Library, type Me } from "../api";
import { andList, when } from "../format";
import { ratingFor, ratingsQuery, startingCountry, useServerCountry, type RatingSystem } from "../limits/data";
import { asError, callWithReason, fieldError, reasonOf, Section, useEdited, useSay } from "../settings/common";
import { Choice } from "../limits/parts";
import { SetByEnvironment } from "../settings/setBy";
import { librariesQuery } from "../shell/Shell";
import { AskFirst, Badge, Button, buttonClass, cx, Field, Icon, Notice, Problem, Skeleton, Switch } from "../ui";
import { accountsQuery, isOwner, ownerName } from "../users/data";
import { ageLimit, InviteAge, InviteLibraries, type AgeDraft } from "../users/Invitations";
import { failedTrip, type Said } from "./answers";
import { signInOptionsQuery, signInSettingsQuery } from "../twoStep/data";
import type { components } from "../schema";
import {
  goThrough,
  providerChanged,
  providerPath,
  providerNow,
  providerQuery,
  strandedQuery,
  trimSlash,
  useArrival,
  useShownAgain,
  type Provider,
  type Starting,
  type Tried,
} from "./data";
import { ButtonPicture } from "./parts";

const PAGE = "/settings/users/sign-in";

/** Whether this browser opened Bosh at the provider's saved address, where a trip starts. */
export function atSaved(address: string): boolean {
  // As the server compares them: origins, so case and a default port don't count.
  try {
    return new URL(address).origin === window.location.origin;
  } catch {
    return trimSlash(address) === window.location.origin;
  }
}

/** The provider's sections of Settings → Users → Sign-in, above Tailscale's (users/SignInTab). */
export function ProviderSections({ me }: { me: Me }) {
  const { t } = useTranslation(["users", "signin"]);
  const provider = useQuery(providerQuery);
  const stranded = useQuery(strandedQuery).data ?? [];
  const accounts = useQuery(accountsQuery);
  const owner = isOwner(me);
  const ownersName = ownerName(accounts.data) ?? t("theOwner");
  return (
    <>
      {provider.isPending && <Skeleton className="h-64 w-full max-w-[44rem]" />}
      {provider.error && <Problem error={provider.error} retry={() => void provider.refetch()} />}
      {provider.data === null && <NotSetUp stranded={stranded} owner={owner} ownersName={ownersName} />}
      {provider.data && (
        <ProviderParts provider={provider.data} stranded={stranded} owner={owner} ownersName={ownersName} />
      )}
    </>
  );
}

type Shown = { stranded: string[]; owner: boolean; ownersName: string };

function NotSetUp({ stranded, owner, ownersName }: Shown) {
  const { t } = useTranslation(["users", "signin"]);
  return (
    <Section id="sso-h" title={t("signIn.title")}>
      <Stranded names={stranded} />
      <p className="text-base text-ink-soft">{t("signIn.none")}</p>
      {owner ? (
        <Link to={`${PAGE}/provider`} className={buttonClass("primary", "self-start")}>
          <Icon name="plus" className="size-5" />
          {t("signIn.setUp")}
        </Link>
      ) : (
        <p className="text-sm text-muted">{t("signIn.ownerSetsUp", { owner: ownersName })}</p>
      )}
    </Section>
  );
}

/** A change to the provider's choices, its answer kept at once so a switch doesn't flip back. */
function useChange() {
  const client = useQueryClient();
  const [saved, setSaved] = useState(false);
  const mutation = useMutation({
    mutationFn: (body: ProviderPatch) =>
      callWithReason(api.PATCH("/api/v1/sign-in/providers/{kind}", { ...providerPath, body })),
    onMutate: () => setSaved(false),
    onSuccess: (answer) => {
      providerChanged(client, answer);
      // Turned off, password sign-in comes back on.
      void client.invalidateQueries({ queryKey: signInSettingsQuery.queryKey });
      void client.invalidateQueries({ queryKey: signInOptionsQuery.queryKey });
      setSaved(true);
    },
  });
  // Hidden while a later change is on its way.
  return { ...mutation, saved: saved && !mutation.isPending };
}

type ProviderPatch = components["schemas"]["ProviderPatch"];

function ProviderParts({ provider, stranded, owner, ownersName }: Shown & { provider: Provider }) {
  return (
    <>
      <SingleSignOn provider={provider} stranded={stranded} owner={owner} ownersName={ownersName} />
      <NewAccounts provider={provider} owner={owner} />
      <Administrators provider={provider} owner={owner} ownersName={ownersName} />
      <SigningOut provider={provider} owner={owner} />
    </>
  );
}

/** How the provider is answering, as a pill: Off before anything else. */
function StatePill({ provider }: { provider: Provider }) {
  const { t } = useTranslation(["users", "signin"]);
  if (!provider.enabled) return <Badge>{t("signIn.state.off")}</Badge>;
  switch (provider.state?.state) {
    case "unreachable":
      return <Badge tone="bad">{t("signIn.state.unreachable")}</Badge>;
    case "turned_down":
    case "unsuitable":
      return <Badge tone="bad">{t("signIn.state.turnedDown")}</Badge>;
    case "working":
      return <Badge tone="ok">{t("signIn.state.working")}</Badge>;
    default:
      return null;
  }
}

function SingleSignOn({ provider, stranded, owner, ownersName }: Shown & { provider: Provider }) {
  const { t } = useTranslation(["users", "signin"]);
  const say = useSay();
  const change = useChange();
  const name = provider.name;
  const [removing, setRemoving] = useState(false);
  // Password sign-in off: turning the provider off turns it back on, and says so.
  const passwordsOff = useQuery(signInSettingsQuery).data?.password_sign_in === false;
  const arrival = useArrival((a) => a.purpose === "try" || a.code === "tried");
  const [tried, setTried] = useState(arrival?.code === "tried");
  const triedFailed: Said | null =
    arrival && arrival.code !== "tried" ? failedTrip(arrival.code, name, t("signIn.triedNothing")) : null;
  const without = provider.without_password;
  const facts: [string, ReactNode, string?][] = [
    [
      t("signIn.facts.button"),
      <>
        <ButtonPicture name={name} />
        <span className="sr-only">{t("signin:sso.signInWith", { name })}</span>
      </>,
    ],
    [t("signIn.facts.issuer"), provider.issuer, "font-mono break-all"],
    [t("signIn.facts.client"), provider.client_id, "font-mono break-all"],
    [
      t("signIn.facts.secret"),
      provider.set_by
        ? t("signIn.facts.secretSet")
        : provider.has_secret
          ? t("signIn.facts.secretKept")
          : t("signIn.facts.secretNone"),
    ],
    ...(provider.redirect
      ? ([[t("signIn.facts.redirect"), provider.redirect, "font-mono break-all"]] as [string, ReactNode, string][])
      : []),
    [
      t("signIn.facts.linked"),
      without.length
        ? t("signIn.facts.linkedWithout", {
            linked: t("signIn.facts.accounts", { count: provider.linked }),
            count: without.length,
          })
        : t("signIn.facts.accounts", { count: provider.linked }),
    ],
  ];
  if (provider.enabled && provider.state?.state === "working")
    facts.push([t("signIn.facts.answered"), capital(when(provider.state.at))]);
  return (
    <Section
      id="sso-h"
      title={t("signIn.title")}
      saved={change.saved}
      badge={
        <>
          <StatePill provider={provider} />
          {provider.new_accounts.who === "anyone" && <Badge>{t("signIn.anyonePill")}</Badge>}
        </>
      }
    >
      <Trouble provider={provider} owner={owner} />
      <Stranded names={stranded} />
      <dl className="grid gap-x-6 gap-y-3 text-base sm:grid-cols-[12rem_1fr]">
        {facts.map(([term, value, look]) => (
          <div key={term} className="contents">
            <dt className="text-ink-soft">{term}</dt>
            <dd className={cx("min-w-0", look)}>{value}</dd>
          </div>
        ))}
      </dl>
      {provider.set_by && <SetByEnvironment group="BOSH_OIDC_…" />}
      {owner ? (
        <div className="flex flex-wrap gap-3 empty:hidden">
          {provider.enabled && provider.address && <TryButton provider={provider} onStart={() => setTried(false)} />}
          {!provider.set_by && (
            <>
              <Link to={`${PAGE}/provider`} className={buttonClass("secondary")}>
                {t("signIn.change")}
              </Link>
              <Button kind="quiet" className="text-danger hover:text-danger" onClick={() => setRemoving(true)}>
                {t("signIn.remove")}
              </Button>
            </>
          )}
        </div>
      ) : (
        <p className="text-sm text-muted">{t("signIn.ownerChanges", { owner: ownersName })}</p>
      )}
      {triedFailed && <Notice tone="problem" title={triedFailed.title} />}
      {tried && <TriedCard provider={provider} onDone={() => setTried(false)} />}
      <Switch
        label={t("signin:sso.signInWith", { name })}
        checked={provider.enabled}
        disabled={!owner || change.isPending}
        hint={t("signIn.onHint")}
        onChange={(enabled) =>
          change.mutate(
            { enabled },
            {
              onSuccess: () =>
                say(
                  enabled
                    ? t("signIn.turnedOn", { name })
                    : `${t("signIn.turnedOff", { name })}${passwordsOff ? ` ${t("signIn.passwordsBack")}` : ""}`,
                ),
            },
          )
        }
      />
      {change.error && <Problem error={asError(change.error)} />}
      {removing && <Remove provider={provider} onClose={() => setRemoving(false)} />}
    </Section>
  );
}

function capital(text: string): string {
  return text.charAt(0).toLocaleUpperCase() + text.slice(1);
}

/** Why nobody signs in with it, and what to check; or, while it's off, who can't sign in at all. */
function Trouble({ provider, owner }: { provider: Provider; owner: boolean }) {
  const { t } = useTranslation(["users", "signin"]);
  const name = provider.name;
  const host = hostOf(provider.issuer);
  if (!provider.enabled) {
    const stuck = provider.without_password;
    if (!stuck.length) return null;
    return (
      <Notice
        tone="trouble"
        icon="alert"
        title={t("signIn.trouble.offStuck", { names: andList(stuck), count: stuck.length })}
      />
    );
  }
  if (!provider.address)
    return (
      <Notice tone="trouble" icon="alert" title={t("signIn.trouble.noAddress", { name })}>
        <p>{t("signIn.trouble.noAddressMore", { name })}</p>
        {owner && (
          <Link to="/settings/network/address" className={buttonClass("secondary", "mt-2 self-start")}>
            {t("signIn.trouble.noAddressSet")}
          </Link>
        )}
      </Notice>
    );
  const at = provider.state ? when(provider.state.at) : "";
  if (provider.state?.state === "unreachable")
    return (
      <Notice tone="problem" title={t("signIn.trouble.unreachable", { name, host, at })}>
        <p>{t("signIn.trouble.unreachableMore", { name })}</p>
        <p>{t("signIn.trouble.checkThat")}</p>
        <ul className="list-disc pl-5">
          <li>{t("signIn.trouble.opens")}</li>
          <li>{t("signIn.trouble.running", { name })}</li>
          <li>{t("signIn.trouble.certificate")}</li>
        </ul>
        {owner && <CheckAgain provider={provider} />}
      </Notice>
    );
  if (provider.state?.state === "unsuitable")
    return (
      <Notice tone="problem" title={t("signIn.trouble.unsuitable", { name, at })}>
        <p>{t("signIn.trouble.unsuitableMore", { name })}</p>
        {owner && <CheckAgain provider={provider} />}
      </Notice>
    );
  if (provider.state?.state === "turned_down")
    return (
      <Notice tone="problem" title={t("signIn.trouble.turnedDown", { name, at })}>
        <p>{t("signIn.trouble.checkThat")}</p>
        <ul className="list-disc pl-5">
          <li>{t(provider.set_by ? "signIn.trouble.clientSecretSet" : "signIn.trouble.clientSecret", { name })}</li>
          <li>{t("signIn.trouble.redirect", { name })}</li>
        </ul>
        {owner && !provider.set_by && (
          <Link to={`${PAGE}/provider`} className={buttonClass("secondary", "mt-2 self-start")}>
            {t("signIn.change")}
          </Link>
        )}
      </Notice>
    );
  return null;
}

/** Who can't sign in, as the server's environment sets, or set, another provider than theirs. */
function Stranded({ names }: { names: string[] }) {
  const { t } = useTranslation(["users", "signin"]);
  if (!names.length) return null;
  const said = { names: andList(names), count: names.length };
  return (
    <Notice tone="trouble" icon="alert" title={t("signIn.trouble.stranded", said)}>
      <p>{t("signIn.trouble.strandedMore", said)}</p>
    </Notice>
  );
}

function hostOf(address: string): string {
  try {
    return new URL(address).host;
  } catch {
    return address;
  }
}

/** Checks again that the provider answers, as it's set. */
function CheckAgain({ provider }: { provider: Provider }) {
  const { t } = useTranslation(["users", "signin"]);
  const client = useQueryClient();
  const say = useSay();
  const check = useMutation({
    mutationFn: () => callWithReason(api.POST("/api/v1/sign-in/providers/{kind}/check", providerPath)),
    onSuccess: (answer) => {
      providerChanged(client, answer);
      say(t("signIn.answered", { name: provider.name }));
    },
    // It may be out of order in another way now.
    onError: () => void client.invalidateQueries({ queryKey: providerQuery.queryKey }),
  });
  const failure = check.error instanceof Failure ? (check.error.fields.issuer ?? check.error.message) : undefined;
  return (
    <div className="mt-2 flex flex-col items-start gap-2">
      <Button kind="secondary" busy={check.isPending && t("signIn.checking")} onClick={() => check.mutate()}>
        {t("signIn.checkAgain")}
      </Button>
      {check.error && (
        <p role="alert" className="flex items-start gap-1.5 text-sm text-danger">
          <Icon name="alert" className="mt-px size-4" />
          {failure ?? asError(check.error).message}
        </p>
      )}
    </div>
  );
}

/** A try of a sign-in: through the provider and back, signing nobody in. */
function TryButton({ provider, onStart }: { provider: Provider; onStart: () => void }) {
  const { t } = useTranslation(["users", "signin"]);
  const [leaving, setLeaving] = useState(false);
  const go = useMutation({
    mutationFn: () => goThrough(provider.id, "try", { returnTo: PAGE }),
    onMutate: () => onStart(),
    onSuccess: () => setLeaving(true),
  });
  useShownAgain(() => {
    setLeaving(false);
    go.reset();
  });
  const elsewhere = !atSaved(provider.address) || reasonOf(go.error) === "sso_wrong_address";
  return (
    <>
      <Button
        kind="secondary"
        busy={(go.isPending || leaving) && t("signin:sso.opening", { name: provider.name })}
        onClick={() => go.mutate()}
      >
        {t("signIn.try")}
      </Button>
      {go.error && (
        <p role="alert" className="flex basis-full items-start gap-1.5 text-sm text-danger">
          <Icon name="alert" className="mt-px size-4" />
          {elsewhere ? (
            <span>
              <Trans
                t={t}
                i18nKey="signIn.openToTry"
                values={{ address: provider.address }}
                components={{ address: <span className="font-mono break-all" /> }}
              />
            </span>
          ) : (
            asError(go.error).message
          )}
        </p>
      )}
    </>
  );
}

/** What the provider said at a try: who, their groups, and what they'd be here. */
function TriedCard({ provider, onDone }: { provider: Provider; onDone: () => void }) {
  const { t } = useTranslation(["users", "signin"]);
  const tried = useQuery({
    queryKey: ["sso", "tried"],
    queryFn: () => call(api.GET("/api/v1/auth/sso/tried")),
    retry: false,
    staleTime: Infinity,
  });
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (tried.data) box.current?.focus();
  }, [tried.data]);
  if (tried.isPending) return <Skeleton className="h-48 w-full" />;
  if (tried.error)
    return tried.error instanceof Failure && tried.error.status === 404 ? null : <Problem error={tried.error} />;
  const answer = tried.data;
  const who = answer.name || answer.subject;
  return (
    <div
      ref={box}
      tabIndex={-1}
      role="region"
      aria-labelledby="sso-tried-h"
      className="flex flex-col gap-4 rounded-md border border-line bg-raised p-5 outline-none"
    >
      <h3 id="sso-tried-h" className="flex items-center gap-2 text-md font-semibold">
        <Icon name="check" className="size-5 text-primary-strong" />
        {t("signIn.tried.title", { name: provider.name, who })}
      </h3>
      <dl className="grid gap-x-6 gap-y-3 text-base sm:grid-cols-[10rem_1fr]">
        <dt className="text-ink-soft">{t("signIn.tried.subject")}</dt>
        <dd className="font-mono break-all">{answer.subject}</dd>
        <dt className="text-ink-soft">{t("signIn.tried.name")}</dt>
        <dd>{answer.name || t("signIn.tried.noName")}</dd>
        <dt className="text-ink-soft">{t("signIn.tried.groups")}</dt>
        <dd className="flex flex-wrap gap-2">
          {answer.groups.length
            ? answer.groups.map((g) => (
                <span key={g} className="rounded-sm bg-well px-2 py-0.5 font-mono text-sm">
                  {g}
                </span>
              ))
            : t("signIn.tried.noGroups")}
        </dd>
        <dt className="text-ink-soft">{t("signIn.tried.secondFactor")}</dt>
        <dd>{answer.second_factor ? t("signIn.tried.used") : t("signIn.tried.notUsed")}</dd>
        <dt className="text-ink-soft">{t("signIn.tried.here")}</dt>
        <dd>{hereSentence(answer, provider, t)}</dd>
      </dl>
      <p className="text-sm text-muted">{t("signIn.tried.nothing")}</p>
      <Button kind="secondary" className="self-start" onClick={onDone}>
        {t("signIn.tried.done")}
      </Button>
    </div>
  );
}

function hereSentence(
  answer: Tried,
  provider: Provider,
  t: ReturnType<typeof useTranslation<["users", "signin"]>>["t"],
) {
  const group = provider.admin_group ?? "";
  const admin = answer.administrator && group ? t("signIn.tried.admin", { group }) : "";
  const first = answer.linked_to
    ? t("signIn.tried.linkedTo", { account: answer.linked_to })
    : answer.would_make_account
      ? t("signIn.tried.wouldMake")
      : t("signIn.tried.wouldRefuse");
  return admin ? `${first} ${admin}` : first;
}

function Remove({ provider, onClose }: { provider: Provider; onClose: () => void }) {
  const { t } = useTranslation(["users", "signin"]);
  const client = useQueryClient();
  const say = useSay();
  const name = provider.name;
  const passwordsOff = useQuery(signInSettingsQuery).data?.password_sign_in === false;
  const remove = useMutation({
    mutationFn: () => call(api.DELETE("/api/v1/sign-in/providers/{kind}", providerPath)),
    onSuccess: () => {
      providerChanged(client, null);
      void client.invalidateQueries({ queryKey: ["sso"] });
      void client.invalidateQueries({ queryKey: ["accounts"] });
      void client.invalidateQueries({ queryKey: signInSettingsQuery.queryKey });
      void client.invalidateQueries({ queryKey: signInOptionsQuery.queryKey });
      say(`${t("signIn.removed", { name })}${passwordsOff ? ` ${t("signIn.passwordsBack")}` : ""}`);
      onClose();
    },
  });
  const stuck = provider.without_password;
  return (
    <AskFirst
      title={t("signIn.removeTitle", { name })}
      confirm={t("signIn.removeConfirm", { name })}
      busy={remove.isPending && t("signIn.removing")}
      error={remove.error}
      onConfirm={() => remove.mutate()}
      onCancel={onClose}
    >
      <p>{t("signIn.removeLine", { count: provider.linked })}</p>
      {passwordsOff && <p>{t("signIn.passwordsBackAsk")}</p>}
      {stuck.length > 0 && (
        <p>
          <strong>{t("signIn.noPasswordNames", { names: andList(stuck), count: stuck.length })}</strong>
          {t("signIn.removeStuck", { count: stuck.length })}
        </p>
      )}
    </AskFirst>
  );
}

/* ---------- New accounts ---------- */

type Who = Provider["new_accounts"]["who"];

/** The starting limits as the invitation's fields edit them. */
type LimitsDraft = AgeDraft & { every: boolean; libraries: string[]; home: boolean };

function draftOf(starting: Starting, systems: RatingSystem[], country: string, libraries: Library[]): LimitsDraft {
  const age = starting.age_limit;
  const years = age?.kind === "age" ? age.age : 12;
  const at = age?.kind === "rating" ? age.country : country;
  return {
    every: starting.libraries == null,
    libraries: starting.libraries ?? libraries.map((l) => l.id),
    how: age?.kind === "rating" ? "rating" : age?.kind === "age" ? "age" : "none",
    country: at,
    rating:
      age?.kind === "rating"
        ? age.rating
        : (ratingFor(
            systems.find((s) => s.country === at),
            years,
          ) ?? ""),
    age: years,
    month: 1,
    year: 2000,
    home: Boolean(starting.home),
  };
}

function startingOf(draft: LimitsDraft): Starting {
  return {
    libraries: draft.every ? null : draft.libraries,
    age_limit: ageLimit(draft),
    home: draft.home,
  };
}

function NewAccounts({ provider, owner }: { provider: Provider; owner: boolean }) {
  const { t } = useTranslation(["users", "signin"]);
  const say = useSay();
  const change = useChange();
  const name = provider.name;
  const saved = provider.new_accounts;
  // A choice made but not saved yet: Anyone until it's confirmed, a group until it's named.
  const [picked, setPicked] = useState<Who | null>(null);
  const chosen = picked ?? saved.who;
  const groupField = useRef<HTMLInputElement>(null);
  const [group, setGroup] = useEdited(
    saved.group ?? "",
    change.isPending ? (change.variables.new_accounts?.group ?? undefined) : undefined,
  );
  // Who and their starting limits are one change, sent one at a time, each
  // built on the provider as last saved, so neither undoes the other. What
  // waits goes once that's answered; a part that failed isn't sent again.
  const client = useQueryClient();
  const queue = useRef<{ busy: boolean; waiting: Part[] }>({ busy: false, waiting: [] });
  const fire = (parts: Part[]) => {
    const q = queue.current;
    q.busy = true;
    const now = providerNow(client)?.new_accounts ?? saved;
    const body: NewAccountsBody = {
      who: now.who,
      group: now.group ?? null,
      starting: now.starting,
      ...Object.assign({}, ...parts.map((p) => p.part)),
      confirm_anyone: parts.some((p) => p.part.confirm_anyone),
    };
    change
      .mutateAsync({ new_accounts: body })
      .then(
        () => parts.forEach((p) => p.onSuccess()),
        () => {},
      )
      .finally(() => {
        q.busy = false;
        const waiting = q.waiting;
        q.waiting = [];
        if (waiting.length) fire(waiting);
      });
  };
  const send: Send = (part, onSuccess) => {
    const q = queue.current;
    if (q.busy) q.waiting.push({ part, onSuccess });
    else fire([{ part, onSuccess }]);
  };
  // The limits' fields are shown once what they're chosen from is here.
  const ratingsHere = useQuery(ratingsQuery).isSuccess;
  const librariesHere = useQuery(librariesQuery).isSuccess;
  const limitsShown = ratingsHere && librariesHere;
  const besideItsField = ["group", ...(chosen !== "nobody" && limitsShown ? ["libraries", "age_limit", "age"] : [])];
  const save = (who: Who, extra: { group?: string; confirm_anyone?: boolean } = {}, said?: string) =>
    send(
      { who, ...(extra.group !== undefined && { group: extra.group }), confirm_anyone: extra.confirm_anyone ?? false },
      () => {
        setPicked(null);
        say(said ?? t("signIn.new.saved"));
      },
    );
  const choose = (who: Who) => {
    if (who === "nobody") return save("nobody");
    if (who === "anyone") return setPicked(saved.who === "anyone" ? null : "anyone");
    // A group named before is kept for coming back to.
    if (saved.group) return save("group");
    setPicked("group");
    requestAnimationFrame(() => groupField.current?.focus());
  };
  const saveGroup = () => {
    const typed = group.trim();
    if (!typed || (typed === (saved.group ?? "") && saved.who === "group")) return;
    save("group", { group: typed });
  };
  const choices: { who: Who; label: string; line: string }[] = [
    { who: "nobody", label: t("signIn.new.nobody"), line: t("signIn.new.nobodyLine") },
    { who: "anyone", label: t("signIn.new.anyone", { name }), line: t("signIn.new.anyoneLine", { name }) },
    { who: "group", label: t("signIn.new.group"), line: t("signIn.new.groupLine") },
  ];
  return (
    <Section id="sso-new-h" title={t("signIn.new.title")} saved={change.saved}>
      <fieldset className="flex flex-col gap-1">
        <legend className="mb-1.5 text-sm font-semibold text-ink-soft">{t("signIn.new.legend")}</legend>
        {choices.map((choice) => (
          <div key={choice.who} className="flex flex-col">
            <Choice
              name="sso-new"
              checked={chosen === choice.who}
              disabled={!owner || change.isPending}
              label={choice.label}
              line={choice.line}
              onChange={() => choose(choice.who)}
            />
            {choice.who === "anyone" && chosen === "anyone" && picked === "anyone" && (
              <div className="mb-2 ml-7" role="group" aria-labelledby="sso-anyone-q">
                <Notice
                  tone="caution"
                  live={false}
                  title={<span id="sso-anyone-q">{t("signIn.new.anyoneAsk", { name })}</span>}
                >
                  <div className="mt-2 flex flex-wrap gap-3">
                    <Button
                      kind="primary"
                      busy={change.isPending && t("signIn.saving")}
                      onClick={() => save("anyone", { confirm_anyone: true }, t("signIn.new.anyoneSaved", { name }))}
                    >
                      {t("signIn.new.anyoneConfirm")}
                    </Button>
                    <Button kind="quiet" onClick={() => setPicked(null)} disabled={change.isPending}>
                      {t("cancel")}
                    </Button>
                  </div>
                </Notice>
              </div>
            )}
            {choice.who === "group" && chosen === "group" && (
              <form
                noValidate
                className="mb-2 ml-7 max-w-sm"
                onSubmit={(event: FormEvent<HTMLFormElement>) => {
                  event.preventDefault();
                  saveGroup();
                }}
              >
                <Field
                  ref={groupField}
                  label={t("signIn.new.groupField")}
                  className="[&_input]:font-mono"
                  autoComplete="off"
                  spellCheck={false}
                  autoCapitalize="none"
                  readOnly={!owner}
                  value={group}
                  hint={t("signIn.new.groupHint", { name })}
                  error={fieldError(change.error, "group")}
                  onChange={(event) => setGroup(event.target.value)}
                  onBlur={saveGroup}
                />
              </form>
            )}
          </div>
        ))}
      </fieldset>
      {/* The one change's error, once: a field's beside its field, where that field is shown. */}
      {change.error && !besideItsField.some((f) => fieldError(change.error, f)) && (
        <Problem error={asError(change.error)} />
      )}
      {chosen !== "nobody" && (
        <StartingLimits
          provider={provider}
          owner={owner}
          chosen={chosen}
          group={group.trim() || saved.group || ""}
          send={send}
          change={change}
        />
      )}
    </Section>
  );
}

/** What accounts made at a first sign-in start with: members, with these limits. */
type NewAccountsBody = components["schemas"]["NewAccountsRequest"];
type Send = (part: Partial<NewAccountsBody>, onSuccess: () => void) => void;
type Part = { part: Partial<NewAccountsBody>; onSuccess: () => void };

function StartingLimits(props: {
  provider: Provider;
  owner: boolean;
  chosen: Who;
  group: string;
  send: Send;
  change: ReturnType<typeof useChange>;
}) {
  const { t } = useTranslation(["users", "signin"]);
  const ratings = useQuery(ratingsQuery);
  const libraries = useQuery(librariesQuery);
  const failed = ratings.error ?? libraries.error;
  return (
    <div role="group" aria-labelledby="sso-start-h" className="flex flex-col gap-5 border-t border-line pt-5">
      <h3 id="sso-start-h" className="text-md font-semibold">
        {props.chosen === "anyone" ? (
          t("signIn.new.startAnyone", { name: props.provider.name })
        ) : props.group ? (
          <Trans
            t={t}
            i18nKey="signIn.new.startGroup"
            values={{ group: props.group }}
            components={{ group: <span className="font-mono" /> }}
          />
        ) : (
          t("signIn.new.startTheGroup")
        )}
      </h3>
      {failed && <Problem error={failed} />}
      {!failed && (!ratings.data || !libraries.data) && <Skeleton className="h-48 w-full" />}
      {ratings.data && libraries.data && (
        <LimitsForm
          provider={props.provider}
          owner={props.owner}
          systems={ratings.data.items}
          libraries={libraries.data.items}
          send={props.send}
          change={props.change}
        />
      )}
    </div>
  );
}

function LimitsForm(props: {
  provider: Provider;
  owner: boolean;
  systems: RatingSystem[];
  libraries: Library[];
  send: Send;
  change: ReturnType<typeof useChange>;
}) {
  const { t } = useTranslation(["users", "signin"]);
  const say = useSay();
  const { change } = props;
  const saved = props.provider.new_accounts;
  const country = startingCountry(props.systems, null, useServerCountry());
  const [draft, setDraft] = useState(() => draftOf(saved.starting, props.systems, country, props.libraries));
  const [problem, setProblem] = useState<string>();
  const set = (next: Partial<LimitsDraft>) => {
    const whole = { ...draft, ...next };
    setDraft(whole);
    if (!whole.every && whole.libraries.length === 0) {
      setProblem(t("new.oneLibrary"));
      return;
    }
    setProblem(undefined);
    // A rating's country chosen before its rating: saved once one is.
    if (whole.how === "rating" && !whole.rating) return;
    props.send({ starting: startingOf(whole) }, () => say(t("signIn.new.startSaved")));
  };
  return (
    <>
      <InviteLibraries
        draft={draft}
        libraries={props.libraries}
        disabled={!props.owner}
        error={problem ?? fieldError(change.error, "libraries")}
        onChange={set}
      />
      <InviteAge
        draft={draft}
        systems={props.systems}
        birthday={false}
        disabled={!props.owner}
        error={fieldError(change.error, "age_limit") ?? fieldError(change.error, "age")}
        onChange={set}
      />
      <Switch
        label={t("home.lives")}
        checked={draft.home}
        disabled={!props.owner}
        hint={t("signIn.new.homeHint")}
        onChange={(home) => set({ home })}
      />
      <p className="text-sm text-muted">{t("signIn.new.later")}</p>
    </>
  );
}

/* ---------- Administrators and signing out ---------- */

function Administrators({ provider, owner, ownersName }: { provider: Provider; owner: boolean; ownersName: string }) {
  const { t } = useTranslation(["users", "signin"]);
  const say = useSay();
  const change = useChange();
  const saved = provider.admin_group ?? "";
  const [group, setGroup] = useEdited(
    saved,
    change.isPending ? (change.variables.admin_group ?? undefined) : undefined,
  );
  const save = () => {
    const typed = group.trim();
    if (typed === saved) return;
    change.mutate(
      { admin_group: typed },
      { onSuccess: () => say(typed ? t("signIn.admins.saved", { group: typed }) : t("signIn.admins.cleared")) },
    );
  };
  return (
    <Section id="sso-adm-h" title={t("signIn.admins.title")} saved={change.saved}>
      <form
        noValidate
        className="max-w-sm"
        onSubmit={(event) => {
          event.preventDefault();
          save();
        }}
      >
        <Field
          label={t("signIn.admins.field")}
          required={false}
          className="[&_input]:font-mono"
          autoComplete="off"
          spellCheck={false}
          autoCapitalize="none"
          readOnly={!owner}
          value={group}
          hint={t("signIn.admins.hint", { name: provider.name, owner: ownersName })}
          error={fieldError(change.error, "admin_group")}
          onChange={(event) => setGroup(event.target.value)}
          onBlur={save}
        />
      </form>
      {change.error && !fieldError(change.error, "admin_group") && <Problem error={asError(change.error)} />}
    </Section>
  );
}

function SigningOut({ provider, owner }: { provider: Provider; owner: boolean }) {
  const { t } = useTranslation(["users", "signin"]);
  const say = useSay();
  const change = useChange();
  const name = provider.name;
  const on = provider.sign_out_there;
  return (
    <Section id="sso-out-h" title={t("signIn.out.title")} saved={change.saved}>
      <Switch
        label={t("signIn.out.label", { name })}
        checked={on}
        disabled={!owner || change.isPending}
        hint={on ? t("signIn.out.on", { name }) : t("signIn.out.off", { name })}
        onChange={(sign_out_there) =>
          change.mutate({ sign_out_there }, { onSuccess: () => say(t("signIn.out.saved")) })
        }
      />
      {change.error && <Problem error={asError(change.error)} />}
    </Section>
  );
}
