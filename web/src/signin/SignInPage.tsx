// Signing in (specs/web.md#signing-in; mockups/web/signin.html, screens.signin):
// a card over the server's art, headed with the server's name; the
// sign-in name and password; one message for a wrong name or password,
// never saying which; how long to wait after too many tries; a busy or
// unreachable server said plainly; and why a session that was in use
// ended. No "remember me" and no reset link: a line says how long the
// browser stays signed in, and who resets a password. Above them, the ways
// in: on a device on the server's tailnet, Tailscale's (./tailscale), and
// the single sign-on provider's button (sso/SignInWays), with what the
// provider answered. With password sign-in off, the ways in are the whole
// page, the provider's button primary; at home, the owner's password
// still signs in, a quiet link away. A sign-in waiting for its second step
// asks for it next (twoStep/SecondStep), then, after a recovery code, says
// how many are left; an administrator without one, once Bosh is on the
// internet, is offered to set it up (twoStep/SetUp). Where the page is
// open at the address passkeys belong to, a passkey signs in by itself
// (passkeys/SignIn), from its button or the name field; elsewhere, the
// aside says where to open Bosh to use one.
import { signedInAtHome } from "../address/Offer";
import { landing } from "../account/quickConnectLink";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useRef, useState, type FormEvent, type ReactNode } from "react";
import { Trans, useTranslation } from "react-i18next";
import { Link, Navigate, useLocation, useNavigate } from "react-router";
import { api, call, Failure, tryAgainIn, type Me } from "../api";
import { askedOf, returnPath, signInOptionsQuery, type Asked } from "../twoStep/data";
import { NotNow, RecoveryUsed, SecondStep, type Taken } from "../twoStep/SecondStep";
import { Offer, SetUpApp } from "../twoStep/SetUp";
import { t } from "../i18n";
import { Button, Field, Notice, type NoticeTone, useUntil, WindowTitle } from "../ui";
import { forgetRestored, madeAt, restoredFrom } from "../settings/backups";
import { dropLook } from "../shell/look";
import { onTv } from "../shell/tv";
import { useArrival, waysQuery, oidcWay } from "../sso/data";
import { ProviderLink, signInAnswer } from "../sso/SignInWays";
import { Door, Panel, Title, Ways } from "./Door";
import { meQuery, nowWatching, serverQuery, setupQuery, useSignIn, wayIn, type SignedOutState } from "./session";
import { ContinueAs, nextAfter, tailscaleDeviceQuery, TailscaleButton } from "./tailscale";
import { usePasskeysWhere } from "../passkeys/data";
import { OpenAt } from "../address/Addresses";
import { PasskeyButton, usePasskeySignIn } from "../passkeys/SignIn";

/** Why a session in use ended, by the reason the server gives. */
function endedBecause(reason: unknown): [string, string] {
  if (reason === "server_restored") return [t("signin:restored.undated"), t("signin:restored.signInAgain")];
  if (reason === "password_changed") return [t("signin:ended.passwordChanged"), t("signin:ended.withNewOne")];
  if (reason === "signed_out_by_admin") return [t("signin:ended.byAdmin"), t("signin:ended.keepWatching")];
  if (reason === "two_step_required") return [t("signin:ended.twoStepRequired"), t("signin:ended.setItUp")];
  return [t("signin:ended.anyway"), t("signin:ended.keepWatching")];
}

type Said = { tone: NoticeTone; title: string; more?: ReactNode };

/** What a failed sign-in says, by how it failed. */
function saidFor(error: Failure): Said {
  if (error.status === 401)
    return { tone: "problem", title: t("signin:failed.wrong"), more: t("signin:failed.checkBoth") };
  if (error.status === 429)
    return error.retryAfter
      ? { tone: "problem", title: t("signin:failed.tooMany"), more: tryAgainIn(error.retryAfter) }
      : { tone: "problem", title: error.message };
  if (error.status === 503)
    return { tone: "trouble", title: t("signin:failed.busy"), more: t("signin:failed.inAMoment") };
  if (error.status === 0)
    return { tone: "trouble", title: t("signin:failed.unreachable"), more: t("signin:failed.checkConnection") };
  return { tone: "problem", title: error.message };
}

