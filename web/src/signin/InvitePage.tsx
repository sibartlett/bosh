// Accepting an invitation (accounts.md#invitations; mockups/web/signin.html,
// screens.invite): its link (`/invite/XXXX-XXXX-XXXX-XXXX`), or its code
// typed at `/invite`; then who invited them and until when, a sign-in name
// and a password, and in to the new account's main profile. A used or
// expired invitation says so, and makes nothing; so does a wrong code,
// which counts against the address's tries like a setup code. With single
// sign-on on, Continue with the provider stands in for the password: back
// from it, only the sign-in name is chosen (DESIGN.md#single-sign-on). On a
// device whose Tailscale user isn't linked yet, joining with Tailscale links
// it too; a password is still chosen, as Tailscale is never the only way in.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useRef, useState, type FormEvent, type ReactNode } from "react";
import { Trans, useTranslation } from "react-i18next";
import { Link, useNavigate, useParams, useLocation } from "react-router";
import { api, call, Failure, tryAgainIn } from "../api";
import { date } from "../format";
import { t } from "../i18n";
import type { components } from "../schema";
import { Rules } from "../setup/FirstAccount";
import { Button, Field, focusFirst, Icon, Notice, Problem, Spinner, useUntil, WindowTitle } from "../ui";
import { goThrough, oidcWay, trimSlash, useArrival, useShownAgain, waysQuery, type Way } from "../sso/data";
import { wayClass } from "../sso/parts";
import { signInAnswer } from "../sso/SignInWays";
import { Door, Lede, Panel, Title, Ways } from "./Door";
import { signInOptionsQuery } from "../twoStep/data";
import { nowWatching, serverQuery, useSignIn } from "./session";
import { tailscaleDeviceQuery, TailscaleButton } from "./tailscale";
import "./profiles.css";

/** 16 letters and digits. */
const CODE_LENGTH = 16;

/**
 * The code as the link carries it (XXXX-XXXX-XXXX-XXXX), whatever was
 * typed or pasted: a pasted link carries it so, and the last one is taken.
 */
export function formatInvitation(typed: string): string {
  const up = typed.toUpperCase();
  const found = up.match(/[A-Z0-9]{4}-[A-Z0-9]{4}-[A-Z0-9]{4}-[A-Z0-9]{4}/g);
  const raw = (found ? found.at(-1)! : up).replace(/[^A-Z0-9]/g, "").slice(0, CODE_LENGTH);
  return raw.match(/.{1,4}/g)?.join("-") ?? "";
}

export default function InvitePage() {
  const { code } = useParams();
  // Each code starts afresh.
  return code ? <Arrived key={code} code={code} /> : <EnterCode />;
}

/** Back from the provider: the name to choose, an identity already here, or the invitation as it was. */
function Arrived({ code }: { code: string }) {
  const arrival = useArrival((a) => a.purpose === "invitation" || a.purpose === undefined);
  const location = useLocation();
  const navigate = useNavigate();
  const reference = new URLSearchParams(location.hash.slice(1)).get("email");
  const [token, setToken] = useState(reference ?? arrival?.prefill);
  useEffect(() => {
    // Opening the emailed link over the same copied link changes only the fragment.
    if (reference !== null) {
      setToken(reference);
      navigate(location.pathname, { replace: true });
    }
  }, [reference, location.pathname, navigate]);
  const [answer, setAnswer] = useState(arrival?.code ?? null);
  // Back to the invitation as it was: the same address, so it's this page's to show.
  const back = () => setAnswer(null);
  // With password sign-in off, the provider's way in stays on sign-in's card: known before either is drawn.
  const { known, failed, passwordOff } = useJoining();
  if ((answer === "join" || answer === "taken") && !known) return <Loading failed={failed} />;
  if (answer === "join")
    return (
      <ChooseName
        code={code}
        token={token}
        passwordOff={passwordOff}
        onTaken={() => setAnswer("taken")}
        onBack={back}
      />
    );
  if (answer === "taken") return <AlreadyHere token={token} code={code} passwordOff={passwordOff} onBack={back} />;
  if (answer === "invitation_gone") return <Unusable error={gone()} />;
  return <Invitation token={token} code={code} answer={answer} />;
}

