// Settings → Users' accounts (DESIGN.md#the-account-list): one row per
// account, cut to what an administrator scans for, the same two lines for
// 3 accounts, 30 and a phone. Above the list, two lines on an account
// versus a profile; a filter of three (Everyone, Administrators, No
// two-step) with More (Away from home network, Disabled), each with its
// count, an empty one left out; a search field above 8 accounts.
import { useQuery, useQueryClient, useMutation } from "@tanstack/react-query";
import { Fragment, useId, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { Link, useLocation, useNavigate } from "react-router";
import { api, call, type Me } from "../api";
import { caseless } from "../caseless";
import { useHeldOpen } from "../account/parts";
import { Face } from "../signin/Face";
import type { Account } from "../account/data";
import { count, when } from "../format";
import { aboutFields, AreaHead, asError, fieldError, useFlash } from "../settings/common";
import {
  Button,
  buttonClass,
  cx,
  Dialog,
  DialogCancel,
  DialogFoot,
  DialogSave,
  Field,
  Icon,
  Notice,
  Problem,
  Segmented,
  Skeleton,
} from "../ui";
import { signInOptionsQuery } from "../twoStep/data";
import { accountsQuery, mainOf, mayManage, nameOf, seesSessions, newPassword, passes, rank, type Filter } from "./data";
import { AddProfileDialog, DisabledPill, HomeNetwork, RolePill, TwoStepPill, UsersTabs } from "./parts";

/** Above this many accounts, a search field. */
const SEARCH_FROM = 9;

export function AccountsPage({ me }: { me: Me }) {
  const { t } = useTranslation("users");
  const accounts = useQuery(accountsQuery);
  const flash = useFlash();
  // "See who doesn't", from Sign-in, comes with its filter.
  const location = useLocation();
  const [filter, setFilter] = useState<Filter>(() => (location.state as { filter?: Filter } | null)?.filter ?? "all");
  // With password sign-in off, people join through the provider: no account made with a password.
  const options = useQuery(signInOptionsQuery);
  const passwords = options.data?.password !== false;
  const [query, setQuery] = useState("");
  const [adding, setAdding] = useState<Account | null>(null);
  const [making, setMaking] = useState(false);
  const all = accounts.data ?? [];
  const counts = Object.fromEntries(
    (["all", "admins", "no-two-step", "away", "disabled"] as Filter[]).map((f) => [
      f,
      all.filter((a) => passes(a, f)).length,
    ]),
  ) as Record<Filter, number>;
  const segments = (["all", "admins", "no-two-step"] as Filter[]).filter((f) => f === "all" || counts[f] > 0);
  const more = (["away", "disabled"] as Filter[]).filter((f) => counts[f] > 0);
  // A filter that's emptied goes back to Everyone.
  const shown: Filter = [...segments, ...more].includes(filter) ? filter : "all";
  const q = caseless(query.trim());
  const list = all
    .filter((a) => passes(a, shown))
    .filter((a) => !q || caseless(a.name).includes(q) || a.profiles.some((p) => caseless(p.name).includes(q)))
    .sort((a, b) => rank(a) - rank(b) || nameOf(a).localeCompare(nameOf(b)));
  const profiles = all.reduce((n, a) => n + a.profiles.length, 0);
  const names: Record<Filter, string> = {
    all: t("filter.all"),
    admins: t("filter.admins"),
    "no-two-step": t("filter.noTwoStep"),
    away: t("filter.away"),
    disabled: t("filter.disabled"),
  };
  return (
    <div className="flex flex-col gap-section" aria-busy={accounts.isPending || undefined}>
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
        <Kinds />
        {accounts.error && !accounts.data && <Problem error={accounts.error} retry={() => void accounts.refetch()} />}
        {accounts.isPending && <Skeleton className="h-64 w-full" />}
        {accounts.data && (
          <>
            <div className="flex flex-wrap items-end gap-3">
              {all.length >= SEARCH_FROM && <Search value={query} onChange={setQuery} />}
              <Segmented<Filter>
                legend={t("filter.legend")}
                quietLegend
                value={more.includes(shown) ? ("" as Filter) : shown}
                onChange={setFilter}
                choices={segments.map((f) => ({
                  value: f,
                  label: t("filter.withCount", { name: names[f], count: counts[f] }),
                }))}
              />
              {more.length > 0 && (
                <More
                  value={more.includes(shown) ? shown : null}
                  choices={more.map((f) => ({
                    value: f,
                    label: t("filter.withCountBrackets", { name: names[f], count: counts[f] }),
                  }))}
                  onChange={(f) => setFilter(f ?? "all")}
                />
              )}
            </div>
            <p role="status" className="text-sm text-muted">
              {list.length === all.length && !q
                ? t("count.all", {
                    accounts: count(all.length),
                    count: all.length,
                    profiles: t("count.profiles", { count: profiles, n: count(profiles) }),
                  })
                : t("count.some", { shown: count(list.length), count: all.length, all: count(all.length) })}
            </p>
            {list.length ? (
              <ul aria-label={t("listLabel")} className="flex flex-col border-t border-line">
                {list.map((account) => (
                  <Row
                    key={account.id}
                    account={account}
                    seen={seesSessions(me, account)}
                    onAdd={mayManage(me, account) ? () => setAdding(account) : undefined}
                  />
                ))}
              </ul>
            ) : (
              <p className="flex flex-wrap items-center gap-2 text-base text-ink-soft">
                <Icon name="search" className="size-5" />
                {q ? t("noMatch", { query: query.trim() }) : t("noneHere")}
                <button
                  type="button"
                  className="min-h-11 cursor-pointer font-semibold text-primary-strong underline"
                  onClick={() => {
                    setQuery("");
                    setFilter("all");
                  }}
                >
                  {t("showEveryone")}
                </button>
              </p>
            )}
            {passwords && (
              <div className="flex flex-col items-start gap-1">
                <Button kind="quiet" icon="plus" onClick={() => setMaking(true)}>
                  {t("make.open")}
                </Button>
                <p className="max-w-[44rem] text-sm text-muted">{t("make.line")}</p>
              </div>
            )}
          </>
        )}
      </div>
      {adding && <AddProfileDialog account={adding} onClose={() => setAdding(null)} />}
      {making && <MakeAccount onClose={() => setMaking(false)} />}
    </div>
  );
}

/** Account or profile, said where people choose between them. */
function Kinds() {
  const { t } = useTranslation("users");
  return (
    <div className="grid gap-x-6 gap-y-3 rounded-md border border-line bg-sunken px-4 py-3.5 wide:grid-cols-2">
      <p className="flex items-start gap-2.5 text-sm text-ink-soft">
        <Icon name="key" className="mt-px size-5" />
        <span>
          <strong className="text-ink">{t("kinds.account")}</strong> {t("kinds.accountLine")}{" "}
          <Link to="/settings/users/invitations/new" className="font-semibold text-primary-strong">
            {t("kinds.inviteThem")}
          </Link>{" "}
          {t("kinds.toMake")}
        </span>
      </p>
      <p className="flex items-start gap-2.5 text-sm text-ink-soft">
        <Icon name="users" className="mt-px size-5" />
        <span>
          <strong className="text-ink">{t("kinds.profile")}</strong> {t("kinds.profileLine")}{" "}
          <strong className="font-semibold whitespace-nowrap text-ink">
            <Icon name="plus" className="mr-[0.1em] inline size-[0.95em] align-[-0.12em]" />
            {t("kinds.profileButton")}
          </strong>{" "}
          {t("kinds.onTheAccount")}
        </span>
      </p>
    </div>
  );
}

function Search({ value, onChange }: { value: string; onChange: (value: string) => void }) {
  const { t } = useTranslation("users");
  const id = useId();
  return (
    <div className="flex min-w-[14rem] flex-1 flex-col gap-1.5">
      <label htmlFor={id} className="text-sm font-semibold text-ink-soft">
        {t("find")}
      </label>
      <span className="relative block">
        <Icon
          name="search"
          className="pointer-events-none absolute top-1/2 left-3 size-5 -translate-y-1/2 text-muted"
        />
        <input
          id={id}
          type="search"
          autoComplete="off"
          value={value}
          onChange={(event) => onChange(event.target.value)}
          className="block h-12 w-full rounded-sm border border-line-control bg-raised pr-3 pl-10 text-md text-ink"
        />
      </span>
    </div>
  );
}

function More(props: {
  value: Filter | null;
  choices: { value: Filter; label: string }[];
  onChange: (value: Filter | null) => void;
}) {
  const { t } = useTranslation("users");
  const id = useId();
  return (
    <div className="flex flex-col gap-1.5">
      <label htmlFor={id} className="sr-only">
        {t("filter.moreLabel")}
      </label>
      <select
        id={id}
        value={props.value ?? ""}
        onChange={(event) => props.onChange((event.target.value || null) as Filter | null)}
        className="block h-11 rounded-sm border border-line-control bg-raised px-3 text-sm font-semibold text-ink"
      >
        <option value="">{t("filter.more")}</option>
        {props.choices.map((choice) => (
          <option key={choice.value} value={choice.value}>
            {choice.label}
          </option>
        ))}
      </select>
    </div>
  );
}

/**
 * An account's two lines: the name with a role pill and Two-step
 * (Disabled replaces both); under it, the sign-in name, how many
 * profiles, Home network, and when it was last seen, or Watching now
 * while any of its profiles plays (the server counts them, never says
 * what). Its + Profile button
 * ends it.
 */
/** `seen`: whether the viewer sees when it was last seen; not, nothing is said. */
function Row({ account, seen, onAdd }: { account: Account; seen: boolean; onAdd?: () => void }) {
  const { t } = useTranslation("users");
  const main = mainOf(account);
  const others = account.profiles.filter((p) => p !== main);
  const name = nameOf(account);
  const facts = [
    <span key="sign" className="font-mono">
      {account.name}
    </span>,
    others.length > 0 ? (
      <span key="n" className="whitespace-nowrap">
        {t("row.profiles", { count: account.profiles.length })}
      </span>
    ) : null,
    account.home && !account.disabled ? <HomeNetwork key="home" /> : null,
    account.disabled ? (
      <span key="seen" className="whitespace-nowrap">
        {t("row.disabledSince", { when: when(account.disabled) })}
      </span>
    ) : seen && account.watching ? (
      <span key="seen" className="font-medium whitespace-nowrap text-primary-strong">
        {t("row.watching")}
      </span>
    ) : seen ? (
      <span key="seen" className="whitespace-nowrap">
        {account.last_seen ? t("row.seen", { when: when(account.last_seen) }) : t("row.neverSeen")}
      </span>
    ) : null,
  ].filter(Boolean);
  return (
    <li className="flex items-center gap-2 border-b border-line">
      <Link
        to={`/settings/users/a/${account.id}`}
        className="group flex min-h-16 min-w-0 flex-1 items-center gap-3.5 py-2.5 pr-2 text-ink no-underline"
      >
        <span className={cx("flex shrink-0 items-center wide:w-34", account.disabled && "opacity-60")}>
          {main && <Face id={main.id} name={main.name} picture={main.picture} className="size-11 text-[19px]" />}
          <span className="ml-2 flex items-center max-wide:hidden">
            {others.slice(0, 3).map((p) => (
              <span key={p.id} className="-ml-1.5 first:ml-0">
                <Face
                  id={p.id}
                  name={p.name}
                  picture={p.picture}
                  className="size-[30px] text-[13px] ring-2 ring-paper"
                />
              </span>
            ))}
            {others.length > 3 && (
              <span
                aria-hidden="true"
                className="-ml-1.5 grid size-[30px] place-items-center rounded-full bg-well text-2xs font-bold text-ink-soft ring-2 ring-paper"
              >
                +{others.length - 3}
              </span>
            )}
          </span>
        </span>
        <span className="flex min-w-0 flex-col gap-0.5">
          <span className="flex flex-wrap items-center gap-2">
            <strong className={cx("text-md font-semibold group-hover:underline", account.disabled && "text-muted")}>
              {name}
            </strong>
            {account.disabled ? (
              <DisabledPill />
            ) : (
              <>
                {main && <RolePill role={main.role} />}
                {account.two_step && <TwoStepPill />}
              </>
            )}
          </span>
          {/* One line on the desk; a phone's takes another rather than losing the last facts, each whole, its dot kept at the line's end. */}
          <span className="text-sm text-muted max-wide:[overflow-wrap:anywhere] wide:truncate">
            {facts.map((fact, n) => (
              <Fragment key={n}>
                {n > 0 && <span aria-hidden="true">{"\u00a0· "}</span>}
                {fact}
              </Fragment>
            ))}
          </span>
        </span>
      </Link>
      {!account.disabled && onAdd && (
        <Button
          kind="quiet"
          icon="plus"
          onClick={onAdd}
          aria-label={t("row.addProfile", { name })}
          className="shrink-0"
        >
          <span aria-hidden="true">{t("kinds.profileButton")}</span>
        </Button>
      )}
    </li>
  );
}

/** Making an account with a password, for someone who'd rather not use a link. */
function MakeAccount({ onClose }: { onClose: () => void }) {
  const { t } = useTranslation("users");
  const client = useQueryClient();
  const navigate = useNavigate();
  const [sign, setSign] = useState("");
  const [profile, setProfile] = useState("");
  const [email, setEmail] = useState("");
  const [password, setPassword] = useState(newPassword);
  const [problem, setProblem] = useState<string | undefined>();
  const make = useMutation({
    mutationFn: () =>
      call(
        api.POST("/api/v1/accounts", {
          body: { name: sign.trim(), password, email: email.trim() || undefined, profile_name: profile.trim() || null },
        }),
      ),
    onSuccess: (account) => {
      void client.invalidateQueries({ queryKey: ["accounts"] });
      navigate(`/settings/users/a/${account.id}`, { state: { flash: t("make.made", { name: account.name }) } });
    },
  });
  const held = useHeldOpen(make.isPending, onClose);
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!sign.trim()) {
      setProblem(t("make.nameNeeded"));
      return;
    }
    setProblem(undefined);
    make.mutate();
  };
  return (
    <Dialog
      key={held.key}
      open
      onClose={held.onClose}
      title={t("make.title")}
      description={t("make.lede")}
      editor={{ saving: make.isPending }}
    >
      <form noValidate onSubmit={submit} className="flex flex-col gap-4">
        <Field
          label={t("make.sign")}
          autoComplete="off"
          autoCapitalize="none"
          spellCheck={false}
          autoFocus
          value={sign}
          error={problem ?? fieldError(make.error, "name")}
          onChange={(event) => setSign(event.target.value)}
        />
        <Field
          label={t("make.profile")}
          required={false}
          hint={t("make.profileHint")}
          autoComplete="off"
          maxLength={64}
          value={profile}
          error={fieldError(make.error, "profile_name")}
          onChange={(event) => setProfile(event.target.value)}
        />
        <Field
          label={t("make.email")}
          type="email"
          autoComplete="off"
          required={false}
          hint={t("make.emailHint")}
          value={email}
          error={fieldError(make.error, "email")}
          onChange={(e) => setEmail(e.target.value)}
        />
        <Field
          label={t("make.password")}
          hint={t("make.passwordHint")}
          autoComplete="off"
          className="[&_input]:font-mono"
          value={password}
          error={fieldError(make.error, "password")}
          onChange={(event) => setPassword(event.target.value)}
        />
        {make.error && !aboutFields(make.error) && <Problem error={asError(make.error)} />}
        {/* On a TV the form is taller than the screen: its buttons stay in view. */}
        <DialogFoot sticky>
          <DialogCancel kind="quiet">{t("cancel")}</DialogCancel>
          <DialogSave busy={make.isPending && t("make.making")}>{t("make.confirm")}</DialogSave>
        </DialogFoot>
      </form>
    </Dialog>
  );
}
