// Account → Sign-in → Passkeys (DESIGN.md#signing-in-safely, "Passkeys";
// mockups/web/sign-in-safety.js `passkeysSection`): one line on what they
// are, a row each (its name, when it was added and last used, Rename… and
// Remove…), and Add a passkey… with how many of 10. Elsewhere than the
// address passkeys belong to, a line says where to open Bosh in place of
// the button; the list stays, as removing works anywhere. One made at a
// name passkeys no longer belong to says so, with Remove only.
import { useIsMutating, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState, type FormEvent, type RefObject } from "react";
import { useTranslation } from "react-i18next";
import { api, call, Failure, mayBeDone, type Me } from "../api";
import { browserOf } from "../account/data";
import { when } from "../format";
import { fieldError, Section } from "../settings/common";
import { meQuery } from "../signin/session";
import { useDroppedOnSwitch } from "../ui/backOut";
import {
  codeProblem,
  lockedFor,
  lockedWords,
  ownTwoStepQuery,
  sendable,
  useCodeNowNeeded,
  useLockedFor,
  wrongPassword,
  type TwoStep,
} from "../twoStep/data";
import { passkeyProblem, SecondStepPart, usePasskeyStep, type PasskeyAnswer } from "../twoStep/ProveStep";
import { RecoveryCodes } from "../twoStep/RecoveryCodes";
import {
  asError,
  AskFirst,
  Button,
  Dialog,
  DialogFoot,
  DialogSave,
  Field,
  Icon,
  Notice,
  Problem,
  Skeleton,
  Spinner,
  useErrorFocus,
  useSent,
} from "../ui";
import {
  addedAllTheSame,
  ownPasskeysQuery,
  PASSKEYS_AT_MOST,
  turnedDown,
  usePasskeysWhere,
  working,
  type OwnPasskeys,
  type Passkey,
} from "./data";
import { forgetPasskey, makePasskey } from "./webauthn";
import { usePasskeyWindow } from "./window";
import { OpenAt } from "../address/Addresses";

/** The key of adding one, and of proving who it is first: once sent, the dialog waits for the answer. */
const ADDING = ["add a passkey"];

export function PasskeysSection({ me, onDone }: { me: Me; onDone: (said: string) => void }) {
  const { t } = useTranslation(["account", "signin"]);
  const own = useQuery(ownPasskeysQuery);
  const twoStep = useQuery(ownTwoStepQuery);
  const where = usePasskeysWhere();
  const [adding, setAdding] = useState(false);
  const [renaming, setRenaming] = useState<Passkey | null>(null);
  const [removing, setRemoving] = useState<Passkey | null>(null);
  const addButton = useRef<HTMLButtonElement>(null);
  const list = own.data?.passkeys ?? [];
  const n = list.length;
  const most = own.data?.at_most ?? PASSKEYS_AT_MOST;
  const full = n >= most;
  return (
    <Section id="sign-in-passkeys" title={t("passkeys.title")}>
      <p className="max-w-[36rem] text-base [text-wrap:pretty] text-ink-soft">{t("passkeys.line")}</p>
      {where?.why && (
        <p className="flex max-w-[36rem] items-start gap-2.5 rounded-md bg-well px-4 py-3 text-base [text-wrap:pretty]">
          <Icon name="passkey" className="mt-0.5 size-5 text-ink-soft" />
          {where.plain ? (
            <span>
              {t("signin:passkeys.needAddress")} <OpenAt url={where.where?.address} />
            </span>
          ) : (
            <span>{where.why}</span>
          )}
        </p>
      )}
      {own.error && !own.data ? (
        <Problem error={asError(own.error)} retry={() => void own.refetch()} />
      ) : !own.data ? (
        <Skeleton className="h-24 w-full" />
      ) : (
        <>
          {n > 0 && (
            <ul className="w-full border-t border-line">
              {list.map((p) => (
                <Row key={p.id} passkey={p} onRename={() => setRenaming(p)} onRemove={() => setRemoving(p)} />
              ))}
            </ul>
          )}
          {where?.usable && (
            <div className="flex flex-col items-start gap-1.5">
              <Button
                ref={addButton}
                kind="secondary"
                icon="plus"
                aria-disabled={full || undefined}
                aria-describedby="passkeys-room"
                onClick={() => !full && setAdding(true)}
              >
                {t("passkeys.add")}
              </Button>
              <p id="passkeys-room" className="text-sm text-muted">
                {full ? t("passkeys.full", { most }) : t("passkeys.room", { count: n, most })}
              </p>
            </div>
          )}
        </>
      )}
      {adding && twoStep.data !== undefined && (
        <Adding
          me={me}
          info={twoStep.data}
          onClose={() => setAdding(false)}
          onDone={(said) => {
            setAdding(false);
            onDone(said);
          }}
        />
      )}
      {renaming && (
        <NameDialog
          passkey={renaming}
          onClose={() => setRenaming(null)}
          onDone={(said) => {
            setRenaming(null);
            onDone(said);
          }}
        />
      )}
      {removing && (
        <Remove
          passkey={removing}
          info={twoStep.data}
          working={working(own.data).length}
          onClose={() => setRemoving(null)}
          onDone={(said) => {
            setRemoving(null);
            onDone(said);
          }}
        />
      )}
    </Section>
  );
}

