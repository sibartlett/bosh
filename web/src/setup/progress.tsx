// Setup's steps and how far along it is (specs/web.md#first-run-setup):
// the first two needed, the rest skippable and found later in Settings.
// "How to start" joins them in phase 1c, when there's a Plex server to
// bring over; until then it's left out.
//
// How far setup got is kept in this browser, for the owner's account: the
// server keeps no record of it yet. Leaving and coming back resumes where
// it was; "Finish setup later" leaves it alone for the rest of the visit.
import { useCallback, useState, type ReactNode } from "react";
import { Navigate, useLocation } from "react-router";
import type { Me } from "../api";
import { i18n, t } from "../i18n";
import { isAdmin } from "../shell";

export type StepId = "code" | "account" | "server" | "libraries" | "playback";
/** The steps that can be visited in any order once the account exists. */
export type LaterStep = Exclude<StepId, "code" | "account">;

/** The steps in order; their words are `setup:steps.<id>`. */
export const steps: { id: StepId }[] = [{ id: "code" }, { id: "account" }, { id: "server" }, { id: "libraries" }, { id: "playback" }];

/** A step's name, as a heading: "Your server". */
export function stepName(id: StepId): string {
  return t(`setup:steps.${id}.name`);
}

/** A step's name in the rail beside the steps, shorter where it can be: "Server". */
export function stepRail(id: StepId): string {
  const key = `setup:steps.${id}.rail` as const;
  return i18n.exists(key) ? t(key as `setup:steps.${"account" | "server"}.rail`) : stepName(id);
}

/** A step's name within a sentence: "your server". */
export function stepInSentence(id: StepId): string {
  return t(`setup:steps.${id}.inSentence`);
}

/** Where a later step waits in Settings: "Settings → Server". */
export function stepLater(id: LaterStep): string {
  return t(`setup:steps.${id}.later`);
}

export const laterSteps: LaterStep[] = ["server", "libraries", "playback"];

export function isLaterStep(id: string | undefined): id is LaterStep {
  return laterSteps.includes(id as LaterStep);
}

export function stepIndex(id: StepId): number {
  return steps.findIndex((step) => step.id === id);
}

export function stepOf(id: StepId) {
  return steps[stepIndex(id)]!;
}

export type Progress = {
  /** The step last open, where coming back resumes. */
  at: LaterStep;
  done: LaterStep[];
  skipped: LaterStep[];
  /** The step just skipped, said on the one after it. */
  lastSkipped?: LaterStep;
  finished?: boolean;
};

const key = (account: string) => `bosh-setup:${account}`;
const laterKey = "bosh-setup-later";

function laterSteps_(value: unknown): LaterStep[] {
  return Array.isArray(value) ? value.filter(isLaterStep) : [];
}

/** What this page knows, where the browser refuses to keep it: setup goes on, and can't resume. */
const memory = new Map<string, Progress>();
/** The accounts whose last write the browser refused: what this page knows wins. */
const unwritten = new Set<string>();

/** What this browser kept of setup for `account`, if anything. */
export function readProgress(account: string): Progress | null {
  // Storage, which another tab may have written since; but where this page
  // couldn't write over it, it holds an older record than this page knows.
  if (unwritten.has(account)) return memory.get(account) ?? null;
  let stored: string | null;
  try {
    stored = localStorage.getItem(key(account));
  } catch {
    return memory.get(account) ?? null;
  }
  return (stored === null ? null : parseProgress(stored)) ?? memory.get(account) ?? null;
}

function parseProgress(stored: string): Progress | null {
  try {
    const kept = JSON.parse(stored) as Partial<Progress> | null;
    if (!kept || typeof kept !== "object" || !isLaterStep(kept.at)) return null;
    return {
      at: kept.at,
      done: laterSteps_(kept.done),
      skipped: laterSteps_(kept.skipped),
      lastSkipped: isLaterStep(kept.lastSkipped) ? kept.lastSkipped : undefined,
      finished: kept.finished === true,
    };
  } catch {
    return null;
  }
}

export function writeProgress(account: string, progress: Progress) {
  memory.set(account, progress);
  try {
    localStorage.setItem(key(account), JSON.stringify(progress));
    unwritten.delete(account);
  } catch {
    unwritten.add(account);
    // Storage refused: setup still goes on, from what this page knows.
  }
}

/** The accounts whose setup this page started: not come back to. */
const started = new Set<string>();

/** Setup's later steps begin, as the owner's account is made. */
export function startSetup(account: string) {
  started.add(account);
  writeProgress(account, fresh);
}

/** Whether this page started `account`'s setup (so it's carrying on, not coming back). */
export function startedHere(account: string): boolean {
  return started.has(account);
}

/** Forgets what this page knew of setup, as a newly loaded page would: for tests. */
export function forgetProgress() {
  memory.clear();
  unwritten.clear();
  started.clear();
  laterInMemory = false;
}

/** Setup's steps after the account, from the start. */
export const fresh: Progress = { at: "server", done: [], skipped: [] };

/** "Finish setup later", where the browser refuses to keep it: for this page. */
let laterInMemory = false;

/** Whether "Finish setup later" was chosen in this visit (this tab, until it's closed). */
export function finishingLater(): boolean {
  if (laterInMemory) return true;
  try {
    return sessionStorage.getItem(laterKey) === "1";
  } catch {
    return false;
  }
}

export function finishLater(later: boolean) {
  laterInMemory = later;
  try {
    if (later) sessionStorage.setItem(laterKey, "1");
    else sessionStorage.removeItem(laterKey);
  } catch {
    // Storage refused: setup may come back on the next page.
  }
}

/** This browser's progress for `account`, kept as it changes. */
export function useProgress(account: string): [Progress | null, (change: (was: Progress) => Progress) => void] {
  const [progress, setProgress] = useState(() => readProgress(account));
  const change = useCallback(
    (update: (was: Progress) => Progress) => {
      const next = update(readProgress(account) ?? fresh);
      writeProgress(account, next);
      setProgress(next);
    },
    [account],
  );
  return [progress, change];
}

/**
 * The pages behind sign-in, or setup where the owner left it: coming back
 * to Bosh with setup unfinished resumes it, unless "Finish setup later"
 * was chosen in this visit.
 */
export function ResumeSetup({ me, children }: { me: Me; children: ReactNode }) {
  const { pathname } = useLocation();
  const progress = readProgress(me.account.id);
  const resume = isAdmin(me) && progress !== null && !progress.finished && !finishingLater() && !pathname.startsWith("/setup");
  if (resume) return <Navigate to="/setup" replace />;
  return children;
}
