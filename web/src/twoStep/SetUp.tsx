// Setting two-step sign-in up on the way in (DESIGN.md#signing-in-safely,
// "Required, at the next sign-in" and "The firm offer"; mockups/web/signin.html
// `#two-step/setup`): the QR code and key, the app's first code and
// Continue, then the recovery codes. Required, the aside is Sign out, and
// the server refuses everything else until it's done (`two_step_setup_needed`);
// offered to an administrator once Bosh is on the internet, it's Not now.
// Required, where passkeys work, Use a passkey instead names one and adds
// it. An account whose passkeys met Require is shown its recovery codes
// once, at its next sign-in; made and not shown, it's told to make new ones.
import { useIsMutating, useMutation, useQueryClient } from "@tanstack/react-query";
import { startTransition, Suspense, useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { useNavigate } from "react-router";
import { api, call, Failure, mayBeDone, type Me } from "../api";
import { Door, Lede, Panel, Title } from "../signin/Door";
import { SWITCHED } from "../askedAs";
import { goIn, meQuery, signedOut } from "../signin/session";
import { useSignOut } from "../signin/signOut";
import {
  asError,
  BareButton,
  Button,
  LoadBoundary,
  cx,
  DialogFoot,
  Field,
  Icon,
  Notice,
  offLook,
  Problem,
  Skeleton,
  useErrorFocus,
  WindowTitle,
} from "../ui";
import { AppKey } from "./AppKey";
import { CodeField } from "./CodeField";
import {
  aboutProof,
  CHANGING,
  codeProblem,
  codesFirst,
  codesMayBeLost,
  forgetCodesLost,
  lockedFor,
  useLockedFor,
  lockedWords,
  noteCodesLost,
  sixDigits,
  sendable,
  wrongPassword,
  type AppSet,
  type NewApp,
} from "./data";
import { RecoveryCodes } from "./RecoveryCodes";
import { usePasskeysWhere } from "../passkeys/data";
import { withWords } from "../i18n";
import { onDemand } from "../onDemand";
import { NotNow, OtherWay } from "./SecondStep";

/** Adding a passkey on the way in, with Account's words for naming it: loaded once chosen. */
const SetUpPasskey = onDemand(
  () => withWords(import("../passkeys/SetUpPasskey"), ["signin", "account"]),
  (m) => m.default,
);

/**
 * A new secret for the app, asked for once as the screen (or dialog)
 * opens, while `asking`; `again` asks for another, the one shown having
 * gone. Kept out of the query cache: everything there is read again at
 * times (the event stream's reset, a page shown again, a language
 * change), and each ask makes a new secret, so the code just scanned
 * would stop working.
 */
export function useNewApp(asking = true) {
  const ask = useMutation({
    mutationFn: () => call(api.POST("/api/v1/account/two-step/app", { body: {} })),
  });
  const asked = useRef(false);
  const { mutate } = ask;
  useEffect(() => {
    if (!asking || asked.current) return;
    asked.current = true;
    mutate();
  }, [asking, mutate]);
  return { app: ask.data, error: ask.error, again: () => mutate() };
}

/** Going in, once the codes are kept. */
interface Going {
  isPending: boolean;
  error: Error | null;
}

/** The recovery codes, to keep, and why they aren't in yet. */
function KeepCodes({ codes, onKept, going }: { codes: string[]; onKept: () => void; going?: Going }) {
  const { t } = useTranslation("signin");
  return (
    <>
      <RecoveryCodes
        className="mt-8"
        codes={codes}
        done={
          <Button kind="primary" busy={going?.isPending && t("twoStep.codes.kept")} onClick={onKept}>
            {t("twoStep.codes.kept")}
          </Button>
        }
      />
      {going?.error && <Problem className="mt-6" error={going.error} />}
    </>
  );
}

/** Recovery codes were made, and the answer with them lost: where to make new ones, and Continue, which goes in. */
function CodesLost(props: { title: string; onKept: () => void; going?: Going; children?: ReactNode }) {
  const { t } = useTranslation("signin");
  return (
    <>
      <Title>{props.title}</Title>
      <Lede>{t("twoStep.codesLostLede")}</Lede>
      <div className="mt-8">
        <Button
          kind="primary"
          autoFocus
          busy={props.going?.isPending && t("twoStep.continue")}
          onClick={props.onKept}
          className="min-h-12 px-6 text-base max-wide:w-full"
        >
          {t("twoStep.continue")}
        </Button>
      </div>
      {props.going?.error && <Problem className="mt-6" error={props.going.error} />}
      {props.children}
    </>
  );
}

/**
 * The app's QR code, key and first code, then the codes: `kept` once
 * they're kept. `aside` is what's under it (Sign out, or Not now). It and
 * the other ways wait while a code or passkey is with the server: gone,
 * the recovery codes its answer brings would never be shown.
 */
export function SetUpApp(props: {
  offered?: boolean;
  aside: (waits: boolean) => ReactNode;
  /** Signing out: nothing more is sent, whose recovery codes nobody would see. */
  leaving?: boolean;
  /** When that was last asked for, if it was. */
  leftAt?: number;
  /** The recovery codes are shown: they stay until they're kept. */
  onCodes?: () => void;
  onKept: () => void;
  /** Going in once they're kept, where that waits for the server. */
  going?: Going;
}) {
  const { t } = useTranslation("signin");
  const where = usePasskeysWhere();
  // Required, a passkey sets it up as well as an app, where passkeys work.
  const [passkey, setPasskey] = useState(false);
  const app = useNewApp(!passkey);
  const [codes, setCodes] = useState<string[] | "lost" | null>(null);
  const waits = useIsMutating({ mutationKey: CHANGING }) > 0;
  const passkeyOffered = !props.offered && !!where?.usable;
  // A passkey added, though the answer with its codes was lost.
  if (codes === "lost")
    return (
      <CodesLost title={t("twoStep.codesLostTitle")} onKept={props.onKept} going={props.going}>
        <p className="mt-6 text-sm [text-wrap:pretty] text-muted">{t("twoStep.jellyfinSignedOut")}</p>
      </CodesLost>
    );
  if (codes)
    return (
      <>
        <Title>{t("twoStep.keepTitle")}</Title>
        <Lede>{t("twoStep.codes.lede")}</Lede>
        <KeepCodes codes={codes} onKept={props.onKept} going={props.going} />
        {!props.offered && (
          <p className="mt-6 text-sm [text-wrap:pretty] text-muted">{t("twoStep.jellyfinSignedOut")}</p>
        )}
      </>
    );
  const shown = (recovery: string[] | "lost") => {
    props.onCodes?.();
    setCodes(recovery);
  };
  if (passkey)
    return (
      <>
        <Title>{t("twoStep.setUpTitle")}</Title>
        <Lede>{t("twoStep.passkeySetUpLede")}</Lede>
        {/* Its own, so an app can still be used where it doesn't come. */}
        <div className="mt-8">
          <LoadBoundary what={t("twoStep.passkeyStep")}>
            <Suspense fallback={<Skeleton className="h-44 w-full" />}>
              <SetUpPasskey leaving={props.leaving} leftAt={props.leftAt} onSet={(codes) => shown(codes ?? "lost")} />
            </Suspense>
          </LoadBoundary>
        </div>
        <div className="mt-6">
          <OtherWay waits={waits} onClick={() => setPasskey(false)}>
            {t("twoStep.useAppInstead")}
          </OtherWay>
        </div>
        <div className="mt-8 text-base">{props.aside(waits)}</div>
      </>
    );
  return (
    <>
      <Title>{t("twoStep.setUpTitle")}</Title>
      <Lede>{props.offered ? t("twoStep.setUpOffered") : t("twoStep.setUpRequired")}</Lede>
      {app.error ? (
        <Problem className="mt-8" error={asError(app.error)} retry={app.again} />
      ) : !app.app ? (
        // Busy, so a TV's remote waits for the code field rather than starting below it.
        <div aria-busy="true">
          <Skeleton className="mt-8 h-44 w-full" />
        </div>
      ) : (
        <AppForm
          className="mt-8"
          app={app.app}
          leaving={props.leaving}
          codeHint={t("twoStep.thenCodes")}
          submit={t("twoStep.continue")}
          onSet={(answer) => shown(answer.recovery_codes ?? [])}
          onStartAgain={app.again}
        />
      )}
      {passkeyOffered && (
        <Button kind="secondary" icon="passkey" className="mt-6" disabled={waits} onClick={() => setPasskey(true)}>
          {t("twoStep.usePasskeyInstead")}
        </Button>
      )}
      <div className="mt-8 text-base">{props.aside(waits)}</div>
    </>
  );
}

/**
 * The app's key and its first code (with the password where it's
 * needed), sent to finish setting it up: on the way in, a large Continue;
 * in a dialog, Cancel and the action at its end.
 */
export function AppForm(props: {
  app: NewApp;
  submit: string;
  codeHint?: string;
  /** In a dialog: Cancel beside the action. */
  cancel?: string;
  className?: string;
  /** Its person is signing out: it's not sent. */
  leaving?: boolean;
  onSet: (answer: AppSet) => void;
  /** The secret has gone (started again elsewhere, or too long): a new one, or proving it again first. */
  onStartAgain: () => void;
}) {
  const { t } = useTranslation("signin");
  const [code, setCode] = useState("");
  const [password, setPassword] = useState("");
  const [problems, setProblems] = useState<{ code?: string; password?: string }>({});
  const finish = useMutation({
    mutationKey: CHANGING,
    mutationFn: (body: { code: string; password?: string }) => call(api.PUT("/api/v1/account/two-step/app", { body })),
    onSuccess: props.onSet,
    onError: (error) => {
      if (wrongPassword(error)) return setProblems({ password: (error as Failure).message });
      const wrong = codeProblem(error);
      if (wrong) {
        setCode("");
        setProblems({ code: wrong });
      }
    },
  });
  const failure = finish.error instanceof Failure ? finish.error : null;
  const gone = failure?.reason === "setup_gone";
  // Gone, it stays so whatever's typed, with Start again.
  const [form, toError] = useErrorFocus({ ...finish, reset: gone ? undefined : finish.reset });
  const wait = useLockedFor(failure, finish.reset, () => setCode(""));
  const said = gone ? failure.message : wait !== null ? lockedWords(wait) : null;
  const other =
    finish.error &&
    !gone &&
    lockedFor(failure) === null &&
    !problems.code &&
    !problems.password &&
    !aboutProof(finish.error)
      ? finish.error
      : null;
  const needed = props.app.password_needed;
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (finish.isPending || props.leaving) return;
    const now = {
      password: needed && !password ? t("enterPassword") : undefined,
      // Emptied and read-only for the wait, the code isn't what's missing.
      code: wait !== null || sixDigits(code) ? undefined : t("twoStep.sixDigits"),
    };
    setProblems(now);
    if (now.password || now.code) return toError();
    if (wait !== null) return;
    finish.mutate({ code: sendable(code), ...(needed ? { password } : {}) });
  };
  const button = (
    <Button
      type="submit"
      kind="primary"
      busy={finish.isPending && t("twoStep.checking")}
      aria-disabled={wait !== null || props.leaving || undefined}
      className={props.cancel ? undefined : "min-h-12 px-6 text-base max-wide:w-full"}
    >
      {props.submit}
    </Button>
  );
  return (
    <form
      ref={form}
      noValidate
      onSubmit={submit}
      aria-busy={finish.isPending || undefined}
      className={cx("flex flex-col gap-6", props.className)}
    >
      <AppKey app={props.app} keyLabel={t("twoStep.keyInstead")} />
      {needed && (
        <Field
          label={t("password")}
          type="password"
          name="password"
          autoComplete="current-password"
          value={password}
          readOnly={finish.isPending}
          error={problems.password}
          onChange={(event) => {
            setPassword(event.target.value);
            setProblems((was) => ({ ...was, password: undefined }));
          }}
        />
      )}
      <CodeField
        label={t("twoStep.appShows")}
        hint={props.codeHint}
        // On the way in, a TV's remote starts here, not at the aside below the fold.
        pageStart={!props.cancel}
        digits
        value={code}
        error={problems.code}
        locked={wait !== null}
        busy={finish.isPending}
        onChange={(value) => {
          setCode(value);
          setProblems((was) => ({ ...was, code: undefined }));
        }}
      />
      <div role="alert" className="empty:hidden">
        {said && (
          <Notice tone="problem" title={said} live={false}>
            {gone && (
              <Button
                kind="secondary"
                className="mt-2"
                onClick={() => {
                  finish.reset();
                  setCode("");
                  props.onStartAgain();
                }}
              >
                {t("twoStep.startAgain")}
              </Button>
            )}
          </Notice>
        )}
      </div>
      {other && <Problem error={asError(other)} />}
      {props.cancel ? (
        <DialogFoot cancel={props.cancel} waits={finish.isPending}>
          {button}
        </DialogFoot>
      ) : (
        <div>{button}</div>
      )}
    </form>
  );
}

