// Confirm it's you (specs/accounts.md#confirming-for-administration,
// DESIGN.md#confirming-before-what-cant-be-undone): when the server
// answers an administration request with `confirmation_required`, the
// password again, then the request goes again. Every request refused
// while it's open waits on the one answer. The mockup's password prompt
// (mockups/web/admin.js), in a dialog over the page.
import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useRef, useState, useSyncExternalStore, type FormEvent } from "react";
import { Trans, useTranslation } from "react-i18next";
import { api, call, Failure, tryAgainIn, type Me } from "../api";
import { meQuery } from "../signin/session";
import { Button, Dialog, Field, Notice } from "../ui";
import { isAsking, promptMounted, settleConfirmation, subscribe } from "./confirmation";

/** The prompt, open while a request waits on the password; `say` reads out that it's confirmed. */
export function ConfirmAdmin({ say }: { say: (words: string) => void }) {
  const asking = useSyncExternalStore(subscribe, isAsking);
  useEffect(promptMounted, []);
  return <Prompt open={asking} say={say} />;
}

function Prompt({ open, say }: { open: boolean; say: (words: string) => void }) {
  const { t } = useTranslation("confirm");
  const client = useQueryClient();
  const [password, setPassword] = useState("");
  const [missing, setMissing] = useState(false);
  const [wrong, setWrong] = useState(false);
  /** What went wrong that isn't the password: too many tries, or no server. */
  const [problem, setProblem] = useState<string | null>(null);
  const [lockedUntil, setLockedUntil] = useState<number | null>(null);
  const [checking, setChecking] = useState(false);
  const field = useRef<HTMLDivElement>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  const noticeId = useId();
  const me = client.getQueryData<Me>(meQuery.queryKey);

  const focusPassword = () => field.current?.querySelector("input")?.focus();

  // Each time it opens, it starts afresh, with focus in the password.
  useEffect(() => {
    if (!open) return;
    setPassword("");
    setMissing(false);
    setWrong(false);
    setProblem(null);
    setChecking(false);
    focusPassword();
  }, [open]);

  useEffect(() => {
    if (lockedUntil === null) return;
    // The wait over, what said to wait goes too.
    const wait = setTimeout(() => {
      setLockedUntil(null);
      setProblem(null);
    }, Math.max(0, lockedUntil - Date.now()));
    return () => clearTimeout(wait);
  }, [lockedUntil]);

  const locked = lockedUntil !== null;

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (checking || locked) return;
    if (!password) {
      setMissing(true);
      return focusPassword();
    }
    setChecking(true);
    setProblem(null);
    try {
      await call(api.POST("/api/v1/auth/confirm", { body: { password } }));
      setChecking(false);
      settleConfirmation(true);
      say(t("confirmed"));
    } catch (error) {
      setChecking(false);
      const failure = error instanceof Failure ? error : null;
      if (failure?.status === 422) {
        // The password is cleared, and focus stays with it.
        setPassword("");
        setWrong(true);
        // After the field's readonly is lifted.
        requestAnimationFrame(focusPassword);
      } else if (failure?.status === 429) {
        setWrong(false);
        setPassword("");
        const wait = failure.retryAfter;
        setProblem(wait ? t("tooMany", { wait: tryAgainIn(wait) }) : t("tooManyNow"));
        if (wait) setLockedUntil(Date.now() + wait * 1000);
        heading.current?.focus();
      } else if (failure?.status === 401) {
        // The session is over: the page says so, from who's signed in.
        settleConfirmation(false);
        void client.invalidateQueries({ queryKey: meQuery.queryKey });
      } else {
        // No server, or it failed: the password is kept for trying again.
        setProblem(error instanceof Error ? error.message : String(error));
        requestAnimationFrame(focusPassword);
      }
    }
  };

  const cancel = () => {
    if (checking) return;
    settleConfirmation(false);
  };

  return (
    <Dialog open={open} onClose={cancel} title={t("title")} icon="lock" headingRef={heading} className="w-[min(26rem,calc(100vw-32px))] bg-sunken">
      <p className="text-base text-ink-soft [text-wrap:pretty]">{t("lede")}</p>
      {me && (
        <p className="text-sm text-muted">
          <Trans t={t} i18nKey="as" values={{ name: me.account.name }} components={{ strong: <strong className="font-medium text-ink" /> }} />
        </p>
      )}
      {/* Always in the dialog, so what fills it is heard. */}
      <div role="alert" id={noticeId}>
        {problem && <Notice tone="problem" title={problem} live={false} />}
      </div>
      <form onSubmit={(event) => void submit(event)} noValidate aria-busy={checking || undefined} className="flex flex-col gap-6">
        <div ref={field}>
          <Field
            label={t("password")}
            name="password"
            type="password"
            autoComplete="current-password"
            value={password}
            readOnly={checking || locked}
            error={missing ? t("enterPassword") : wrong ? t("wrong") : undefined}
            onChange={(event) => {
              setPassword(event.target.value);
              setMissing(false);
            }}
          />
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <Button type="submit" kind="primary" busy={checking && t("checking")} aria-disabled={locked || undefined}>
            {t("confirm")}
          </Button>
          <Button kind="quiet" onClick={cancel}>
            {t("cancel")}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}
