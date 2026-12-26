import { useMutation, useQuery, useQueryClient, type UseMutationResult } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link, useLocation, useNavigate } from "react-router";
import { api, call, Failure, type Me } from "../api";
import type { components } from "../schema";
import { goThrough, oidcWay, ownSignInQuery, useArrival, waysQuery } from "../sso/data";
import { confirmAnswer } from "../sso/answers";
import {
  codeProblem,
  lockedFor,
  lockedWords,
  ownTwoStepQuery,
  sendable,
  signInOptionsQuery,
  useCodeNowNeeded,
  useLockedFor,
  wrongPassword,
} from "../twoStep/data";
import { SecondStepPart, usePasskeyStep } from "../twoStep/ProveStep";
import { Button, buttonClass, Dialog, DialogFoot, Field, Notice, Problem, Skeleton, useErrorFocus } from "../ui";
import { forgetEmailLink } from "./emailLink";
import { AccountHead, useHeldOpen } from "./parts";

type Request = components["schemas"]["EmailRequest"];
type Edit = Exclude<Request["action"], "resend">;
type Email = components["schemas"]["EmailView"];
const home = "/account/email";
/** What the link in the message goes back with, once its address is verified. */
const justVerified = "email-verified";
const emailQuery = (me: Me) => ({
  queryKey: ["account", "email", me.account.id],
  queryFn: () => call(api.GET("/api/v1/account/email")),
  gcTime: 0,
});
const post = (body: Request) => call(api.POST("/api/v1/account/email", { body }));
const row = "flex flex-wrap items-center gap-3";
const area = "flex max-w-[40rem] flex-col gap-5 [overflow-wrap:anywhere]";

/** A refusal of the address itself: said beside it, where it can be changed. */
const aboutAddress = (error: Error): error is Failure => error instanceof Failure && !!error.fields.email;

