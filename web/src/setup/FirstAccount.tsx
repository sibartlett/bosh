// Setup's first two steps (specs/web.md#first-run-setup;
// mockups/web/signin.html, screens.setup and accountScreen): the setup
// code from the server's log, then the owner's account.
//
// The code is checked on its own before the account is asked for, without
// using it up. It's sent again with the account; if it's gone wrong since
// (the server restarted), setup goes back to the code.
import { useEffect, useId, useRef, useState, type FormEvent } from "react";
import { useOpened } from "../ui/useOpened";
import { Trans, useTranslation } from "react-i18next";
import { Link, Navigate, useSearchParams } from "react-router";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { api, call, Failure, tryAgainIn, type Me } from "../api";
import { t } from "../i18n";
import { useSay } from "../settings/common";
import { Door, Lede, Panel, Title } from "../signin/Door";
import { setupQuery, useSignIn } from "../signin/session";
import { Button, cx, Field, Icon, Notice, useUntil, WindowTitle } from "../ui";
import { startSetup } from "./progress";
import { Steps } from "./Steps";

/** The server's log, from its data folder: the same in every language. */
const LOG_FILE = "logs/bosh.log";

/** What setup codes are written with: no 0, O, 1 or I to misread. */
const codeLetters = /^[ABCDEFGHJKLMNPQRSTUVWXYZ23456789]{12}$/;

/**
 * The code as the log prints it (XXXX-XXXX-XXXX), whatever was typed or
 * pasted: a pasted log line or link carries it so, and the last one is
 * taken.
 */
export function formatCode(typed: string): string {
  const up = typed.toUpperCase();
  const found = up.match(/[A-Z0-9]{4}-[A-Z0-9]{4}-[A-Z0-9]{4}/g);
  const raw = (found ? found.at(-1)! : up).replace(/[^A-Z0-9]/g, "").slice(0, 12);
  return raw.match(/.{1,4}/g)?.join("-") ?? "";
}

/** Why a code can't be sent, before sending it. */
export function codeProblem(code: string): string | undefined {
  const raw = code.replace(/-/g, "");
  if (raw.length !== 12) return t("setup:account.codeLength");
  if (!codeLetters.test(raw)) return t("setup:account.notACode");
  return undefined;
}

/** What a refused code says: wrong, beside the field; locked, above it. */
export type Refused = { wrong: true } | { locked: string; until: number | null } | { problem: string };

export function refusal(error: unknown): Refused | null {
  if (!(error instanceof Failure)) return error instanceof Error ? { problem: error.message } : null;
  if (error.status === 403) return { wrong: true };
  if (error.status === 429)
    return error.retryAfter
      ? {
          locked: t("setup:account.tooMany", { wait: tryAgainIn(error.retryAfter) }),
          until: Date.now() + error.retryAfter * 1000,
        }
      : { locked: error.message, until: null };
  return { problem: error.message };
}

/** Asks the server whether the code is right, using nothing up. */
async function checkCode(code: string): Promise<void> {
  await call(api.POST("/api/v1/auth/setup/code", { body: { code } }));
}

