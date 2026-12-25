// Settings → Moving in (specs/moving-in.md, DESIGN.md#moving-in;
// mockups/web/moving-in.js): bringing a Plex server over. Before anything,
// what moving in is; signing in with Plex and choosing the server; what
// was found, a step at a time, writing nothing (Plan.tsx); the move under
// way and how it ended (Run.tsx); the report (Report.tsx); and moving in
// again (Again.tsx).
import { useMutation, useQuery } from "@tanstack/react-query";
import { useState, type MouseEvent, type ReactNode } from "react";
import { Trans, useTranslation } from "react-i18next";
import { Link, Navigate, Route, Routes, useLocation, useNavigate } from "react-router";
import type { Me } from "../api";
import { AreaHead, asError, useFlash } from "../settings/common";
import { Button, buttonClass, cx, Icon, Notice, Problem, Skeleton } from "../ui";
import { Again } from "./Again";
import { area, choicesKeptFor, moveQuery, runningEvery, signInQuery, underWay, type SignInState } from "./data";
import { PlanPage } from "./Plan";
import { ReportDialog } from "./Report";
import { Done, Progress } from "./Run";
import { PlexWaiting, ServerChoice, startPlexSignIn, TokenForm } from "./SignIn";

/** What a sign-in is for: choosing (the default), choices kept through a restart, moving in again, or a move waiting after one. */
export type After = "plan" | "keep" | "again" | "resume";

/** Whether a sign-in is for a move there already is, which has its own server: the choices aren't what it's about. */
const forMove = (after: After) => after === "again" || after === "resume";

export function MovingInArea({ me }: { me: Me }) {
  return (
    <Routes>
      <Route index element={<Overview />} />
      <Route path="connect" element={<Connect />} />
      <Route path="connect/token" element={<TokenPage />} />
      <Route path="server" element={<ServerPage />} />
      <Route path="plan" element={<Navigate to={`${area}/plan/libraries`} replace />} />
      <Route path="plan/:step" element={<PlanPage me={me} />} />
      <Route path="again" element={<Again />} />
      <Route
        path="report"
        element={
          <>
            <Overview />
            <ReportDialog />
          </>
        }
      />
      <Route path="*" element={<Navigate to={area} replace />} />
    </Routes>
  );
}

/** The way back to the area, from a page within it. */
export function useBack() {
  const { t } = useTranslation("movingIn");
  return { to: area, label: t("title") };
}

/** Starts Plex's sign-in from a click, then waits for it on Connect. */
export function useSignIn(after: After) {
  const navigate = useNavigate();
  const { mutate, isPending, error } = useMutation({ mutationFn: startPlexSignIn });
  // Not once the page has been left.
  const start = () => mutate(undefined, { onSuccess: () => navigate(`${area}/connect`, { state: { after } }) });
  return { start, isPending, error };
}

/** A button that signs in with Plex, and what went wrong starting it. */
export function SignInButton(props: {
  after: After;
  kind?: "primary" | "secondary";
  children?: ReactNode;
  className?: string;
}) {
  const { t } = useTranslation("movingIn");
  const signIn = useSignIn(props.after);
  return (
    <>
      <Button
        kind={props.kind ?? "primary"}
        icon="move"
        busy={signIn.isPending && t("signIn.opening")}
        onClick={signIn.start}
        className={props.className}
      >
        {props.children ?? t("signIn.button")}
      </Button>
      {signIn.error != null && <Problem error={asError(signIn.error)} className="basis-full" />}
    </>
  );
}

/** Signed in to a Plex account that doesn't own the server the move is from: another is asked for. */
export function WrongAccount({ name, after }: { name: string; after: "again" | "resume" }) {
  const { t } = useTranslation("movingIn");
  return (
    <Notice
      tone="trouble"
      icon="key"
      title={t("wrongAccount.title", { name })}
      className="max-w-[52rem]"
      action={
        <div className="flex flex-wrap gap-3">
          <SignInButton after={after}>{t("server.anotherAccount")}</SignInButton>
        </div>
      }
    >
      {t(after === "resume" ? "wrongAccount.resumeLine" : "wrongAccount.againLine")}
    </Notice>
  );
}

