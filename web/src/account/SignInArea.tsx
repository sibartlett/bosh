// Account → Sign-in, for the account's main profile: changing the
// password, which asks whether to sign out everywhere else (ticked); and
// single sign-on's links (sso/AccountSignIn), and the Tailscale user linked
// to it (./TailscalePart). An account with no password leads with the
// provider it signs in with, then a Password section that sets a first one
// after signing in again through the provider.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useRef, useState, type FormEvent, type ReactNode } from "react";
import { Trans, useTranslation } from "react-i18next";
import { api, call, Failure, type Me } from "../api";
import { t as tText } from "../i18n";
import { asError, Section } from "../settings/common";
import { NoPasswordSection, ProviderSection } from "../sso/AccountSignIn";
import { confirmAnswer, failedTrip, type Said } from "../sso/answers";
import { oidcWay, useArrival, waysQuery, type Arrival } from "../sso/data";
import { ownSignInQuery } from "./data";
import {
  Button,
  CheckRow,
  cx,
  Dialog,
  DialogFoot,
  DialogSave,
  Field,
  Icon,
  Notice,
  Problem,
  Skeleton,
  useErrorFocus,
} from "../ui";
import { AccountHead } from "./parts";
import { TailscalePart } from "./TailscalePart";
import { PasskeysSection } from "../passkeys/AccountSection";
import { TwoStepSection } from "../twoStep/AccountSection";
import { passkeyProblem, SecondStepPart, usePasskeyStep, type PasskeyAnswer } from "../twoStep/ProveStep";
import {
  codeProblem,
  lockedFor,
  lockedWords,
  ownTwoStepQuery,
  sendable,
  signInOptionsQuery,
  useCodeNowNeeded,
  useLockedFor,
} from "../twoStep/data";

/** Codes that come back from linking, whoever's trip it was. */
const LINKING = ["linked", "taken", "already_linked"];

export function SignInArea({ me }: { me: Me }) {
  const { t } = useTranslation("account");
  const own = useQuery(ownSignInQuery);
  const ways = useQuery(waysQuery);
  const way = oidcWay(ways.data);
  const arrival = useArrival(
    (a) =>
      a.purpose === "link" ||
      a.purpose === "password" ||
      a.purpose === "unlink" ||
      (!a.purpose && LINKING.includes(a.code)),
  );
  const [flash, setFlash] = useState<string | null>(null);
  const [choosing, setChoosing] = useState(false);
  // Back from the provider to set a first password: it's them, so the password is asked for now.
  useEffect(() => {
    if (arrival?.purpose === "password" && arrival.code === "confirmed") setChoosing(true);
    if (arrival?.code === "linked" && way) setFlash(t("sso.linkedNow", { provider: way.name }));
  }, [arrival, way?.name]);
  const link = own.data?.links.find((l) => l.provider === way?.provider);
  const confirming = arrival?.purpose === "password" || arrival?.purpose === "unlink";
  const confirmSaid = arrival && confirming ? confirmAnswer(arrival, way?.name, link?.name ?? me.account.name) : null;
  const linkSaid =
    arrival && !confirming ? linkAnswer(arrival, way?.name) : arrival?.purpose === "unlink" ? confirmSaid : null;
  const passwordSaid = arrival?.purpose === "password" ? confirmSaid : null;
  const password = own.data?.password ?? true;
  // Unread, it's said once here; Tailscale's section, reading it too, waits.
  const lost = own.error && !own.data;
  const provider = way && (
    <ProviderSection
      way={way}
      link={link}
      password={password}
      taken={arrival?.code === "taken"}
      unlinking={arrival?.purpose === "unlink" && arrival.code === "confirmed"}
      said={linkSaid}
      onDone={setFlash}
    />
  );
  return (
    <div className="flex flex-col gap-6">
      <AccountHead
        title={t("areas.sign-in.name")}
        line={
          <Trans
            ns="account"
            i18nKey={password || !way ? (me.account.two_step ? "signIn.lineWithCode" : "signIn.line") : "sso.line"}
            values={{ name: me.account.name, provider: way?.name }}
            components={{ name: <span className="font-mono" /> }}
          />
        }
      />
      <div role="status" className="empty:hidden">
        {flash && <Notice tone="good" title={flash} live={false} className="max-w-[44rem]" />}
      </div>
      {lost && <Problem error={own.error} retry={() => void own.refetch()} />}
      {own.isPending ? (
        <Skeleton className="h-64 w-full max-w-[44rem]" />
      ) : password ? (
        <>
          <PasswordPart me={me} />
          <TwoStepSection me={me} onDone={setFlash} />
          <PasskeysSection me={me} onDone={setFlash} />
          {provider}
          {!lost && <TailscalePart />}
        </>
      ) : (
        <>
          {/* It's how they sign in, so it leads. */}
          {provider}
          <NoPasswordSection way={way} said={passwordSaid} onDone={setFlash} />
          {!lost && <TailscalePart />}
        </>
      )}
      {choosing && (
        <FirstPassword
          name={me.account.name}
          onClose={() => setChoosing(false)}
          onDone={() => {
            setChoosing(false);
            setFlash(t("sso.passwordSet"));
          }}
        />
      )}
    </div>
  );
}