export function FirstAccount() {
  const client = useQueryClient();
  const { t } = useTranslation("setup");
  const say = useSay();
  // The link in the server's log carries the code (`/setup?code=…`); it's
  // taken out of the address bar, so it isn't left on screen or copied on.
  const [search, setSearch] = useSearchParams();
  const [linked] = useState(() => formatCode(search.get("code") ?? "") || null);
  const [code, setCode] = useState(linked ?? "");
  const [stage, setStage] = useState<"code" | "account">("code");
  const [checking, setChecking] = useState(linked !== null);
  const [refused, setRefused] = useState<Refused | null>(null);
  const [done, setDone] = useState(false);
  useEffect(() => {
    if (!search.has("code")) return;
    const rest = new URLSearchParams(search);
    rest.delete("code");
    setSearch(rest, { replace: true });
  }, [search, setSearch]);

  const check = async (sent: string) => {
    setChecking(true);
    setRefused(null);
    say(t("account.checking"));
    try {
      await checkCode(sent);
      setStage("account");
    } catch (error) {
      if (error instanceof Failure && error.status === 409) setDone(true);
      else setRefused(refusal(error));
    } finally {
      setChecking(false);
    }
  };
  // The link's code is checked as the page opens: right, straight to the
  // account; old, the code step with it filled in.
  const checked = useRef(false);
  useEffect(() => {
    if (linked === null || checked.current) return;
    checked.current = true;
    void check(linked);
    // Once, for the code the page opened with.
  }, [linked]);

  // Someone else finished setting up first: sign in instead.
  useEffect(() => {
    if (done) client.setQueryData(setupQuery.queryKey, { needed: false });
  }, [client, done]);
  if (done) return <Navigate to="/sign-in" replace />;

  return (
    <Door side={<Steps at={stage} progress={null} />} appearance steps screen={stage}>
      <WindowTitle title={stage === "code" ? t("account.codePageTitle") : t("account.accountPageTitle")} />
      {stage === "code" ? (
        <CodeStep
          code={code}
          setCode={(typed) => {
            setCode(typed);
            // A new code clears what was said of the last, but a wait the
            // server set: a lock with none (restart for a new code) ends
            // with the new code.
            if (refused && !("locked" in refused && refused.until !== null)) setRefused(null);
          }}
          checking={checking}
          refused={refused}
          onSubmit={() => void check(code)}
          onUnlocked={() => setRefused(null)}
        />
      ) : (
        <AccountStep
          code={code}
          onCodeRefused={(error) => {
            setStage("code");
            setRefused(refusal(error));
          }}
          onAlreadySetUp={() => setDone(true)}
          // No navigating from here: told setup is no longer needed, the setup
          // page goes on to the first step itself. Sent to /setup/server first,
          // it could get there before hearing so, and be sent back to /setup.
          // It hears after this returns (useSignIn sets the queries, whose
          // observers are told on a later tick), so the step it opens reads
          // the progress started here.
          onMade={(me) => startSetup(me.account.id)}
        />
      )}
    </Door>
  );
}

/** The command that shows the log in Docker: shown and copied as it is, in every language. */
const dockerLogs = "docker logs bosh";

/** Where the code is, one way of running Bosh at a time; their names are `setup:account.ways`. */
const ways = ["docker", "service", "hand"] as const;
type Way = (typeof ways)[number];
const wayKey = "bosh-where";

/** How the owner said Bosh runs, as setup's code step kept it; until they say, Docker where the server runs in it. */
function keptWay(docker: boolean): Way {
  const guess = docker ? "docker" : "service";
  try {
    const kept = localStorage.getItem(wayKey);
    return ways.some((w) => w === kept) ? (kept as Way) : guess;
  } catch {
    return guess;
  }
}

function CodeStep(props: {
  code: string;
  setCode: (code: string) => void;
  checking: boolean;
  refused: Refused | null;
  onSubmit: () => void;
  onUnlocked: () => void;
}) {
  const { t } = useTranslation("setup");
  const [problem, setProblem] = useState<string | undefined>(undefined);
  const field = useRef<HTMLDivElement>(null);
  const noticeId = useId();
  const refused = props.refused;
  const locked = refused !== null && "locked" in refused;
  const until = locked ? refused.until : null;
  const wrong = refused !== null && "wrong" in refused;
  useUntil(until, props.onUnlocked);
  useEffect(() => {
    if (wrong) field.current?.querySelector("input")?.focus();
  }, [wrong, refused]);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (props.checking || locked) return;
    const now = codeProblem(props.code);
    setProblem(now);
    if (now) return field.current?.querySelector("input")?.focus();
    props.onSubmit();
  };
  return (
    <Panel width="wide">
      <Title>{t("account.codeTitle")}</Title>
      <Lede>{t("account.codeLede")}</Lede>
      <div role="alert" id={noticeId} className={refused && !wrong ? "mt-6" : undefined}>
        {refused && "locked" in refused && <Notice tone="problem" title={refused.locked} live={false} />}
        {refused && "problem" in refused && <Notice tone="problem" title={refused.problem} live={false} />}
      </div>
      <form onSubmit={submit} noValidate aria-busy={props.checking || undefined}>
        <div ref={field} className="mt-6">
          <Field
            label={t("account.codeLabel")}
            name="code"
            className="setup-code"
            placeholder={t("account.codePlaceholder")}
            autoComplete="off"
            autoCapitalize="characters"
            autoCorrect="off"
            spellCheck={false}
            value={props.code}
            readOnly={props.checking}
            error={problem ?? (wrong ? t("account.wrongCode") : undefined)}
            hint={t("account.codeHint")}
            onChange={(event) => {
              props.setCode(formatCode(event.target.value));
              setProblem(undefined);
            }}
          />
        </div>
        <div className="mt-8 flex flex-wrap items-center gap-4">
          <Button
            type="submit"
            kind="primary"
            busy={props.checking && t("account.checking")}
            aria-disabled={locked || undefined}
            className="min-h-12 px-6 text-base max-wide:w-full"
          >
            {t("account.continue")}
          </Button>
        </div>
      </form>
      <WhereToFind wrong={wrong} />
      <p className="mt-8 border-t border-line pt-4 text-sm text-ink-soft">
        {t("restore.instead")}{" "}
        <Link
          to="/setup/restore"
          className="font-semibold text-ink pointer-coarse:inline-flex pointer-coarse:min-h-[44px] pointer-coarse:items-center"
        >
          {t("restore.insteadLink")}
        </Link>
      </p>
    </Panel>
  );
}