export function EmailArea({ me }: { me: Me }) {
  const { t } = useTranslation("account");
  const client = useQueryClient();
  const query = emailQuery(me);
  const email = useQuery(query);
  const arrival = useArrival((a) => a.purpose === "email");
  const [provider, setProvider] = useState(arrival?.code === "confirmed");
  const ways = useQuery({ ...waysQuery, enabled: !!arrival });
  const [refused, setRefused] = useState(!!arrival && arrival.code !== "confirmed");
  const answer = refused && arrival ? confirmAnswer(arrival, oidcWay(ways.data)?.name, me.account.name) : null;
  // Back from the link in the message: its address is verified.
  const { state } = useLocation();
  const navigate = useNavigate();
  const [verifiedNow] = useState(state === justVerified);
  const [said, say] = useState(
    verifiedNow ? t("email.done") : arrival?.code === "confirmed" ? t("email.confirmed") : "",
  );
  const [wrong, setWrong] = useState<string>();
  const [address, setAddress] = useState<string | null>(null);
  const [action, ask] = useState<Edit | null>(null);
  const region = useRef<HTMLDivElement>(null);
  const change = useMutation({
    networkMode: "always",
    mutationFn: post,
    gcTime: 0,
    onError: (error) => {
      if (!(error instanceof Failure)) return;
      if (error.reason === "confirm_through_provider") setProvider(false);
      if (aboutAddress(error)) {
        setWrong(error.fields.email);
        ask(null);
      }
    },
    onSuccess: (data, request) => {
      client.setQueriesData({ queryKey: query.queryKey }, data);
      if (request.action !== "resend") setProvider(false);
      ask(null);
      setAddress(null);
      change.reset();
      if (request.action === "remove") say(t("email.removed"));
      else if (request.action === "discard") say(t("email.canceled"));
      else say(data.failed ? "" : data.sent ? t("email.delivered") : t("email.saved"));
      requestAnimationFrame(() => region.current?.focus());
    },
  });
  const e = email.data;
  const shown = !!e;
  useEffect(() => {
    if (verifiedNow && shown) region.current?.focus();
  }, [verifiedNow, shown]);
  // Said once: not again on a reload or Back.
  useEffect(() => {
    if (state === justVerified) void navigate(home, { replace: true, state: null });
  }, [navigate, state]);
  if (!e)
    return email.error ? (
      <Problem error={email.error} retry={() => void email.refetch()} />
    ) : (
      <Skeleton className="h-32" />
    );
  const { verified, pending } = e;
  const unavailable = !e.configured ? t("email.offline") : !e.has_address ? t("email.addressNeeded") : null;
  const note =
    unavailable ??
    (e.failed ? t("email.failed") : e.expired ? t("email.expired") : e.sent ? t("email.sent") : t("email.ready"));
  const begin = (next: Edit) => {
    change.reset();
    say("");
    setRefused(false);
    ask(next);
  };
  return (
    <div className={area} ref={region} tabIndex={-1}>
      <AccountHead title={t("areas.email.name")} />
      {answer && (
        <Notice tone={answer.tone} title={answer.title} live={false}>
          {answer.more}
        </Notice>
      )}
      {address !== null ? (
        <form
          className="flex max-w-[29rem] flex-col gap-4"
          onSubmit={(event) => {
            event.preventDefault();
            const same = [pending, verified].includes(address.trim());
            setWrong(same ? t("email.different") : undefined);
            if (!same) begin("set");
          }}
        >
          <Field
            autoFocus
            type="email"
            autoComplete="email"
            label={verified ? t("email.new") : t("email.label")}
            value={address}
            error={wrong}
            onChange={(ev) => {
              setAddress(ev.target.value);
              setWrong(undefined);
            }}
            hint={[verified ? t("email.keep", { address: verified }) : t("email.hint"), unavailable].join(" ")}
          />
          <div className={row}>
            <Button type="submit" kind="primary">
              {unavailable ? t("email.save") : t("email.send")}
            </Button>
            <Button
              kind="quiet"
              onClick={() => {
                setAddress(null);
                change.reset();
                requestAnimationFrame(() => region.current?.focus());
              }}
            >
              {t("cancel")}
            </Button>
          </div>
        </form>
      ) : (
        <>
          {verified && (
            <p>
              <strong>{verified}</strong>{" "}
              <span className="rounded-full bg-tint px-2 py-1 text-sm text-primary-strong">{t("email.verified")}</span>
            </p>
          )}
          {!verified && !pending && (
            <p>
              {t("email.empty")} {unavailable}
            </p>
          )}
          {pending && (
            <div className="flex flex-col gap-2">
              <p>
                <strong>{pending}</strong>{" "}
                <span className="rounded-full bg-well px-2 py-1 text-sm">{t("email.pending")}</span>
              </p>
              <p className={e.failed && !unavailable ? "text-danger" : "text-ink-soft"}>
                {note} {verified && t("email.active")}
              </p>
            </div>
          )}
          <div className={row}>
            {pending && !unavailable && (
              <Button kind="secondary" disabled={change.isPending} onClick={() => change.mutate({ action: "resend" })}>
                {e.failed ? t("email.retry") : e.sent ? t("email.resend") : t("email.send")}
              </Button>
            )}
            <Button
              kind={pending ? "quiet" : "secondary"}
              disabled={change.isPending}
              onClick={() => {
                say("");
                setWrong(undefined);
                setAddress(pending ?? "");
              }}
            >
              {pending ? t("email.edit") : verified ? t("email.change") : t("email.add")}
            </Button>
            {pending && verified && (
              <Button kind="quiet" disabled={change.isPending} onClick={() => begin("discard")}>
                {t("email.discard")}
              </Button>
            )}
            {(pending || verified) && (
              <Button kind="quiet-danger" disabled={change.isPending} onClick={() => begin("remove")}>
                {pending && verified ? t("email.both") : t("email.remove")}
              </Button>
            )}
          </div>
        </>
      )}
      <p role="status" className="text-ink-soft">
        {said}
      </p>
      {!action && change.error && !(address !== null && aboutAddress(change.error)) && <Problem error={change.error} />}
      {action && (
        <Confirm
          me={me}
          email={e}
          action={action}
          address={address?.trim() ?? ""}
          provider={provider}
          close={() => {
            ask(null);
            change.reset();
          }}
          change={change}
        />
      )}
    </div>
  );
}

