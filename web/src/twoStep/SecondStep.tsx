// The sign-in page's second step (DESIGN.md#signing-in-safely,
// mockups/web/signin.html `#two-step`): after the right password (or a
// provider or Tailscale without a second step of its own), a code from
// the authenticator app, with Use a recovery code beside Continue. A wrong
// code is drawn on the field; five wrong in 15 minutes lock the codes for
// a while, the field emptied and read-only; after 100 wrong in a row only
// a recovery code works. Back to sign in under each. Then, after a
// recovery code, how many are left, or, after the app stopped, that
// someone may know the password. With passkeys too, Use a passkey instead
// under an `or` rule; with passkeys only, Use your passkey leads, or, where
// passkeys don't work, where to open Bosh. Once a code or a passkey is sent,
// everything else here, the way back too, waits for the answer.
import { useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { api, call, Failure, type Me } from "../api";
import { BackTo, Lede, Title } from "../signin/Door";
import { OrRule } from "../sso/parts";
import { useSignIn } from "../signin/session";
import { BareButton, Button, buttonClass, cx, Icon, Notice, offLook, useErrorFocus, useStayed } from "../ui";
import { CodeField } from "./CodeField";
import { codeProblem, lockedFor, lockedWords, sendable, sixDigits, useLockedFor, type Asked } from "./data";
import { usePasskeysWhere } from "../passkeys/data";
import { askPasskey, canceled } from "../passkeys/webauthn";
import { usePasskeyWindow } from "../passkeys/window";

/** What a second step taken leaves to say: recovery codes left after one, the app stopped, where to go on. */
export type Taken = { left?: number; stopped: boolean; returnTo?: string | null };

export function SecondStep(props: {
  asked: Asked;
  onSignedIn: (me: Me, taken: Taken) => void;
  /** No sign-in waits any more (it took too long, or was ended): back to the password, saying why. */
  onGone: (why: string) => void;
  onBack: () => void;
}) {
  const { t } = useTranslation("signin");
  // The app's codes stopped (or can't be checked here): only a recovery code.
  const [stopped, setStopped] = useState(props.asked.stopped);
  const appWorks = props.asked.ways.includes("totp") && !stopped;
  const hasPasskeys = props.asked.ways.includes("passkey");
  const where = usePasskeysWhere();
  const passkeyWorks = hasPasskeys && !!where?.usable;
  // Passkeys only: the passkey leads, a recovery code a link away.
  const passkeyFirst = hasPasskeys && !appWorks && !stopped;
  const [recovery, setRecovery] = useState(!appWorks);
  const [codeShown, setCodeShown] = useState(!passkeyFirst);
  // What a passkey's try came to: none used or refused, or, with `why`, not checked at all.
  const [passkeySaid, setPasskeySaid] = useState<{ title: string; why?: string } | null>(null);
  const browser = usePasskeyWindow();
  const [code, setCode] = useState("");
  const [problem, setProblem] = useState<string | undefined>();
  const field = useRef<HTMLInputElement>(null);
  const taken = useRef<Taken>({ stopped: false });
  // Left another way than Back (the browser's own, a remote's), what's on its way is stopped.
  const sending = useRef<AbortController>(null);
  useEffect(() => () => sending.current?.abort(), []);
  const take = useSignIn(
    async (sent: { code: string } | { passkey: Record<string, unknown> }) => {
      const { signal } = (sending.current = new AbortController());
      const view = await call(api.POST("/api/v1/auth/two-step", { body: sent, signal })).finally(() => {
        sending.current = null;
        if (signal.aborted) return signOutLeft();
      });
      signal.throwIfAborted();
      const { recovery_codes_left, stopped: gone, return_to, ...me } = view;
      taken.current = { left: recovery_codes_left ?? undefined, stopped: gone, returnTo: return_to };
      return me;
    },
    (me) => props.onSignedIn(me, taken.current),
  );
  const failure = take.error instanceof Failure ? take.error : null;
  const withPasskey = take.variables !== undefined && "passkey" in take.variables;
  // Too many wrong codes: a passkey still signs in meanwhile.
  const wait = useLockedFor(take.error, take.reset, () => setCode(""));
  const asking = take.isPending || browser.waiting;
  // A code sent over the open window is another thing asked, with focus where they sent it from.
  const asked = browser.waiting || (take.isPending && withPasskey) ? "passkey" : take.isPending;
  const [form, toError] = useErrorFocus({ ...take, isPending: asked });
  const stayed = useStayed(asked);
  /** The server failed, or wasn't reached, before it could say whether the passkey is right. */
  const unchecked = (why: string) => setPasskeySaid({ title: t("passkeys.notChecked"), why });
  useEffect(() => {
    if (!failure) return;
    if (failure.status === 401) return props.onGone(failure.message);
    if (lockedFor(failure) !== null) return;
    // Said by the passkey's button, which tries again; what's typed as a code stays.
    if (withPasskey)
      return failure.code === "passkey_refused"
        ? setPasskeySaid({ title: failure.message })
        : unchecked(failure.message);
    if (failure.reason === "stopped" || failure.reason === "unreadable") {
      setStopped(failure.reason === "stopped");
      setRecovery(true);
    }
    setCode("");
    const wrong = codeProblem(failure, recovery) ?? (failure.status === 422 ? failure.message : undefined);
    setProblem(wrong);
    // Anything else is said once, above the form, and the code is typed again.
    if (!wrong && stayed()) field.current?.focus();
    // Once for each answer.
  }, [failure]);
  const locked = wait !== null;
  const switchTo = (toRecovery: boolean) => {
    setRecovery(toRecovery);
    setCode("");
    setProblem(undefined);
    take.reset();
    requestAnimationFrame(() => field.current?.focus());
  };
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (take.isPending || locked) return;
    const given = recovery ? sendable(code) : sixDigits(code);
    const missing = given ? undefined : recovery ? t("twoStep.enterRecovery") : t("twoStep.sixDigits");
    setProblem(missing);
    if (missing) return toError();
    // This way instead: an answer to the browser's window isn't sent too, and what it came to is over.
    browser.close();
    setPasskeySaid(null);
    take.mutate({ code: sendable(code) });
  };
  const usePasskey = () => {
    if (asking) return;
    setPasskeySaid(null);
    setProblem(undefined);
    take.reset();
    const asked = async (signal: AbortSignal) => {
      const options = await call(api.POST("/api/v1/auth/two-step/passkey"));
      take.mutate({ passkey: await askPasskey(options, { signal }) });
    };
    browser.run(asked, (error) => {
      if (error instanceof Failure && error.status === 401) props.onGone(error.message);
      else if (error instanceof Failure) unchecked(error.message);
      else
        setPasskeySaid({
          title: canceled(error) ? t("passkeys.noneUsed") : error instanceof Error ? error.message : String(error),
        });
    });
  };
  const passkeyBusy = browser.waiting || (take.isPending && withPasskey);
  const other =
    failure && !withPasskey && failure.status !== 401 && failure.status !== 422 && lockedFor(failure) === null;
  const lede = !codeShown
    ? t("twoStep.passkeyLede")
    : stopped
      ? t("twoStep.stoppedLede")
      : recovery
        ? t("twoStep.recoveryLede")
        : t("twoStep.lede");
  const passkeyPart = hasPasskeys && (
    <>
      {passkeyWorks ? (
        <Button
          kind={passkeyFirst && !codeShown ? "primary" : "secondary"}
          icon="passkey"
          busy={passkeyBusy && t("passkeys.waiting")}
          disabled={take.isPending}
          onClick={() => void usePasskey()}
          className="min-h-12 px-6 text-base max-wide:w-full"
        >
          {passkeyFirst ? t("twoStep.usePasskey") : t("passkeys.useInstead")}
        </Button>
      ) : (
        where?.why && <p className="text-base [text-wrap:pretty] text-ink-soft">{where.why}</p>
      )}
    </>
  );
  const passkeyAlert = (
    <div role="alert" className={passkeySaid ? "mt-6" : undefined}>
      {passkeySaid && (
        <Notice tone={passkeySaid.why ? "problem" : "trouble"} title={passkeySaid.title} live={false}>
          {passkeySaid.why}
        </Notice>
      )}
    </div>
  );
  if (!codeShown)
    return (
      <>
        <Title>{t("twoStep.title")}</Title>
        <Lede>{lede}</Lede>
        {passkeyAlert}
        <div className="mt-6 flex flex-wrap items-center gap-x-5 gap-y-3">
          {passkeyPart}
          <OtherWay
            waits={take.isPending}
            onClick={() => {
              setCodeShown(true);
              switchTo(true);
            }}
          >
            {t("twoStep.useRecovery")}
          </OtherWay>
        </div>
        <BackTo onClick={props.onBack} waits={take.isPending}>
          {t("twoStep.back")}
        </BackTo>
      </>
    );
  return (
    <>
      <Title>{t("twoStep.title")}</Title>
      <Lede>{lede}</Lede>
      <div role="alert" className={locked || other ? "mt-6" : undefined}>
        {wait !== null && <Notice tone="problem" title={lockedWords(wait)} live={false} />}
        {other && <Notice tone="problem" title={failure.message} live={false} />}
      </div>
      <form
        ref={form}
        noValidate
        onSubmit={submit}
        aria-busy={take.isPending || undefined}
        className="mt-6 flex flex-col gap-5"
      >
        <CodeField
          ref={field}
          key={recovery ? "recovery" : "app"}
          label={recovery ? t("twoStep.recoveryLabel") : t("twoStep.appLabel")}
          digits={!recovery}
          // Not one that takes the app's place as its codes stop: focus follows the refusal, if they're still there.
          autoFocus={!failure}
          value={code}
          error={problem}
          locked={locked}
          busy={take.isPending}
          onChange={(value) => {
            setCode(value);
            setProblem(undefined);
          }}
        />
        <div className="mt-2 flex flex-wrap items-center gap-x-5 gap-y-3">
          <Button
            type="submit"
            kind="primary"
            busy={take.isPending && t("twoStep.checking")}
            aria-disabled={locked || undefined}
            className="min-h-12 px-6 text-base max-wide:w-full"
          >
            {t("twoStep.continue")}
          </Button>
          {appWorks && (
            <OtherWay waits={take.isPending} onClick={() => switchTo(!recovery)}>
              {recovery ? t("twoStep.useApp") : t("twoStep.useRecovery")}
            </OtherWay>
          )}
        </div>
      </form>
      {hasPasskeys && (
        <>
          <OrRule className="mt-6" />
          {passkeyAlert}
          <div className="mt-5">{passkeyPart}</div>
        </>
      )}
      <BackTo onClick={props.onBack} waits={take.isPending}>
        {t("twoStep.back")}
      </BackTo>
    </>
  );
}

