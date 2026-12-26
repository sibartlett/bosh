// Account → Sign-in's single sign-on parts (DESIGN.md#single-sign-on,
// mockups/web/sign-on.js `accountSections`, `noPassword`): the provider's
// section, linked or not, and the Password section of an account with
// none. Each change asks first that it's them: the password, with the
// second step where two-step is on, or, for an account with none, the
// provider again. Linking and confirming go
// through the provider only from the saved address; elsewhere the section
// says where to open Bosh.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { Trans, useTranslation } from "react-i18next";
import { Link } from "react-router";
import { api, call, Failure, tryAgainIn } from "../api";
import { inTurn } from "../askedAs";
import { useHeldOpen } from "../account/parts";
import { when } from "../format";
import { Section } from "../settings/common";
import { meQuery } from "../signin/session";
import {
  aboutProof,
  codeProblem,
  lockedFor,
  lockedWords,
  ownTwoStepQuery,
  sendable,
  useCodeNowNeeded,
  useLockedFor,
  wrongPassword,
} from "../twoStep/data";
import { passkeyProblem, SecondStepPart, usePasskeyStep, type PasskeyAnswer } from "../twoStep/ProveStep";
import { asError, Badge, Button, Dialog, DialogFoot, Field, Notice, Problem, useErrorFocus, useStayed } from "../ui";
import type { Said } from "./answers";
import { goThrough, useShownAgain, type Link as SsoLink, type Purpose, type Way } from "./data";
import { SignOutToo } from "./parts";

/** The provider's section: linked, with Unlink…; or Link…, or where to open Bosh to link it. */
export function ProviderSection(props: {
  way: Way;
  link: SsoLink | undefined;
  password: boolean;
  /** The last link was refused: its identity is another account's here. */
  taken: boolean;
  /** Back from the provider, confirmed for unlinking: its dialog opens ready to unlink. */
  unlinking: boolean;
  said: Said | null;
  onDone: (said: string) => void;
}) {
  const { t } = useTranslation("account");
  const { way, link } = props;
  const [asking, setAsking] = useState<"link" | "unlink" | null>(props.unlinking && link ? "unlink" : null);
  // Confirmed for one unlink: the dialog it opened, not the next.
  const [confirmed, setConfirmed] = useState(props.unlinking && link !== undefined);
  // The sign-out choice ticked before the trip, read once as the section comes back.
  const [keptOut] = useState(() => keptSignOut() && props.unlinking);
  const onlyWay = link !== undefined && !link.can_unlink;
  return (
    <Section id="sign-in-provider" title={way.name} badge={link && <Badge tone="ok">{t("sso.linked")}</Badge>}>
      {props.said && (
        <Notice tone={props.said.tone} title={props.said.title} live={false}>
          {props.said.more}
        </Notice>
      )}
      {link ? (
        <>
          <p className="text-base text-ink-soft">
            <Trans
              t={t}
              i18nKey="sso.linkedAs"
              values={{ name: link.name, when: when(link.created), provider: way.name }}
              components={{ name: <span className="font-mono" /> }}
            />
          </p>
          <div className="flex flex-col items-start gap-1.5">
            <Button
              kind="secondary"
              aria-disabled={onlyWay || undefined}
              aria-describedby={onlyWay ? "sign-in-only-way" : undefined}
              onClick={() => !onlyWay && setAsking("unlink")}
            >
              {t("sso.unlink")}
            </Button>
            {onlyWay && (
              <p id="sign-in-only-way" className="text-sm text-muted">
                {t("sso.onlyWay")}
              </p>
            )}
          </div>
        </>
      ) : way.here ? (
        <>
          <p className="text-base text-ink-soft">{t("sso.linkLine", { provider: way.name })}</p>
          <Button kind="secondary" icon="link" className="self-start" onClick={() => setAsking("link")}>
            {props.taken ? t("sso.linkAnother", { provider: way.name }) : t("sso.link", { provider: way.name })}
          </Button>
        </>
      ) : (
        <OpenAt provider={way.name} address={way.address} words="sso.openToLink" />
      )}
      {asking === "link" && (
        <AskAgain
          way={way}
          password={props.password}
          title={t("sso.linkTitle", { provider: way.name })}
          line={t("sso.linkAsk", { provider: way.name })}
          action={t("sso.continue")}
          busy={t("sso.opening", { provider: way.name })}
          // Linking needs a password: an account without one is linked already.
          then={() => goThrough(way.provider, "link", { returnTo: "/account/sign-in", again: props.taken })}
          purpose="link"
          leaves
          onClose={() => setAsking(null)}
        />
      )}
      {asking === "unlink" && link && (
        <Unlink
          way={way}
          link={link}
          password={props.password}
          confirmed={confirmed}
          signOut={confirmed && keptOut}
          onClose={() => {
            setAsking(null);
            setConfirmed(false);
          }}
          onDone={props.onDone}
        />
      )}
    </Section>
  );
}