/** Where to find the code: one way of running at a time, the line to look for, and that a restart makes a new one. */
function WhereToFind({ wrong }: { wrong: boolean }) {
  const { t } = useTranslation("setup");
  const say = useSay();
  const docker = useQuery(setupQuery).data?.docker === true;
  const [way, setWay] = useState<Way>(() => keptWay(docker));
  const opened = useOpened(wrong);
  const [copied, setCopied] = useState(false);
  // Only where the browser lets a page copy (a secure address).
  const clipboard = globalThis.navigator?.clipboard;

  const name = useId();
  useEffect(() => {
    if (!copied) return;
    const back = setTimeout(() => setCopied(false), 2000);
    return () => clearTimeout(back);
  }, [copied]);
  const choose = (next: Way) => {
    setWay(next);
    try {
      localStorage.setItem(wayKey, next);
    } catch {
      // Storage refused: chosen for this page only.
    }
  };
  return (
    <details {...opened} className="mt-6 mb-7 rounded-lg bg-sunken p-5 max-wide:p-4">
      <summary className="cursor-pointer font-sans text-md font-semibold tracking-normal pointer-coarse:min-h-[44px] pointer-coarse:py-3">
        {t("account.whereTitle")}
      </summary>
      <fieldset className="mt-3.5 min-w-0 border-0 p-0">
        <legend className="mb-2 p-0 text-sm font-medium text-ink-soft">{t("account.howRun")}</legend>
        <div className="inline-grid max-w-full auto-cols-fr grid-flow-col gap-0.5 rounded-md bg-well p-1">
          {ways.map((w) => (
            <label
              key={w}
              className={cx(
                "flex min-h-9 min-w-0 cursor-pointer items-center justify-center rounded-sm px-3.5 py-1.5 text-center text-sm font-medium",
                "has-[:focus-visible]:outline-3 has-[:focus-visible]:outline-offset-1 has-[:focus-visible]:outline-focus",
                way === w
                  ? "border border-line-control bg-raised text-primary-strong shadow-xs"
                  : "text-ink-soft hover:text-ink",
              )}
            >
              <input
                type="radio"
                name={name}
                value={w}
                checked={way === w}
                className="sr-only"
                onChange={() => choose(w)}
              />
              {t(`account.ways.${w}`)}
            </label>
          ))}
        </div>
      </fieldset>
      <p className="mt-3 flex flex-wrap items-center gap-2 text-base">
        {way === "docker" ? (
          <>
            <Trans
              t={t}
              i18nKey="account.runDocker"
              components={{
                command: (
                  <code className="rounded-xs bg-well px-1.5 py-0.5 font-mono text-[.92em] text-ink">{dockerLogs}</code>
                ),
              }}
            />
            {clipboard && (
              <button
                type="button"
                className="inline-flex cursor-pointer items-center gap-1 rounded-full border border-line-control bg-raised px-2 py-1 text-xs font-medium text-ink-soft hover:bg-well hover:text-ink"
                onClick={() => {
                  clipboard.writeText(dockerLogs).then(
                    () => {
                      setCopied(true);
                      say(t("account.copied"));
                    },
                    () => say(t("account.copyRefused")),
                  );
                }}
              >
                <Icon name="copy" className="size-3.5" />
                <span>{copied ? t("account.copied") : t("account.copy")}</span>
              </button>
            )}
          </>
        ) : way === "service" ? (
          <>
            <Trans
              t={t}
              i18nKey="account.inLogFile"
              components={{
                log: (
                  <code className="rounded-xs bg-well px-1.5 py-0.5 font-mono text-[.92em] text-ink">{LOG_FILE}</code>
                ),
              }}
            />
          </>
        ) : (
          t("account.inTerminal")
        )}
      </p>
      <p className="mt-3 text-base text-ink-soft">{t("account.lookFor")}</p>
      <pre className="mt-1.5 rounded-sm bg-well px-3 py-2.5 font-mono text-sm leading-relaxed break-words whitespace-pre-wrap text-ink-soft">
        {/* The server's log line, quoted as it prints it: its log is in English. */}
        {/* eslint-disable bosh/no-literal-words */}
        <code>
          Bosh has no account yet: open http://localhost:2674/setup?code=… to make the first one (… the setup code is{" "}
          <mark className="rounded-xs bg-tint px-1 py-px font-semibold whitespace-nowrap text-primary-strong">
            XXXX-XXXX-XXXX
          </mark>
          , …)
        </code>
        {/* eslint-enable bosh/no-literal-words */}
      </pre>
      <p className="mt-3 text-base text-ink-soft">{t("account.openLink")}</p>
      <p className="mt-2.5 text-sm text-muted">{t("account.restartNewCode")}</p>
    </details>
  );
}