function Confirm({
  me,
  email,
  action,
  address,
  provider,
  close,
  change,
}: {
  me: Me;
  email: Email;
  action: Edit;
  address: string;
  provider: boolean;
  close: () => void;
  change: UseMutationResult<Email, Error, Request>;
}) {
  const { error, isPending: busy } = change;
  const { t } = useTranslation("account");
  const [password, setPassword] = useState("");
  const [code, setCode] = useState("");
  /** What's missing, found before it's sent. */
  const [problems, setProblems] = useState<{ password?: string; code?: string }>({});
  const own = useQuery({ ...ownSignInQuery, enabled: !provider });
  const ways = useQuery({ ...waysQuery, enabled: !provider });
  const way = oidcWay(ways.data);
  const linked = way && own.data?.links.some((l) => l.provider === way.provider);
  const trip = useMutation({
    networkMode: "always",
    mutationFn: (id: string) => goThrough(id, "email", { returnTo: home, again: true }),
  });
  const step = usePasskeyStep(me.account.passkeys);
  const { t: signIn } = useTranslation("signin");
  // Off, a password still confirms the owner's change at home.
  const { data: options, isPending } = useQuery({ ...signInOptionsQuery, enabled: !provider });
  const passwordWorks = options
    ? options.password || (options.owner_password && me.profile.role === "owner")
    : !isPending;
  const withPassword = !provider && !!own.data?.password && passwordWorks;
  // The provider may already have checked the second factor. Once the
  // server says it hasn't, the code stays asked for.
  const [codeAsked, setCodeAsked] = useState(false);
  const needsCode = me.account.two_step && (provider ? codeAsked : withPassword);
  const codeField = useRef<HTMLInputElement>(null);
  const passwordField = useRef<HTMLInputElement>(null);
  const working = busy || step.busy;
  const codeNowNeeded = useCodeNowNeeded(codeField, needsCode, working);
  const wait = useLockedFor(error, change.reset, () => setCode(""));
  const [form, toError] = useErrorFocus({ error, isPending: working, reset: change.reset });
  const two = useQuery({ ...ownTwoStepQuery, enabled: needsCode });
  // Still being read, the app's, as it most often is.
  const appWorks = two.data ? !!two.data.app_added && !two.data.stopped : !two.isError;
  const held = useHeldOpen(busy, close);
  // Once the dialog is open, which puts focus on its first control: the provider's button is before it.
  useEffect(() => passwordField.current?.focus(), [withPassword, held.key]);
  const set = action === "set",
    remove = action === "remove";
  const title = set ? t("email.title") : remove ? t("email.removeTitle") : t("email.discardTitle");
  const description = set
    ? t("email.use", { address })
    : remove
      ? t("email.removeBody")
      : t("email.discardBody", { verified: email.verified, pending: email.pending });
  const send = (passkey?: Record<string, unknown>) =>
    change.mutate(
      {
        action,
        email: set ? address : undefined,
        provider,
        password: provider || passkey ? undefined : password,
        code: passkey ? undefined : sendable(code) || undefined,
        passkey,
      },
      {
        onError: (refusal) => {
          if (!codeProblem(refusal)) return;
          setCodeAsked(true);
          setCode("");
          codeNowNeeded(refusal);
        },
      },
    );
  const wrong = withPassword && wrongPassword(error) ? error?.message : undefined;
  const missing = () => {
    const now = {
      password: withPassword && !password ? t("signIn.enterCurrent") : undefined,
      // Emptied and read-only for the wait, the code isn't what's missing.
      code:
        !needsCode || wait !== null || sendable(code)
          ? undefined
          : appWorks
            ? signIn("twoStep.sixDigits")
            : t("twoStep.enterRecovery"),
    };
    setProblems(now);
    if (!now.password && !now.code) return false;
    toError();
    return true;
  };
  const askKey = () => {
    if (working) return;
    setProblems({});
    step.ask(send);
  };
  return (
    <Dialog
      key={held.key}
      open
      onClose={held.onClose}
      title={title}
      // Not said to be saving: the form minds its own focus, which the browser's passkey window counts for too.
      editor={{ saving: false, dirty: false }}
    >
      <form
        ref={form}
        noValidate
        className="flex flex-col gap-4"
        onSubmit={(ev) => {
          ev.preventDefault();
          // The dialog's own check would find what was refused before, still drawn.
          ev.stopPropagation();
          if (working || missing() || wait !== null) return;
          step.clear();
          send();
        }}
      >
        <p className="[overflow-wrap:anywhere]">{description}</p>
        {!provider && linked && way.here && (
          <Button kind="secondary" disabled={trip.isPending || busy} onClick={() => trip.mutate(way.provider)}>
            {t("email.provider", { provider: way.name })}
          </Button>
        )}
        {!provider && linked && !way.here && <p>{t("email.openAt", { address: way.address, provider: way.name })}</p>}
        {!provider && own.data && !isPending && !withPassword && !linked && !step.offered && ways.isSuccess && (
          <p>{t("email.unavailable")}</p>
        )}
        {!provider && ways.error && !withPassword && <Problem error={ways.error} retry={() => void ways.refetch()} />}
        {trip.error && <Problem error={trip.error} />}
        {!provider && own.error && <Problem error={own.error} />}
        {withPassword && (
          <Field
            type="password"
            ref={passwordField}
            label={t("signIn.current")}
            autoComplete="current-password"
            value={password}
            readOnly={busy}
            error={problems.password ?? wrong}
            onChange={(ev) => {
              setPassword(ev.target.value);
              setProblems((was) => ({ ...was, password: undefined }));
              if (wrong) change.reset();
            }}
          />
        )}
        {!provider && !needsCode && step.offered && (
          <>
            <Button kind="secondary" icon="passkey" disabled={working} onClick={askKey}>
              {signIn("passkeys.use")}
            </Button>
            {step.said && <p role="alert">{step.said}</p>}
          </>
        )}
        {needsCode && (
          <SecondStepPart
            fieldRef={codeField}
            appWorks={appWorks}
            value={code}
            error={problems.code ?? codeProblem(error, !appWorks)}
            onChange={(value) => {
              setCode(value);
              setProblems((was) => ({ ...was, code: undefined }));
            }}
            locked={wait !== null}
            busy={busy}
            passkey={{ ...step, onUse: askKey }}
          />
        )}
        {wait !== null && <Notice tone="problem" title={lockedWords(wait)} alert />}
        {error && !wrong && lockedFor(error) === null && !(codeProblem(error) && needsCode) && (
          <Problem error={error} />
        )}
        <DialogFoot cancel={t("cancel")} waits={busy}>
          {(provider || withPassword) && (
            <Button
              kind={set ? "primary" : "danger-fill"}
              type="submit"
              disabled={working}
              aria-disabled={wait !== null || undefined}
            >
              {set ? t("email.confirm") : remove ? t("email.removeAction") : t("email.discardAction")}
            </Button>
          )}
        </DialogFoot>
      </form>
    </Dialog>
  );
}