function Unlink(props: {
  way: Way;
  link: SsoLink;
  password: boolean;
  confirmed: boolean;
  /** Ticked before the trip through the provider. */
  signOut: boolean;
  onClose: () => void;
  onDone: (said: string) => void;
}) {
  const { t } = useTranslation("account");
  const client = useQueryClient();
  const [out, setOut] = useState(props.signOut);
  return (
    <AskAgain
      way={props.way}
      password={props.password}
      confirmed={props.confirmed}
      title={t("sso.unlinkTitle", { provider: props.way.name })}
      line={t("sso.unlinkLine", { provider: props.way.name })}
      action={t("sso.unlinkAction")}
      busy={t("sso.unlinking")}
      extra={(off) => <SignOutToo count={props.link.sessions} checked={out} off={off} onChange={setOut} />}
      then={async () => {
        const answer = await call(
          api.DELETE("/api/v1/account/sign-in/links/{provider}", {
            params: { path: { provider: props.link.provider }, query: { sign_out: out } },
          }),
        );
        await client.invalidateQueries({ queryKey: ["account", "sign-in"] });
        props.onDone(answer.signed_out > 0 ? t("sso.unlinkedOut", { count: answer.signed_out }) : t("sso.unlinked"));
      }}
      purpose="unlink"
      onLeave={() => keepSignOut(out)}
      onClose={props.onClose}
    />
  );
}

const SIGN_OUT = "bosh.sso.signOut";

function keepSignOut(out: boolean) {
  try {
    sessionStorage.setItem(SIGN_OUT, out ? "1" : "");
  } catch {
    // Storage refused: it's asked again.
  }
}

function keptSignOut(): boolean {
  try {
    const kept = sessionStorage.getItem(SIGN_OUT) === "1";
    sessionStorage.removeItem(SIGN_OUT);
    return kept;
  } catch {
    return false;
  }
}

/** "To link your Authentik account, open Bosh at …": in place of the button, away from the saved address. */
export function OpenAt(props: { provider: string; address: string; words: "sso.openToLink" | "sso.openToSet" }) {
  const { provider, address, words } = props;
  const { t } = useTranslation("account");
  return (
    <p className="text-base text-ink-soft">
      <Trans
        t={t}
        i18nKey={words}
        values={{ provider, address }}
        components={{ address: <span className="font-mono [overflow-wrap:anywhere]" /> }}
      />
    </p>
  );
}

/** The Password section of an account with none: how it signs in, and Set a password…. */
export function NoPasswordSection(props: { way: Way | undefined; said: Said | null; onDone: (said: string) => void }) {
  const { t } = useTranslation("account");
  const [asking, setAsking] = useState(false);
  const { way } = props;
  return (
    <Section id="sign-in-password" title={t("signIn.password")} badge={<Badge tone="state">{t("sso.none")}</Badge>}>
      {props.said && (
        <Notice tone={props.said.tone} title={props.said.title} live={false}>
          {props.said.more}
        </Notice>
      )}
      <p className="text-base text-ink-soft">
        <Trans
          t={t}
          i18nKey={way ? "sso.noPassword" : "sso.noPasswordOff"}
          values={{ provider: way?.name }}
          components={{
            quick: <Link to="/account/quick-connect" className="tap-line font-medium text-primary-strong" />,
            apps: <Link to="/account/apps" className="tap-line font-medium text-primary-strong" />,
          }}
        />
      </p>
      {way &&
        (way.here ? (
          <Button kind="secondary" className="self-start" onClick={() => setAsking(true)}>
            {t("sso.setPassword")}
          </Button>
        ) : (
          <OpenAt provider={way.name} address={way.address} words="sso.openToSet" />
        ))}
      {asking && way && (
        <AskAgain
          way={way}
          password={false}
          title={t("sso.setTitle")}
          line={t("sso.setLine", { provider: way.name })}
          action={t("sso.continueWith", { provider: way.name })}
          busy={t("sso.opening", { provider: way.name })}
          purpose="password"
          leaves
          onClose={() => setAsking(false)}
        />
      )}
    </Section>
  );
}

