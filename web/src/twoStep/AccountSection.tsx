// Account → Sign-in → Two-step sign-in (DESIGN.md#signing-in-safely,
// mockups/web/sign-in-safety.js `twoStepSection`): off, with Turn on…; on,
// with when the app was set up, the recovery codes left, and Move to
// another app…, New recovery codes… and Turn off… (not while the server
// requires it). The app stopped after 100 wrong codes says someone may know
// the password, and Set up your app again… leads. Each change but turning
// it on asks for the password and the second step first. With passkeys, it
// turns on with them or an app, and with passkeys only, Add an
// authenticator app… takes Move's place.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { Trans, useTranslation } from "react-i18next";
import { Link } from "react-router";
import { api, call, Failure, isAdmin, type Me } from "../api";
import { useHeldOpen } from "../account/parts";
import { when } from "../format";
import { Section } from "../settings/common";
import { meQuery } from "../signin/session";
import {
  asError,
  Badge,
  Button,
  Choice,
  cx,
  Dialog,
  DialogFoot,
  Field,
  Notice,
  Problem,
  Skeleton,
  Spinner,
  useErrorFocus,
} from "../ui";
import { ownPasskeysQuery, provePasskey, usePasskeysWhere, working, type Passkey } from "../passkeys/data";
import { canceled } from "../passkeys/webauthn";
import { usePasskeyWindow } from "../passkeys/window";
import {
  aboutProof,
  codeProblem,
  useLockedFor,
  lockedWords,
  ownTwoStepQuery,
  sendable,
  wrongPassword,
  type NewApp,
  type TwoStep,
} from "./data";
import { passkeyProblem, SecondStepPart, usePasskeyStep, type PasskeyAnswer } from "./ProveStep";
import { RecoveryCodes } from "./RecoveryCodes";
import { AppForm, useNewApp } from "./SetUp";

/**
 * What's being changed: choosing how to turn it on, turning it on with an
 * app or with passkeys, moving to another app (or adding one beside
 * passkeys), new recovery codes, or turning it off.
 */
type Doing = "choose" | "on" | "passkeys" | "move" | "add" | "codes" | "off";

/** Fewer than this many recovery codes left, and new ones are asked for. */
const LOW = 3;

export function TwoStepSection({ me, onDone }: { me: Me; onDone: (said: string) => void }) {
  const { t } = useTranslation("account");
  const own = useQuery(ownTwoStepQuery);
  const keys = useQuery(ownPasskeysQuery);
  const passkeys = working(keys.data);
  const [doing, setDoing] = useState<Doing | null>(null);
  const done = (said?: string) => {
    setDoing(null);
    if (said) onDone(said);
  };
  const s = own.data;
  return (
    <Section
      id="sign-in-two-step"
      title={t("twoStep.title")}
      badge={
        s && (
          <>
            <Badge tone={s.on ? "ok" : "state"}>{s.on ? t("twoStep.on") : t("twoStep.off")}</Badge>
            {s.required && <Badge>{t("twoStep.requiredHere")}</Badge>}
          </>
        )
      }
    >
      {own.error && !s ? (
        <Problem error={asError(own.error)} retry={() => void own.refetch()} />
      ) : !s ? (
        <Skeleton className="h-32 w-full" />
      ) : s.on ? (
        <On info={s} passkeys={passkeys.length} onDo={setDoing} />
      ) : (
        <Off
          offer={isAdmin(me) && me.account.two_step_offer}
          onDo={(what) => setDoing(what === "on" && passkeys.length ? "choose" : what)}
        />
      )}
      {doing === "choose" && <ChooseWay passkeys={passkeys} onChosen={setDoing} onClose={() => setDoing(null)} />}
      {doing === "passkeys" && <OnWithPasskeys onDone={done} />}
      {doing && doing !== "choose" && doing !== "passkeys" && s && (
        <Change doing={doing} info={s} passkeys={me.account.passkeys} onDone={done} />
      )}
    </Section>
  );
}

function Off({ offer, onDo }: { offer: boolean; onDo: (doing: Doing) => void }) {
  const { t } = useTranslation("account");
  return (
    <>
      {/* The firm offer, kept on the page: an administrator without it, with Bosh on the internet. */}
      {offer && <Notice tone="caution" icon="shield" live={false} title={t("twoStep.offer")} />}
      <p className="max-w-[36rem] text-base [text-wrap:pretty] text-ink-soft">{t("twoStep.offLine")}</p>
      <div>
        <Button kind="primary" onClick={() => onDo("on")}>
          {t("twoStep.turnOn")}
        </Button>
      </div>
      <p className="text-sm [text-wrap:pretty] text-muted">{t("twoStep.appsOff")}</p>
    </>
  );
}