/** What Tailscale's answer says: why it said no (a 409) and what to do, or what went wrong on the way. */
function saidOfTailscale(error: Error | null): Said | null {
  // Right, and waiting for its second step: that's asked next.
  if (!error || askedOf(error)) return null;
  if (!(error instanceof Failure)) return { tone: "problem", title: error.message };
  if (error.status === 409) return { tone: "trouble", title: error.message, more: nextAfter(error) };
  return saidFor(error);
}

/** What the page shows: the password and the ways in, or what follows them. */
type Screen =
  | { kind: "password" }
  | { kind: "second"; asked: Asked }
  | { kind: "used"; me: Me; taken: Taken }
  | { kind: "offer"; me: Me; to: string | null }
  | { kind: "setup"; me: Me; to: string | null };

export function SignInPage() {
  const { t } = useTranslation("signin");
  const setup = useQuery(setupQuery);
  const server = useQuery(serverQuery);
  const navigate = useNavigate();
  const location = useLocation();
  // Why a session ended, until signing in is tried.
  const [tried, setTried] = useState(false);
  const ended = tried ? undefined : (location.state as SignedOutState | null)?.signedOut;
  // Restored from this browser: when to, said until someone signs in.
  const [restored] = useState(restoredFrom);
  const client = useQueryClient();
  // What the provider answered, coming back from it.
  const arrival = useArrival(() => true);
  const ways = useQuery(waysQuery);
  const oidc = oidcWay(ways.data);
  // No one is signed in, however the session ended: the next page load starts at Bosh's own look.
  useEffect(() => dropLook(), []);
  // What was kept came from the server as it was before: it's asked for afresh.
  useEffect(() => {
    if (restored)
      client.removeQueries({ predicate: (query) => !["setup", "server"].includes(String(query.queryKey[0])) });
  }, [client, restored]);
  const noticeId = useId();
  const [name, setName] = useState("");
  const [password, setPassword] = useState("");
  const [missing, setMissing] = useState<{ name?: string; password?: string }>({});
  const nameField = useRef<HTMLDivElement>(null);
  const passwordField = useRef<HTMLDivElement>(null);
  // After too many tries, Sign in waits until the server will listen again.
  const [lockedUntil, setLockedUntil] = useState<number | null>(null);
  const [screen, setScreen] = useState<Screen>({ kind: "password" });
  // Why the sign-in waiting for its second step went (it took too long): said over the password.
  const [secondGone, setSecondGone] = useState<string | null>(null);
  const options = useQuery(signInOptionsQuery);
  const passwordOff = options.data?.password === false;
  // Password sign-in off, at home: the owner's password, once asked for.
  const [ownersForm, setOwnersForm] = useState(false);
  // Held until the server says whether passwords sign in, so a form that's off never shows first.
  const passwordOn = !options.isPending && !passwordOff;
  const form = passwordOn || ownersForm;
  // In: with more than one profile on the account, "Who's watching?" first;
  // else where a provider's sign-in was going, or the landing page.
  // Not known, with no connection say: in all the same, as they're signed in.
  const goIn = (to: string | null = null) => {
    const there = () => to ?? landing();
    return wayIn(client, there)
      .catch(there)
      .then((way) => navigate(way, { replace: true }));
  };
  // Then, an administrator without a second step, once Bosh is on the internet, is offered one.
  const onIn = (me: Me, to: string | null = null) => {
    signedInAtHome(me);
    // Not when it must be set up anyway: the setup page asks for that.
    if (me.account.two_step_offer && !me.account.two_step_setup_needed) return setScreen({ kind: "offer", me, to });
    return goIn(to);
  };
  const signedIn = (me: Me) => {
    forgetRestored();
    // Whoever was signed in on this browser before leaves nothing behind.
    nowWatching(client, me);
    return onIn(me);
  };
  const secondTaken = (me: Me, taken: Taken) => {
    forgetRestored();
    nowWatching(client, me);
    // A provider's sign-in goes on where it was going, unless that was back here.
    const to = returnPath(taken.returnTo);
    const there = to && !to.startsWith("/sign-in") ? to : null;
    if (taken.left !== undefined) return setScreen({ kind: "used", me, taken: { ...taken, returnTo: there } });
    return onIn(me, there);
  };
  const signIn = useSignIn(
    (fields: { name: string; password: string }) => call(api.POST("/api/v1/auth/sign-in", { body: fields })),
    signedIn,
  );
  const deviceQuery = useQuery(tailscaleDeviceQuery);
  const device = deviceQuery.data;
  const tailscale = useSignIn((_: void) => call(api.POST("/api/v1/auth/tailscale/sign-in")), signedIn);
  const passkeys = usePasskeysWhere();
  const passkey = usePasskeySignIn({
    offering: !!passkeys?.usable && screen.kind === "password",
    onSignedIn: signedIn,
    onTry: () => {
      setTried(true);
      setSecondGone(null);
      signIn.reset();
      tailscale.reset();
    },
  });
  // Right, and waiting for the second step (a password's, or Tailscale's): asked next.
  useEffect(() => {
    const asked = askedOf(signIn.error) ?? askedOf(tailscale.error);
    if (!asked) return;
    setSecondGone(null);
    setScreen({ kind: "second", asked });
  }, [signIn.error, tailscale.error]);
  // Once Tailscale has said no (a 409 from it), it isn't offered again on this page.
  const tailscaleRefused = tailscale.error instanceof Failure && tailscale.error.status === 409;
  const offered = !!device && device.state !== "away";
  const continueAs = useRef<HTMLButtonElement>(null);
  const providerLink = useRef<HTMLAnchorElement>(null);
  const linked = device?.state === "linked" ? device.account : undefined;
  const tryTailscale = () => {
    setTried(true);
    setSecondGone(null);
    passkey.clear();
    tailscale.mutate();
  };
  // A device Tailscale knows starts on Continue as, unless the person has
  // already moved somewhere (a field, the link to the other ways in). On a
  // TV, otherwise, the provider's button does, so the remote goes down
  // through the ways in; only once Tailscale has answered, as Continue as
  // comes first.
  useEffect(() => {
    if (deviceQuery.isPending) return;
    const unmoved = !document.activeElement || document.activeElement === document.body;
    if (!unmoved) return;
    if (linked) continueAs.current?.focus();
    else if (onTv()) providerLink.current?.focus();
    // Once each, as what Tailscale and the provider say arrives.
  }, [deviceQuery.isPending, Boolean(linked), Boolean(oidc)]);
  // Signed in through the provider: on as a password's sign-in goes. No
  // session after all (its cookie refused), it's said as a refusal.
  const [notKept, setNotKept] = useState(false);
  /** Who's signed in couldn't be read (no server): said as it is. */
  const [lost, setLost] = useState<Error | null>(null);
  // Back from a provider whose sign-in waits for Bosh's second step: what can follow, then asked.
  useEffect(() => {
    if (arrival?.code !== "two_step") return;
    call(api.GET("/api/v1/auth/two-step")).then(
      (asked) => setScreen({ kind: "second", asked }),
      (error: unknown) => setLost(error instanceof Error ? error : new Error(String(error))),
    );
  }, [arrival]);
  useEffect(() => {
    if (arrival?.code !== "in") return;
    client.fetchQuery({ ...meQuery, staleTime: 0 }).then(signedIn, (error: unknown) => {
      if (error instanceof Failure && error.status === 401) setNotKept(true);
      else setLost(error instanceof Error ? error : new Error(String(error)));
    });
  }, [arrival]);
  // A password that asks for a second step isn't a failure.
  const refused = askedOf(signIn.error) ? null : signIn.error;
  const failure = refused instanceof Failure ? refused : null;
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
  // The wait over, what said to wait goes too.
  useUntil(lockedUntil, () => {
    setLockedUntil(null);
    signIn.reset();
  });

  // Until the first account is made, there's no one to sign in as.
  if (setup.data?.needed || setup.data?.keys_needed) return <Navigate to="/setup" replace />;

  const backToPassword = () => {
    signIn.reset();
    tailscale.reset();
    setScreen({ kind: "password" });
  };
  if (screen.kind !== "password")
    return (
      <Door art screen={screen.kind}>
        <WindowTitle title={t("pageTitle", { server: server.data?.name || "Bosh" })} />
        <Panel width={screen.kind === "setup" ? "wider" : undefined}>
          {screen.kind === "second" && (
            <SecondStep
              asked={screen.asked}
              onSignedIn={secondTaken}
              onGone={(why) => {
                setSecondGone(why);
                backToPassword();
              }}
              onBack={backToPassword}
            />
          )}
          {screen.kind === "used" && (
            <RecoveryUsed
              left={screen.taken.left ?? 0}
              stopped={screen.taken.stopped}
              onContinue={() => void onIn(screen.me, screen.taken.returnTo ?? null)}
            />
          )}
          {screen.kind === "offer" && (
            <Offer
              onSetUp={() => setScreen({ kind: "setup", me: screen.me, to: screen.to })}
              onNotNow={() => void goIn(screen.to)}
            />
          )}
          {screen.kind === "setup" && (
            <SetUpApp
              offered
              onKept={() => {
                // `me` said there's no second step: now there is.
                void client.invalidateQueries({ queryKey: meQuery.queryKey });
                void goIn(screen.to);
              }}
              aside={(waits) => <NotNow waits={waits} onClick={() => void goIn(screen.to)} />}
            />
          )}
        </Panel>
      </Door>
    );

  const answered =
    arrival && !tried
      ? !["in", "two_step"].includes(arrival.code)
        ? arrival.code
        : notKept
          ? "not_kept"
          : null
      : null;
  const problem = refused ?? (tried ? null : lost);
  const said: Said | null = failure
    ? saidFor(failure)
    : problem
      ? { tone: "problem", title: problem.message }
      : secondGone
        ? { tone: "trouble", title: secondGone }
        : answered
          ? signInAnswer(answered, oidc?.name)
          : restored && !tried
            ? { tone: "good", title: t("restored.title", { when: madeAt(restored) }), more: t("restored.signInAgain") }
            : ended
              ? (() => {
                  const [title, more] = endedBecause(ended);
                  return { tone: "trouble" as const, title, more };
                })()
              : null;
  const fromProvider = !failure && !problem && answered !== null;
  const above = fromProvider ? said : null;
  const below = fromProvider ? null : said;
  const tailscaleSaid = saidOfTailscale(tailscale.error);
  const busy = signIn.isPending || tailscale.isPending || passkey.busy;
  const locked = lockedUntil !== null;
  const serverName = server.data?.name;

  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (busy || locked) return;
    const now = {
      name: name.trim() ? undefined : t("enterName"),
      password: password ? undefined : t("enterPassword"),
    };
    setMissing(now);
    if (now.name) return nameField.current?.querySelector("input")?.focus();
    if (now.password) return passwordField.current?.querySelector("input")?.focus();
    setTried(true);
    setSecondGone(null);
    passkey.clear();
    signIn.mutate({ name: name.trim(), password });
  };

  // The ways in besides a password: Tailscale's "Continue as" first, the
  // provider's button, then Tailscale's button; "or" under them.
  const waysIn = (
    <Ways or={form}>
      {linked && (
        <ContinueAs
          ref={continueAs}
          account={linked}
          login={device?.login ?? undefined}
          busy={tailscale.isPending}
          onClick={tryTailscale}
        />
      )}
      {oidc && <ProviderLink ref={providerLink} way={oidc} primary={!form && !linked && !options.isPending} />}
      {passkeys?.usable && <PasskeyButton busy={passkey.busy} onClick={passkey.start} />}
      {offered && !linked && !tailscaleRefused && (
        <TailscaleButton
          label={t("tailscale.signIn")}
          busy={tailscale.isPending && t("signingIn")}
          onClick={tryTailscale}
        />
      )}
    </Ways>
  );

  return (
    <Door art>
      <WindowTitle title={t("pageTitle", { server: serverName || "Bosh" })} />
      <Panel>
        <Title>{serverName ? t("titleTo", { server: serverName }) : t("signIn")}</Title>
        {/* Tailscale's answer leads, above the ways in: there from when it's offered, so what fills it is heard. */}
        {offered && (
          <div role="alert" className={tailscaleSaid ? "mt-6" : undefined}>
            {tailscaleSaid && (
              <Notice tone={tailscaleSaid.tone} title={tailscaleSaid.title} live={false}>
                {tailscaleSaid.more}
              </Notice>
            )}
          </div>
        )}
        {/* What the provider answered leads, above the ways in; a password's sits over the form.
            Each in the page while it can be filled, so what fills it is heard; the ways in stay put,
            keeping focus. */}
        {arrival && (
          <div role="alert" className={above ? "mt-6" : undefined}>
            {above && (
              <Notice tone={above.tone} title={above.title} live={false}>
                {above.more}
              </Notice>
            )}
          </div>
        )}
        {/* What a passkey's try came to: above the ways in, there while passkeys are offered. */}
        {passkeys?.usable && (
          <div role="alert" className={passkey.said ? "mt-6" : undefined}>
            {passkey.said && <Notice tone={passkey.said.tone} icon="passkey" title={passkey.said.title} live={false} />}
          </div>
        )}
        {/* The invitation link arrives before the ways in. Let the remote start on the first way in: an
            arrow waits only until there is one. */}
        {(options.isPending || ways.isPending || deviceQuery.isPending) &&
          (form || oidc || offered || passkeys?.usable ? (
            <span hidden data-start-wait />
          ) : (
            <span hidden data-nav-wait />
          ))}
        {waysIn}
        <div role="alert" id={noticeId} className={below ? "mt-6" : undefined}>
          {below && (
            <Notice tone={below.tone} title={below.title} live={false}>
              {below.more}
            </Notice>
          )}
        </div>
        {form && (
          <form
            onSubmit={submit}
            noValidate
            aria-busy={signIn.isPending || undefined}
            className="mt-6 flex flex-col gap-5"
          >
            <div ref={nameField}>
              <Field
                label={t("name")}
                name="name"
                autoComplete={passkeys?.usable ? "username webauthn" : "username"}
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
                label={t("password")}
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
                busy={signIn.isPending && t("signingIn")}
                aria-disabled={locked || undefined}
                className="min-h-12 px-6 text-base max-wide:w-full"
              >
                {t("signIn")}
              </Button>
            </div>
          </form>
        )}
        <div className="mt-6 flex flex-col gap-1 text-sm [text-wrap:pretty] text-muted">
          {passwordOn && (
            <p>
              <Trans t={t} i18nKey="forgot" components={{ strong: <strong className="font-semibold text-ink" /> }} />
            </p>
          )}
          {passwordOff && options.data?.owner_password && !ownersForm && (
            <p>
              <button
                type="button"
                className="min-h-11 cursor-pointer text-base font-medium text-primary-strong hover:underline"
                onClick={() => {
                  setOwnersForm(true);
                  requestAnimationFrame(() => nameField.current?.querySelector("input")?.focus());
                }}
              >
                {t("ownersPassword")}
              </button>
            </p>
          )}
          {passkeys?.why && passkeys.where && (
            <p className="mt-4">
              {passkeys.plain ? (
                <>
                  {t("passkeys.needAddress")} <OpenAt url={passkeys.where.address} />
                </>
              ) : (
                passkeys.why
              )}
            </p>
          )}
          <p className="mt-4">
            <Trans
              t={t}
              i18nKey="haveInvitation"
              components={{ code: <Link to="/invite" className="tap-line font-medium text-primary-strong" /> }}
            />
          </p>
          <p className="mt-4 text-xs">{t("staySignedIn")}</p>
        </div>
      </Panel>
    </Door>
  );
}
