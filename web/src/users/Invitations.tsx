// Invitations (specs/accounts.md#invitations): a link that makes one
// account, with the role, libraries, an age limit and labels it
// starts with. Its link is shown once (DESIGN.md#shown-once); the list
// keeps each as waiting, used, expired or withdrawn, and a waiting one
// can be withdrawn.
import { AddressOffer } from "../address/Offer";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useId, useRef, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { Link, Navigate, useNavigate } from "react-router";
import { api, call, Failure, type Library, type Me, wasUnsent } from "../api";
import type { Account, Role } from "../account/data";
import { andList, count, date, when } from "../format";
import { t as tText } from "../i18n";
import { Labels, orList, quoted } from "../limits/Labels";
import {
  AGE_AT_MOST,
  birthdayAge,
  birthdayFor,
  listedRating,
  shownApply,
  labelsQuery,
  ratingChoice,
  ratedAt,
  ratingAge,
  ratingsQuery,
  startingCountry,
  useRatingChange,
  useServerCountry,
  type Month,
  type RatingPicked,
  type RatingSystem,
  type ShowMode,
} from "../limits/data";
import { BirthdayPick } from "../limits/LimitsEditor";
import { FieldProblem } from "../limits/parts";
import { AreaHead, aboutFields, asError, Choose, fieldError, useFlash, useSay } from "../settings/common";
import { librariesQuery } from "../shell/Shell";
import {
  AskFirst,
  Badge,
  Button,
  buttonClass,
  cx,
  Field,
  Icon,
  Notice,
  NumberStepper,
  Problem,
  Skeleton,
  Switch,
  Segmented,
  NamesIn,
  useErrorFocus,
} from "../ui";
import {
  accountsQuery,
  invitationsQuery,
  isOwner,
  mayManage,
  nameOf,
  ownerName,
  type Invitation,
  type InvitationLimits,
} from "./data";
import { AddProfileDialog, UsersTabs } from "./parts";
import { countryName } from "../names";
import { Addresses } from "../address/Addresses";
import { connectionsQuery } from "../settings/tmdb";
import { addressQuery, onInternet } from "../settings/address/data";
import { useAddresses } from "../address/data";

/** The month an invitation's birthday is read against: UTC, as the server checks invitations (#343). */
function invitationMonth(now = new Date()): Month {
  return { year: now.getUTCFullYear(), month: now.getUTCMonth() + 1 };
}

const back = (label: string) => ({ to: "/settings/users/invitations", label });

/** "Every library", or their names. */
function librariesText(ids: readonly string[] | null | undefined, libraries: readonly Library[]): string {
  if (!ids) return tText("users:invitations.everyLibrary");
  const names = libraries.filter((l) => ids.includes(l.id)).map((l) => l.name);
  return names.length
    ? names.join(tText("common:list.separator"))
    : tText("users:invitations.librariesGone", { count: ids.length });
}

/** "No age limit", "Up to age 12", "Up to 15 (United Kingdom)", "Born March 2017: up to age 9 now". */
function ageText(limits: InvitationLimits): string {
  const age = limits.age_limit;
  if (!age) return tText("users:invitations.noAge");
  if (age.kind === "age") return tText("users:invitations.upToAge", { age: age.age });
  if (age.kind === "birthday") {
    const born = date(Date.UTC(age.year, age.month - 1, 1), { month: "long", year: "numeric", timeZone: "UTC" });
    const now = birthdayAge(age.month, age.year, invitationMonth());
    return now === null
      ? tText("users:invitations.bornNoLimit", { born, most: AGE_AT_MOST })
      : tText("users:invitations.bornUpTo", { born, age: now });
  }
  return tText("users:invitations.upToRating", { rating: age.rating, country: countryName(age.country) });
}

/** The labels `labelsText` names. */
const namedLabels = (limits: InvitationLimits) => [...(limits.labels_hidden ?? []), ...(limits.labels_shown ?? [])];

/** The labels by name, as an administrator scanning the list needs them: Hides “Scary” · Shows “Bluey” past the age limit. */
function labelsText(limits: InvitationLimits): string {
  const hidden = limits.labels_hidden ?? [];
  const shown = limits.labels_shown ?? [];
  const show = limits.show_mode ?? "as_well";
  const parts: string[] = [];
  if (hidden.length) parts.push(tText("users:invitations.hidesNamed", { labels: andList(quoted(hidden)) }));
  if (shownApply(shown, show, Boolean(limits.age_limit))) {
    parts.push(
      show === "instead"
        ? tText("limits:labels.onlyLabeled", { labels: orList(quoted(shown)) })
        : tText("users:invitations.showsNamed", { labels: andList(quoted(shown)) }),
    );
  }
  return parts.join(" · ");
}