function On({ info, passkeys, onDo }: { info: TwoStep; passkeys: number; onDo: (doing: Doing) => void }) {
  const { t } = useTranslation("account");
  const left = info.recovery_codes_left;
  const low = !info.stopped && left < LOW;
  return (
    <>
      {info.stopped && (
        <Notice tone="problem" live={false} title={t("twoStep.mayKnow")}>
          {t("twoStep.mayKnowLine")}
        </Notice>
      )}
      {low && <Notice tone="caution" live={false} title={t("twoStep.low", { count: left })} />}
      <dl className="grid gap-x-6 gap-y-3 text-base sm:grid-cols-[12rem_1fr]">
        <dt className="text-ink-soft">{t("twoStep.app")}</dt>
        <dd>
          {info.stopped
            ? t("twoStep.appStopped")
            : info.app_added
              ? t("twoStep.appAdded", { when: when(info.app_added) })
              : t("twoStep.appNone")}
        </dd>
        {passkeys > 0 && (
          <>
            <dt className="text-ink-soft">{t("passkeys.title")}</dt>
            <dd>{t("twoStep.passkeysWork", { count: passkeys })}</dd>
          </>
        )}
        <dt className="text-ink-soft">{t("twoStep.codes")}</dt>
        <dd>{t("twoStep.codesLeft", { count: left })}</dd>
      </dl>
      <div className="flex flex-wrap gap-3">
        {info.stopped || info.app_added ? (
          <Button kind={info.stopped ? "primary" : "secondary"} onClick={() => onDo("move")}>
            {info.stopped ? t("twoStep.setUpAgain") : t("twoStep.move")}
          </Button>
        ) : (
          <Button kind="secondary" onClick={() => onDo("add")}>
            {t("twoStep.addApp")}
          </Button>
        )}
        <Button kind={low ? "primary" : "secondary"} onClick={() => onDo("codes")}>
          {t("twoStep.newCodes")}
        </Button>
        {!info.required && (
          <Button kind="quiet-danger" onClick={() => onDo("off")}>
            {t("twoStep.turnOff")}
          </Button>
        )}
      </div>
      {info.required && <p className="text-sm text-muted">{t("twoStep.stays")}</p>}
      <p className="text-sm [text-wrap:pretty] text-muted">
        <Trans
          ns="account"
          i18nKey="twoStep.appsOn"
          components={{
            qc: (
              <Link to="/account/quick-connect" className="tap-line font-medium text-primary-strong hover:underline" />
            ),
            apps: <Link to="/account/apps" className="tap-line font-medium text-primary-strong hover:underline" />,
          }}
        />
      </p>
    </>
  );
}

/**
 * The change, in one dialog through its stages: proving it's them (the
 * password and the second step), the new app's key and first code, then
 * recovery codes where there are new ones.
 */