/** What linking's trip came back with, in the provider's section; linked is said at the top. */
function linkAnswer(arrival: Arrival, provider = tText("signin:sso.yourProvider")): Said | null {
  switch (arrival.code) {
    case "linked":
      return null;
    case "taken":
      return { tone: "problem", title: tText("account:sso.taken", { provider }) };
    case "already_linked":
      return { tone: "problem", title: tText("account:sso.alreadyLinked", { provider }) };
    default:
      return failedTrip(arrival.code, provider, tText("account:sso.notLinked"));
  }
}

/** A first password, once the provider has said it's them: nobody is signed out, as nothing was lost. */
function FirstPassword({ name, onClose, onDone }: { name: string; onClose: () => void; onDone: () => void }) {
  const { t } = useTranslation("account");
  const client = useQueryClient();
  const rulesId = useId();
  const [next, setNext] = useState("");
  const [problem, setProblem] = useState<string | undefined>();
  const [turnedDown, setTurnedDown] = useState<string | null>(null);
  const set = useMutation({
    mutationFn: (password: string) =>
      call(api.POST("/api/v1/account/password", { body: { current: "", new: password, sign_out_elsewhere: false } })),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: ["account"] });
      void client.invalidateQueries({ queryKey: ["me"] });
      onDone();
    },
    onError: (error, password) => {
      const refused = error instanceof Failure ? error.fields.password : undefined;
      if (refused) {
        setTurnedDown(password);
        setProblem(refused);
      }
    },
  });
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (set.isPending) return;
    const now = newPasswordProblem(next, name);
    setProblem(now);
    if (!now) set.mutate(next);
  };
  const other = set.error && !(set.error instanceof Failure && set.error.fields.password) ? set.error : null;
  return (
    <Dialog open onClose={onClose} title={t("sso.setPasswordTitle")} narrow editor={{ saving: set.isPending }}>
      <form noValidate onSubmit={submit} className="flex flex-col gap-4">
        <div>
          <Field
            label={t("signIn.new")}
            type="password"
            name="new"
            autoComplete="new-password"
            autoFocus
            value={next}
            error={problem}
            describedBy={rulesId}
            onChange={(event) => {
              setNext(event.target.value);
              setProblem(undefined);
            }}
          />
          <Rules id={rulesId} password={next} name={name} turnedDown={turnedDown} />
        </div>
        {other && <Problem error={asError(other)} />}
        <DialogFoot cancel={t("cancel")}>
          <DialogSave busy={set.isPending && t("sso.savingPassword")}>{t("sso.savePassword")}</DialogSave>
        </DialogFoot>
      </form>
    </Dialog>
  );
}

type Problems = { current?: string; new?: string; code?: string };