/** Password rules, checked as they're typed; "common" only the server can say. */
export function Rules(props: { id: string; password: string; name: string; turnedDown: string | null }) {
  const { t } = useTranslation("setup");
  const chars = [...props.password].length;
  const length: Mark = !chars ? "" : chars > 256 ? "failed" : chars >= 8 ? "met" : "";
  const notName: Mark = !chars
    ? ""
    : props.name.trim() && props.password.trim().toLowerCase() === props.name.trim().toLowerCase()
      ? "failed"
      : "met";
  const common: Mark = props.password && props.password === props.turnedDown ? "failed" : "";
  return (
    <ul id={props.id} aria-label={t("account.rules.label")} className="mt-2 grid gap-1 text-sm text-muted">
      <Rule mark={length}>{chars > 256 ? t("account.rules.atMost") : t("account.rules.atLeast")}</Rule>
      <Rule mark={notName}>{t("account.rules.notName")}</Rule>
      <Rule mark={common}>{common ? t("account.rules.notCommon") : t("account.rules.notCommonChecked")}</Rule>
    </ul>
  );
}

type Mark = "met" | "failed" | "";

function Rule({ mark, children }: { mark: Mark; children: string }) {
  const { t } = useTranslation("setup");
  return (
    <li
      className={cx(
        "flex items-center gap-2",
        mark === "met" && "text-ink-soft",
        mark === "failed" && "font-medium text-danger",
      )}
    >
      {mark === "met" ? (
        <Icon name="check" className="size-4 stroke-[2.2] text-accent" />
      ) : mark === "failed" ? (
        <Icon name="close" className="size-4 stroke-[2.2]" />
      ) : (
        <span className="grid size-4 place-items-center" aria-hidden="true">
          <span className="size-1.5 rounded-full border border-current" />
        </span>
      )}
      <span>
        <span className="sr-only">
          {mark === "met" ? `${t("account.rules.done")} ` : mark === "failed" ? `${t("account.rules.notYet")} ` : ""}
        </span>
        {children}
      </span>
    </li>
  );
}