/** The invitation was used, withdrawn or expired meanwhile: which, the answer doesn't say. */
function gone(): Failure {
  return new Failure(409, "", {}, undefined, "invitation_gone");
}

/** The page's title in the browser's tab. */
function PageTitle() {
  const { t } = useTranslation("signin");
  const server = useQuery(serverQuery);
  return <WindowTitle title={t("invite.pageTitle", { server: server.data?.name || "Bosh" })} />;
}

/** The code, typed: then the invitation it opens. */
function EnterCode() {
  const { t } = useTranslation("signin");
  const navigate = useNavigate();
  const [code, setCode] = useState("");
  const [problem, setProblem] = useState<string | undefined>();
  const field = useRef<HTMLDivElement>(null);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (code.replace(/-/g, "").length !== CODE_LENGTH) {
      setProblem(t("invite.enterCode"));
      return field.current?.querySelector("input")?.focus();
    }
    navigate(`/invite/${encodeURIComponent(code)}`);
  };
  return (
    <Door screen="invite-code">
      <PageTitle />
      <Panel>
        <Title>{t("invite.codeTitle")}</Title>
        <Lede>{t("invite.codeLede")}</Lede>
        <form onSubmit={submit} noValidate className="mt-8">
          <div ref={field}>
            <Field
              label={t("invite.code")}
              name="code"
              className="setup-code invite-code"
              autoComplete="off"
              autoCapitalize="characters"
              autoCorrect="off"
              spellCheck={false}
              value={code}
              error={problem}
              hint={t("invite.codeHint")}
              onChange={(event) => {
                setCode(formatInvitation(event.target.value));
                setProblem(undefined);
              }}
            />
          </div>
          <div className="mt-8">
            <Button type="submit" kind="primary" className="min-h-12 px-6 text-base max-wide:w-full">
              {t("invite.continue")}
            </Button>
          </div>
        </form>
        <BackToSignIn />
      </Panel>
    </Door>
  );
}

function BackToSignIn() {
  const { t } = useTranslation("signin");
  return <BackTo to="/sign-in">{t("invite.backToSignIn")}</BackTo>;
}

/** Why an invitation can't be used, as its screen's title and words: a wrong code, or one used, expired or withdrawn. */
function unusableWords(error: Failure): [string, string] {
  if (error.status === 404) return [t("signin:invite.wrongTitle"), t("signin:invite.wrong")];
  const askNew = t("signin:invite.askNew");
  if (error.reason === "invitation_unreadable") return [t("signin:invite.versionTitle"), askNew];
  switch (error.details.gone) {
    case "used":
      return [t("signin:invite.usedTitle"), `${t("signin:invite.used")} ${askNew}`];
    case "expired":
      return [t("signin:invite.expiredTitle"), `${t("signin:invite.expired")} ${askNew}`];
    case "withdrawn":
      return [t("signin:invite.withdrawnTitle"), askNew];
    default:
      return [t("signin:invite.goneTitle"), `${t("signin:invite.gone")} ${askNew}`];
  }
}

function Unusable({ error }: { error: Failure }) {
  const { t } = useTranslation("signin");
  const [title, body] = unusableWords(error);
  return (
    <Door screen="invite-unusable">
      <PageTitle />
      <Panel>
        <Title>{title}</Title>
        <Lede>{body}</Lede>
        <div className="mt-8 flex flex-wrap items-center gap-4">
          <Link
            to="/sign-in"
            className="inline-flex min-h-12 items-center rounded-full border border-line-control bg-raised px-6 text-base font-semibold text-ink no-underline hover:bg-well max-wide:w-full max-wide:justify-center"
          >
            {t("invite.toSignIn")}
          </Link>
          {error.status === 404 && (
            <Link to="/invite" className="tap-room text-base font-medium text-primary-strong">
              {t("invite.codeTitle")}
            </Link>
          )}
        </div>
      </Panel>
    </Door>
  );
}