export function InvitationsPage({ me }: { me: Me }) {
  const { t } = useTranslation(["users", "common", "limits"]);
  const invitations = useQuery(invitationsQuery);
  const libraries = useQuery(librariesQuery);
  const flash = useFlash();
  const [withdrawing, setWithdrawing] = useState<Invitation | null>(null);
  const items = invitations.data ?? [];
  const waiting = items.filter((i) => i.state === "waiting");
  const done = items.filter((i) => i.state !== "waiting");
  // An administrator's invitation is the owner's alone to withdraw (the server says `owner_only` to anyone else).
  const mayWithdraw = (i: Invitation) => i.role !== "administrator" || isOwner(me);
  const row = (i: Invitation) => (
    <Row
      key={i.id}
      invitation={i}
      libraries={libraries.data?.items ?? []}
      onWithdraw={mayWithdraw(i) ? () => setWithdrawing(i) : undefined}
    />
  );
  return (
    <div className="flex flex-col gap-section" aria-busy={invitations.isPending || undefined}>
      <AreaHead
        area="users"
        action={
          <Link to="/settings/users/invitations/new" className={buttonClass("primary")}>
            <Icon name="plus" className="size-5" />
            {t("invite")}
          </Link>
        }
      />
      {flash && <Notice tone="good" title={flash} className="max-w-[44rem]" />}
      <div className="flex flex-col gap-5">
        <UsersTabs />
        <p className="max-w-[44rem] text-base text-ink-soft">{t("invitations.lede")}</p>
        {invitations.error && !invitations.data && (
          <Problem error={invitations.error} retry={() => void invitations.refetch()} />
        )}
        {invitations.isPending && <Skeleton className="h-40 w-full" />}
        {invitations.data && (
          <>
            <section aria-labelledby="inv-waiting" className="flex flex-col gap-2">
              <h2 id="inv-waiting" className="flex items-center gap-2 font-display text-subheading">
                {t("invitations.waiting")} <span className="font-sans text-md text-muted">{waiting.length}</span>
              </h2>
              {waiting.length ? (
                <ul className="flex flex-col border-t border-line">{waiting.map(row)}</ul>
              ) : (
                <p className="text-base text-muted">{t("invitations.noneWaiting")}</p>
              )}
            </section>
            {done.length > 0 && (
              <details className="group flex flex-col gap-2">
                <summary className="flex min-h-11 cursor-pointer list-none items-center gap-2 [&::-webkit-details-marker]:hidden">
                  <h2 className="flex items-center gap-2 font-display text-subheading">
                    {t("invitations.done")} <span className="font-sans text-md text-muted">{done.length}</span>
                  </h2>
                  <Icon name="down" className="size-5 transition-transform group-open:rotate-180" />
                </summary>
                <ul className="flex flex-col border-t border-line">{done.map(row)}</ul>
              </details>
            )}
          </>
        )}
      </div>
      {withdrawing && <Withdraw invitation={withdrawing} onClose={() => setWithdrawing(null)} />}
    </div>
  );
}