function Row({ passkey, onRename, onRemove }: { passkey: Passkey; onRename: () => void; onRemove: () => void }) {
  const { t } = useTranslation("account");
  const line = !passkey.works
    ? t("passkeys.madeElsewhere", { name: passkey.made_at })
    : `${t("passkeys.added", { when: when(passkey.added) })} · ${
        passkey.here
          ? t("passkeys.usedHere")
          : passkey.last_used
            ? t("passkeys.lastUsed", { when: when(passkey.last_used) })
            : t("passkeys.notUsed")
      }`;
  return (
    <li className="flex flex-wrap items-center gap-x-3.5 gap-y-2 border-b border-line py-4">
      <Icon name="passkey" className="size-6 shrink-0 text-ink-soft" />
      <span className="flex min-w-0 flex-1 basis-56 flex-col gap-0.5">
        <strong className="font-medium break-words">{passkey.name}</strong>
        <small className="text-sm text-muted">{line}</small>
      </span>
      <span className="flex flex-wrap gap-1 max-sm:ml-[2.375rem]">
        {passkey.works && (
          <Button kind="quiet" aria-label={t("passkeys.renameNamed", { name: passkey.name })} onClick={onRename}>
            {t("passkeys.rename")}
          </Button>
        )}
        <Button kind="quiet" aria-label={t("passkeys.removeNamed", { name: passkey.name })} onClick={onRemove}>
          {t("passkeys.remove")}
        </Button>
      </span>
    </li>
  );
}

/** The name a new passkey starts with: this browser and system, as Sessions name them. */
export function guessName(): string {
  return browserOf(globalThis.navigator?.userAgent ?? "").name;
}

type Stage =
  | { kind: "prove" }
  | { kind: "waiting" }
  /** None was made, or, `lost`, the browser made one the server doesn't have. */
  | { kind: "none"; lost?: boolean }
  | { kind: "name"; credential: PasskeyAnswer };

/**
 * Adding a passkey: the password (and second step), then the browser's own
 * window, then naming it. Canceled or timed out, "No passkey was made",
 * with Try again.
 */