/**
 * How people join: whether that's known yet (each read answered; a later
 * read again keeps what's shown, and a read that failed isn't known, as it
 * would show the password way where it may be off), the provider, and
 * whether password sign-in is off, when they join through the provider
 * alone, on sign-in's card. `failed`, the read that failed, to try again.
 */
function useJoining() {
  const options = useQuery(signInOptionsQuery);
  const ways = useQuery(waysQuery);
  const oidc = oidcWay(ways.data);
  const failed = (!options.data && options.error) || (!ways.data && ways.error) || null;
  return {
    known: options.data !== undefined && ways.data !== undefined,
    failed: failed && (
      <Problem
        error={failed}
        retry={() => {
          if (!options.data) void options.refetch();
          if (!ways.data) void ways.refetch();
        }}
      />
    ),
    oidc,
    passwordOff: options.data?.password === false && oidc !== undefined,
  };
}

/** Waiting for what the invitation shows; or what went wrong reading how people join, to try again. */
function Loading({ failed }: { failed?: ReactNode }) {
  const { t } = useTranslation("signin");
  return (
    <Door screen={failed ? "invite-failed" : "invite-loading"}>
      <PageTitle />
      {failed ? (
        <Panel>
          <Title>{t("invite.title")}</Title>
          <div className="mt-6">{failed}</div>
          <BackToSignIn />
        </Panel>
      ) : (
        <p className="flex justify-center" aria-busy="true">
          <Spinner />
        </p>
      )}
    </Door>
  );
}

function invitationEnded(error: Failure) {
  return error.reason === "invitation_gone" || error.reason === "invitation_unreadable";
}

/** A wrong code, or an invitation used, withdrawn, expired or unreadable. */
function unusable(error: unknown): error is Failure {
  return error instanceof Failure && (error.status === 404 || invitationEnded(error));
}

function Invitation({ code, answer, token }: { token?: string; code: string; answer: string | null }) {
  const { t } = useTranslation("signin");
  const preview = useQuery({
    queryKey: ["invitation", code],
    queryFn: () => call(api.GET("/api/v1/auth/invitations/{code}", { params: { path: { code } } })),
    // Each look counts against the address's tries: asked once.
    retry: false,
    staleTime: Infinity,
    refetchOnWindowFocus: false,
  });
  const joining = useJoining();
  // The wait over, it's looked up again by itself.
  const wait = preview.error instanceof Failure && preview.error.status === 429 && preview.error.retryAfter;
  useUntil(wait ? preview.errorUpdatedAt + wait * 1000 : null, () => void preview.refetch());
  if (unusable(preview.error)) return <Unusable error={preview.error} />;
  if (preview.error) {
    return (
      <Loading
        failed={
          wait ? (
            <Notice tone="problem" title={t("invite.tooMany")} alert>
              {tryAgainIn(wait)}
            </Notice>
          ) : (
            <Problem error={preview.error} retry={() => void preview.refetch()} />
          )
        }
      />
    );
  }
  if (!preview.data || !joining.known) return <Loading failed={preview.data ? joining.failed : null} />;
  return (
    <Accept
      token={token}
      code={code}
      preview={preview.data}
      answer={answer}
      oidc={joining.oidc}
      passwordOff={joining.passwordOff}
    />
  );
}

type Preview = components["schemas"]["InvitationPreviewView"];

// Keep the recipient out of the query cache. The reference alone cannot
// open an invitation. A copied link carries no reference.
function useJoinEmail(code: string, token?: string) {
  const [email, setEmail] = useState<string | null>(null);
  const [loaded, setLoaded] = useState(!token);
  // The answer whose words about the address no longer hold: it's changed since.
  const [past, setPast] = useState<Failure | null>(null);
  useEffect(() => {
    if (!token) return;
    setLoaded(false);
    let active = true;
    void call(api.POST("/api/v1/auth/invitations/prefill", { body: { code, token } }))
      .then((value) => {
        if (active) setEmail((old) => old ?? value ?? "");
      })
      .catch(() => {})
      .finally(() => {
        if (active) setLoaded(true);
      });
    return () => {
      active = false;
    };
  }, [code, token]);
  return {
    email: email?.trim() || undefined,
    loaded,
    field: (failure: Failure | null, busy?: boolean) => (
      <Field
        label={t("setup:account.email")}
        name="email"
        type="email"
        autoComplete="email"
        required={false}
        value={email ?? ""}
        readOnly={busy || !loaded}
        hint={t("signin:invite.emailHint")}
        error={failure !== past ? failure?.fields.email : undefined}
        onChange={(e) => {
          setEmail(e.target.value);
          setPast(failure);
        }}
      />
    ),
  };
}