/**
 * Required, at the next sign-in: before anything else, as the server
 * refuses the rest until it's done. Kept, in to the pages as anyone
 * signing in goes.
 */
export function TwoStepSetUpPage({ me, onCodes }: { me: Me; onCodes: (shown: boolean) => void }) {
  // Two-step is on already, with passkeys Require met: only the codes, once.
  // Its codes asked for, it stays so until they're in, though `me`, read again, says they're not due.
  const [stays, setStays] = useState(false);
  const due = stays || (codesFirst(me) && !me.account.two_step_setup_needed);
  const { t } = useTranslation("signin");
  const client = useQueryClient();
  const navigate = useNavigate();
  const signOut = useSignOut();
  const going = useMutation({
    mutationFn: () => goIn(client),
    onSuccess: (to) => {
      // Together, or the page they were going to first shows for a moment.
      startTransition(() => {
        void navigate(to, { replace: true });
        setStays(false);
        onCodes(false);
      });
    },
  });
  const onKept = () => !going.isPending && going.mutate();
  return (
    <Door art screen="two-step-setup">
      <WindowTitle title={t("twoStep.setUpTitle")} />
      <Panel width="wider">
        {/* For password managers: whose code this is. */}
        <input type="text" name="username" autoComplete="username" value={me.account.name} readOnly hidden />
        {due ? (
          <DueCodes
            me={me}
            onStay={(asked) => {
              setStays(asked);
              onCodes(asked);
            }}
            onKept={onKept}
            going={going}
          />
        ) : (
          <SetUpApp
            onCodes={() => onCodes(true)}
            onKept={onKept}
            going={going}
            leaving={signOut.isPending}
            leftAt={signOut.submittedAt}
            aside={(waits) => (
              <>
                <BareButton
                  className={cx(
                    "inline-flex min-h-11 cursor-pointer items-center gap-1.5 font-medium text-primary-strong hover:underline",
                    offLook,
                  )}
                  disabled={waits}
                  onClick={() => signOut.mutate()}
                >
                  <Icon name="left" className="size-5" />
                  {t("twoStep.signOut")}
                </BareButton>
                {signOut.error && <Problem className="mt-3" error={signOut.error} />}
              </>
            )}
          />
        )}
      </Panel>
    </Door>
  );
}

