// Account → Sign-in → Two-step sign-in (DESIGN.md#signing-in-safely,
// mockups/web/sign-in-safety.js `twoStepSection`): off, with Turn on…; on,
// with when the app was set up, the recovery codes left, and Move to
// another app…, New recovery codes… and Turn off… (not while the server
// requires it). The app stopped after 100 wrong codes says someone may know
// the password, and Set up your app again… leads. Each change but turning
// it on asks for the password and the second step first.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useRef, useState, type FormEvent, type ReactNode } from "react";
import { Trans, useTranslation } from "react-i18next";
import { Link } from "react-router";
import { api, call, Failure, isAdmin, type Me } from "../api";
import { useHeldOpen } from "../account/parts";
import { when } from "../format";
import { Section } from "../settings/common";
import { meQuery } from "../signin/session";
import { Badge, Button, cx, Dialog, DialogCancel, Field, Notice, Problem, Skeleton, asError } from "../ui";
import { CodeField } from "./CodeField";
import {
  codeProblem,
  lockedFor,
  lockedWords,
  ownTwoStepQuery,
  sendable,
  wrongPassword,
  type NewApp,
  type TwoStep,
} from "./data";
import { RecoveryCodes } from "./RecoveryCodes";
import { AppForm, newAppQuery } from "./SetUp";

/** What's being changed: turning it on, moving to another app, new recovery codes, or turning it off. */
type Doing = "on" | "move" | "codes" | "off";

/** Fewer than this many recovery codes left, and new ones are asked for. */
const LOW = 3;

export function TwoStepSection({ me, onDone }: { me: Me; onDone: (said: string) => void }) {
  const { t } = useTranslation("account");
  const own = useQuery(ownTwoStepQuery);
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
        <On info={s} onDo={setDoing} />
      ) : (
        <Off offer={isAdmin(me) && me.account.two_step_offer} onDo={setDoing} />
      )}
      {doing && s && <Change doing={doing} info={s} onDone={done} />}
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

function On({ info, onDo }: { info: TwoStep; onDo: (doing: Doing) => void }) {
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
        <dt className="text-ink-soft">{t("twoStep.codes")}</dt>
        <dd>{t("twoStep.codesLeft", { count: left })}</dd>
      </dl>
      <div className="flex flex-wrap gap-3">
        <Button kind={info.stopped ? "primary" : "secondary"} onClick={() => onDo("move")}>
          {info.stopped ? t("twoStep.setUpAgain") : t("twoStep.move")}
        </Button>
        <Button kind={low ? "primary" : "secondary"} onClick={() => onDo("codes")}>
          {t("twoStep.newCodes")}
        </Button>
        {!info.required && (
          <Button kind="quiet" className="text-danger! hover:underline" onClick={() => onDo("off")}>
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
            qc: <Link to="/account/quick-connect" className="font-medium text-primary-strong hover:underline" />,
            apps: <Link to="/account/apps" className="font-medium text-primary-strong hover:underline" />,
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
function Change(props: { doing: Doing; info: TwoStep; onDone: (said?: string) => void }) {
  const { t } = useTranslation(["account", "signin"]);
  const client = useQueryClient();
  const { doing, info } = props;
  // Turning it on starts with the app; anything else with proving it's them.
  const [app, setApp] = useState<NewApp | null>(null);
  const [codes, setCodes] = useState<string[] | null>(null);
  const [proving, setProving] = useState(doing !== "on");
  const changed = () => {
    void client.invalidateQueries({ queryKey: ownTwoStepQuery.queryKey });
    void client.invalidateQueries({ queryKey: meQuery.queryKey });
  };
  const fresh = useQuery({ ...newAppQuery, enabled: doing === "on" });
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
        : doing === "codes"
          ? t("twoStep.newCodesTitle")
          : t("twoStep.turnOffTitle");
  const cancel = <DialogCancel kind="quiet">{t("cancel")}</DialogCancel>;
  const appStage = (shown: NewApp) => (
    <>
      <p className="text-base text-ink-soft">{t("twoStep.scan")}</p>
      <AppForm
        app={shown}
        submit={t("twoStep.check")}
        codeHint={doing === "move" ? t("twoStep.oldStops") : undefined}
        cancel={cancel}
        onSet={(answer) => {
          changed();
          if (answer.recovery_codes) setCodes(answer.recovery_codes);
          else props.onDone(info.stopped ? t("twoStep.setUpAgainDone") : t("twoStep.moved"));
        }}
        onStartAgain={() => {
          if (doing === "on") void client.resetQueries({ queryKey: newAppQuery.queryKey });
          else {
            setApp(null);
            setProving(true);
          }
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
          stopped={info.stopped}
          cancel={cancel}
          onProved={(answer) => {
            if (doing === "move") {
              setApp(answer as NewApp);
              setProving(false);
            } else if (doing === "codes") {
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
          <Problem error={asError(fresh.error)} retry={() => void fresh.refetch()} />
          <div className="flex justify-end">{cancel}</div>
        </>
      ) : fresh.data ? (
        appStage(fresh.data)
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
function Prove(props: { doing: Doing; stopped: boolean; cancel: ReactNode; onProved: (answer: unknown) => void }) {
  const { t } = useTranslation(["account", "signin"]);
  const form = useRef<HTMLFormElement>(null);
  const [password, setPassword] = useState("");
  const [code, setCode] = useState("");
  const [problems, setProblems] = useState<{ password?: string; code?: string }>({});
  const prove = useMutation({
    mutationFn: (body: { password: string; code: string }) => {
      switch (props.doing) {
        case "move":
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
        const wrong = codeProblem(error, props.stopped);
        if (!wrong) return;
        setCode("");
        setProblems({ code: wrong });
      }
      requestAnimationFrame(() => form.current?.querySelector<HTMLInputElement>("[aria-invalid=true]")?.focus());
    },
  });
  const wait = lockedFor(prove.error);
  const other = prove.error && wait === null && !problems.password && !problems.code ? prove.error : null;
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (prove.isPending) return;
    const now = {
      password: password ? undefined : t("twoStep.enterPassword"),
      code: sendable(code) ? undefined : props.stopped ? t("twoStep.enterRecovery") : t("signin:twoStep.sixDigits"),
    };
    setProblems(now);
    if (now.password || now.code) {
      requestAnimationFrame(() => form.current?.querySelector<HTMLInputElement>("[aria-invalid=true]")?.focus());
      return;
    }
    prove.mutate({ password, code: sendable(code) });
  };
  const line =
    props.doing === "move"
      ? props.stopped
        ? t("twoStep.proveStopped")
        : t("twoStep.proveMove")
      : props.doing === "codes"
        ? t("twoStep.proveCodes")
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
      <CodeField
        label={props.stopped ? t("signin:twoStep.recoveryLabel") : t("signin:twoStep.appLabel")}
        hint={props.stopped ? undefined : t("twoStep.recoveryWorks")}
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
      <div className="flex flex-wrap justify-end gap-3">
        {props.cancel}
        <Button
          type="submit"
          kind={props.doing === "off" ? "danger-fill" : "primary"}
          busy={prove.isPending && t("twoStep.checking")}
          aria-disabled={wait !== null || undefined}
        >
          {action}
        </Button>
      </div>
    </form>
  );
}