function Accept(props: {
  token?: string;
  code: string;
  preview: Preview;
  answer: string | null;
  oidc: Way | undefined;
  /** Password sign-in is off: the provider alone, on sign-in's card. */
  passwordOff: boolean;
}) {
  const { code, preview, answer, oidc, passwordOff } = props;
  const mail = useJoinEmail(code, passwordOff ? undefined : props.token);
  const { t } = useTranslation(["signin", "setup"]);
  const navigate = useNavigate();
  const client = useQueryClient();
  const [name, setName] = useState("");
  const [password, setPassword] = useState("");
  const [problems, setProblems] = useState<{ name?: string; password?: string }>({});
  const [turnedDown, setTurnedDown] = useState<string | null>(null);
  const rulesId = useId();
  const form = useRef<HTMLFormElement>(null);
  // A device whose Tailscale user isn't linked to anyone here can join as them.
  const device = useQuery(tailscaleDeviceQuery).data;
  const login = device?.state === "unlinked" ? device.login : undefined;
  const [withTailscale, setWithTailscale] = useState(false);
  const joining = withTailscale && !!login;
  const accept = useSignIn(
    (fields: { name: string; password: string; tailscale?: boolean }) =>
      call(api.POST("/api/v1/auth/invitations/accept", { body: { code, ...fields, email: mail.email } })),
    // In to the new account's main profile, its only one; whoever was
    // signed in on this browser before leaves nothing behind.
    (me) => {
      // Used now: not looked up again (each look counts against the address).
      client.removeQueries({ queryKey: ["invitation"] });
      nowWatching(client, me);
      navigate("/", { replace: true });
    },
  );
  const failure = accept.error instanceof Failure ? accept.error : null;
  const [waitUntil, setWaitUntil] = useState<number | null>(null);
  useUntil(waitUntil, () => {
    setWaitUntil(null);
    accept.reset();
  });
  useEffect(() => {
    if (!failure) return;
    if (failure.status === 429 && failure.retryAfter !== undefined)
      return setWaitUntil(Date.now() + failure.retryAfter * 1000);
    const fields = failure.fields;
    if (Object.keys(fields).length === 0) return;
    setProblems({ name: fields.name, password: fields.password });
    // The rules the page checks passed: what the server refused is a common password.
    if (fields.password && [...password].length >= 8 && password.trim().toLowerCase() !== name.trim().toLowerCase())
      setTurnedDown(password);
    requestAnimationFrame(() => focusFirst(form.current));
    // Once for each answer.
  }, [failure]);
  // Used up or withdrawn while the form was open: said as the link would.
  if (unusable(accept.error)) return <Unusable error={accept.error} />;

  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (!mail.loaded || accept.isPending || waitUntil !== null) return;
    const n = name.trim();
    const chars = [...password].length;
    const now = {
      name: n ? undefined : t("setup:account.chooseName"),
      password: !password
        ? t("setup:account.choosePassword")
        : chars < 8
          ? t("setup:account.useAtLeast")
          : chars > 256
            ? t("setup:account.useAtMost")
            : n && password.trim().toLowerCase() === n.toLowerCase()
              ? t("setup:account.notYourName")
              : password === turnedDown
                ? t("setup:account.common")
                : undefined,
    };
    setProblems(now);
    if (now.name || now.password) return requestAnimationFrame(() => focusFirst(form.current));
    accept.mutate(joining ? { name: n, password, tailscale: true } : { name: n, password });
  };
  const until = date(new Date(preview.expires), { month: "long", day: "numeric" });
  const other =
    accept.error &&
    !(
      failure &&
      (Object.keys(failure.fields).length > 0 || (failure.status === 429 && failure.retryAfter !== undefined))
    );
  const said: ReactNode =
    waitUntil !== null && failure?.retryAfter
      ? t("setup:account.tooMany", { wait: tryAgainIn(failure.retryAfter) })
      : other
        ? accept.error?.message
        : undefined;
  const by = preview.made_by;
  // With another way in on offer, the lede leaves choosing a password to the form.
  const only = oidc || login || passwordOff;
  const lede = only ? (by ? "invite.ledeByOnly" : "invite.ledeOnly") : by ? "invite.ledeBy" : "invite.lede";
  const tailscale = login && !passwordOff && (
    <TailscaleButton
      label={t("tailscale.joinAs", { login })}
      onClick={() => {
        accept.reset();
        setWithTailscale(true);
      }}
    />
  );
  return (
    <Door screen={joining ? "invite-tailscale" : "invite"} art={passwordOff}>
      <PageTitle />
      <Panel>
        <Title>{preview.server ? t("invite.titleTo", { server: preview.server }) : t("invite.title")}</Title>
        <Lede>
          {joining ? (
            <Trans
              t={t}
              i18nKey="tailscale.joiningLede"
              values={{ login }}
              components={{ strong: <strong className="font-semibold [overflow-wrap:anywhere] text-ink" /> }}
            />
          ) : (
            t(lede, { name: by, date: until })
          )}
        </Lede>
        {!joining &&
          (oidc ? (
            <ContinueWith token={props.token} way={oidc} code={code} answer={answer} only={passwordOff}>
              {tailscale}
            </ContinueWith>
          ) : (
            <Ways>{tailscale}</Ways>
          ))}
        <div role="alert" className={said ? "mt-6" : undefined}>
          {said && <Notice tone="problem" title={said} live={false} />}
        </div>
        {!passwordOff && (
          <form
            ref={form}
            onSubmit={submit}
            noValidate
            aria-busy={accept.isPending || undefined}
            className="mt-8 flex flex-col gap-5"
          >
            <Field
              label={t("setup:account.name")}
              name="name"
              autoComplete="username"
              autoCapitalize="none"
              autoCorrect="off"
              spellCheck={false}
              value={name}
              readOnly={accept.isPending}
              error={problems.name}
              hint={t("setup:account.nameHint")}
              onChange={(event) => {
                setName(event.target.value);
                setProblems((was) => ({ ...was, name: undefined }));
              }}
            />
            <div>
              <Field
                label={t("setup:account.password")}
                name="password"
                type="password"
                autoComplete="new-password"
                value={password}
                readOnly={accept.isPending}
                error={problems.password}
                describedBy={rulesId}
                onChange={(event) => {
                  setPassword(event.target.value);
                  setProblems((was) => ({ ...was, password: undefined }));
                }}
              />
              <Rules id={rulesId} password={password} name={name} turnedDown={turnedDown} />
            </div>
            {mail.field(failure, accept.isPending)}
            <div className="mt-3">
              <Button
                type="submit"
                kind="primary"
                busy={accept.isPending && t("invite.creating")}
                aria-disabled={waitUntil !== null || !mail.loaded || undefined}
                className="min-h-12 px-6 text-base max-wide:w-full"
              >
                {t("invite.create")}
              </Button>
            </div>
          </form>
        )}
        {joining && (
          <button
            type="button"
            onClick={() => {
              accept.reset();
              setWithTailscale(false);
            }}
            className="tap-room mt-8 inline-flex cursor-pointer items-center gap-1.5 text-base font-medium text-primary-strong hover:underline"
          >
            <Icon name="left" className="size-5" />
            {t("tailscale.back")}
          </button>
        )}
      </Panel>
    </Door>
  );
}

