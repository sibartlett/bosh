// What two-step sign-in and how people sign in ask the server
// (specs/accounts.md#two-step-sign-in, #password-sign-in; DESIGN.md#signing-in-safely),
// and what a refused code says.
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState, type RefObject } from "react";
import { api, call, Failure, tryAgainIn, type Me } from "../api";
import { t } from "../i18n";
import type { components } from "../schema";
import { useStayed, useUntil } from "../ui";

export type Asked = components["schemas"]["AskedView"];
export type TwoStep = components["schemas"]["TwoStepInfo"];
export type NewApp = components["schemas"]["NewAppView"];
export type SignInSettings = components["schemas"]["SignInSettingsView"];
export type SecondStepTaken = components["schemas"]["SecondStepView"];
export type AppSet = components["schemas"]["AppSetView"];

/** How this server signs people in (public): whether passwords do, and whether this browser is at home. */
export const signInOptionsQuery = {
  queryKey: ["sign-in-options"],
  queryFn: () => call(api.GET("/api/v1/auth/sign-in-options")),
  retry: false,
};

/** The account's own two-step sign-in, for its main profile. */
export const ownTwoStepQuery = {
  queryKey: ["account", "two-step"],
  queryFn: () => call(api.GET("/api/v1/account/two-step")),
};

/**
 * Whether the app's codes are what a form asks for, else a recovery code:
 * with passkeys only, or the app stopped. Still being read, the app's; not
 * read, a recovery code (which works either way). Read while `enabled`.
 */
export function useAppWorks(enabled: boolean): boolean {
  const { data, isError } = useQuery({ ...ownTwoStepQuery, enabled });
  return data ? !data.stopped && data.app_added != null : !isError;
}

/** What to say at its field of a code not typed whole, before it's sent. */
export function codeMissing(code: string, appWorks: boolean): string | undefined {
  if (sendable(code)) return undefined;
  return appWorks ? t("signin:twoStep.sixDigits") : t("signin:twoStep.enterRecovery");
}

/** How people sign in, server-wide (administrators). */
export const signInSettingsQuery = {
  queryKey: ["sign-in", "settings"],
  queryFn: () => call(api.GET("/api/v1/sign-in/settings")),
};

/** Whether a refusal asks for a code none was sent with. */
function codeNeeded(error: unknown): boolean {
  return error instanceof Failure && error.code === "wrong_code" && error.reason === "needed";
}

/** What can follow the password, where an answer says a second step is due (`two_step`) or needed with it. */
export function askedOf(error: unknown): Asked | null {
  if (!(error instanceof Failure)) return null;
  if (error.code !== "two_step" && !codeNeeded(error)) return null;
  const ways = error.details.ways;
  return {
    ways: Array.isArray(ways) ? ways.filter((w): w is string => typeof w === "string") : [],
    stopped: error.details.stopped === true,
  };
}

/** A code as it's sent: what was typed, without the spaces and dashes the field or a paste put in. */
export function sendable(typed: string): string {
  return typed.replace(/[\s-]/g, "");
}

/** Whether a field that takes only the app's code has its six digits. */
export function sixDigits(typed: string): boolean {
  return /^\d{6}$/.test(sendable(typed));
}

/** `123 456`, as the app shows it: digits only, a space after the third. */
export function spacedCode(typed: string): string {
  const digits = typed.replace(/\D/g, "").slice(0, 6);
  return digits.length > 3 ? `${digits.slice(0, 3)} ${digits.slice(3)}` : digits;
}

/** The app's key as it's typed into an app: groups of four. */
export function groupedKey(secret: string): string {
  return secret.replace(/(.{4})(?=.)/g, "$1 ");
}

/**
 * What a refused answer says about the code given, for its field: a
 * wrong code, one already used, the app stopped; none when it was about
 * something else.
 */
export function codeProblem(error: unknown, recovery = false): string | undefined {
  if (!(error instanceof Failure) || error.code !== "wrong_code") return undefined;
  switch (error.reason) {
    case "needed":
      return t("signin:twoStep.codeNeeded");
    case "wrong":
      return recovery ? t("signin:twoStep.wrongRecovery") : t("signin:twoStep.wrong");
    case "used":
      return t("signin:twoStep.used");
    case "stopped":
      return t("signin:twoStep.stoppedField");
    default:
      return error.message;
  }
}

/**
 * For a form whose code field (`field`, there while `shown`) shows only
 * with two-step on: a code was needed and none was sent, as two-step came
 * on since `me` was read (another tab, another browser). `me` is read
 * again, so the field shows, and focus moves to it once it's there, unless
 * the person moved to something else since it was sent (`isPending`).
 */