function PasswordPart({ me }: { me: Me }) {
  const { t } = useTranslation(["account", "signin"]);
  const name = me.account.name;
  // With two-step on, a change asks for the second step too: the app's code, a recovery code, or a passkey.
  const second = me.account.two_step;
  const twoStep = useQuery({ ...ownTwoStepQuery, enabled: second });
  const stopped = twoStep.data?.stopped ?? false;
  // Passkeys only, or the app stopped: a recovery code in place of the app's.
  const appWorks = !stopped && twoStep.data?.app_added != null;
  const step = usePasskeyStep(me.account.passkeys);
  const options = useQuery(signInOptionsQuery);
  const passwordOff = options.data?.password === false;
  const [code, setCode] = useState("");
  const client = useQueryClient();
  const codeField = useRef<HTMLInputElement>(null);
  const rulesId = useId();
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");
  const [out, setOut] = useState(true);
  const [problems, setProblems] = useState<Problems>({});
  const [turnedDown, setTurnedDown] = useState<string | null>(null);
  const [done, setDone] = useState<string | null>(null);
  const change = useMutation({
    networkMode: "always",
    mutationFn: (body: {
      current: string;
      new: string;
      sign_out_elsewhere: boolean;
      code?: string;
      passkey?: PasskeyAnswer;
    }) => call(api.POST("/api/v1/account/password", { body })),
    onMutate: () => setDone(null),
    onSuccess: (_answer, body) => {
      setCurrent("");
      setNext("");
      setCode("");
      setTurnedDown(null);
      setDone(body.sign_out_elsewhere ? t("signIn.changedOut") : t("signIn.changedStay"));
      void client.invalidateQueries({ queryKey: ["account"] });
      void client.invalidateQueries({ queryKey: ["me"] });
    },
    onError: (error, body) => {
      codeNowNeeded(error);
      if (!(error instanceof Failure) || error.status !== 422) return;
      // The new one refused says so for its field; a code, for its own; else the current one was wrong.
      const refused = error.fields.password;
      const wrongCode = codeProblem(error, !appWorks) ?? passkeyProblem(error);
      if (refused) {
        setTurnedDown(body.new);
        setProblems({ new: refused });
      } else if (wrongCode) {
        setCode("");
        setProblems({ code: wrongCode });
      } else setProblems({ current: error.message });
    },
  });
  const busy = change.isPending || step.busy;
  const codeNowNeeded = useCodeNowNeeded(codeField, second, busy);
  const wait = useLockedFor(change.error, change.reset, () => setCode(""));
  const [form, toError] = useErrorFocus({ error: change.error, isPending: busy, reset: change.reset });
  /** What's missing before it's sent: the second step only when it's a code. */
  const missing = (withCode: boolean) => {
    const now: Problems = {
      current: current ? undefined : t("signIn.enterCurrent"),
      new: newPasswordProblem(next, name),
      code:
        !withCode || !second || sendable(code)
          ? undefined
          : appWorks
            ? t("signin:twoStep.sixDigits")
            : t("twoStep.enterRecovery"),
    };
    setProblems(now);
    if (!now.current && !now.new && !now.code) return false;
    toError();
    return true;
  };
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    // Emptied and read-only for the wait, the code isn't what's missing.
    if (busy || missing(wait === null) || wait !== null) return;
    step.clear();
    change.mutate({ current, new: next, sign_out_elsewhere: out, ...(second ? { code: sendable(code) } : {}) });
  };
  const usePasskey = () => {
    if (busy || missing(false)) return;
    step.ask((passkey) => change.mutate({ current, new: next, sign_out_elsewhere: out, passkey }));
  };
  const other =
    change.error &&
    lockedFor(change.error) === null &&
    !(change.error instanceof Failure && change.error.status === 422)
      ? change.error
      : null;
  return (
    <Section id="sign-in-password" title={t("signIn.password")}>
      {passwordOff && (
        <p className="max-w-[36rem] text-base [text-wrap:pretty] text-ink-soft">
          {me.profile.role === "owner" ? t("signIn.offOwner") : t("signIn.off")}
        </p>
      )}
      <form ref={form} noValidate onSubmit={submit} className="flex max-w-[29rem] flex-col gap-4">
        <Field
          label={t("signIn.current")}
          type="password"
          name="current"
          autoComplete="current-password"
          value={current}
          readOnly={change.isPending}
          error={problems.current}
          onChange={(event) => {
            setCurrent(event.target.value);
            if (problems.current) setProblems({ ...problems, current: undefined });
          }}
        />
        {second && (
          <SecondStepPart
            fieldRef={codeField}
            appWorks={appWorks}
            passkey={{ ...step, onUse: usePasskey }}
            value={code}
            error={problems.code}
            locked={wait !== null}
            busy={change.isPending}
            onChange={(value) => {
              setCode(value);
              if (problems.code) setProblems({ ...problems, code: undefined });
            }}
          />
        )}
        <div>
          <Field
            label={t("signIn.new")}
            type="password"
            name="new"
            autoComplete="new-password"
            value={next}
            readOnly={change.isPending}
            error={problems.new}
            describedBy={rulesId}
            onChange={(event) => {
              setNext(event.target.value);
              if (problems.new) setProblems({ ...problems, new: undefined });
            }}
          />
          <Rules id={rulesId} password={next} name={name} turnedDown={turnedDown} />
        </div>
        <CheckRow
          label={t("signIn.signOutElsewhere")}
          hint={t("signIn.signOutElsewhereHint")}
          checked={out}
          off={change.isPending}
          onChange={setOut}
        />
        <div role="status" className="empty:absolute">
          {done && <Notice tone="good" live={false} title={done} />}
        </div>
        <div role="alert" className="empty:hidden">
          {wait !== null && <Notice tone="problem" live={false} title={lockedWords(wait)} />}
        </div>
        {other && <Problem error={asError(other)} />}
        <div>
          <Button
            type="submit"
            kind="primary"
            busy={change.isPending && t("signIn.changing")}
            aria-disabled={wait !== null || undefined}
          >
            {t("signIn.change")}
          </Button>
        </div>
      </form>
    </Section>
  );
}

