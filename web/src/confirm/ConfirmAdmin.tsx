// Confirm it's you (specs/accounts.md#confirming-for-administration,
// DESIGN.md#confirming-before-what-cant-be-undone): when the server
// answers an administration request with `confirmation_required`, the
// password again, then the request goes again. Every request refused
// while it's open waits on the one answer. The mockup's password prompt
// (mockups/web/admin.js), in a dialog over the page, on every page:
// Settings, setup, and a library's Scan or Home's Add library. With single
// sign-on, signing in again through the provider confirms too: under the
// password, or alone for an account with none (or an administrator by the
// provider's group). That trip leaves the page; what was refused is done
// again once back (DESIGN.md#single-sign-on). An account with passkeys
// confirms with one of them, under the `or` rule, where passkeys work; a
// passkey takes no password.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  useSyncExternalStore,
  type FormEvent,
  type Ref,
} from "react";
import { Trans, useTranslation } from "react-i18next";
import { useLocation } from "react-router";
import { api, call, Failure, tryAgainIn } from "../api";
import { meQuery } from "../signin/session";
import { confirmAnswer } from "../sso/answers";
import { goThrough, oidcWay, ownSignInQuery, useArrival, useShownAgain, waysQuery, type Way } from "../sso/data";
import { OrRule } from "../sso/parts";
import { Button, Dialog, DialogFoot, Field, Notice, useStayed, useUntil } from "../ui";
import { CodeField } from "../twoStep/CodeField";
import { codeProblem, ownTwoStepQuery, sendable, useCodeNowNeeded } from "../twoStep/data";
import { provePasskey, usePasskeysWhere } from "../passkeys/data";
import { canceled } from "../passkeys/webauthn";
import { usePasskeyWindow } from "../passkeys/window";
import {
  askingNow,
  confirmAdministration,
  isAsking,
  pageShown,
  promptMounted,
  settleConfirmation,
  subscribe,
} from "./confirmation";

/** Codes only confirming comes back with, whoever's trip it was. */
const CONFIRMING = ["confirmed", "not_this_account", "not_fresh"];