/** Where a sign-in goes on to, by what it was for. */
function useAfterSignIn() {
  const navigate = useNavigate();
  const { t } = useTranslation("movingIn");
  return (state: SignInState, after: After) => {
    if (after === "resume") {
      const declined = state.wrong_account;
      const flash = declined ? t("wrongAccount.declinedLine") : t("signIn.resumed");
      return navigate(area, { replace: true, state: { flash, declined } });
    }
    if (after === "again") return navigate(`${area}/again`, { replace: true });
    // Signed in to another server, its own choices start over, as when another is chosen.
    if (after === "keep" && choicesKeptFor(state.server?.id))
      return navigate(`${area}/plan/check`, { replace: true, state: { flash: t("signIn.kept") } });
    return navigate(state.server ? `${area}/plan/libraries` : `${area}/server`, { replace: true });
  };
}

function afterOf(state: unknown): After {
  const after = (state as { after?: unknown } | null)?.after;
  return after === "keep" || after === "again" || after === "resume" ? after : "plan";
}

/** The area's page for what the move is now. */
function Overview() {
  const { t } = useTranslation("movingIn");
  const move = useQuery({
    ...moveQuery,
    refetchInterval: (query) => (underWay(query.state.data?.state) ? runningEvery : false),
  });
  const location = useLocation();
  // The sign-in come from wasn't taken: read before the flash is taken out of the history entry.
  const [declined] = useState(() => (location.state as { declined?: boolean } | null)?.declined === true);
  const flash = useFlash();
  if (move.isPending) {
    return (
      <div className="flex flex-col gap-section" aria-busy="true">
        <AreaHead area="moving-in" />
        <Skeleton className="h-64 w-full max-w-[44rem]" />
      </div>
    );
  }
  if (move.error && !move.data) {
    return (
      <div className="flex flex-col gap-section">
        <AreaHead area="moving-in" />
        <Problem error={move.error} retry={() => void move.refetch()} />
      </div>
    );
  }
  const state = move.data!;
  // Signed in, and the move carries on: said while that's so. An account that doesn't own its server doesn't resume it.
  const carriesOn = underWay(state.state) && state.signed_in && !state.wrong_account;
  const flashed =
    flash &&
    carriesOn &&
    (declined ? (
      <Notice tone="trouble" icon="key" title={t("wrongAccount.title", { name: state.run?.server_name })}>
        {flash}
      </Notice>
    ) : (
      <Notice tone="good" title={flash} />
    ));
  if (underWay(state.state) || state.state === "stopped") return <Progress move={state} flash={flashed} />;
  if (state.state === "finished") return <Done move={state} flash={flashed} />;
  return <Intro flash={flashed} />;
}

/** Before anything: what moving in is, and the way in. */
function Intro({ flash }: { flash: ReactNode }) {
  const { t } = useTranslation("movingIn");
  const sign = useQuery(signInQuery);
  const choosing = sign.data?.signed_in && sign.data.server;
  return (
    <div className="flex flex-col gap-section">
      <AreaHead area="moving-in" title={t("intro.title")} />
      {flash}
      {choosing && (
        <Notice
          tone="trouble"
          icon="move"
          title={t("intro.choosingTitle", { name: sign.data!.server!.name })}
          className="max-w-[44rem]"
          action={
            <Link className={buttonClass("secondary")} to={`${area}/plan/libraries`}>
              {t("intro.goOn")}
            </Link>
          }
        >
          {t("intro.choosingLine")}
        </Notice>
      )}
      <div className="flex max-w-[52rem] flex-col gap-4">
        <p className="max-w-[44rem] text-base text-ink-soft">{t("intro.line")}</p>
        <div className="flex flex-wrap items-center gap-3">
          <SignInButton after="plan" />
          <Link className={buttonClass("quiet")} to={`${area}/connect/token`}>
            {t("intro.useToken")}
          </Link>
        </div>
      </div>
      <section
        aria-label={t("intro.listsLabel")}
        className="grid max-w-[52rem] gap-6 border-t border-line pt-6 wide:grid-cols-2"
      >
        <Bullets
          title={t("intro.comes.title")}
          items={(["libraries", "people", "history", "care", "rules"] as const).map((item) => t(`intro.comes.${item}`))}
        />
        <Bullets
          title={t("intro.stays.title")}
          items={(["files", "friends", "photos", "settings"] as const).map((item) => t(`intro.stays.${item}`))}
          quiet
        />
      </section>
    </div>
  );
}