function Adding(props: { me: Me; info: TwoStep; onClose: () => void; onDone: (said: string) => void }) {
  const { t } = useTranslation(["account", "signin"]);
  const [stage, setStage] = useState<Stage>({ kind: "prove" });
  const [codes, setCodes] = useState<{ codes: string[]; said: string } | null>(null);
  // The options stay good for a while, so Try again needn't ask for the password again.
  const [options, setOptions] = useState<unknown>(null);
  /** The passkey being named, while it's known to be only in the browser: gone unsaved, it's forgotten there. */
  const unkept = useRef<(() => void) | null>(null);
  useEffect(() => () => unkept.current?.(), []);
  // Naming the first may turn two-step on, with recovery codes shown only then: the dialog waits for them.
  const sending = useIsMutating({ mutationKey: ADDING }) > 0;
  // Closed with the dialog: a passkey made all the same is never added.
  const browser = usePasskeyWindow();
  const make = async (options: unknown) => {
    setOptions(options);
    setStage({ kind: "waiting" });
    const signal = browser.open();
    try {
      const credential = await makePasskey(options, signal);
      unkept.current = () => forgetPasskey(options, credential);
      setStage({ kind: "name", credential });
    } catch {
      if (signal.aborted) return;
      // Closed, timed out, or refused by the browser (one it has already): none was made.
      setStage({ kind: "none" });
    }
  };
  const title =
    codes !== null
      ? t("twoStep.onTitle")
      : stage.kind === "prove"
        ? t("passkeys.addTitle")
        : stage.kind === "name"
          ? t("passkeys.nameTitle")
          : stage.kind === "none"
            ? stage.lost
              ? t("passkeys.lostTitle")
              : t("passkeys.noneTitle")
            : t("passkeys.addingTitle");
  return (
    <Dialog open held={sending} onClose={props.onClose} title={title}>
      {codes ? (
        <>
          <p className="text-base text-ink-soft">{t("twoStep.codesLede")}</p>
          <RecoveryCodes
            codes={codes.codes}
            done={
              <Button kind="primary" onClick={() => props.onDone(codes.said)}>
                {t("signin:twoStep.codes.kept")}
              </Button>
            }
          />
        </>
      ) : stage.kind === "prove" ? (
        <ProveToAdd me={props.me} info={props.info} onProved={(options) => void make(options)} />
      ) : stage.kind === "waiting" ? (
        <>
          <p className="flex items-center gap-2.5 text-base text-ink-soft" role="status">
            <Spinner />
            {t("passkeys.waitingBrowser")}
          </p>
          <DialogFoot cancel={t("cancel")} />
        </>
      ) : stage.kind === "none" ? (
        <>
          <p className="text-base text-ink-soft">{stage.lost ? t("passkeys.lostLine") : t("passkeys.noneLine")}</p>
          <DialogFoot cancel={t("passkeys.close")}>
            <Button
              kind="primary"
              autoFocus
              onClick={() => (options === null ? setStage({ kind: "prove" }) : void make(options))}
            >
              {t("passkeys.tryAgain")}
            </Button>
          </DialogFoot>
        </>
      ) : (
        <NameForm
          credential={stage.credential}
          twoStepOn={props.me.account.two_step}
          unkept={unkept}
          onAdded={(said, recovery) => (recovery ? setCodes({ codes: recovery, said }) : props.onDone(said))}
          onGone={(lost) => {
            // The server forgot the options: Try again starts over.
            unkept.current?.();
            unkept.current = null;
            setOptions(null);
            setStage({ kind: "none", lost });
          }}
        />
      )}
    </Dialog>
  );
}