/**
 * The firm offer at sign-in (an administrator without a second step, once
 * Bosh is on the internet): it asks, never forces. Set it up, or Not now,
 * which goes on in.
 */
export function Offer(props: { onSetUp: () => void; onNotNow: () => void }) {
  const { t } = useTranslation("signin");
  return (
    <>
      <span className="mb-5 inline-flex size-12 items-center justify-center rounded-full bg-tint text-primary-strong">
        <Icon name="shield" className="size-6" />
      </span>
      <Title>{t("twoStep.offerTitle")}</Title>
      <Lede>{t("twoStep.offerLede")}</Lede>
      <div className="mt-8 flex flex-wrap items-center gap-x-5 gap-y-3">
        <Button kind="primary" autoFocus onClick={props.onSetUp} className="min-h-12 px-6 text-base max-wide:w-full">
          {t("twoStep.setItUp")}
        </Button>
        <NotNow onClick={props.onNotNow} />
      </div>
      <p className="mt-6 text-sm [text-wrap:pretty] text-muted">{t("twoStep.offerAside")}</p>
    </>
  );
}

/**
 * Recovery codes waiting since passkeys met Require: made now, shown once.
 * `onStay`: whether the page stays though they're not due any more, as once
 * they're asked for they may have been made, and are shown nowhere else.
 * With no answer that's kept in this browser, so the page loaded again, or
 * another tab, says so.
 */
