// The sign-in page's second step (DESIGN.md#signing-in-safely,
// mockups/web/signin.html `#two-step`): after the right password (or a
// provider or Tailscale without a second step of its own), a code from
// the authenticator app, with Use a recovery code beside Continue. A wrong
// code is drawn on the field; five wrong in 15 minutes lock the codes for
// a while, the field emptied and read-only; after 100 wrong in a row only
// a recovery code works. Back to sign in under each. Then, after a
// recovery code, how many are left, or, after the app stopped, that
// someone may know the password.
import { useEffect, useRef, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { api, call, Failure, type Me } from "../api";
import { Lede, Title } from "../signin/Door";
import { useSignIn } from "../signin/session";
import { Button, Icon, Notice, useUntil } from "../ui";
import { CodeField } from "./CodeField";
import { codeProblem, lockedFor, lockedWords, sendable, sixDigits, type Asked } from "./data";

/** What a second step taken leaves to say: recovery codes left after one, the app stopped, where to go on. */
export type Taken = { left?: number; stopped: boolean; returnTo?: string | null };

/** A `SecondStepView`, without what isn't who's signed in. */
type View = Me & { recovery_codes_left?: number | null; stopped: boolean; return_to?: string | null };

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
  const [recovery, setRecovery] = useState(!appWorks);
  const [code, setCode] = useState("");
  const [problem, setProblem] = useState<string | undefined>();
  const [lockedUntil, setLockedUntil] = useState<number | null>(null);
  const field = useRef<HTMLInputElement>(null);
  const taken = useRef<Taken>({ stopped: false });
  const take = useSignIn(
    async (sent: string) => {
      const view = (await call(api.POST("/api/v1/auth/two-step", { body: { code: sent } }))) as View;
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
      setLockedUntil(Date.now() + wait * 1000);
      setCode("");
      return;
    }
    if (failure.reason === "stopped" || failure.reason === "unreadable") {
      setStopped(failure.reason === "stopped");
      setRecovery(true);
    }
    setCode("");
    setProblem(codeProblem(failure, recovery) ?? failure.message);
    requestAnimationFrame(() => field.current?.focus());
    // Once for each answer.
  }, [failure]);
  useUntil(lockedUntil, () => {
    setLockedUntil(null);
    take.reset();
  });
  const locked = lockedUntil !== null;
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
    take.mutate(sendable(code));
  };
  const other = failure && failure.status !== 401 && failure.status !== 422 && lockedUntil === null;
  const lede = stopped ? t("twoStep.stoppedLede") : recovery ? t("twoStep.recoveryLede") : t("twoStep.lede");
  return (
    <>
      <Title>{t("twoStep.title")}</Title>
      <Lede>{lede}</Lede>
      <div role="alert" className={locked || other ? "mt-6" : undefined}>
        {locked && <Notice tone="problem" title={lockedWords(lockedFor(failure) ?? 60)} live={false} />}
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
      <BackToSignIn onClick={props.onBack} />
    </>
  );
}

/** Back to the password, under a panel of the second step. */
export function BackToSignIn({ onClick }: { onClick: () => void }) {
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
          <Link
            to="/account/sign-in"
            className="inline-flex min-h-12 items-center justify-center rounded-full bg-primary px-6 text-base font-semibold text-on-night no-underline hover:bg-primary-hover max-wide:w-full"
          >
            {t("twoStep.changePassword")}
          </Link>
          <button
            type="button"
            className="min-h-11 cursor-pointer text-base font-medium text-primary-strong hover:underline"
            onClick={props.onContinue}
          >
            {t("twoStep.notNow")}
          </button>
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