/** The prompt, open while a request waits on the password. */
export function ConfirmAdmin() {
  const { t } = useTranslation(["confirm", "signin"]);
  const asking = useSyncExternalStore(subscribe, askingNow);
  const open = asking !== null;
  const client = useQueryClient();
  // Where the person is: a read the page makes asks only on an administration page.
  const { pathname } = useLocation();
  /** Who's signed in, as the page knows it; not asked for here. */
  const account = useQuery({ ...meQuery, enabled: false }).data?.account;
  useLayoutEffect(() => pageShown(pathname, account?.id), [pathname, account?.id]);
  const [password, setPassword] = useState("");
  /** With two-step on, the second step too: the app's code, or a recovery code. */
  const second = account?.two_step ?? false;
  // With passkeys, the account may have no authenticator app: then the field takes a recovery code.
  const ownTwoStep = useQuery({ ...ownTwoStepQuery, enabled: open && second && (account?.passkeys ?? false) });
  const recoveryOnly = ownTwoStep.data !== undefined && (ownTwoStep.data.app_added == null || ownTwoStep.data.stopped);
  // Read only while asking, for an account with passkeys.
  const passkeys = usePasskeysWhere(open && (account?.passkeys ?? false));
  const [passkeyWaiting, setPasskeyWaiting] = useState(false);
  const browser = usePasskeyWindow();
  const [code, setCode] = useState("");
  const [codeError, setCodeError] = useState<string | undefined>();
  const codeField = useRef<HTMLInputElement>(null);
  /** What's wrong with the password: none given, or not the account's. */
  const [fieldError, setFieldError] = useState<"empty" | "wrong" | null>(null);
  /** Each error said again in the alert, though the words are the same. */
  const [errors, setErrors] = useState(0);
  /** What went wrong that isn't the password: no passkey used, or no server. */
  const [problem, setProblem] = useState<string | null>(null);
  /** Too many tries: until when, and what says so, which stays while a passkey is tried. */
  const [lock, setLock] = useState<{ until: number; words: string } | null>(null);
  const [checking, setChecking] = useState(false);
  // Focus goes to what's wrong, unless they moved on while they waited.
  const stayed = useStayed(checking || passkeyWaiting);
  const codeNowNeeded = useCodeNowNeeded(codeField, second, checking || passkeyWaiting);
  /** That it was confirmed, said where the page hears it once the prompt has gone. */
  const [said, setSaid] = useState("");
  const field = useRef<HTMLDivElement>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  const again = useRef<HTMLButtonElement>(null);
  /** Each opening and closing: an answer to an earlier check is shown only where it still belongs. */
  const round = useRef(0);
  const locked = useRef(false);
  /** Too many tries are an account's: whose they were. */
  const lockedFor = useRef<string | undefined>(undefined);
  const noticeId = useId();
  useEffect(promptMounted, []);
  // Single sign-on: the provider, and whether this account is linked to it and has a password.
  const arrival = useArrival(
    (a) => a.purpose === "confirm" || a.purpose === "confirm_only" || (!a.purpose && CONFIRMING.includes(a.code)),
  );
  const ways = useQuery({ ...waysQuery, enabled: open || arrival !== null });
  const way = oidcWay(ways.data);
  // Only where there's a provider to confirm through.
  const own = useQuery({ ...ownSignInQuery, enabled: (open || arrival !== null) && way !== undefined, retry: false });
  const link = own.data?.links.find((l) => l.provider === way?.provider);
  /** Confirmed only through the provider: refused the password (an administrator by its group). */
  const [throughProvider, setThroughProvider] = useState(arrival?.purpose === "confirm_only");
  /** What the provider answered when it didn't confirm, until the prompt is cancelled. */
  const [dismissed, setDismissed] = useState(false);
  const answered = arrival && !dismissed ? confirmAnswer(arrival, way?.name, link?.name ?? account?.name) : null;
  // The account's links not read (another profile than the main one may not; or no server): the provider is offered, and its start says if it isn't linked.
  const viaProvider = way && (link || own.isError) ? way : undefined;
  const onlyProvider = viaProvider !== undefined && (own.data?.password === false || throughProvider);
  /** What was refused for want of it, and didn't wait, is read again. */
  const confirmed = () => {
    settleConfirmation(true);
    void client.invalidateQueries({
      predicate: ({ state }) => state.error instanceof Failure && state.error.code === "confirmation_required",
    });
  };
  // Back from the provider: confirmed, said once the page is heard; or not, said in the prompt, opened again.
  useEffect(() => {
    if (!arrival) return;
    if (arrival.code === "confirmed") {
      confirmed();
      requestAnimationFrame(() => requestAnimationFrame(() => setSaid(t("confirmed"))));
      return;
    }
    void confirmAdministration();
  }, [arrival]);
  useEffect(() => {
    locked.current = lock !== null;
  }, [lock]);

  const focusPassword = () => field.current?.querySelector("input")?.focus();

  // The only way, the provider has the focus the password would: Cancel is before it.
  useEffect(() => {
    if (open && onlyProvider) again.current?.focus();
  }, [open, onlyProvider]);
  // Closed (confirmed or not), what the provider answered last and how it confirmed go with it.
  const wasOpen = useRef(false);
  useEffect(() => {
    if (wasOpen.current && !open) {
      setDismissed(true);
      setThroughProvider(false);
    }
    wasOpen.current = open;
  }, [open]);
  // Another account signed in, in this tab: nothing of the last one's.
  const lastAccount = useRef(account?.id);
  useEffect(() => {
    if (lastAccount.current && lastAccount.current !== account?.id) {
      setDismissed(true);
      setThroughProvider(false);
    }
    lastAccount.current = account?.id;
  }, [account?.id]);
  // Each time it opens, it starts afresh, with focus in the password;
  // while too many tries still wait, it says so, with focus on its heading.
  // Closed, it keeps nothing typed, and the browser's passkey window goes too.
  useEffect(() => {
    round.current += 1;
    browser.close();
    setPasskeyWaiting(false);
    setPassword("");
    setCode("");
    if (!asking) return;
    setCodeError(undefined);
    setFieldError(null);
    setProblem(null);
    setChecking(false);
    if (locked.current && lockedFor.current === account?.id) return heading.current?.focus();
    setLock(null);
    focusPassword();
  }, [asking]);
  // The wait over, what said to wait goes too.
  useUntil(lock?.until ?? null, () => setLock(null));

  const fail = (error: "empty" | "wrong", focus = true) => {
    setProblem(null);
    setFieldError(error);
    setErrors((n) => n + 1);
    if (focus) focusPassword();
  };

  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (checking || lock) return;
    if (!password) return fail("empty");
    if (second && !sendable(code)) {
      setCodeError(t("enterCode"));
      codeField.current?.focus();
      return;
    }
    // This way instead: an answer to the browser's window isn't sent too.
    browser.close();
    setPasskeyWaiting(false);
    void send({ password, ...(second ? { code: sendable(code) } : {}) });
  };

  /** One of the account's passkeys, which confirms by itself. */
  const usePasskey = async () => {
    if (checking || passkeyWaiting) return;
    setProblem(null);
    setFieldError(null);
    setPasskeyWaiting(true);
    const signal = browser.open();
    try {
      const passkey = await provePasskey(signal);
      void send({ passkey });
    } catch (error) {
      // Closed meanwhile: nothing to say to whoever's asked next.
      if (signal.aborted) return;
      setProblem(canceled(error) ? t("noPasskey") : error instanceof Error ? error.message : String(error));
    } finally {
      if (!signal.aborted) setPasskeyWaiting(false);
    }
  };

  const send = async (body: { password?: string; code?: string; passkey?: Record<string, unknown> }) => {
    setChecking(true);
    setProblem(null);
    const mine = round.current;
    try {
      await call(api.POST("/api/v1/auth/confirm", { body }));
      if (round.current === mine) {
        setChecking(false);
        setPassword("");
        setCode("");
      }
      confirmed();
      // Once the dialog has closed and the page outside it is heard again;
      // cleared first, so the same words twice are said twice.
      setSaid("");
      requestAnimationFrame(() => requestAnimationFrame(() => setSaid(t("confirmed"))));
    } catch (error) {
      const failure = error instanceof Failure ? error : null;
      // Closed (or opened afresh) while the server checked, only what
      // outlasts the prompt it was asked in counts: the session's end, or
      // the wait for too many tries.
      const current = round.current === mine;
      if (current) setChecking(false);
      const still = stayed();
      if (failure?.status === 401) {
        // The session is over: the page says so, from who's signed in.
        setPassword("");
        settleConfirmation(false);
        void client.invalidateQueries({ queryKey: meQuery.queryKey });
      } else if (failure?.status === 429) {
        setPassword("");
        setCode("");
        setFieldError(null);
        const wait = failure.retryAfter;
        if (wait) {
          setLock({ until: Date.now() + wait * 1000, words: t("tooMany", { wait: tryAgainIn(wait) }) });
          lockedFor.current = account?.id;
        } else setProblem(t("tooManyNow"));
        if (isAsking() && (!current || still)) heading.current?.focus();
      } else if (!current) {
        return;
      } else if (failure?.reason === "confirm_through_provider" || failure?.code === "password_sign_in_off") {
        setPassword("");
        setFieldError(null);
        setThroughProvider(true);
      } else if (failure?.code === "passkey_refused") {
        setFieldError(null);
        setProblem(failure.message);
      } else if (failure?.code === "wrong_code") {
        codeNowNeeded(failure);
        // The code alone was wrong: the password stays, and focus goes to the code.
        setCode("");
        setFieldError(null);
        setCodeError(codeProblem(failure, recoveryOnly));
        setErrors((n) => n + 1);
        if (still) codeField.current?.focus();
      } else if (failure?.status === 422) {
        // The password is cleared, and focus stays with it.
        setPassword("");
        fail("wrong", still);
      } else {
        // No server, or it failed: the password is kept for trying again.
        setFieldError(null);
        setProblem(error instanceof Error ? error.message : String(error));
        // A passkey is tried again from its own button.
        if (still && !body.passkey) focusPassword();
      }
    }
  };

  // Always possible, even while the server checks: the browser may have
  // closed the dialog already (a second Escape).
  const cancel = () => {
    setChecking(false);
    setPassword("");
    setDismissed(true);
    settleConfirmation(false);
  };

  const name = account?.name;
  const fieldWords = fieldError === "empty" ? t("enterPassword") : fieldError === "wrong" ? t("wrong") : undefined;

  return (
    <>
      <Dialog
        open={open}
        onClose={cancel}
        title={t("title")}
        description={
          onlyProvider
            ? t("sso.ledeProvider", { provider: viaProvider.name })
            : viaProvider || account?.passkeys
              ? t("sso.lede")
              : t("lede")
        }
        icon="lock"
        headingRef={heading}
        narrow
      >
        {name && (
          <p className="text-sm text-muted">
            <Trans
              t={t}
              i18nKey="as"
              values={{ name }}
              components={{ strong: <strong className="font-medium text-ink" /> }}
            />
          </p>
        )}
        {/* Always in the dialog, so what fills it is heard: what's wrong
            with the password is said here too, as focus stays in it. */}
        <div role="alert" id={noticeId}>
          {lock && <Notice tone="problem" title={lock.words} live={false} />}
          {problem ? (
            <Notice tone="problem" title={problem} live={false} className={lock ? "mt-3" : undefined} />
          ) : (
            (fieldWords || codeError) && (
              <span key={errors} className="sr-only">
                {fieldWords ?? codeError}
              </span>
            )
          )}
        </div>
        {onlyProvider ? (
          <>
            {answered && (
              <Notice tone={answered.tone} title={answered.title} alert>
                {answered.more}
              </Notice>
            )}
            <ThroughProvider way={viaProvider} only={again} />
          </>
        ) : (
          <>
            <form onSubmit={submit} noValidate aria-busy={checking || undefined} className="flex flex-col gap-6">
              <div ref={field}>
                <Field
                  label={t("password")}
                  name="password"
                  type="password"
                  autoComplete="current-password"
                  value={password}
                  readOnly={checking || lock !== null}
                  error={fieldWords}
                  describedBy={lock || problem ? noticeId : undefined}
                  onChange={(event) => {
                    setPassword(event.target.value);
                    if (fieldError === "empty") setFieldError(null);
                  }}
                />
              </div>
              {second && (
                <CodeField
                  ref={codeField}
                  label={recoveryOnly ? t("signin:twoStep.recoveryLabel") : t("signin:twoStep.appLabel")}
                  hint={recoveryOnly ? undefined : t("recoveryWorks")}
                  value={code}
                  error={codeError}
                  locked={lock !== null}
                  busy={checking}
                  onChange={(value) => {
                    setCode(value);
                    setCodeError(undefined);
                  }}
                />
              )}
              <DialogFoot cancel={t("cancel")}>
                <Button
                  type="submit"
                  kind="primary"
                  busy={checking && t("checking")}
                  aria-disabled={lock !== null || undefined}
                >
                  {t("confirm")}
                </Button>
              </DialogFoot>
            </form>
            {(viaProvider || account?.passkeys) && <OrRule />}
            {viaProvider && (
              <>
                {answered && (
                  <Notice tone={answered.tone} title={answered.title} alert>
                    {answered.more}
                  </Notice>
                )}
                <ThroughProvider way={viaProvider} />
              </>
            )}
            {account?.passkeys &&
              (passkeys?.usable ? (
                <div>
                  <Button
                    kind="secondary"
                    icon="passkey"
                    busy={passkeyWaiting && t("signin:passkeys.waiting")}
                    onClick={() => void usePasskey()}
                  >
                    {t("passkey")}
                  </Button>
                </div>
              ) : (
                passkeys?.why && <p className="text-sm [text-wrap:pretty] text-muted">{passkeys.why}</p>
              ))}
          </>
        )}
      </Dialog>
      {/* Already in the page, so what fills it is heard once the dialog has closed. */}
      <p className="sr-only" role="status">
        {said}
      </p>
    </>
  );
}