/** Answered just as they left, it may have signed them in all the same: whoever left is signed out. */
async function signOutLeft() {
  const { response } = await api.GET("/api/v1/me");
  if (response.ok) await api.POST("/api/v1/auth/sign-out");
}

/** Something else to do, beside what's asked: off while it `waits`. */
function OtherWay(props: { waits?: boolean; onClick: () => void; children: ReactNode }) {
  return (
    <BareButton
      className={cx("min-h-11 cursor-pointer text-base font-medium text-primary-strong hover:underline", offLook)}
      disabled={props.waits}
      onClick={props.onClick}
    >
      {props.children}
    </BareButton>
  );
}

/**
 * Signed in with a recovery code: how many are left. After the app
 * stopped, what that means first: someone may know the password, with
 * Change your password (Account → Sign-in) and Not now.
 */
export function RecoveryUsed(props: { left: number; stopped: boolean; onContinue: () => void }) {
  const { t } = useTranslation("signin");
  if (props.stopped)
    return (
      <>
        <span className="mb-5 inline-flex size-12 items-center justify-center rounded-full bg-danger-soft text-danger">
          <Icon name="alert" className="size-6" />
        </span>
        <Title>{t("twoStep.mayKnowTitle")}</Title>
        <Lede>{t("twoStep.mayKnowLede")}</Lede>
        <div className="mt-8 flex flex-wrap items-center gap-x-5 gap-y-3">
          <Link to="/account/sign-in" className={buttonClass("primary", "min-h-12 px-6 text-base max-wide:w-full")}>
            {t("twoStep.changePassword")}
          </Link>
          <NotNow onClick={props.onContinue} />
        </div>
        <p className="mt-6 text-sm [text-wrap:pretty] text-muted">{t("twoStep.mayKnowAside", { count: props.left })}</p>
      </>
    );
  return (
    <>
      <Title>{t("twoStep.usedTitle")}</Title>
      <Lede>{t("twoStep.usedLede", { count: props.left })}</Lede>
      <div className="mt-8">
        <Button kind="primary" autoFocus onClick={props.onContinue} className="min-h-12 px-6 text-base max-wide:w-full">
          {t("twoStep.continue")}
        </Button>
      </div>
    </>
  );
}

/** Going on without doing what's offered. */
export function NotNow({ onClick }: { onClick: () => void }) {
  const { t } = useTranslation("signin");
  return <OtherWay onClick={onClick}>{t("twoStep.notNow")}</OtherWay>;
}