function Row({
  invitation: i,
  libraries,
  onWithdraw,
}: {
  invitation: Invitation;
  libraries: Library[];
  onWithdraw?: () => void;
}) {
  const { t } = useTranslation(["users", "common", "limits"]);
  const facts = [t(`common:roles.${i.role}`)];
  if (i.role === "member") {
    facts.push(librariesText(i.limits.libraries, libraries), ageText(i.limits));
    const labels = labelsText(i.limits);
    if (labels) facts.push(labels);
  }
  if (i.home) facts.push(t("homeNetwork"));
  const state =
    i.state === "waiting" ? (
      <>
        <Badge tone="ok">{t("invitations.states.waiting")}</Badge>
        <small className="text-sm text-muted">{t("invitations.until", { when: when(i.expires) })}</small>
      </>
    ) : (
      <>
        <Badge tone="state">{t(`invitations.states.${i.state}`)}</Badge>
        <small className="text-sm text-muted">
          {i.state === "used"
            ? i.used_by
              ? t("invitations.usedBy", { name: i.used_by, when: when(i.used) })
              : when(i.used)
            : i.state === "withdrawn"
              ? when(i.withdrawn)
              : when(i.expires)}
        </small>
      </>
    );
  return (
    <li
      className={cx(
        "grid gap-x-4 gap-y-1 border-b border-line py-3 wide:grid-cols-[minmax(0,1fr)_auto_auto] wide:items-center",
        i.state !== "waiting" && "text-ink-soft",
      )}
    >
      <div className="flex min-w-0 flex-col gap-0.5">
        <strong className="font-semibold">{invitationLabel(i)}</strong>
        {i.recipient && <span className="text-sm [overflow-wrap:anywhere]">{i.recipient}</span>}
        {i.delivery && <span className="text-sm text-ink-soft">{t(`invitations.${deliveryStatus(i.delivery)}`)}</span>}
        <small className="text-sm [overflow-wrap:anywhere] text-muted">
          <NamesIn text={facts.join(" · ")} names={namedLabels(i.limits)} />
        </small>
        <small className="text-xs text-muted">
          {i.made_by
            ? t("invitations.madeBy", { name: i.made_by, when: when(i.created) })
            : t("invitations.made", { when: when(i.created) })}
        </small>
      </div>
      <div className="flex items-center gap-2">{state}</div>
      <div>
        {i.state === "waiting" && onWithdraw && (
          <Button
            kind="quiet"
            onClick={onWithdraw}
            aria-label={
              i.note
                ? t("invitations.withdrawNamed", { note: i.note })
                : t("invitations.withdrawNumbered", { number: count(i.number) })
            }
          >
            {t("invitations.withdraw")}
          </Button>
        )}
      </div>
    </li>
  );
}

/** An answer that trying again can't change: used meanwhile, gone, or the owner's to withdraw. */
function cantWithdraw(error: unknown): boolean {
  return (
    error instanceof Failure &&
    (error.reason === "invitation_gone" || error.reason === "owner_only" || error.status === 404)
  );
}

function Withdraw({ invitation, onClose }: { invitation: Invitation; onClose: () => void }) {
  const { t } = useTranslation(["users", "common", "limits"]);
  const client = useQueryClient();
  const say = useSay();
  const withdraw = useMutation({
    mutationFn: () => call(api.DELETE("/api/v1/invitations/{id}", { params: { path: { id: invitation.id } } })),
    // Used or gone meanwhile: the server says so, and the list is asked again.
    onError: (error) => {
      if (cantWithdraw(error)) void client.invalidateQueries({ queryKey: invitationsQuery.queryKey });
    },
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: invitationsQuery.queryKey });
      say(t("invitations.withdrawn"));
      onClose();
    },
  });
  return (
    <AskFirst
      title={
        invitation.note
          ? t("invitations.askNamed", { note: invitation.note })
          : t("invitations.askNumbered", { number: count(invitation.number) })
      }
      confirm={t("invitations.askConfirm")}
      busy={withdraw.isPending && t("invitations.withdrawing")}
      error={withdraw.error}
      over={cantWithdraw(withdraw.error)}
      onConfirm={() => withdraw.mutate()}
      onCancel={() => {
        withdraw.reset();
        onClose();
      }}
    >
      <p>{t("invitations.askBody")}</p>
    </AskFirst>
  );
}

type Draft = {
  note: string;
  role: Role;
  every: boolean;
  libraries: string[];
  how: "none" | "rating" | "age" | "birthday";
  country: string;
  /** None ("") until one is chosen. */
  rating: string;
  /** The age the limit holds to, however it's set, so another way of setting it starts there. */
  age: number;
  month: number;
  year: number;
  hidden: string[];
  shown: string[];
  show: ShowMode;
  home: boolean;
  days: number;
};

/** The age limit a draft makes. */
export function ageLimit(draft: AgeDraft): InvitationLimits["age_limit"] {
  switch (draft.how) {
    case "none":
      return null;
    case "age":
      return { kind: "age", age: draft.age };
    case "birthday":
      return { kind: "birthday", month: draft.month, year: draft.year };
    case "rating":
      // None picked, where the country has none within the age: that stays.
      return draft.rating
        ? { kind: "rating", country: draft.country, rating: draft.rating }
        : { kind: "age", age: draft.age };
  }
}

type MadeInvitation = import("../schema").components["schemas"]["MadeInvitation"];