function Bullets({ title, items, quiet }: { title: string; items: string[]; quiet?: boolean }) {
  return (
    <div className="flex flex-col gap-3">
      <h2 className="font-display text-subheading">{title}</h2>
      <ul className="flex flex-col gap-2">
        {items.map((item) => (
          <li key={item} className={cx("flex gap-3 text-base", quiet ? "text-ink-soft" : "text-ink")}>
            <span
              className={cx("mt-2 size-2 shrink-0 rounded-full", quiet ? "border border-ink-soft" : "bg-primary")}
              aria-hidden="true"
            />
            {item}
          </li>
        ))}
      </ul>
    </div>
  );
}

/** Plex's window, waited on. */
function Connect() {
  const { t } = useTranslation("movingIn");
  const location = useLocation();
  const navigate = useNavigate();
  const after = afterOf(location.state);
  const onward = useAfterSignIn();
  return (
    <div className="flex flex-col gap-section">
      <AreaHead area="moving-in" title={t("signIn.title")} back={useBack()} />
      <PlexWaiting
        onSignedIn={(state) => onward(state, after)}
        keepChoices={forMove(after)}
        onCancel={() => navigate(area)}
        tokenLink={
          <Trans
            t={t}
            i18nKey="signIn.blocked"
            components={{
              token: (
                <Link
                  to={`${area}/connect/token`}
                  state={{ after }}
                  className="tap-line font-semibold text-ink-soft underline"
                />
              ),
            }}
          />
        }
      />
    </div>
  );
}

/** Signing in with an address and a token. */
function TokenPage() {
  const { t } = useTranslation("movingIn");
  const location = useLocation();
  const after = afterOf(location.state);
  const onward = useAfterSignIn();
  return (
    <div className="flex flex-col gap-section">
      <AreaHead area="moving-in" title={t("token.title")} back={useBack()} line={t("token.lede")} />
      <TokenForm
        onSignedIn={(state) => onward(state, after)}
        keepChoices={forMove(after)}
        cancel={
          <Link className={buttonClass("quiet")} to={area}>
            {t("cancel")}
          </Link>
        }
      />
    </div>
  );
}

/** Choosing the server, once signed in. */
function ServerPage() {
  const { t } = useTranslation("movingIn");
  const navigate = useNavigate();
  const sign = useQuery(signInQuery);
  const another = useSignIn("plan");
  const back = useBack();
  if (sign.data && !sign.data.signed_in) return <Navigate to={area} replace />;
  return (
    <div className="flex flex-col gap-section">
      <AreaHead area="moving-in" title={t("server.title")} back={back} />
      <ChoosingSteps at="plex" />
      <ServerChoice
        account={sign.data?.account}
        onChosen={() => navigate(`${area}/plan/libraries`)}
        anotherAccount={another.start}
        cancel={
          <Link className={buttonClass("quiet")} to={area}>
            {t("cancel")}
          </Link>
        }
      />
      {another.error != null && <Problem error={asError(another.error)} />}
    </div>
  );
}

export type ChoosingStep = "plex" | "libraries" | "people" | "bring" | "check";
const choosingSteps: ChoosingStep[] = ["plex", "libraries", "people", "bring", "check"];