function AccountStep(props: {
  code: string;
  onCodeRefused: (error: unknown) => void;
  onAlreadySetUp: () => void;
  onMade: (me: Me) => void;
}) {
  const { t } = useTranslation("setup");
  const [name, setName] = useState("");
  const [password, setPassword] = useState("");
  const [email, setEmail] = useState("");
  const [profile, setProfile] = useState("");
  const [problems, setProblems] = useState<{ name?: string; password?: string; email?: string; profile_name?: string }>(
    {},
  );
  const [turnedDown, setTurnedDown] = useState<string | null>(null);
  const rulesId = useId();
  const form = useRef<HTMLFormElement>(null);
  const make = useSignIn(
    (fields: { name: string; password: string; profile_name: string | null }) =>
      call(api.POST("/api/v1/auth/setup", { body: { code: props.code, ...fields, email: email.trim() || undefined } })),
    props.onMade,
  );
  const failure = make.error instanceof Failure ? make.error : null;
  // Too many tries from this address, with a wait: said here, the account's
  // fields kept, and Create account waits with it.
  const waiting = failure?.status === 429 && failure.retryAfter !== undefined;
  const [waitUntil, setWaitUntil] = useState<number | null>(null);
  useUntil(waitUntil, () => {
    setWaitUntil(null);
    make.reset();
  });
  useEffect(() => {
    if (!failure) return;
    if (failure.status === 429 && failure.retryAfter !== undefined)
      return setWaitUntil(Date.now() + failure.retryAfter * 1000);
    if (failure.status === 403 || failure.status === 429) return props.onCodeRefused(failure);
    if (failure.status === 409) return props.onAlreadySetUp();
    const fields = failure.fields;
    if (Object.keys(fields).length === 0) return;
    setProblems({
      email: fields.email,
      name: fields.name,
      password: fields.password,
      profile_name: fields.profile_name,
    });
    // The rules the page checks passed: what the server refused is a common password.
    if (fields.password && [...password].length >= 8 && password.trim().toLowerCase() !== name.trim().toLowerCase())
      setTurnedDown(password);
    requestAnimationFrame(() => focusFirst(form.current));
    // Once for each answer.
  }, [failure]);

  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (make.isPending || waitUntil !== null) return;
    const n = name.trim();
    const chars = [...password].length;
    const now = {
      name: n ? undefined : t("account.chooseName"),
      password: !password
        ? t("account.choosePassword")
        : chars < 8
          ? t("account.useAtLeast")
          : chars > 256
            ? t("account.useAtMost")
            : n && password.trim().toLowerCase() === n.toLowerCase()
              ? t("account.notYourName")
              : password === turnedDown
                ? t("account.common")
                : undefined,
    };
    setProblems(now);
    if (now.name || now.password) return requestAnimationFrame(() => focusFirst(form.current));
    make.mutate({ name: n, password, profile_name: profile.trim() || null });
  };
  const other =
    make.error && !(failure && (Object.keys(failure.fields).length > 0 || [403, 409, 429].includes(failure.status)));
  const said =
    waiting && failure
      ? t("account.tooMany", { wait: tryAgainIn(failure.retryAfter!) })
      : other
        ? make.error?.message
        : undefined;
  return (
    <Panel>
      <Title>{t("account.title")}</Title>
      <Lede>{t("account.lede")}</Lede>
      <div role="alert" className={said ? "mt-6" : undefined}>
        {said && <Notice tone="problem" title={said} live={false} />}
      </div>
      <form
        ref={form}
        onSubmit={submit}
        noValidate
        aria-busy={make.isPending || undefined}
        className="mt-8 flex flex-col gap-5"
      >
        <Field
          label={t("account.name")}
          name="name"
          autoComplete="username"
          autoCapitalize="none"
          autoCorrect="off"
          spellCheck={false}
          value={name}
          readOnly={make.isPending}
          error={problems.name}
          hint={t("account.nameHint")}
          onChange={(event) => {
            setName(event.target.value);
            setProblems((was) => ({ ...was, name: undefined }));
          }}
        />
        <Field
          label={t("account.email")}
          type="email"
          name="email"
          autoComplete="email"
          required={false}
          hint={t("account.emailHint")}
          readOnly={make.isPending}
          value={email}
          error={problems.email}
          onChange={(e) => {
            setEmail(e.target.value);
            setProblems((was) => ({ ...was, email: undefined }));
          }}
        />
        <div>
          <Field
            label={t("account.password")}
            name="password"
            type="password"
            autoComplete="new-password"
            value={password}
            readOnly={make.isPending}
            error={problems.password}
            describedBy={rulesId}
            onChange={(event) => {
              setPassword(event.target.value);
              setProblems((was) => ({ ...was, password: undefined }));
            }}
          />
          <Rules id={rulesId} password={password} name={name} turnedDown={turnedDown} />
        </div>
        <Field
          label={t("account.profile")}
          name="profile_name"
          autoComplete="nickname"
          required={false}
          value={profile}
          placeholder={name.trim()}
          readOnly={make.isPending}
          error={problems.profile_name}
          onChange={(event) => setProfile(event.target.value)}
        />
        <div className="mt-3">
          <Button
            type="submit"
            kind="primary"
            busy={make.isPending && t("account.creating")}
            aria-disabled={waitUntil !== null || undefined}
            className="min-h-12 px-6 text-base max-wide:w-full"
          >
            {t("account.create")}
          </Button>
        </div>
      </form>
    </Panel>
  );
}

/** Focus to the first field in error (DESIGN.md#form-fields-and-errors). */
export function focusFirst(form: HTMLElement | null) {
  form?.querySelector<HTMLElement>("[aria-invalid=true]")?.focus();
}
