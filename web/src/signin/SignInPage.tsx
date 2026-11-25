// Signing in (specs/web.md#signing-in; mockups/web/signin.html, screens.signin):
// a card over the server's art, headed with the server's name; the
// sign-in name and password; one message for a wrong name or password,
// never saying which; how long to wait after too many tries; a busy or
// unreachable server said plainly; and why a session that was in use
// ended. No "remember me" and no reset link: a line says how long the
// browser stays signed in, and who resets a password.
import { useQuery } from "@tanstack/react-query";
import { useEffect, useId, useRef, useState, type FormEvent, type ReactNode } from "react";
import { Navigate, useLocation, useNavigate } from "react-router";
import { api, call, Failure, tryAgainIn } from "../api";
import { Button, Field, Notice, type NoticeTone } from "../ui";
import { Door, Panel, Title } from "./Door";
import { serverQuery, setupQuery, useSignIn, type SignedOutState } from "./session";

/** Why a session in use ended, by the reason the server gives. */
const endedBecause: Record<string, [string, string]> = {
  password_changed: ["You were signed out because your password was changed.", "Sign in again with the new one."],
  signed_out_by_admin: ["An administrator signed you out of this browser.", "Sign in again to keep watching."],
};
const endedAnyway: [string, string] = ["You were signed out of this browser.", "Sign in again to keep watching."];

type Said = { tone: NoticeTone; title: string; more?: ReactNode };

/** What a failed sign-in says, by how it failed. */
function saidFor(error: Failure): Said {
  if (error.status === 401) return { tone: "problem", title: "That sign-in name and password don't match.", more: "Check both and try again." };
  if (error.status === 429)
    return error.retryAfter
      ? { tone: "problem", title: "Too many tries.", more: tryAgainIn(error.retryAfter) }
      : { tone: "problem", title: error.message };
  if (error.status === 503)
    return { tone: "trouble", title: "The server is checking too many passwords right now.", more: "Try again in a moment." };
  if (error.status === 0) return { tone: "trouble", title: "Can't reach the server.", more: "Check your connection, then try again." };
  return { tone: "problem", title: error.message };
}

export function SignInPage() {
  const setup = useQuery(setupQuery);
  const server = useQuery(serverQuery);
  const navigate = useNavigate();
  const location = useLocation();
  // Why a session ended, until signing in is tried.
  const [tried, setTried] = useState(false);
  const ended = tried ? undefined : (location.state as SignedOutState | null)?.signedOut;
  const noticeId = useId();
  const [name, setName] = useState("");
  const [password, setPassword] = useState("");
  const [missing, setMissing] = useState<{ name?: string; password?: string }>({});
  const nameField = useRef<HTMLDivElement>(null);
  const passwordField = useRef<HTMLDivElement>(null);
  // After too many tries, Sign in waits until the server will listen again.
  const [lockedUntil, setLockedUntil] = useState<number | null>(null);
  const signIn = useSignIn(
    (fields: { name: string; password: string }) => call(api.POST("/api/v1/auth/sign-in", { body: fields })),
    () => navigate("/", { replace: true }),
  );
  const failure = signIn.error instanceof Failure ? signIn.error : null;
  const wrong = failure?.status === 401;

  useEffect(() => {
    if (!failure) return;
    if (failure.status === 401) {
      // The password is cleared and the name kept.
      setPassword("");
      passwordField.current?.querySelector("input")?.focus();
    }
    if (failure.status === 429 && failure.retryAfter) setLockedUntil(Date.now() + failure.retryAfter * 1000);
  }, [failure]);
  useEffect(() => {
    if (lockedUntil === null) return;
    // The wait over, what said to wait goes too.
    const wait = setTimeout(() => {
      setLockedUntil(null);
      signIn.reset();
    }, Math.max(0, lockedUntil - Date.now()));
    return () => clearTimeout(wait);
    // The mutation's reset is stable.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [lockedUntil]);

  // Until the first account is made, there's no one to sign in as.
  if (setup.data?.needed) return <Navigate to="/setup" replace />;

  const said: Said | null = failure
    ? saidFor(failure)
    : signIn.error
      ? { tone: "problem", title: signIn.error.message }
      : ended
        ? (() => {
            const [title, more] = (typeof ended === "string" && endedBecause[ended]) || endedAnyway;
            return { tone: "trouble" as const, title, more };
          })()
        : null;
  const locked = lockedUntil !== null;
  const serverName = server.data?.name;

  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (signIn.isPending || locked) return;
    setTried(true);
    const now = {
      name: name.trim() ? undefined : "Enter your sign-in name.",
      password: password ? undefined : "Enter your password.",
    };
    setMissing(now);
    if (now.name) return nameField.current?.querySelector("input")?.focus();
    if (now.password) return passwordField.current?.querySelector("input")?.focus();
    signIn.mutate({ name: name.trim(), password });
  };

  return (
    <Door art={null}>
      <title>{serverName ? `Sign in · ${serverName}` : "Sign in · Bosh"}</title>
      <Panel className="justify-self-center rounded-lg bg-paper p-[clamp(24px,4vw,40px)] shadow-lg">
        <Title>{serverName ? `Sign in to ${serverName}` : "Sign in"}</Title>
        {/* Always in the page, so what fills it is heard. */}
        <div role="alert" id={noticeId} className={said ? "mt-6" : undefined}>
          {said && (
            <Notice tone={said.tone} title={said.title} live={false}>
              {said.more}
            </Notice>
          )}
        </div>
        <form onSubmit={submit} noValidate aria-busy={signIn.isPending || undefined} className="mt-6 flex flex-col gap-5">
          <div ref={nameField}>
            <Field
              label="Sign-in name"
              name="name"
              autoComplete="username"
              autoCapitalize="none"
              autoCorrect="off"
              spellCheck={false}
              value={name}
              readOnly={signIn.isPending}
              error={missing.name}
              invalid={wrong}
              describedBy={wrong ? noticeId : undefined}
              onChange={(event) => {
                setName(event.target.value);
                setMissing((was) => ({ ...was, name: undefined }));
              }}
            />
          </div>
          <div ref={passwordField}>
            <Field
              label="Password"
              name="password"
              type="password"
              autoComplete="current-password"
              value={password}
              readOnly={signIn.isPending}
              error={missing.password}
              invalid={wrong && !password}
              describedBy={wrong ? noticeId : undefined}
              onChange={(event) => {
                setPassword(event.target.value);
                setMissing((was) => ({ ...was, password: undefined }));
              }}
            />
          </div>
          <div className="mt-2">
            <Button
              type="submit"
              kind="primary"
              busy={signIn.isPending && "Signing in…"}
              aria-disabled={locked || undefined}
              className="min-h-12 px-6 text-base max-wide:w-full"
            >
              Sign in
            </Button>
          </div>
        </form>
        <div className="mt-6 flex flex-col gap-1 text-sm text-muted [text-wrap:pretty]">
          <p>
            <strong className="font-semibold text-ink">Forgot your password?</strong> Ask an administrator to reset it.
          </p>
          <p className="mt-4 text-xs">You stay signed in on this browser for 30 days after you last use it.</p>
        </div>
      </Panel>
    </Door>
  );
}