function Change(props: { doing: Doing; info: TwoStep; passkeys: boolean; onDone: (said?: string) => void }) {
  const { t } = useTranslation(["account", "signin"]);
  const client = useQueryClient();
  const { doing, info } = props;
  // Turning it on starts with the app; anything else with proving it's them.
  const [app, setApp] = useState<NewApp | null>(null);
  const [codes, setCodes] = useState<string[] | null>(null);
  const proving = doing !== "on" && app === null;
  const changed = () => {
    void client.invalidateQueries({ queryKey: ownTwoStepQuery.queryKey });
    void client.invalidateQueries({ queryKey: meQuery.queryKey });
  };
  const fresh = useNewApp(doing === "on");
  const held = useHeldOpen(false, () => props.onDone(codes && doing === "on" ? t("twoStep.onNow") : undefined));
  const title =
    doing === "on"
      ? codes
        ? t("twoStep.onTitle")
        : t("twoStep.turnOnTitle")
      : doing === "move"
        ? info.stopped
          ? t("twoStep.setUpAgainTitle")
          : t("twoStep.moveTitle")
        : doing === "add"
          ? t("twoStep.addAppTitle")
          : doing === "codes"
            ? t("twoStep.newCodesTitle")
            : t("twoStep.turnOffTitle");
  const appStage = (shown: NewApp) => (
    <>
      <p className="text-base text-ink-soft">{t("twoStep.scan")}</p>
      <AppForm
        app={shown}
        submit={t("twoStep.check")}
        codeHint={doing === "move" && !info.stopped ? t("twoStep.oldStops") : undefined}
        cancel={t("cancel")}
        onSet={(answer) => {
          changed();
          if (answer.recovery_codes) setCodes(answer.recovery_codes);
          else
            props.onDone(
              doing === "add"
                ? t("twoStep.appAddedNow")
                : info.stopped
                  ? t("twoStep.setUpAgainDone")
                  : t("twoStep.moved"),
            );
        }}
        onStartAgain={() => {
          if (doing === "on") fresh.again();
          else setApp(null);
        }}
      />
    </>
  );
  return (
    <Dialog key={held.key} open onClose={held.onClose} title={title}>
      {doing === "on" && <StepsLine at={codes ? 1 : 0} />}
      {codes ? (
        <>
          <p className="text-base text-ink-soft">
            {doing === "on" ? t("twoStep.codesLede") : `${t("twoStep.codesLede")} ${t("twoStep.oldCodesStop")}`}
          </p>
          <RecoveryCodes
            codes={codes}
            done={
              <Button kind="primary" onClick={held.onClose}>
                {t("signin:twoStep.codes.kept")}
              </Button>
            }
          />
        </>
      ) : proving ? (
        <Prove
          doing={doing}
          appWorks={!info.stopped && info.app_added != null}
          passkeys={props.passkeys}
          onProved={(answer) => {
            if (doing === "move" || doing === "add") setApp(answer as NewApp);
            else if (doing === "codes") {
              changed();
              setCodes((answer as { recovery_codes: string[] }).recovery_codes);
            } else {
              changed();
              props.onDone(t("twoStep.offNow"));
            }
          }}
        />
      ) : app ? (
        appStage(app)
      ) : fresh.error ? (
        <>
          <Problem error={asError(fresh.error)} retry={fresh.again} />
          <DialogFoot cancel={t("cancel")} />
        </>
      ) : fresh.app ? (
        appStage(fresh.app)
      ) : (
        <Skeleton className="h-44 w-full" />
      )}
    </Dialog>
  );
}

/** "1 Your app  2 Recovery codes", as turning it on goes. */
function StepsLine({ at }: { at: number }) {
  const { t } = useTranslation("account");
  const steps = [t("twoStep.stepApp"), t("twoStep.stepCodes")];
  return (
    <ol aria-label={t("twoStep.steps")} className="-mt-2 flex gap-4 text-sm text-muted">
      {steps.map((step, n) => (
        <li
          key={step}
          aria-current={n === at ? "step" : undefined}
          className={cx("flex items-center gap-1.5", n === at && "font-medium text-ink")}
        >
          <span aria-hidden className="grid size-[22px] place-items-center rounded-full bg-well text-2xs font-semibold">
            {n + 1}
          </span>
          {step}
        </li>
      ))}
    </ol>
  );
}

/**
 * The password and the second step, before a change: the app's code (a
 * recovery code works too), or, with the app stopped, a recovery code.
 */