export function useCodeNowNeeded(
  field: RefObject<HTMLInputElement | null>,
  shown: boolean,
  isPending: boolean | string,
) {
  const client = useQueryClient();
  // What was asked is asked still, while the field is waited for: they were there as it was sent.
  const asked = useRef<boolean | string>(true);
  useEffect(() => {
    if (isPending) asked.current = isPending;
  }, [isPending]);
  const [waiting, setWaiting] = useState<boolean | string>(false);
  const stayed = useStayed(isPending || waiting);
  useEffect(() => {
    if (!shown || !waiting) return;
    setWaiting(false);
    if (stayed()) field.current?.focus();
  }, [shown, waiting, field]);
  return (error: unknown) => {
    if (!codeNeeded(error)) return;
    if (!shown) setWaiting(asked.current);
    // `me` back without a second step: no field comes, and one that shows later is another form's.
    void client.invalidateQueries({ queryKey: ["me"] }).finally(() => {
      if (!client.getQueryData<Me>(["me"])?.account.two_step) setWaiting(false);
    });
  };
}

/** Whether a refused answer means the password was wrong. */
export function wrongPassword(error: unknown): boolean {
  return error instanceof Failure && error.code === "wrong_password";
}

/** Whether a refusal is of what was given to confirm it's them, said by its field and nowhere else. */
export function aboutProof(error: unknown): boolean {
  return error instanceof Failure && ["wrong_password", "wrong_code", "passkey_refused"].includes(error.code ?? "");
}

/** The key of what changes two-step sign-in: once sent, the dialog or page it's on waits for the answer. */
export const CHANGING = ["change two-step"];

/** Too many wrong codes: how long to wait, in seconds, where the server said. */
export function lockedFor(error: unknown): number | null {
  if (!(error instanceof Failure) || error.status !== 429 || error.reason !== "two_step_locked") return null;
  const said = typeof error.details.retry_after === "number" ? error.details.retry_after : undefined;
  return error.retryAfter ?? said ?? 60;
}

/**
 * How long a refusal locks the code field, in seconds, or `null`. The wait
 * goes on whatever else is tried meanwhile (a passkey, a missing password),
 * and ends by itself: `end` runs then, to clear the refusal, if it's still
 * the last answer. `empty` clears the code that was wrong, so it isn't there
 * to be sent again after.
 */
export function useLockedFor(error: unknown, end: () => void, empty: () => void): number | null {
  const [lock, setLock] = useState<{ wait: number; until: number } | null>(null);
  useEffect(() => {
    const wait = lockedFor(error);
    if (wait === null) return;
    setLock({ wait, until: Date.now() + wait * 1000 });
    empty();
  }, [error]);
  useUntil(lock?.until ?? null, () => {
    setLock(null);
    if (lockedFor(error) !== null) end();
  });
  // From the moment it's refused, so what else a refusal draws never shows first.
  return lockedFor(error) ?? lock?.wait ?? null;
}

/** "Too many wrong codes. Try again in 12 minutes." */
export function lockedWords(seconds: number): string {
  return `${t("signin:twoStep.locked")} ${tryAgainIn(seconds)}`;
}

/**
 * Where a provider's sign-in was going, once its second step is taken:
 * a path on this server only, never another site.
 */
export function returnPath(to: string | null | undefined): string | null {
  // "/" is nowhere in particular: the landing page, as without a second step.
  if (!to || to === "/" || !to.startsWith("/") || to.startsWith("//") || to.startsWith("/\\")) return null;
  return to;
}

/** Where this browser keeps that recovery codes due to `account` were asked for, and not answered. */
const codesLostKey = (account: string) => `bosh-codes-lost:${account}`;
/** The accounts it couldn't be kept for: known until the page is loaded again. */
const codesLostHere = new Set<string>();

/** The recovery codes due to `account` were asked for with no answer: they may be made, and are shown nowhere else. */
export function noteCodesLost(account: string) {
  try {
    localStorage.setItem(codesLostKey(account), "1");
  } catch {
    codesLostHere.add(account);
  }
}

/** `account` has been shown recovery codes, or told they were lost. */
export function forgetCodesLost(account: string) {
  codesLostHere.delete(account);
  try {
    localStorage.removeItem(codesLostKey(account));
  } catch {
    // None was kept.
  }
}

/** Whether recovery codes due to `me` may have been made here and never shown, in any tab, and it hasn't been said. */
export function codesMayBeLost({ account, profile }: Me): boolean {
  if (!profile.main || !account.two_step) return false;
  if (codesLostHere.has(account.id)) return true;
  try {
    return localStorage.getItem(codesLostKey(account.id)) !== null;
  } catch {
    return false;
  }
}

/** Whether the recovery codes made as passkeys met Require come before anything else: they're due, or may be lost. */
export const codesFirst = (me: Me) => (me.account.recovery_codes_due && me.profile.main) || codesMayBeLost(me);