type Mark = "met" | "failed" | "";

/** The password's rules, ticked off as it's typed; "common" only the server can say. */
function Rules(props: { id: string; password: string; name: string; turnedDown: string | null }) {
  const { t } = useTranslation("account");
  const chars = [...props.password].length;
  const length: Mark = !chars ? "" : chars > 256 ? "failed" : chars >= 8 ? "met" : "";
  const notName: Mark = !chars
    ? ""
    : props.name.trim() && props.password.trim().toLowerCase() === props.name.trim().toLowerCase()
      ? "failed"
      : "met";
  const common: Mark = props.password && props.password === props.turnedDown ? "failed" : "";
  return (
    <ul id={props.id} aria-label={t("signIn.rules.label")} className="mt-2 grid gap-1 text-sm text-muted">
      <Rule mark={length}>{chars > 256 ? t("signIn.rules.atMost") : t("signIn.rules.atLeast")}</Rule>
      <Rule mark={notName}>{t("signIn.rules.notName")}</Rule>
      <Rule mark={common}>{t("signIn.rules.notCommon")}</Rule>
    </ul>
  );
}

function Rule({ mark, children }: { mark: Mark; children: ReactNode }) {
  const { t } = useTranslation("account");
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
        <Icon name="minus" className="size-4" />
      )}
      <span>
        <span className="sr-only">
          {mark === "met" ? `${t("signIn.rules.done")} ` : mark === "failed" ? `${t("signIn.rules.notYet")} ` : ""}
        </span>
        {children}
      </span>
    </li>
  );
}

/** What's wrong with a new password before it's sent: none, too short or long (in characters), or the name. */
function newPasswordProblem(next: string, name: string): string | undefined {
  const chars = [...next].length;
  if (!next) return tText("account:signIn.enterNew");
  if (chars < 8) return tText("account:signIn.useAtLeast");
  if (chars > 256) return tText("account:signIn.useAtMost");
  if (next.trim().toLowerCase() === name.trim().toLowerCase()) return tText("account:signIn.notTheName");
  return undefined;
}