export function VerifyEmail({ me }: { me: Me }) {
  const { t } = useTranslation("account");
  const navigate = useNavigate();
  const { hash } = useLocation();
  const client = useQueryClient();
  const query = emailQuery(me);
  const token = hash.slice(1);
  const check = useMutation({
    networkMode: "always",
    gcTime: 0,
    mutationFn: (confirm: boolean) => call(api.POST("/api/v1/account/email/verify", { body: { token, confirm } })),
    onSuccess: (result, confirm) => {
      if (confirm && result.address) {
        void client.invalidateQueries({ queryKey: query.queryKey });
        void navigate(home, { replace: true, state: justVerified });
      }
    },
  });
  useEffect(() => {
    forgetEmailLink();
    check.mutate(false);
  }, [token]);
  const address = check.data?.address;
  const email = useQuery({ ...query, enabled: !!check.data });
  const resend = useMutation({
    networkMode: "always",
    mutationFn: () => post({ action: "resend" }),
    gcTime: 0,
    onSuccess: (data) => {
      client.setQueriesData({ queryKey: query.queryKey }, data);
      void navigate(home, { replace: true });
    },
  });
  const verified = email.data?.verified;
  return (
    <div className={area}>
      <AccountHead title={t("email.verify")} />
      {check.error ? (
        <Problem error={check.error} retry={() => check.mutate(false)} />
      ) : !check.data ? (
        <Skeleton className="h-24" />
      ) : address ? (
        <>
          <p>{t("email.question", { address })}</p>
          {verified && <p>{t("email.replace", { address: verified })}</p>}
          <div className={row}>
            <Button kind="primary" onClick={() => check.mutate(true)}>
              {t("email.verify")}
            </Button>
            <Link to={home} replace className={buttonClass("quiet")}>
              {t("cancel")}
            </Link>
          </div>
        </>
      ) : (
        <>
          <p>{t("email.stale")}</p>
          {email.data?.pending && email.data.configured && email.data.has_address && (
            <Button className="self-start" kind="primary" disabled={resend.isPending} onClick={() => resend.mutate()}>
              {t("email.resend")}
            </Button>
          )}
          {resend.error && <Problem error={resend.error} />}
          <Link to={home} replace className={buttonClass("secondary")}>
            {t("email.manage")}
          </Link>
        </>
      )}
    </div>
  );
}