/** The steps of choosing, across the top: done ones link back; on phones, "Step 2 of 5: Libraries". */
export function ChoosingSteps({ at }: { at: ChoosingStep }) {
  const { t } = useTranslation("movingIn");
  const current = choosingSteps.indexOf(at);
  return (
    <nav aria-label={t("choosing.label")} className="max-w-[52rem]">
      <ol className="flex flex-wrap gap-x-5 gap-y-2 max-wide:hidden">
        {choosingSteps.map((step, n) => {
          const done = n < current;
          const mark = (
            <span
              className={cx(
                "grid size-6 shrink-0 place-items-center rounded-full border text-xs font-semibold tabular-nums",
                done && "border-tint bg-tint text-primary-strong",
                n === current && "border-primary bg-primary text-on-night",
                n > current && "border-line-control text-ink-soft",
              )}
            >
              {done ? (
                <>
                  <Icon name="check" className="size-3.5 stroke-[2.4]" />
                  <span className="sr-only">{`${t("choosing.done")} `}</span>
                </>
              ) : (
                n + 1
              )}
            </span>
          );
          const name = <span>{t(`choosing.steps.${step}`)}</span>;
          return (
            <li
              key={step}
              aria-current={n === current ? "step" : undefined}
              className={cx(
                "flex items-center gap-2 text-sm",
                n === current ? "font-semibold text-ink" : "text-ink-soft",
              )}
            >
              {done ? (
                <Link
                  to={step === "plex" ? `${area}/server` : `${area}/plan/${step}`}
                  className="flex items-center gap-2 text-inherit no-underline hover:text-ink"
                >
                  {mark}
                  {name}
                </Link>
              ) : (
                <>
                  {mark}
                  {name}
                </>
              )}
            </li>
          );
        })}
      </ol>
      <p className="text-sm text-ink-soft wide:hidden">
        <Trans
          t={t}
          i18nKey="choosing.stepOf"
          values={{ at: current + 1, all: choosingSteps.length, name: t(`choosing.steps.${at}`) }}
          components={{ name: <strong className="font-semibold text-ink" /> }}
        />
      </p>
    </nav>
  );
}

/** A choosing page's foot: Back, and the next step. */
export function PlanFoot(props: {
  back: string;
  next?: { to: string; label: string; onClick?: (event: MouseEvent<HTMLAnchorElement>) => void };
  /** Said beside Continue as it changes: why it didn't go on. */
  status?: string;
  children?: ReactNode;
}) {
  const { t } = useTranslation("movingIn");
  return (
    <div className="flex max-w-[52rem] flex-wrap items-center justify-between gap-3 border-t border-line pt-5 max-wide:flex-col-reverse max-wide:items-stretch">
      <Link className={buttonClass("quiet", "max-wide:justify-center")} to={props.back}>
        <Icon name="left" className="size-5" />
        {t("back")}
      </Link>
      {props.next && (
        <div className="flex flex-wrap items-center gap-3 max-wide:flex-col-reverse max-wide:items-stretch">
          {props.status !== undefined && (
            <p role="status" className="text-sm text-danger empty:sr-only">
              {props.status}
            </p>
          )}
          <Link
            className={buttonClass("primary", "max-wide:justify-center")}
            to={props.next.to}
            onClick={props.next.onClick}
          >
            {props.next.label}
          </Link>
        </div>
      )}
      {props.children}
    </div>
  );
}

/** The Plex sign-in ended while choosing (a restart, an hour away): the choices are kept. */
export function ForgotNotice() {
  const { t } = useTranslation("movingIn");
  return (
    <Notice
      tone="trouble"
      icon="key"
      title={t("forgot.title")}
      className="max-w-[52rem]"
      action={
        <div className="flex flex-wrap gap-3">
          <SignInButton after="keep" kind="secondary" />
        </div>
      }
    >
      {t("forgot.line")}
    </Notice>
  );
}