function DueCodes(props: { me: Me; onStay: (stays: boolean) => void; onKept: () => void; going: Going }) {
  const { t } = useTranslation("signin");
  const client = useQueryClient();
  // Whose they are, though another tab signs in as someone else as they're on their way.
  const [account] = useState(props.me.account.id);
  const [lost, setLost] = useState(false);
  const here = useRef(false);
  useEffect(() => {
    here.current = true;
    return () => void (here.current = false);
  }, []);
  const make = useMutation({
    onMutate: () => props.onStay(true),
    // Noted here, as nothing below hears of an answer that comes once the page has gone or has another profile.
    mutationFn: async () => {
      try {
        const made = await call(api.POST("/api/v1/account/two-step/recovery-codes/due"));
        if (!here.current) noteCodesLost(account);
        return made;
      } catch (error) {
        if (mayBeDone(error) || (error instanceof Failure && error.code === SWITCHED)) noteCodesLost(account);
        throw error;
      }
    },
    onError: (error) => {
      if (mayBeDone(error)) return;
      if (notDue(error)) {
        if (codesMayBeLost(props.me)) return setLost(true);
        // Shown meanwhile in another tab, or before they were asked for here: nothing to show, so on in.
        return props.onKept();
      }
      // The pages hear by their own read that they're signed out.
      if (signedOut(error)) void client.invalidateQueries({ queryKey: meQuery.queryKey });
      props.onStay(false);
    },
  });
  const { data, isPending } = make;
  // Closed or loaded again before they're answered: made, as far as is known. Not said sooner, as another tab would
  // take the ones about to show here for lost.
  useEffect(() => {
    if (!isPending) return;
    const left = () => noteCodesLost(account);
    window.addEventListener("pagehide", left);
    return () => window.removeEventListener("pagehide", left);
  }, [isPending, account]);
  // Another profile or account meanwhile, in another tab: they aren't its to see. Any shown already stay until they're kept.
  const theirs = props.me.profile.main && props.me.account.id === account;
  useEffect(() => {
    if (!theirs && !data) props.onStay(false);
  }, [theirs, data]);
  const asked = useRef(false);
  const { mutate } = make;
  useEffect(() => {
    if (asked.current) return;
    asked.current = true;
    mutate();
  }, [mutate]);
  if (lost)
    return (
      <CodesLost
        title={t("twoStep.codesLostDueTitle")}
        onKept={() => {
          forgetCodesLost(account);
          props.onKept();
        }}
        going={props.going}
      />
    );
  return (
    <>
      <Title>{t("twoStep.dueTitle")}</Title>
      <Lede>{t("twoStep.dueLede")}</Lede>
      {make.error && !notDue(make.error) ? (
        <Problem className="mt-8" error={asError(make.error)} retry={() => mutate()} />
      ) : make.data ? (
        <KeepCodes codes={make.data.recovery_codes} onKept={props.onKept} going={props.going} />
      ) : props.going.error ? (
        <Problem className="mt-6" error={props.going.error} retry={props.onKept} />
      ) : (
        <Skeleton className="mt-8 h-44 w-full" />
      )}
    </>
  );
}

/** Whether recovery codes asked for aren't due: they've been made. */
const notDue = (error: unknown) => error instanceof Failure && error.reason === "recovery_codes_not_due";
