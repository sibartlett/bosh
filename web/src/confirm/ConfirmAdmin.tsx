// Confirm it's you (specs/accounts.md#confirming-for-administration,
// DESIGN.md#confirming-before-what-cant-be-undone): when the server
// answers an administration request with `confirmation_required`, the
// password again, then the request goes again. Every request refused
// while it's open waits on the one answer. The mockup's password prompt
// (mockups/web/admin.js), in a dialog over the page, on every page:
// Settings, setup, and a library's Scan or Home's Add library.
import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useLayoutEffect, useRef, useState, useSyncExternalStore, type FormEvent } from "react";
import { Trans, useTranslation } from "react-i18next";
import { useLocation } from "react-router";
import { api, call, Failure, tryAgainIn, type Me } from "../api";
import { meQuery } from "../signin/session";
import { Button, Dialog, Field, Notice } from "../ui";
import { isAsking, pageShown, promptMounted, settleConfirmation, subscribe } from "./confirmation";

/** The prompt, open while a request waits on the password. */
export function ConfirmAdmin() {
  const { t } = useTranslation("confirm");
  const open = useSyncExternalStore(subscribe, isAsking);
  // Where the person is: a read the page makes asks only on an administration page.
  const { pathname } = useLocation();
  useLayoutEffect(() => pageShown(pathname), [pathname]);
  const client = useQueryClient();
  /** Who's signed in, as the page knows it when the prompt opens; not asked for here. */
  const account = () => client.getQueryData<Me>(meQuery.queryKey)?.account;
  const [password, setPassword] = useState("");
  /** What's wrong with the password: none given, or not the account's. */
  const [fieldError, setFieldError] = useState<"empty" | "wrong" | null>(null);
  /** Each error said again in the alert, though the words are the same. */
  const [errors, setErrors] = useState(0);
  /** What went wrong that isn't the password: too many tries, or no server. */
  const [problem, setProblem] = useState<string | null>(null);
  const [lockedUntil, setLockedUntil] = useState<number | null>(null);
  const [checking, setChecking] = useState(false);
  /** That it was confirmed, said where the page hears it once the prompt has gone. */
  const [said, setSaid] = useState("");
  const field = useRef<HTMLDivElement>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  /** Each opening and closing: an answer to an earlier check is shown only where it still belongs. */
  const round = useRef(0);
  const locked = useRef(false);
  /** Too many tries are an account's: whose they were. */
  const lockedFor = useRef<string | undefined>(undefined);
  const noticeId = useId();
  useEffect(promptMounted, []);
  useEffect(() => {
    locked.current = lockedUntil !== null;
  }, [lockedUntil]);

  const focusPassword = () => field.current?.querySelector("input")?.focus();

  // Each time it opens, it starts afresh, with focus in the password;
  // while too many tries still wait, it says so, with focus on its heading.
  useEffect(() => {
    round.current += 1;
    if (!open) return;
    setPassword("");
    setFieldError(null);
    setChecking(false);
    if (locked.current && lockedFor.current === account()?.id) return heading.current?.focus();
    setLockedUntil(null);
    setProblem(null);
    focusPassword();
  }, [open]);

  useEffect(() => {
    if (lockedUntil === null) return;
    // The wait over, what said to wait goes too.
    const wait = setTimeout(
      () => {
        setLockedUntil(null);
        setProblem(null);
      },
      Math.max(0, lockedUntil - Date.now()),
    );
    return () => clearTimeout(wait);
  }, [lockedUntil]);

  const fail = (error: "empty" | "wrong") => {
    setProblem(null);
    setFieldError(error);
    setErrors((n) => n + 1);
    focusPassword();
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (checking || lockedUntil !== null) return;
    if (!password) return fail("empty");
    setChecking(true);
    setProblem(null);
    const mine = round.current;
    try {
      await call(api.POST("/api/v1/auth/confirm", { body: { password } }));
      if (round.current === mine) {
        setChecking(false);
        setPassword("");
      }
      settleConfirmation(true);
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
      if (failure?.status === 401) {
        // The session is over: the page says so, from who's signed in.
        setPassword("");
        settleConfirmation(false);
        void client.invalidateQueries({ queryKey: meQuery.queryKey });
      } else if (failure?.status === 429) {
        setPassword("");
        setFieldError(null);
        const wait = failure.retryAfter;
        setProblem(wait ? t("tooMany", { wait: tryAgainIn(wait) }) : t("tooManyNow"));
        if (wait) {
          setLockedUntil(Date.now() + wait * 1000);
          lockedFor.current = account()?.id;
        }
        if (isAsking()) heading.current?.focus();
      } else if (!current) {
        return;
      } else if (failure?.status === 422) {
        // The password is cleared, and focus stays with it.
        setPassword("");
        fail("wrong");
      } else {
        // No server, or it failed: the password is kept for trying again.
        setFieldError(null);
        setProblem(error instanceof Error ? error.message : String(error));
        focusPassword();
      }
    }
  };

  // Always possible, even while the server checks: the browser may have
  // closed the dialog already (a second Escape).
  const cancel = () => {
    setChecking(false);
    setPassword("");
    settleConfirmation(false);
  };

  const name = account()?.name;
  const fieldWords = fieldError === "empty" ? t("enterPassword") : fieldError === "wrong" ? t("wrong") : undefined;

  return (
    <>
      <Dialog
        open={open}
        onClose={cancel}
        title={t("title")}
        description={t("lede")}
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
          {problem ? (
            <Notice tone="problem" title={problem} live={false} />
          ) : (
            fieldWords && (
              <span key={errors} className="sr-only">
                {fieldWords}
              </span>
            )
          )}
        </div>
        <form
          onSubmit={(event) => void submit(event)}
          noValidate
          aria-busy={checking || undefined}
          className="flex flex-col gap-6"
        >
          <div ref={field}>
            <Field
              label={t("password")}
              name="password"
              type="password"
              autoComplete="current-password"
              value={password}
              readOnly={checking || lockedUntil !== null}
              error={fieldWords}
              describedBy={problem ? noticeId : undefined}
              onChange={(event) => {
                setPassword(event.target.value);
                if (fieldError === "empty") setFieldError(null);
              }}
            />
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <Button
              type="submit"
              kind="primary"
              busy={checking && t("checking")}
              aria-disabled={lockedUntil !== null || undefined}
            >
              {t("confirm")}
            </Button>
            <Button kind="quiet" onClick={cancel}>
              {t("cancel")}
            </Button>
          </div>
        </form>
      </Dialog>
      {/* Already in the page, so what fills it is heard once the dialog has closed. */}
      <p className="sr-only" role="status">
        {said}
      </p>
    </>
  );
}
