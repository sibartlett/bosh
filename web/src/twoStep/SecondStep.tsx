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
// passkeys don't work, where to open Bosh.
import { useEffect, useRef, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { api, call, Failure, type Me } from "../api";
import { Lede, Title } from "../signin/Door";
import { useSignIn } from "../signin/session";
import { Button, buttonClass, Icon, Notice, useUntil } from "../ui";
import { CodeField } from "./CodeField";
import { codeProblem, lockedFor, lockedWords, sendable, sixDigits, type Asked } from "./data";
import { usePasskeysWhere } from "../passkeys/data";
import { askPasskey, canceled } from "../passkeys/webauthn";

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
  const [passkeyWaiting, setPasskeyWaiting] = useState(false);
  const [passkeySaid, setPasskeySaid] = useState<string | null>(null);
  const [code, setCode] = useState("");
  const [problem, setProblem] = useState<string | undefined>();
  // Too many wrong codes: how long the server said to wait, and until when.
  const [lock, setLock] = useState<{ wait: number; until: number } | null>(null);
  const field = useRef<HTMLInputElement>(null);
  const taken = useRef<Taken>({ stopped: false });
  const take = useSignIn(
    async (sent: { code: string } | { passkey: Record<string, unknown> }) => {
      const view = await call(api.POST("/api/v1/auth/two-step", { body: sent }));
      const { recovery_codes_left, stopped: gone, return_to, ...me } = view;
      taken.current = { left: recovery_codes_left ?? undefined, stopped: gone, returnTo: return_to };
      return me;
    },
    (me) => props.onSignedIn(me, taken.current),
  );
  const failure = take.error instanceof Failure ? take.error : null;
  useEffect(() => {
    if (!failure) return;
    if (failure.status === 401) return props.onGone(failure.message);
    const wait = lockedFor(failure);
    if (wait !== null) {
      setLock({ wait, until: Date.now() + wait * 1000 });
      setCode("");
      return;
    }
    if (failure.code === "passkey_refused") {
      setPasskeySaid(failure.message);
      return;
    }
    if (failure.reason === "stopped" || failure.reason === "unreadable") {
      setStopped(failure.reason === "stopped");
      setRecovery(true);
    }
    setCode("");
    // Anything else is said once, above the form.
    setProblem(codeProblem(failure, recovery) ?? (failure.status === 422 ? failure.message : undefined));
    requestAnimationFrame(() => field.current?.focus());
    // Once for each answer.
  }, [failure]);
  useUntil(lock?.until ?? null, () => {
    setLock(null);
    take.reset();
  });
  const locked = lock !== null;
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
    if (!recovery && !sixDigits(code)) return setProblem(t("twoStep.sixDigits"));
    if (recovery && !sendable(code)) return setProblem(t("twoStep.enterRecovery"));
    setProblem(undefined);
    take.mutate({ code: sendable(code) });
  };
  const usePasskey = async () => {
    if (take.isPending || passkeyWaiting) return;
    setPasskeySaid(null);
    setProblem(undefined);
    take.reset();
    setPasskeyWaiting(true);
    try {
      const options = await call(api.POST("/api/v1/auth/two-step/passkey"));
      take.mutate({ passkey: await askPasskey(options) });
    } catch (error) {
      if (error instanceof Failure && error.status === 401) props.onGone(error.message);
      else
        setPasskeySaid(
          canceled(error) ? t("passkeys.noneUsed") : error instanceof Error ? error.message : String(error),
        );
    } finally {
      setPasskeyWaiting(false);
    }
  };
  const passkeyBusy = passkeyWaiting || (take.isPending && take.variables !== undefined && "passkey" in take.variables);
  const other = failure && failure.status !== 401 && failure.status !== 422 && lockedFor(failure) === null;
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
      {passkeySaid && <Notice tone="trouble" title={passkeySaid} live={false} />}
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
          <button
            type="button"
            className="min-h-11 cursor-pointer text-base font-medium text-primary-strong hover:underline"
            onClick={() => {
              setCodeShown(true);
              switchTo(true);
            }}
          >
            {t("twoStep.useRecovery")}
          </button>
        </div>
        <BackToSignIn onClick={props.onBack} />
      </>
    );
  return (
    <>
      <Title>{t("twoStep.title")}</Title>
      <Lede>{lede}</Lede>
      <div role="alert" className={locked || other ? "mt-6" : undefined}>
        {lock && <Notice tone="problem" title={lockedWords(lock.wait)} live={false} />}
        {other && <Notice tone="problem" title={failure.message} live={false} />}
      </div>
      <form noValidate onSubmit={submit} aria-busy={take.isPending || undefined} className="mt-6 flex flex-col gap-5">
        <CodeField
          ref={field}
          key={recovery ? "recovery" : "app"}
          label={recovery ? t("twoStep.recoveryLabel") : t("twoStep.appLabel")}
          digits={!recovery}
          autoFocus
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
            <button
              type="button"
              className="min-h-11 cursor-pointer text-base font-medium text-primary-strong hover:underline"
              onClick={() => switchTo(!recovery)}
            >
              {recovery ? t("twoStep.useApp") : t("twoStep.useRecovery")}
            </button>
          )}
        </div>
      </form>
      {hasPasskeys && (
        <>
          <p className="mt-6 flex items-center gap-3 text-sm text-muted before:h-px before:flex-1 before:bg-line after:h-px after:flex-1 after:bg-line">
            {t("or")}
          </p>
          {passkeyAlert}
          <div className="mt-5">{passkeyPart}</div>
        </>
      )}
      <BackToSignIn onClick={props.onBack} />
    </>
  );
}

/** Back to the password, under a panel of the second step. */
function BackToSignIn({ onClick }: { onClick: () => void }) {
  const { t } = useTranslation("signin");
  return (
    <button
      type="button"
      onClick={onClick}
      className="mt-8 inline-flex cursor-pointer items-center gap-1.5 text-base font-medium text-primary-strong hover:underline"
    >
      <Icon name="left" className="size-5" />
      {t("twoStep.back")}
    </button>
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
  return (
    <button
      type="button"
      className="min-h-11 cursor-pointer text-base font-medium text-primary-strong hover:underline"
      onClick={onClick}
    >
      {t("twoStep.notNow")}
    </button>
  );
}