/** Invite someone: what the new account starts with, and the link, shown once. */
export function NewInvitation({ me }: { me: Me }) {
  const { t } = useTranslation(["users", "common", "limits"]);
  const ratings = useQuery(ratingsQuery);
  const labels = useQuery(labelsQuery);
  const libraries = useQuery(librariesQuery);
  const [made, setMade] = useState<MadeInvitation | null>(null);
  if (made)
    return (
      <>
        <Made made={made} libraries={libraries.data?.items ?? []} />
        {!made.invitation.home && <AddressOffer me={me} occasion="invite" />}
      </>
    );
  const failed = ratings.error ?? labels.error ?? libraries.error;
  const ready = ratings.data && labels.data && libraries.data;
  return (
    <div className="flex flex-col gap-section">
      <AreaHead area="users" title={t("new.title")} back={back(t("tabs.invitations"))} line={t("new.lede")} />
      {failed && !ready && <Problem error={failed} />}
      {!ready && !failed && <Skeleton className="h-96 w-full max-w-[44rem]" />}
      {ready && (
        <Form
          me={me}
          systems={ratings.data.items}
          labels={labels.data.items}
          libraries={libraries.data.items}
          onMade={setMade}
        />
      )}
    </div>
  );
}

function invitationLabel(i: Invitation) {
  return i.note || tText("users:invitations.noNote", { number: count(i.number) });
}

function Form(props: {
  me: Me;
  systems: RatingSystem[];
  labels: string[];
  libraries: Library[];
  onMade: (made: MadeInvitation) => void;
}) {
  const { t } = useTranslation(["users", "common", "limits"]);
  const client = useQueryClient();
  const owner = isOwner(props.me);
  const mail = useQuery(connectionsQuery).data?.items.some((c) => c.integration === "smtp");
  const bosh = useQuery({ ...addressQuery, enabled: !!mail }).data;
  const way = bosh?.way ?? "home";
  // Nowhere for the link to lead: the message couldn't be sent.
  const noAddress = bosh && !bosh.url && !bosh.local;
  const [email, setEmail] = useState("");
  // Typed before it was known no address could go in the link: the field is gone, so it isn't sent.
  const recipient = noAddress ? "" : email.trim();
  const accounts = useQuery(accountsQuery);
  const country = startingCountry(props.systems, null, useServerCountry());
  const [draft, setDraft] = useState<Draft>(() => ({
    note: "",
    role: "member",
    every: true,
    libraries: props.libraries.map((l) => l.id),
    how: "none",
    country,
    rating: "",
    age: 12,
    // Twelve years ago this month, as a profile's birthday starts.
    month: invitationMonth().month,
    year: invitationMonth().year - 12,
    hidden: [],
    shown: [],
    show: "as_well",
    home: false,
    days: 7,
  }));
  const [problem, setProblem] = useState<string | undefined>();
  const set = (change: Partial<Draft>) => {
    setDraft((d) => ({ ...d, ...change }));
    if ("libraries" in change || "every" in change) setProblem(undefined);
  };
  const member = draft.role === "member";
  const make = useMutation({
    gcTime: 0,
    mutationFn: () => {
      const limits: InvitationLimits | undefined = member
        ? {
            libraries: draft.every ? null : draft.libraries,
            age_limit: ageLimit(draft),
            labels_hidden: draft.hidden,
            labels_shown: draft.shown,
            show_mode: draft.show,
          }
        : undefined;
      return call(
        api.POST("/api/v1/invitations", {
          body: {
            email: recipient || undefined,
            note: draft.note.trim(),
            role: draft.role,
            home: draft.home,
            days: draft.days,
            limits,
          },
        }),
      );
    },
    onSuccess: (answer) => {
      void client.invalidateQueries({ queryKey: invitationsQuery.queryKey });
      props.onMade(answer);
    },
  });
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (make.isPending) return;
    if (member && !draft.every && draft.libraries.length === 0) {
      setProblem(t("new.oneLibrary"));
      return toError();
    }
    setProblem(undefined);
    make.mutate();
  };
  const [form, toError] = useErrorFocus(make);
  const expiry = (days: number) => date(Date.now() + days * 86_400_000, { month: "long", day: "numeric" });
  return (
    <form ref={form} noValidate onSubmit={submit} className="flex max-w-[44rem] flex-col gap-6">
      <OrAddProfile accounts={accounts.data?.filter((a) => !a.disabled && mayManage(props.me, a)) ?? []} />
      <Field
        label={t("new.note")}
        required={false}
        maxLength={64}
        hint={t("new.noteHint")}
        autoComplete="off"
        value={draft.note}
        error={fieldError(make.error, "note")}
        onChange={(event) => set({ note: event.target.value })}
      />
      <div className="flex flex-col gap-1.5">
        <Segmented<Role>
          legend={t("new.role")}
          value={draft.role}
          onChange={(role) => set({ role })}
          choices={[
            { value: "member", label: t("common:roles.member") },
            { value: "administrator", label: t("common:roles.administrator"), disabled: !owner },
          ]}
        />
        {!owner && (
          <p className="text-sm text-muted">
            {t("new.ownerInvitesAdmins", { owner: ownerName(accounts.data) ?? t("theOwner") })}
          </p>
        )}
      </div>
      {member ? (
        <>
          <InviteLibraries
            draft={draft}
            libraries={props.libraries}
            error={problem ?? fieldError(make.error, "libraries")}
            onChange={set}
          />
          <InviteAge
            draft={draft}
            systems={props.systems}
            error={fieldError(make.error, "age_limit") ?? fieldError(make.error, "age")}
            onChange={set}
          />
          <Labels
            scope="invitation"
            value={{ hidden: draft.hidden, shown: draft.shown, show: draft.show }}
            hasAge={draft.how !== "none"}
            subject={null}
            admin
            available={props.labels}
            error={fieldError(make.error, "labels_hidden") ?? fieldError(make.error, "labels_shown")}
            onChange={(next) => set(next)}
          />
        </>
      ) : (
        <p className="text-sm text-muted">{t("new.adminsSeeAll")}</p>
      )}
      <Switch
        label={t("home.lives")}
        checked={draft.home}
        hint={t("new.homeHint")}
        onChange={(home) => set({ home })}
      />
      <Choose
        label={t("new.expires")}
        value={String(draft.days)}
        hint={t("new.expiresHint")}
        choices={[
          { value: "1", label: t("new.tomorrow") },
          { value: "7", label: t("new.inAWeek", { date: expiry(7) }) },
          { value: "30", label: t("new.inThirty", { date: expiry(30) }) },
        ]}
        onChange={(days) => set({ days: Number(days) })}
      />
      {mail && noAddress && <p className="text-base text-ink-soft">{t("new.emailNeedsAddress")}</p>}
      {(mail || email) && !noAddress && (
        <Field
          label={t("make.email")}
          type="email"
          autoComplete="off"
          required={false}
          value={email}
          readOnly={make.isPending}
          hint={[t("new.emailHint"), !onInternet(way) ? t(way === "tailscale" ? "new.tail" : "new.homeOnly") : ""].join(
            " ",
          )}
          error={fieldError(make.error, "email")}
          onChange={(e) => {
            setEmail(e.target.value);
            if (fieldError(make.error, "email")) make.reset();
          }}
        />
      )}
      {make.error && !aboutFields(make.error) && <Problem error={asError(make.error)} />}
      <div className="flex flex-wrap gap-3">
        <Button type="submit" kind="primary" busy={make.isPending && t(recipient ? "new.sending" : "new.making")}>
          {t(recipient ? "new.send" : "new.confirm")}
        </Button>
        <Link to="/settings/users/invitations" className={buttonClass("quiet")}>
          {t("cancel")}
        </Link>
      </div>
    </form>
  );
}