/**
 * Asks first that it's them, in a dialog: the password, with the second
 * step where two-step is on (confirming it in this session), or, without a password, the provider again, which leaves the
 * page and comes back to it (`purpose`), the dialog opening again
 * `confirmed`, asking nothing. Then `then`, which may leave too (`leaves`:
 * the dialog stays busy while the browser goes).
 */
function AskAgain(props: {
  way: Way;
  password: boolean;
  /** Confirmed already, through the provider: nothing is asked. */
  confirmed?: boolean;
  title: string;
  line: string;
  action: string;
  busy: string;
  /** What else it asks, `off` once it's sent. */
  extra?: (off: boolean) => ReactNode;
  /** What the password allows; none when the provider is the only way. */
  then?: () => Promise<unknown>;
  purpose: Purpose;
  leaves?: boolean;
  /** Just before the browser goes to the provider. */
  onLeave?: () => void;
  onClose: () => void;
}) {
  const { t } = useTranslation(["account", "confirm", "signin"]);
  const [typed, setTyped] = useState("");
  const [code, setCode] = useState("");
  const [problems, setProblems] = useState<{ password?: string; code?: string }>({});
  // Some accounts confirm only through the provider (administrators by its group).
  const [throughProvider, setThroughProvider] = useState(!props.password && !props.confirmed);
  // Confirmed here, though what it was for then failed: it isn't asked again, as a code works once.
  const done = useRef(false);
  const [proved, setProved] = useState(false);
  const asks = !props.confirmed && !proved;
  const account = useQuery({ ...meQuery, enabled: false }).data?.account;
  const second = asks && !throughProvider && (account?.two_step ?? false);
  const twoStep = useQuery({ ...ownTwoStepQuery, enabled: second });
  // Passkeys only, or the app stopped: a recovery code in place of the app's.
  // Still being read, the app's; not read, a recovery code (which works either way).
  const appWorks = twoStep.data ? !twoStep.data.stopped && twoStep.data.app_added != null : !twoStep.isError;
  const step = usePasskeyStep(account?.passkeys ?? false);
  const go = useMutation({
    networkMode: "always",
    mutationFn: async (passkey: PasskeyAnswer | null) => {
      if (throughProvider) {
        props.onLeave?.();
        return goThrough(props.way.provider, props.purpose, { returnTo: "/account/sign-in" });
      }
      const given = passkey ? { passkey } : second ? { code: sendable(code) } : {};
      const confirm = async () => {
        await call(api.POST("/api/v1/auth/confirm", { body: { password: typed, ...given } }));
        done.current = true;
      };
      await inTurn([...(asks ? [confirm] : []), ...(props.then ? [props.then] : [])]);
    },
    // Done here (an unlink), it closes, and the page says what changed; going to the provider, it waits.
    onSuccess: () => {
      if (!props.leaves && !throughProvider) props.onClose();
    },
    onError: (error) => {
      if (done.current) return setProved(true);
      codeNowNeeded(error);
      const wrongCode = codeProblem(error, !appWorks) ?? passkeyProblem(error);
      if (wrongPassword(error)) {
        setTyped("");
        setProblems({ password: t("confirm:wrong") });
      } else if (wrongCode) {
        setCode("");
        setProblems({ code: wrongCode });
      } else if (error instanceof Failure && error.reason === "confirm_through_provider") setThroughProvider(true);
    },
  });
  useShownAgain(go.reset);
  const held = useHeldOpen(go.isPending, props.onClose);
  const asking = go.isPending || step.busy;
  const [form, toError] = useErrorFocus({ error: go.error, isPending: asking, reset: go.reset });
  const stayed = useStayed(asking);
  const codeField = useRef<HTMLInputElement>(null);
  const codeNowNeeded = useCodeNowNeeded(codeField, second, asking);
  const locked = useLockedFor(go.error, go.reset, () => setCode(""));
  const password = useRef<HTMLInputElement>(null);
  const onward = useRef<HTMLButtonElement>(null);
  const cancel = useRef<HTMLButtonElement>(null);
  // Once the dialog is open, which puts focus on its first control: to what proves it's them, the password, or
  // going to the provider in its place, now or once only that will do. Proved already, it's a question: Cancel.
  useEffect(() => {
    if (stayed()) (throughProvider || proved ? onward : asks ? password : cancel).current?.focus();
  }, [throughProvider, proved, held.key]);
  const busy = go.isPending || (go.isSuccess && (props.leaves || throughProvider));
  /** What's missing before it's sent: the second step only when it's a code. */
  const missing = (withCode: boolean) => {
    if (!asks || throughProvider) return false;
    const now = {
      password: typed ? undefined : t("confirm:enterPassword"),
      code:
        !withCode || !second || sendable(code)
          ? undefined
          : appWorks
            ? t("signin:twoStep.sixDigits")
            : t("signin:twoStep.enterRecovery"),
    };
    setProblems(now);
    if (!now.password && !now.code) return false;
    toError();
    return true;
  };
  const submit = (event: FormEvent) => {
    event.preventDefault();
    // Emptied and read-only for the wait, the code isn't what's missing.
    if (busy || step.busy || missing(locked === null) || (second && locked !== null)) return;
    step.clear();
    go.mutate(null);
  };
  const usePasskey = () => {
    if (busy || step.busy || missing(false)) return;
    step.ask((passkey) => go.mutate(passkey));
  };
  // What went wrong that isn't a field's: too many tries, or the call itself.
  const failure = go.error instanceof Failure ? go.error : null;
  const other =
    go.error && !aboutProof(go.error) && lockedFor(failure) === null && failure?.reason !== "confirm_through_provider";
  const wait = failure?.status === 429 ? failure.retryAfter : undefined;
  return (
    <Dialog
      key={held.key}
      open
      onClose={held.onClose}
      title={props.title}
      description={throughProvider ? `${props.line} ${t("sso.asksFirst", { provider: props.way.name })}` : props.line}
      narrow
    >
      <form ref={form} noValidate onSubmit={submit} className="flex flex-col gap-4">
        {props.extra?.(busy)}
        {asks && !throughProvider && (
          <Field
            ref={password}
            label={t("sso.yourPassword")}
            type="password"
            name="password"
            autoComplete="current-password"
            value={typed}
            readOnly={busy}
            error={problems.password}
            onChange={(event) => {
              setTyped(event.target.value);
              setProblems((was) => ({ ...was, password: undefined }));
            }}
          />
        )}
        {second && (
          <SecondStepPart
            fieldRef={codeField}
            appWorks={appWorks}
            passkey={{ ...step, onUse: usePasskey }}
            value={code}
            error={problems.code}
            locked={locked !== null}
            busy={busy}
            onChange={(value) => {
              setCode(value);
              setProblems((was) => ({ ...was, code: undefined }));
            }}
          />
        )}
        {second && locked !== null && <Notice tone="problem" title={lockedWords(locked)} alert />}
        {other &&
          (wait ? (
            <Notice tone="problem" title={t("confirm:tooMany", { wait: tryAgainIn(wait) })} alert />
          ) : (
            <Problem error={asError(go.error)} />
          ))}
        <DialogFoot cancel={t("cancel")} cancelRef={cancel} waits={go.isPending}>
          <Button
            ref={onward}
            type="submit"
            kind="primary"
            icon={throughProvider ? "enter" : undefined}
            aria-disabled={(second && locked !== null) || undefined}
            busy={busy && (throughProvider ? t("sso.opening", { provider: props.way.name }) : props.busy)}
          >
            {throughProvider ? t("sso.continueWith", { provider: props.way.name }) : props.action}
          </Button>
        </DialogFoot>
      </form>
    </Dialog>
  );
}