/** Sign in again with the provider: primary when it's the `only` way (its button's ref), else under the password. */
function ThroughProvider({ way, only }: { way: Way; only?: Ref<HTMLButtonElement> }) {
  const { t } = useTranslation("confirm");
  // Back to the page that asked, where the person does it again.
  const { pathname, search } = useLocation();
  const go = useMutation({
    mutationFn: () => goThrough(way.provider, only ? "confirm_only" : "confirm", { returnTo: pathname + search }),
  });
  useShownAgain(go.reset);
  const failure = go.error instanceof Failure ? go.error : null;
  // Away from the saved address, or turned down before leaving: said here.
  const elsewhere = !way.here || failure?.reason === "sso_wrong_address";
  const problem = go.error
    ? failure?.status === 422
      ? `${t("sso.down", { provider: way.name })} ${only ? t("sso.tryAgain") : t("sso.downWithPassword")}`
      : go.error.message
    : null;
  const again = !elsewhere && (
    <Button
      kind={only ? "primary" : "secondary"}
      icon="enter"
      ref={only}
      busy={(go.isPending || go.isSuccess) && t("sso.opening", { provider: way.name })}
      onClick={() => go.mutate()}
    >
      {t("sso.again", { provider: way.name })}
    </Button>
  );
  return (
    <div className="flex flex-col gap-3">
      {problem && !elsewhere && <Notice tone="problem" title={problem} alert />}
      {elsewhere && (
        <p className="text-sm text-muted">
          <Trans
            t={t}
            i18nKey="sso.openAt"
            values={{ provider: way.name, address: way.address }}
            components={{ address: <span className="font-mono [overflow-wrap:anywhere]" /> }}
          />
        </p>
      )}
      {only ? <DialogFoot cancel={t("cancel")}>{again}</DialogFoot> : again && <div>{again}</div>}
    </div>
  );
}