/** Someone who'll watch on an account that's here needs a profile, not an invitation. */
function OrAddProfile({ accounts }: { accounts: Account[] }) {
  const { t } = useTranslation(["users", "common", "limits"]);
  const id = useId();
  const [chosen, setChosen] = useState("");
  const [adding, setAdding] = useState(false);
  const account = accounts.find((a) => a.id === (chosen || accounts[0]?.id));
  if (!accounts.length) return null;
  return (
    <Notice tone="trouble" icon="users" live={false} title={t("new.orTitle")}>
      <p>{t("new.orLine")}</p>
      <div className="mt-1 flex flex-wrap items-end gap-3">
        <label htmlFor={id} className="sr-only">
          {t("new.orAccount")}
        </label>
        <select
          id={id}
          value={account?.id ?? ""}
          onChange={(event) => setChosen(event.target.value)}
          className="block h-11 min-w-[12rem] rounded-sm border border-line-control bg-raised px-3 text-md text-ink"
        >
          {accounts.map((a) => (
            <option key={a.id} value={a.id}>
              {t("new.orOption", { name: nameOf(a) })}
            </option>
          ))}
        </select>
        <Button kind="secondary" icon="plus" onClick={() => setAdding(true)}>
          {t("new.orAdd")}
        </Button>
      </div>
      {adding && account && <AddProfileDialog account={account} onClose={() => setAdding(false)} />}
    </Notice>
  );
}