/**
 * Continue with the provider, in place of a password: what it answered last,
 * then its button beside the other ways in (`children`), and the rule.
 */
function ContinueWith({
  token,
  way,
  code,
  answer,
  only,
  children,
}: {
  token?: string;
  way: Way;
  code: string;
  answer: string | null;
  /** The only way to join (password sign-in is off): primary, and no "or" below it. */
  only?: boolean;
  children?: ReactNode;
}) {
  const { t } = useTranslation("signin");
  const start = useMutation({
    mutationFn: () =>
      goThrough(way.provider, "invitation", { invitation: code, prefill: token, returnTo: `/invite/${code}` }),
  });
  useShownAgain(start.reset);
  const said = start.error
    ? { tone: "problem" as const, title: start.error.message, more: undefined }
    : answer
      ? signInAnswer(answer, way.name, true)
      : null;
  return (
    <>
      <div role="alert" className={said ? "mt-6" : undefined}>
        {said && (
          <Notice tone={said.tone} title={said.title} live={false}>
            {said.more}
          </Notice>
        )}
      </div>
      <Ways or={!only}>
        {way.here ? (
          <Button
            kind={only ? "primary" : "secondary"}
            icon="enter"
            busy={(start.isPending || start.isSuccess) && t("sso.opening", { name: way.name })}
            onClick={() => start.mutate()}
            className="min-h-12 w-full text-base"
          >
            {t("sso.continueWith", { name: way.name })}
          </Button>
        ) : (
          // The provider sends people back only to the saved address.
          <p className="text-sm text-ink-soft">
            <Trans
              t={t}
              i18nKey="sso.openToJoin"
              values={{ name: way.name, address: `${trimSlash(way.address)}/invite/${code}` }}
              components={{ address: <span className="font-mono [overflow-wrap:anywhere]" /> }}
            />
          </p>
        )}
        {children}
      </Ways>
    </>
  );
}