function Prove(props: {
  doing: Doing;
  /** The app's code asked; else (passkeys only, or the app stopped) a recovery code. */
  appWorks: boolean;
  /** The account has passkeys that work, to use in place of a code. */
  passkeys: boolean;
  onProved: (answer: unknown) => void;
}) {
  const { t } = useTranslation(["account", "signin"]);
  const step = usePasskeyStep(props.passkeys);
  const [password, setPassword] = useState("");
  const [code, setCode] = useState("");
  const [problems, setProblems] = useState<{ password?: string; code?: string }>({});
  const prove = useMutation({
    mutationFn: (body: { password: string; code?: string; passkey?: PasskeyAnswer }) => {
      switch (props.doing) {
        case "move":
        case "add":
          return call(api.POST("/api/v1/account/two-step/app", { body }));
        case "codes":
          return call(api.POST("/api/v1/account/two-step/recovery-codes", { body }));
        default:
          return call(api.POST("/api/v1/account/two-step/off", { body }));
      }
    },
    onSuccess: props.onProved,
    onError: (error) => {
      if (wrongPassword(error)) setProblems({ password: (error as Failure).message });
      else {
        const wrong = codeProblem(error, !props.appWorks) ?? passkeyProblem(error);
        if (!wrong) return;
        setCode("");
        setProblems({ code: wrong });
      }
    },
  });
  // Without `reset`: a wait for too many wrong codes goes on.
  const [form, toError] = useErrorFocus({ error: prove.error, isPending: prove.isPending || step.busy });
  const wait = useLockedFor(prove.error, prove.reset);
  const other =
    prove.error && wait === null && !problems.password && !problems.code && !aboutProof(prove.error)
      ? prove.error
      : null;
  const missing = (withCode: boolean) => {
    const now = {
      password: password ? undefined : t("twoStep.enterPassword"),
      code:
        !withCode || sendable(code)
          ? undefined
          : props.appWorks
            ? t("signin:twoStep.sixDigits")
            : t("twoStep.enterRecovery"),
    };
    setProblems(now);
    if (!now.password && !now.code) return false;
    toError();
    return true;
  };
  const submit = (event: FormEvent) => {
    event.preventDefault();
    // Emptied and read-only for the wait, the code isn't what's missing.
    if (prove.isPending || step.busy || missing(wait === null) || wait !== null) return;
    step.clear();
    prove.mutate({ password, code: sendable(code) });
  };
  const usePasskey = () => {
    if (prove.isPending || step.busy || missing(false)) return;
    step.ask((passkey) => prove.mutate({ password, passkey }));
  };
  const line =
    props.doing === "move"
      ? props.appWorks
        ? t("twoStep.proveMove")
        : t("twoStep.proveStopped")
      : props.doing === "add"
        ? t("twoStep.proveAdd")
        : props.doing === "codes"
          ? t("twoStep.proveCodes")
          : props.passkeys
            ? t("twoStep.proveOffPasskeys")
            : t("twoStep.proveOff");
  const action =
    props.doing === "off"
      ? t("twoStep.turnItOff")
      : props.doing === "codes"
        ? t("twoStep.makeCodes")
        : t("twoStep.continue");
  return (
    <form ref={form} noValidate onSubmit={submit} className="flex flex-col gap-4">
      <p className="text-base text-ink-soft">{line}</p>
      <Field
        label={t("twoStep.yourPassword")}
        type="password"
        name="password"
        autoComplete="current-password"
        autoFocus
        value={password}
        error={problems.password}
        onChange={(event) => {
          setPassword(event.target.value);
          setProblems((was) => ({ ...was, password: undefined }));
        }}
      />
      <SecondStepPart
        appWorks={props.appWorks}
        passkey={{ ...step, onUse: usePasskey }}
        value={code}
        error={problems.code}
        locked={wait !== null}
        busy={prove.isPending}
        onChange={(value) => {
          setCode(value);
          setProblems((was) => ({ ...was, code: undefined }));
        }}
      />
      <div role="alert" className="empty:hidden">
        {wait !== null && <Notice tone="problem" live={false} title={lockedWords(wait)} />}
      </div>
      {other && <Problem error={asError(other)} />}
      <DialogFoot cancel={t("cancel")}>
        <Button
          type="submit"
          kind={props.doing === "off" ? "danger-fill" : "primary"}
          busy={prove.isPending && t("twoStep.checking")}
          aria-disabled={wait !== null || undefined}
        >
          {action}
        </Button>
      </DialogFoot>
    </form>
  );
}

/**
 * Turning it on with passkeys already: an authenticator app, or the
 * passkeys (naming them; not where passkeys don't work, saying where they do).
 */
function ChooseWay(props: { passkeys: Passkey[]; onChosen: (doing: Doing) => void; onClose: () => void }) {
  const { t } = useTranslation("account");
  const where = usePasskeysWhere();
  const [way, setWay] = useState("app");
  const names = props.passkeys.map((p) => p.name);
  return (
    <Dialog open onClose={props.onClose} title={t("twoStep.turnOnTitle")}>
      <form
        noValidate
        className="flex flex-col gap-5"
        onSubmit={(event) => {
          event.preventDefault();
          props.onChosen(way === "app" ? "on" : "passkeys");
        }}
      >
        <Choice
          legend={t("twoStep.chooseLegend")}
          value={way}
          onChange={setWay}
          autoFocus
          options={[
            { value: "app", label: t("twoStep.chooseApp"), line: t("twoStep.chooseAppLine") },
            {
              value: "passkeys",
              label: t("twoStep.choosePasskeys"),
              line: where?.usable ? t("twoStep.choosePasskeysLine", { names: orList(names) }) : where?.why,
              disabled: !where?.usable,
            },
          ]}
        />
        <DialogFoot cancel={t("cancel")}>
          <Button type="submit" kind="primary">
            {t("twoStep.continue")}
          </Button>
        </DialogFoot>
      </form>
    </Dialog>
  );
}