/** What the libraries' choice reads and changes: an invitation's, or an automatic account's starting limits. */
export type LibrariesDraft = Pick<Draft, "every" | "libraries">;

export function InviteLibraries(props: {
  draft: LibrariesDraft;
  libraries: Library[];
  error?: string;
  onChange: (change: Partial<LibrariesDraft>) => void;
  disabled?: boolean;
}) {
  const { t } = useTranslation(["users", "common", "limits"]);
  const name = useId();
  const { draft } = props;
  return (
    <fieldset className="flex flex-col gap-1">
      <legend className="mb-1.5 text-sm font-semibold text-ink-soft">{t("new.libraries")}</legend>
      {[
        { every: true, label: t("invitations.everyLibrary"), line: t("new.everyLine") },
        { every: false, label: t("new.onlyThese") },
      ].map((choice) => (
        <label key={String(choice.every)} className="flex min-h-11 cursor-pointer items-start gap-3 py-1.5">
          <input
            type="radio"
            name={name}
            checked={draft.every === choice.every}
            disabled={props.disabled}
            onChange={() => props.onChange({ every: choice.every })}
            aria-describedby={props.error && `${name}-error`}
            data-in-error={props.error && draft.every === choice.every ? "" : undefined}
            className="mt-1 size-4 accent-primary"
          />
          <span className="flex flex-col">
            <span className="text-md">{choice.label}</span>
            {choice.line && <small className="text-sm text-muted">{choice.line}</small>}
          </span>
        </label>
      ))}
      <ul className="ml-7 flex flex-col">
        {props.libraries.map((library) => (
          <li key={library.id}>
            <label
              className={cx(
                "flex min-h-11 items-center gap-3",
                draft.every ? "cursor-default opacity-60" : "cursor-pointer",
              )}
            >
              <input
                type="checkbox"
                disabled={draft.every || props.disabled}
                checked={draft.every || draft.libraries.includes(library.id)}
                onChange={(event) =>
                  props.onChange({
                    libraries: event.target.checked
                      ? [...draft.libraries, library.id]
                      : draft.libraries.filter((l) => l !== library.id),
                  })
                }
                className="size-4 accent-primary"
              />
              <span className="text-md">{library.name}</span>
            </label>
          </li>
        ))}
      </ul>
      <FieldProblem id={`${name}-error`} error={props.error} />
    </fieldset>
  );
}

/** What the age limit's choice reads and changes. */
export type AgeDraft = Pick<Draft, "how" | "country" | "rating" | "age" | "month" | "year">;

export function InviteAge(props: {
  draft: AgeDraft;
  systems: RatingSystem[];
  error?: string;
  onChange: (change: Partial<AgeDraft>) => void;
  /** A birthday is offered too (an invitation's; an automatic account's is set once it's made). */
  birthday?: boolean;
  disabled?: boolean;
}) {
  const { t } = useTranslation(["users", "common", "limits"]);
  const say = useSay();
  const id = useId();
  const { draft, systems } = props;
  const now = invitationMonth();
  const rate = ({ country, rating }: RatingPicked) => ({
    country,
    rating,
    age: ratingAge(systems, country, rating) ?? draft.age,
  });
  const bornAge = (month: number, year: number) => birthdayAge(month, year, now) ?? AGE_AT_MOST;
  // What each way of setting it held as it was left, until something is changed: going back to a birthday gives it again.
  const left = useRef(new Map<Draft["how"], Partial<AgeDraft>>());
  const change = (next: Partial<AgeDraft>) => {
    left.current.clear();
    props.onChange(next);
  };
  // Another way of setting it starts at the same age, as in a profile's limits.
  const setBy = (how: Draft["how"]) => {
    const { country, rating, age, month, year } = draft;
    left.current.set(draft.how, { country, rating, age, month, year });
    const was = left.current.get(how);
    if (was) props.onChange({ how, ...was });
    else if (how === "rating") props.onChange({ how, ...rate(ratedAt(systems, country, age)) });
    else if (how === "birthday") props.onChange({ how, ...birthdayFor(age, now) });
    else props.onChange({ how });
  };
  return (
    <div className="flex flex-col gap-3">
      <Segmented<Draft["how"]>
        legend={t("new.age")}
        value={draft.how}
        onChange={setBy}
        errorId={props.error && `${id}-error`}
        choices={[
          { value: "none", label: t("limits:age.none"), disabled: props.disabled },
          { value: "rating", label: t("limits:age.rating"), disabled: props.disabled },
          { value: "age", label: t("limits:age.age"), disabled: props.disabled },
          ...(props.birthday === false
            ? []
            : [{ value: "birthday" as const, label: t("limits:age.birthday"), disabled: props.disabled }]),
        ]}
      />
      {draft.how === "rating" && (
        <InviteRating
          draft={draft}
          systems={systems}
          disabled={props.disabled}
          onChange={(picked) => change(rate(picked))}
        />
      )}
      {draft.how === "age" && (
        <NumberStepper
          label={t("limits:age.ageLabel")}
          value={draft.age}
          min={0}
          max={AGE_AT_MOST}
          onChange={(age) => change({ age })}
          disabled={props.disabled}
        />
      )}
      {draft.how === "birthday" && (
        <BirthdayPick
          value={{ how: "birthday", month: draft.month, year: draft.year }}
          name=""
          means={t("new.birthdayMeans")}
          above={() => false}
          main={null}
          now={now}
          onChange={(value, words) => {
            if (value.how !== "birthday") return;
            change({ month: value.month, year: value.year, age: bornAge(value.month, value.year) });
            // BirthdayPick moves the year only for a month still to come
            // here (nothing above it): said in words for a form not yet saved.
            if (words && value.year !== draft.year)
              say(
                t("new.yearMoved", {
                  year: value.year,
                  month: date(Date.UTC(2000, value.month - 1, 1), { month: "long", timeZone: "UTC" }),
                }),
              );
          }}
        />
      )}
      <FieldProblem id={`${id}-error`} error={props.error} />
    </div>
  );
}