/** Back from the provider: only the sign-in name is chosen, then in to the new account. */
function ChooseName({
  code,
  token,
  passwordOff,
  onTaken,
  onBack,
}: {
  code: string;
  token?: string;
  /** Password sign-in is off: on sign-in's card, and back to the invitation rather than a password. */
  passwordOff: boolean;
  onTaken: () => void;
  onBack: () => void;
}) {
  const { t } = useTranslation(["signin", "setup"]);
  const server = useQuery(serverQuery);
  const navigate = useNavigate();
  const client = useQueryClient();
  const mail = useJoinEmail(code, token);
  const joining = useQuery({
    queryKey: ["sso", "joining"],
    queryFn: () => call(api.GET("/api/v1/auth/sso/join")),
    retry: false,
    staleTime: Infinity,
    refetchOnWindowFocus: false,
  });
  const [name, setName] = useState<string | null>(null);
  const [missing, setMissing] = useState<string | undefined>();
  const join = useSignIn(
    (fields: { name: string }) => call(api.POST("/api/v1/auth/sso/join", { body: { ...fields, email: mail.email } })),
    (me) => {
      client.removeQueries({ queryKey: ["invitation"] });
      nowWatching(client, me);
      navigate("/", { replace: true });
    },
  );
  const failure = join.error instanceof Failure ? join.error : null;
  useEffect(() => {
    if (failure?.reason === "linked_elsewhere") onTaken();
  }, [failure]);
  if (failure && invitationEnded(failure)) return <Unusable error={failure} />;
  const shown = name ?? joining.data?.suggested_name ?? "";
  const provider = joining.data?.provider_name ?? "";
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (join.isPending || !mail.loaded) return;
    if (!shown.trim()) return setMissing(t("setup:account.chooseName"));
    join.mutate({ name: shown.trim() });
  };
  const title = server.data?.name ? t("invite.titleTo", { server: server.data.name }) : t("invite.title");
  // Nothing waits any more (it took too long, or was used): start again from the invitation.
  const lost = joining.error ?? (failure?.status === 404 ? failure : null);
  const fieldWords = missing ?? failure?.fields.name;
  const other =
    failure && !failure.fields.name && !failure.fields.email && failure.status !== 404 ? failure.message : undefined;
  return (
    <Door screen="invite-sso" art={passwordOff}>
      <PageTitle />
      <Panel>
        <Title>{title}</Title>
        {lost ? (
          <div className="mt-6">
            <Notice tone="trouble" title={lost.message} alert />
          </div>
        ) : !joining.data ? (
          <p className="mt-8 flex justify-center" aria-busy="true">
            <Spinner />
          </p>
        ) : (
          <>
            <Lede>
              {joining.data.suggested_name ? (
                <Trans
                  t={t}
                  i18nKey="invite.ssoLede"
                  values={{ provider, name: joining.data.suggested_name }}
                  components={{ strong: <strong className="font-semibold text-ink" /> }}
                />
              ) : (
                t("invite.ssoLedeNoName", { provider })
              )}
            </Lede>
            <div role="alert" className={other ? "mt-6" : undefined}>
              {other && <Notice tone="problem" title={other} live={false} />}
            </div>
            <form
              onSubmit={submit}
              noValidate
              aria-busy={join.isPending || undefined}
              className="mt-8 flex flex-col gap-5"
            >
              <Field
                label={t("setup:account.name")}
                name="name"
                autoComplete="username"
                autoCapitalize="none"
                autoCorrect="off"
                spellCheck={false}
                value={shown}
                readOnly={join.isPending}
                error={fieldWords}
                hint={t("invite.ssoNameHint", { provider })}
                onChange={(event) => {
                  setName(event.target.value);
                  setMissing(undefined);
                }}
              />
              {mail.field(failure, join.isPending)}
              <div className="mt-3">
                <Button
                  type="submit"
                  kind="primary"
                  busy={join.isPending && t("invite.creating")}
                  aria-disabled={!mail.loaded || undefined}
                  className="min-h-12 px-6 text-base max-wide:w-full"
                >
                  {t("invite.create")}
                </Button>
              </div>
            </form>
          </>
        )}
        <BackTo onClick={onBack}>
          {lost ? t("invite.startAgain") : passwordOff ? t("invite.backToInvitation") : t("invite.usePassword")}
        </BackTo>
      </Panel>
    </Door>
  );
}