/** The password, and the second step where two-step is on, before the browser makes a passkey. */
function ProveToAdd(props: { me: Me; info: TwoStep; onProved: (options: unknown) => void }) {
  const { t } = useTranslation(["account", "signin"]);
  const second = props.me.account.two_step;
  const codeField = useRef<HTMLInputElement>(null);
  const appWorks = props.info.app_added != null && !props.info.stopped;
  const step = usePasskeyStep(props.me.account.passkeys);
  const [password, setPassword] = useState("");
  const [code, setCode] = useState("");
  const [problems, setProblems] = useState<{ password?: string; code?: string }>({});
  const ask = useMutation({
    mutationKey: ADDING,
    networkMode: "always",
    mutationFn: (body: { password: string; code?: string; passkey?: PasskeyAnswer }) =>
      call(api.POST("/api/v1/account/passkeys/options", { body })),
    onSuccess: props.onProved,
    onError: (error) => {
      codeNowNeeded(error);
      if (wrongPassword(error)) setProblems({ password: (error as Failure).message });
      else {
        const wrong = codeProblem(error, !appWorks) ?? passkeyProblem(error);
        if (!wrong) return;
        setCode("");
        setProblems({ code: wrong });
      }
    },
  });
  const [form, toError] = useErrorFocus({ error: ask.error, isPending: ask.isPending || step.busy, reset: ask.reset });
  const codeNowNeeded = useCodeNowNeeded(codeField, second, ask.isPending || step.busy);
  const wait = useLockedFor(ask.error, ask.reset, () => setCode(""));
  const other =
    ask.error &&
    lockedFor(ask.error) === null &&
    !problems.password &&
    !problems.code &&
    !(ask.error instanceof Failure && ask.error.status === 422)
      ? ask.error
      : null;
  /** What's missing before it's sent: the second step only when it's a code. */
  const missing = (withCode: boolean) => {
    const now = {
      password: password ? undefined : t("twoStep.enterPassword"),
      code:
        !withCode || !second || sendable(code)
          ? undefined
          : appWorks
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
    if (ask.isPending || step.busy || missing(wait === null) || wait !== null) return;
    step.clear();
    ask.mutate({ password, ...(second ? { code: sendable(code) } : {}) });
  };
  const usePasskey = () => {
    if (ask.isPending || step.busy || missing(false)) return;
    step.ask((passkey) => ask.mutate({ password, passkey }));
  };
  return (
    <form ref={form} noValidate onSubmit={submit} className="flex flex-col gap-4">
      <p className="text-base text-ink-soft">{t("passkeys.addLine")}</p>
      <Field
        label={t("twoStep.yourPassword")}
        type="password"
        name="password"
        autoComplete="current-password"
        autoFocus
        value={password}
        readOnly={ask.isPending}
        error={problems.password}
        onChange={(event) => {
          setPassword(event.target.value);
          setProblems((was) => ({ ...was, password: undefined }));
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
          busy={ask.isPending}
          onChange={(value) => {
            setCode(value);
            setProblems((was) => ({ ...was, code: undefined }));
          }}
        />
      )}
      <div role="alert" className="empty:hidden">
        {wait !== null && <Notice tone="problem" live={false} title={lockedWords(wait)} />}
      </div>
      {other && <Problem error={asError(other)} />}
      <DialogFoot cancel={t("cancel")} waits={ask.isPending}>
        <Button
          type="submit"
          kind="primary"
          busy={ask.isPending && t("twoStep.checking")}
          aria-disabled={wait !== null || undefined}
        >
          {t("twoStep.continue")}
        </Button>
      </DialogFoot>
    </form>
  );
}

/**
 * Naming the passkey just made, then adding it: Save. Its answer lost, it
 * may have been added all the same: the list is read again, now and before
 * each Save after, and it's done if it's there, named as it is by then.
 */
function NameForm(props: {
  credential: PasskeyAnswer;
  twoStepOn: boolean;
  /** Forgets it in the browser; none once the server may have it. */
  unkept: RefObject<(() => void) | null>;
  onAdded: (said: string, recoveryCodes: string[] | null) => void;
  /** The server doesn't take it any more; `lost`, its answer to a Save before was, and it isn't in the list. */
  onGone: (lost: boolean) => void;
}) {
  const { t } = useTranslation("account");
  const client = useQueryClient();
  const [name, setName] = useState(guessName);
  const [problem, setProblem] = useState<string | undefined>();
  const sent = useSent({ name });
  // To tell it from those there already, should its answer be lost.
  const [before] = useState(() => client.getQueryData<OwnPasskeys>(ownPasskeysQuery.queryKey)?.passkeys ?? []);
  /** The names it was sent with, for want of an answer. */
  const unanswered = useRef<string[]>([]);
  const found = async (named: string) => {
    if (!unanswered.current.length) return null;
    const passkey = await addedAllTheSame(unanswered.current, before);
    if (!passkey) return null;
    if (passkey.name !== named) await renamePasskey(passkey.id, named);
    return { passkey: { ...passkey, name: named }, recovery_codes: null };
  };
  const readAgain = () => {
    for (const { queryKey } of [ownPasskeysQuery, ownTwoStepQuery, meQuery])
      void client.invalidateQueries({ queryKey });
  };
  const add = useMutation({
    mutationKey: ADDING,
    networkMode: "always",
    mutationFn: async (named: string) => {
      const already = await found(named);
      if (already) return already;
      const forget = props.unkept.current;
      props.unkept.current = null;
      try {
        return await call(
          api.POST("/api/v1/account/passkeys", { body: { credential: props.credential, name: named } }),
        );
      } catch (error) {
        if (turnedDown(error)) props.unkept.current = forget;
        if (mayBeDone(error)) {
          unanswered.current.push(named);
          // Not read either, why it wasn't answered is what's said.
          const added = await found(named).catch(() => null);
          if (added) return added;
        } else if (isGone(error)) {
          // The answer before was lost, and it was added after the list was read.
          const added = await found(named);
          if (added) return added;
        }
        throw error;
      }
    },
    onSuccess: (answer) => {
      readAgain();
      const on = props.twoStepOn || !!answer.recovery_codes;
      props.onAdded(
        `${t("passkeys.addedNow", { name: answer.passkey.name })} ${on ? t("passkeys.addedOn") : t("passkeys.addedOff")}`,
        answer.recovery_codes ?? null,
      );
    },
    onError: (error) => {
      const gone = isGone(error);
      // Its answer lost, or that of the try before, it may be in the list all the same.
      if (gone || !turnedDown(error)) readAgain();
      if (gone) props.onGone(unanswered.current.length > 0);
    },
  });
  // Made in the browser, the server still to be told of it.
  useDroppedOnSwitch(!add.isPending && !add.isSuccess);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (add.isPending) return;
    if (!name.trim()) {
      setProblem(t("passkeys.giveName"));
      return toError();
    }
    setProblem(undefined);
    sent.send();
    add.mutate(name.trim());
  };
  const [form, toError] = useErrorFocus(add);
  const refused = fieldError(add.error, "name");
  // A name changed since it was sent isn't the one refused: why is said, and the field isn't marked.
  const marked = sent.changed("name") ? undefined : refused;
  return (
    <form ref={form} noValidate onSubmit={submit} className="flex flex-col gap-4">
      <Field
        label={t("passkeys.name")}
        name="passkey-name"
        autoComplete="off"
        maxLength={50}
        autoFocus
        onFocus={(event) => event.target.select()}
        hint={t("passkeys.nameHint")}
        value={name}
        error={problem ?? marked}
        onChange={(event) => {
          setName(event.target.value);
          setProblem(undefined);
          if (refused) add.reset();
        }}
      />
      {add.error && !marked && <Problem error={asError(add.error)} />}
      {add.error && unanswered.current.length > 0 && (
        <p className="text-base text-ink-soft">{t("passkeys.maybeAdded")}</p>
      )}
      <DialogFoot>
        <Button type="submit" kind="primary" busy={add.isPending && t("passkeys.saving")}>
          {t("passkeys.save")}
        </Button>
      </DialogFoot>
    </form>
  );
}