/** The country and rating of a limit set by one. */
function InviteRating(props: {
  draft: AgeDraft;
  systems: RatingSystem[];
  disabled?: boolean;
  onChange: (picked: RatingPicked) => void;
}) {
  const { t } = useTranslation(["users", "limits"]);
  const { draft, systems } = props;
  const change = useRatingChange(systems, draft, draft.age);
  const system = systems.find((s) => s.country === draft.country);
  const ratings = system?.ratings ?? [];
  const listed = listedRating(system, draft.rating)?.rating;
  return (
    <div className="flex flex-wrap gap-4">
      <Choose
        label={t("limits:age.country")}
        value={draft.country}
        choices={[...systems]
          .sort((a, b) => countryName(a.country).localeCompare(countryName(b.country)))
          .map((s) => ({ value: s.country, label: countryName(s.country) }))}
        disabled={props.disabled}
        onChange={(country) => props.onChange(change.toCountry(country))}
      />
      <Choose
        label={t("limits:age.upTo")}
        value={listed ?? draft.rating}
        hint={draft.rating ? undefined : t("invitations.upToAge", { age: draft.age })}
        choices={[
          ...(listed ? [] : [{ value: draft.rating, label: draft.rating || t("limits:age.choose") }]),
          ...ratings.map((r) => ({ value: r.rating, label: ratingChoice(r) })),
        ]}
        onChange={(rating) => props.onChange(change.toRating(rating))}
        disabled={props.disabled}
      />
    </div>
  );
}

function deliveryStatus(value: string) {
  return value === "sent" || value === "failed" || value === "limited" ? value : "unknown";
}