/** "MacBook or iPhone", as the language joins them. */
function orList(names: string[]): string {
  return new Intl.ListFormat(undefined, { type: "disjunction" }).format(names);
}

/**
 * Turning it on with passkeys alone: the password, then one of them, to
 * check it works; then the recovery codes.
 */
function OnWithPasskeys({ onDone }: { onDone: (said?: string) => void }) {
  const { t } = useTranslation(["account", "signin"]);
  const client = useQueryClient();
  const [password, setPassword] = useState("");
  const [problem, setProblem] = useState<string | undefined>();
  const browser = usePasskeyWindow();
  const [waiting, setWaiting] = useState(false);
  const [said, setSaid] = useState<string | null>(null);
  const [codes, setCodes] = useState<string[] | null>(null);
  const turnOn = useMutation({
    mutationFn: (body: { password: string; passkey: PasskeyAnswer }) =>
      call(api.POST("/api/v1/account/two-step/passkeys", { body })),
    onSuccess: (answer) => {
      void client.invalidateQueries({ queryKey: ownTwoStepQuery.queryKey });
      void client.invalidateQueries({ queryKey: meQuery.queryKey });
      setCodes(answer.recovery_codes);
    },
    onError: (error) => {
      if (wrongPassword(error)) setProblem((error as Failure).message);
      else setSaid(passkeyProblem(error) ?? null);
    },
  });
  const busy = waiting || turnOn.isPending;
  const [form, toError] = useErrorFocus({ error: turnOn.error, isPending: busy, reset: turnOn.reset });
  // Until it's sent, Cancel and Escape close it, and the browser's window with it: it isn't turned on.
  const held = useHeldOpen(turnOn.isPending, () => onDone(codes ? t("twoStep.onNow") : undefined));
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy) return;
    if (!password) {
      setProblem(t("twoStep.enterPassword"));
      return toError();
    }
    setProblem(undefined);
    setSaid(null);
    setWaiting(true);
    const signal = browser.open();
    try {
      const passkey = await provePasskey(signal);
      turnOn.mutate({ password, passkey });
    } catch (error) {
      if (signal.aborted) return;
      setSaid(
        canceled(error) ? t("signin:passkeys.noneUsedHere") : error instanceof Error ? error.message : String(error),
      );
    } finally {
      if (!signal.aborted) setWaiting(false);
    }
  };
  const other = turnOn.error && !problem && !said && !aboutProof(turnOn.error) ? turnOn.error : null;
  return (
    <Dialog
      key={held.key}
      open
      onClose={held.onClose}
      title={codes ? t("twoStep.onTitle") : t("twoStep.usePasskeysTitle")}
    >
      {codes ? (
        <>
          <p className="text-base text-ink-soft">{t("twoStep.codesLede")}</p>
          <RecoveryCodes
            codes={codes}
            done={
              <Button kind="primary" onClick={held.onClose}>
                {t("signin:twoStep.codes.kept")}
              </Button>
            }
          />
        </>
      ) : (
        <form ref={form} noValidate onSubmit={(event) => void submit(event)} className="flex flex-col gap-4">
          <p className="text-base text-ink-soft">{t("twoStep.usePasskeysLine")}</p>
          <Field
            label={t("twoStep.yourPassword")}
            type="password"
            name="password"
            autoComplete="current-password"
            autoFocus
            value={password}
            error={problem}
            onChange={(event) => {
              setPassword(event.target.value);
              setProblem(undefined);
            }}
          />
          {waiting && (
            <p role="status" className="flex items-center gap-2.5 text-base text-ink-soft">
              <Spinner />
              {t("signin:passkeys.waiting")}
            </p>
          )}
          {said && (
            <p role="alert" className="text-sm font-medium text-danger">
              {said}
            </p>
          )}
          {other && <Problem error={asError(other)} />}
          <DialogFoot cancel={t("cancel")} waits={turnOn.isPending}>
            <Button type="submit" kind="primary" busy={busy && t("twoStep.checking")}>
              {t("twoStep.continue")}
            </Button>
          </DialogFoot>
        </form>
      )}
    </Dialog>
  );
}