/** Whether the server doesn't have what the passkey was made from any more: used already, or too long ago. */
const isGone = (error: unknown) =>
  error instanceof Failure && error.code === "passkey_refused" && error.reason === "gone";

const renamePasskey = (id: string, name: string) =>
  call(api.PATCH("/api/v1/account/passkeys/{id}", { params: { path: { id } }, body: { name } }));

/** Renaming a passkey. */
function NameDialog(props: { passkey: Passkey; onClose: () => void; onDone: (said: string) => void }) {
  const { t } = useTranslation("account");
  const client = useQueryClient();
  const [name, setName] = useState(props.passkey.name);
  const [problem, setProblem] = useState<string | undefined>();
  const sent = useSent({ name });
  const rename = useMutation({
    mutationFn: (named: string) => renamePasskey(props.passkey.id, named),
    onSuccess: (_answer, named) => {
      void client.invalidateQueries({ queryKey: ownPasskeysQuery.queryKey });
      props.onDone(t("passkeys.renamedNow", { name: named }));
    },
  });
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (rename.isPending) return;
    if (!name.trim()) return setProblem(t("passkeys.giveName"));
    setProblem(undefined);
    sent.send();
    rename.mutate(name.trim());
  };
  const refused = fieldError(rename.error, "name");
  // A name changed since it was sent isn't the one refused: why is said, and the field isn't marked.
  const marked = sent.changed("name") ? undefined : refused;
  return (
    <Dialog
      open
      onClose={props.onClose}
      title={t("passkeys.renameTitle", { name: props.passkey.name })}
      editor={{ saving: rename.isPending }}
      narrow
    >
      <form noValidate onSubmit={submit} className="flex flex-col gap-4">
        <Field
          label={t("passkeys.name")}
          name="passkey-name"
          autoComplete="off"
          maxLength={50}
          autoFocus
          onFocus={(event) => event.target.select()}
          hint={t("passkeys.nameHint")}
          value={name}
          error={problem ?? marked}
          onChange={(event) => {
            setName(event.target.value);
            setProblem(undefined);
            if (refused) rename.reset();
          }}
        />
        {rename.error && !marked && <Problem error={asError(rename.error)} />}
        <DialogFoot cancel={t("cancel")}>
          <DialogSave busy={rename.isPending && t("passkeys.saving")}>{t("passkeys.save")}</DialogSave>
        </DialogFoot>
      </form>
    </Dialog>
  );
}