/** The invitation just made: its link, this once. Leaving the page forgets it. */
function Made({ made, libraries }: { made: MadeInvitation; libraries: Library[] }) {
  const { t } = useTranslation(["users", "common", "limits"]);
  const navigate = useNavigate();
  const id = useId();
  // What happened, worded when drawn, so a change of language rewords it (#206).
  const [copied, setCopied] = useState<"copied" | "byHand" | null>(null);
  const { main } = useAddresses();
  // At Bosh's address, once it has one, also when it's set while this is open: it works at home and away.
  const link = `${main ?? globalThis.location?.origin ?? ""}${made.path}`;
  const i = made.invitation;
  const client = useQueryClient();
  // The last answer about the email, kept through a retry that's canceled.
  const [delivery, setDelivery] = useState(i.delivery);
  const refused = (error: Error) => error instanceof Failure && [401, 403, 404].includes(error.status);
  // Canceling the password prompt isn't a refusal: nothing was sent, and the link stays.
  const canceled = (error: Error) => error instanceof Failure && error.code === "confirmation_required";
  const retry = useMutation({
    gcTime: 0,
    mutationFn: () =>
      call(
        api.POST("/api/v1/invitations/{id}/retry", {
          params: { path: { id: i.id } },
          body: { code: made.code },
        }),
      ),
    onSuccess: setDelivery,
    onError: (error) => {
      // Never sent, it's as it was, with Try again.
      if (!canceled(error) && !wasUnsent(error)) setDelivery("unknown");
    },
    onSettled: () => void client.invalidateQueries({ queryKey: invitationsQuery.queryKey }),
  });
  // The invitation may have been used or withdrawn in another browser.
  // Once the server refuses a retry, drop the stale recipient and link.
  if (retry.error && !canceled(retry.error) && refused(retry.error))
    return <Navigate to="/settings/users/invitations" replace />;
  const status = deliveryStatus(delivery ?? "");

  const copy = async () => {
    const field = document.getElementById(id) as HTMLInputElement | null;
    field?.select();
    try {
      await navigator.clipboard.writeText(link);
      setCopied("copied");
    } catch {
      setCopied("byHand");
    }
  };
  return (
    <div className="flex flex-col gap-section">
      <AreaHead
        area="users"
        title={t(status === "sent" ? "made.sent" : "made.title")}
        back={back(t("tabs.invitations"))}
      />
      <div className="flex max-w-[44rem] flex-col gap-5">
        <p className="text-md">
          {t("made.summary", {
            label: invitationLabel(i),
            when: date(new Date(i.expires), { month: "long", day: "numeric" }),
          })}
        </p>
        {i.delivery && (
          <div className="flex flex-col items-start gap-3" role="status">
            <strong className="max-w-full [overflow-wrap:anywhere]">{i.recipient}</strong>
            <p>{t(status === "sent" ? "made.accepted" : `made.${status}`)}</p>
            {(status === "failed" || status === "limited") && (
              <Button kind="secondary" busy={retry.isPending && t("new.sending")} onClick={() => retry.mutate()}>
                {t("made.retry")}
              </Button>
            )}
            {retry.error && wasUnsent(retry.error) && <Problem error={retry.error} />}
          </div>
        )}
        <div className="flex flex-col gap-1.5">
          <label htmlFor={id} className="text-sm font-semibold text-ink-soft">
            {t("made.link")}
          </label>
          <div className="flex flex-wrap gap-2">
            <input
              id={id}
              readOnly
              value={link}
              onFocus={(event) => event.currentTarget.select()}
              className="block h-12 min-w-0 flex-1 rounded-sm border border-line-control bg-raised px-3 font-mono text-md text-ink"
            />
            <Button kind="secondary" icon="copy" onClick={() => void copy()}>
              {t("made.copy")}
            </Button>
          </div>
          <p role="status" className="min-h-5 text-sm text-primary-strong">
            {copied === "copied" ? t("made.copied") : copied === "byHand" ? t("made.copyByHand") : ""}
          </p>
        </div>
        {/* The same link on this network, for a TV at home, once Bosh's address leads the way. */}
        {main && <Addresses page path={made.path} purpose={t("made.atHome")} />}
        <Notice tone="trouble" icon="alert" live={false} title={t("made.once")}>
          <p>{t("made.onceLine")}</p>
        </Notice>
        <dl className="grid gap-x-6 gap-y-2 text-base sm:grid-cols-[10rem_1fr]">
          <dt className="text-ink-soft">{t("made.startAs")}</dt>
          <dd>{t(`common:roles.${i.role}`)}</dd>
          {i.role === "member" && (
            <>
              <dt className="text-ink-soft">{t("new.libraries")}</dt>
              <dd>{librariesText(i.limits.libraries, libraries)}</dd>
              <dt className="text-ink-soft">{t("new.age")}</dt>
              <dd>{ageText(i.limits)}</dd>
              <dt className="text-ink-soft">{t("made.labels")}</dt>
              <dd className="min-w-0 [overflow-wrap:anywhere]">
                <NamesIn text={labelsText(i.limits) || t("limits:labels.none")} names={namedLabels(i.limits)} />
              </dd>
            </>
          )}
          <dt className="text-ink-soft">{t("homeNetwork")}</dt>
          <dd>{i.home ? t("made.yes") : t("made.no")}</dd>
        </dl>
        <div>
          <Button
            kind="primary"
            onClick={() => navigate("/settings/users/invitations", { state: { flash: t("made.waiting") } })}
          >
            {t("made.done")}
          </Button>
        </div>
      </div>
    </div>
  );
}