/** The provider's account is linked to another one here: another of its accounts, or a password instead. */
function AlreadyHere({
  code,
  passwordOff,
  onBack,
  token,
}: {
  token?: string;
  code: string;
  passwordOff: boolean;
  onBack: () => void;
}) {
  const { t } = useTranslation("signin");
  const ways = useQuery(waysQuery);
  const way = oidcWay(ways.data);
  const again = useMutation({
    mutationFn: (provider: string) =>
      goThrough(provider, "invitation", { invitation: code, prefill: token, returnTo: `/invite/${code}`, again: true }),
  });
  useShownAgain(again.reset);
  const name = way?.name ?? t("sso.yourProvider");
  return (
    <Door screen="invite-sso-taken" art={passwordOff}>
      <PageTitle />
      <Panel>
        <Title>{t("invite.takenTitle", { name })}</Title>
        <Lede>{t("invite.takenLede")}</Lede>
        <div role="alert" className={again.error ? "mt-6" : undefined}>
          {again.error && <Notice tone="problem" title={again.error.message} live={false} />}
        </div>
        <div className="mt-8 grid gap-3">
          {way && (
            <Button
              kind="secondary"
              icon="enter"
              busy={(again.isPending || again.isSuccess) && t("sso.opening", { name })}
              onClick={() => again.mutate(way.provider)}
              className="min-h-12 w-full text-base"
            >
              {t("invite.useAnother", { name })}
            </Button>
          )}
          {!passwordOff && (
            <button type="button" className={wayClass} onClick={onBack}>
              {t("invite.choosePassword")}
            </button>
          )}
        </div>
        <BackTo to="/sign-in">{t("invite.signInLinked")}</BackTo>
      </Panel>
    </Door>
  );
}

/** The way back under a panel: a link, or a button where it's back to this same address. */
function BackTo({ to, onClick, children }: { to?: string; onClick?: () => void; children: ReactNode }) {
  const look =
    "tap-room mt-8 inline-flex cursor-pointer items-center gap-1.5 text-base font-medium text-primary-strong no-underline hover:underline";
  const inner = (
    <>
      <Icon name="left" className="size-5" />
      {children}
    </>
  );
  return to ? (
    <Link to={to} className={look}>
      {inner}
    </Link>
  ) : (
    <button type="button" className={look} onClick={onClick}>
      {inner}
    </button>
  );
}