/**
 * Removing a passkey, asked first. The last of an account whose only
 * second step is passkeys can't go until another is added, or two-step is
 * turned off.
 */
function Remove(props: {
  passkey: Passkey;
  info: TwoStep | undefined;
  working: number;
  onClose: () => void;
  onDone: (said: string) => void;
}) {
  const { t } = useTranslation("account");
  const client = useQueryClient();
  const { passkey, info } = props;
  const last = !!info?.on && info.app_added == null && passkey.works && props.working === 1;
  const remove = useMutation({
    mutationFn: () => call(api.DELETE("/api/v1/account/passkeys/{id}", { params: { path: { id: passkey.id } } })),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: ownPasskeysQuery.queryKey });
      void client.invalidateQueries({ queryKey: meQuery.queryKey });
      props.onDone(t("passkeys.removedNow", { name: passkey.name }));
    },
  });
  const stays = last || (remove.error instanceof Failure && remove.error.reason === "last_second_step");
  if (stays)
    return (
      <Dialog open onClose={props.onClose} title={t("passkeys.onlyTitle", { name: passkey.name })} narrow>
        <p className="text-base text-ink-soft">
          {info?.required ? t("passkeys.onlyLine") : t("passkeys.onlyLineOptional")}
        </p>
        <DialogFoot>
          <Button kind="primary" autoFocus onClick={props.onClose}>
            {t("passkeys.ok")}
          </Button>
        </DialogFoot>
      </Dialog>
    );
  return (
    <AskFirst
      title={t("passkeys.removeTitle", { name: passkey.name })}
      confirm={t("passkeys.removeConfirm")}
      busy={remove.isPending && t("passkeys.removing")}
      error={remove.error}
      onConfirm={() => remove.mutate()}
      onCancel={props.onClose}
    >
      <p>{t("passkeys.removeLine")}</p>
    </AskFirst>
  );
}
