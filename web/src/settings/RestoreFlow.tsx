// Restoring from Settings → Backups (specs/ops.md#restoring;
// DESIGN.md#restoring; mockups/web/backups.js): a backup from the list,
// checked first, or a file uploaded and checked; its facts, its passphrase,
// and what's replaced, asked harder than other confirmations; then the
// whole window is the restore, which waits for the server to come back on
// the backup and goes on to sign-in.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useEffectEvent, useId, useRef, useState, type DragEvent, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { useNavigate } from "react-router";
import { api, call, Failure } from "../api";
import { t as translate } from "../i18n";
import { size } from "../format";
import { serverQuery } from "../signin/session";
import { Button, cx, Dialog, Field, Icon, Notice, Problem, showModal, Spinner } from "../ui";
import {
  askEvery,
  backupsQuery,
  codeOf,
  forgetRestored,
  longerAfter,
  madeAt,
  madeOn,
  noteRestored,
  sessionGone,
  uploadBackup,
  waitForRestart,
  type BackupEntry,
  type BackupFacts,
  type BackupsPage,
  type Uploaded,
} from "./backups";
import { asError } from "./common";
import { Facts, RestoreSteps, useHeldOpen, type Step } from "./restoring";
import { dropLook } from "../shell/look";

/** What's restored: a backup in the list, or a file uploaded and checked. */
export type Target = { backup: BackupEntry } | { upload: Uploaded };

type Answer = { passphrase?: string; withoutKeys?: boolean };

export function RestoreFlow({
  target,
  onCancel,
  onStopped,
  onUploadGone,
}: {
  target: Target;
  onCancel: () => void;
  /** Its answer never came, and the server has since said it isn't restoring. */
  onStopped: () => void;
  onUploadGone: () => void;
}) {
  const [going, setGoing] = useState<{ facts: BackupFacts; answer: Answer } | null>(null);
  // Kept through a refused restore; a wrong one goes.
  const [passphrase, setPassphrase] = useState("");
  const client = useQueryClient();
  // When its answer was lost: what the server says since tells how far it is.
  const [lost, setLost] = useState<number | null>(null);
  const restore = useMutation({
    mutationFn: ({ answer }: { facts: BackupFacts; answer: Answer }) =>
      call(
        api.POST("/api/v1/server/backups/restore", {
          body: {
            ...("backup" in target ? { backup: target.backup.id } : { upload: target.upload.upload }),
            ...(answer.passphrase !== undefined ? { passphrase: answer.passphrase } : {}),
            ...(answer.withoutKeys ? { without_keys: true } : {}),
          },
        }),
      ),
    onMutate: (sent) => {
      // A stage left from an earlier attempt isn't this one's: it starts at the first step.
      void client.cancelQueries({ queryKey: backupsQuery.queryKey });
      client.setQueryData<BackupsPage>(backupsQuery.queryKey, (page) =>
        page ? { ...page, restoring: null, restoring_keys: null } : page,
      );
      setLost(null);
      setGoing(sent);
    },
    onSuccess: (_answer, sent) => noteRestored(sent.facts.made),
    // Back to the question, which says what went wrong; an upload the
    // server no longer has (it restarted, or another replaced it) is chosen again.
    onError: (error, sent) => {
      // The stage the page last heard may be over: read again, past any
      // read still on its way, rather than following a stage that's gone.
      void client
        .cancelQueries({ queryKey: backupsQuery.queryKey })
        .then(() => client.invalidateQueries({ queryKey: backupsQuery.queryKey }));
      // No answer (a proxy's time ran out, say): it may be restoring all
      // the same, so the screen stays and follows what the server says.
      if (error instanceof Failure && error.status === 0) {
        noteRestored(sent.facts.made);
        setLost(Date.now());
        return;
      }
      if (codeOf(error) === "wrong_passphrase") setPassphrase("");
      setGoing(null);
      if ("upload" in target && error instanceof Failure && error.status === 404) onUploadGone();
    },
  });
  const page = useQuery({ ...backupsQuery, enabled: false });
  const stopped = lost !== null && page.isSuccess && page.dataUpdatedAt > lost && !page.data.restoring;
  const onStop = useEffectEvent(() => {
    forgetRestored();
    onStopped();
  });
  useEffect(() => {
    if (stopped) onStop();
  }, [stopped]);
  if (going)
    return (
      <RestoreScreen
        facts={going.facts}
        keys={going.facts.keys && !going.answer.withoutKeys}
        restored={restore.isSuccess}
        backedUpFirst={restore.data?.backed_up_first ?? null}
        byHand={restore.data && restore.data.restarts === false}
      />
    );
  return (
    <Ask
      target={target}
      known={restore.variables?.facts}
      error={restore.error}
      passphrase={passphrase}
      setPassphrase={setPassphrase}
      onCancel={onCancel}
      onRestore={(facts, answer) => {
        restore.reset();
        restore.mutate({ facts, answer });
      }}
    />
  );
}

/** The question: the backup checked, its facts, its passphrase, and what's replaced. */
function Ask(props: {
  target: Target;
  known?: BackupFacts;
  error: unknown;
  passphrase: string;
  setPassphrase: (passphrase: string) => void;
  onCancel: () => void;
  onRestore: (facts: BackupFacts, answer: Answer) => void;
}) {
  const { t } = useTranslation("backups");
  const id = "backup" in props.target ? props.target.backup.id : null;
  const check = useQuery({
    // Apart from the page's own key: the check reads the whole file, so
    // it's asked for once, not again with the page.
    queryKey: ["backup-check", id],
    queryFn: () => call(api.GET("/api/v1/server/backups/{id}/check", { params: { path: { id: id! } } })),
    // Checked once: back from a refused restore, what it found stands.
    enabled: id !== null && !props.known,
    gcTime: 0,
    staleTime: Infinity,
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
  });
  const facts = "upload" in props.target ? props.target.upload.backup : (props.known ?? check.data);
  const [withoutKeys, setWithoutKeys] = useState(false);
  const made = facts ? madeAt(facts.made) : "backup" in props.target ? madeAt(props.target.backup.made) : "";
  const title = withoutKeys ? t("restore.withoutTitle") : t("restore.title", { when: made });
  return (
    <Dialog open onClose={props.onCancel} title={title} className="w-[min(36rem,calc(100vw-32px))]">
      {!facts && check.isPending && (
        <p className="flex items-center gap-2.5 text-ink-soft" role="status">
          <Spinner />
          {t("restore.checking")}
        </p>
      )}
      {!facts && check.error && (
        <>
          <CheckFailed error={check.error} />
          <div className="flex flex-wrap justify-end gap-3">
            <Button kind="secondary" onClick={props.onCancel}>
              {t("cancel")}
            </Button>
          </div>
        </>
      )}
      {facts && !withoutKeys && (
        <Question
          facts={facts}
          error={props.error}
          passphrase={props.passphrase}
          setPassphrase={props.setPassphrase}
          onCancel={props.onCancel}
          onWithoutKeys={() => setWithoutKeys(true)}
          onRestore={(answer) => props.onRestore(facts, answer)}
        />
      )}
      {facts && withoutKeys && (
        <>
          <div className="flex flex-col gap-2 text-base text-ink-soft">
            <p>{t("restore.withoutMore", { when: made })}</p>
            <p>{t("restore.backsUpFirst")}</p>
          </div>
          <div className="flex flex-wrap justify-end gap-3">
            <Button kind="secondary" onClick={() => setWithoutKeys(false)}>
              {t("restore.backToPassphrase")}
            </Button>
            <Button kind="danger-fill" onClick={() => props.onRestore(facts, { withoutKeys: true })}>
              {t("restore.withoutConfirm")}
            </Button>
          </div>
        </>
      )}
    </Dialog>
  );
}

/** Why a listed or uploaded backup can't be read. Keep the system's own words intact. */
export function backupProblem(reason: string | null | undefined, values: unknown, fallback: string): string {
  const said = values && typeof values === "object" && "said" in values ? values.said : undefined;
  switch (reason) {
    case "unreadable":
      return typeof said === "string" ? translate("backups:problem.unreadable", { said }) : fallback;
    case "inconsistent":
      return typeof said === "string" ? translate("backups:problem.inconsistent", { said }) : fallback;
    case "not_bosh":
      return translate("backups:problem.notBosh");
    case "undescribed":
      return translate("backups:problem.undescribed");
    case "newer":
      return values && typeof values === "object" && "version" in values && typeof values.version === "string"
        ? translate("backups:problem.newer", { version: values.version })
        : `${translate("backups:check.newer")} ${translate("backups:check.newerMore")}`;
    default:
      return fallback;
  }
}

/** Why a backup can't be restored: damaged, or from a newer Bosh; nothing was changed. */
export function CheckFailed({ error, live }: { error: unknown; live?: boolean }) {
  const { t } = useTranslation("backups");
  const code = codeOf(error);
  const version = error instanceof Failure ? error.details.version : undefined;
  const title =
    code === "backup_newer"
      ? typeof version === "string"
        ? t("check.newerVersion", { version })
        : t("check.newer")
      : code === "backup_damaged"
        ? t("check.damaged")
        : asError(error).message;
  return (
    <Notice tone="problem" alert live={live} title={title}>
      {code === "backup_newer" ? (
        t("check.newerMore")
      ) : code === "backup_damaged" ? (
        <>
          {error instanceof Failure
            ? backupProblem(error.reason, error.details.reason_values, error.message)
            : asError(error).message}{" "}
          {t("check.damagedMore")}
        </>
      ) : null}
    </Notice>
  );
}

function Question(props: {
  facts: BackupFacts;
  error: unknown;
  passphrase: string;
  setPassphrase: (passphrase: string) => void;
  onCancel: () => void;
  onWithoutKeys: () => void;
  onRestore: (answer: Answer) => void;
}) {
  const { t } = useTranslation("backups");
  const { facts, passphrase, setPassphrase } = props;
  // Who's watching now, as the page has it: their playback stops with the restart.
  const watching = useQuery(backupsQuery).data?.watching;
  const [missing, setMissing] = useState(false);
  const code = codeOf(props.error);
  const wrong = code === "wrong_passphrase";
  const needed = code === "passphrase_needed";
  const field = useRef<HTMLDivElement>(null);
  const cancel = useRef<HTMLButtonElement>(null);
  // The passphrase has focus, where there's one to give; else Cancel.
  useEffect(() => {
    requestAnimationFrame(() => (field.current?.querySelector("input") ?? cancel.current)?.focus());
  }, [props.error]);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (facts.keys && !passphrase) {
      setMissing(true);
      field.current?.querySelector("input")?.focus();
      return;
    }
    props.onRestore(facts.keys ? { passphrase } : {});
  };
  const fieldError =
    missing || needed
      ? t("restore.enterPassphrase")
      : wrong
        ? t("restore.wrongPassphrase", { day: madeOn(facts.made) })
        : undefined;
  const other = props.error != null && !wrong && !needed;
  return (
    <form onSubmit={submit} noValidate className="flex flex-col gap-4">
      <Facts facts={facts} />
      {facts.keys ? (
        <div ref={field}>
          <Field
            label={t("restore.passphrase")}
            type="password"
            autoComplete="off"
            value={passphrase}
            error={fieldError}
            hint={
              wrong ? (
                <button
                  type="button"
                  className="cursor-pointer font-semibold text-ink underline underline-offset-[.2em] hover:text-accent"
                  onClick={props.onWithoutKeys}
                >
                  {t("restore.withoutInstead")}
                </button>
              ) : (
                t("restore.passphraseHint")
              )
            }
            onChange={(event) => {
              setPassphrase(event.target.value);
              setMissing(false);
            }}
          />
        </div>
      ) : (
        <Notice tone="trouble" icon="key" title={t("restore.noKeysTitle")}>
          {t("restore.noKeysMore")}
        </Notice>
      )}
      <div className="rounded-md bg-danger-soft p-4">
        <h3 className="mb-2 flex items-center gap-2 font-sans text-base font-semibold text-ink">
          <Icon name="alert" className="size-5 text-danger" />
          {t("restore.replacedTitle", { when: madeAt(facts.made) })}
        </h3>
        <ul className="grid list-disc gap-1 pl-5 text-base">
          <li>{t("restore.replacedWatched")}</li>
          <li>{t("restore.replacedAccounts")}</li>
          <li>{t("restore.replacedSettings")}</li>
          <li>
            {t("restore.replacedSignedOut")}
            {watching !== 0 && (
              <>
                {" "}
                <strong className="font-semibold">
                  {watching === undefined ? t("restore.watchingAny") : t("restore.watching", { count: watching })}
                </strong>
              </>
            )}
          </li>
        </ul>
        <p className="mt-3 flex gap-2 border-t border-[color-mix(in_srgb,var(--color-danger)_20%,transparent)] pt-3 text-base">
          <Icon name="shield" className="mt-0.5 size-5 shrink-0 text-primary-strong" />
          <span>{t("restore.safe")}</span>
        </p>
      </div>
      {other &&
        (code === "backup_newer" || code === "backup_damaged" ? (
          <CheckFailed error={props.error} />
        ) : (
          <Problem error={asError(props.error)} />
        ))}
      <div className="flex flex-wrap justify-end gap-3">
        <Button kind="secondary" onClick={props.onCancel} ref={cancel}>
          {t("cancel")}
        </Button>
        <Button type="submit" kind="danger-fill">
          {t("restore.confirm", { day: madeOn(facts.made) })}
        </Button>
      </div>
    </form>
  );
}

/** The stages a restore reaches, as the server names them (`restoring`), in order. */
const stages = ["checking", "unlocking", "copying", "backing_up", "ready"];

/**
 * The restore's own screen, over the whole window, since the server goes
 * away under the page: its steps, following the stages the server reaches,
 * then the wait while it restarts, then sign-in, where it says the server
 * was restored. Without `facts`, it follows a restore already under way
 * when the page was opened.
 */
export function RestoreScreen(props: {
  facts: BackupFacts | null;
  keys: boolean | null;
  restored: boolean;
  backedUpFirst: string | null;
  byHand?: boolean;
}) {
  const { t } = useTranslation("backups");
  const dialog = useRef<HTMLDialogElement>(null);
  const titleId = useId();
  const client = useQueryClient();
  const navigate = useNavigate();
  const server = useQuery({ ...serverQuery, enabled: false });
  const [longer, setLonger] = useState(false);
  // Events update the stage directly. Poll too in case one is missed.
  const [reached, setReached] = useState({ at: 0, keys: null as boolean | null });
  const ready = stages.indexOf("ready");
  const restored = props.restored || reached.at === ready;
  // Not once it says it's ready: the restored server has no session to answer it.
  const page = useQuery({
    ...backupsQuery,
    refetchInterval: (query) => (props.restored || query.state.data?.restoring === "ready" ? false : askEvery),
    retry: false,
  });
  const stage = page.data?.restoring ?? null;
  const restoringKeys = page.data?.restoring_keys;
  // The server can't restart itself: someone restarts it to finish.
  const byHand = props.byHand ?? page.data?.restart_by_hand ?? false;
  useEffect(() => {
    const at = stage ? stages.indexOf(stage) : -1;
    if (at < 0) return;
    setReached((was) => ({
      at: Math.max(was.at, at),
      keys: restoringKeys ?? (stage === "unlocking" ? true : was.keys),
    }));
  }, [stage, restoringKeys]);
  // Gone unanswered once it was backing up: it was ready, and restarts.
  // (`ready` stands only a moment before the restart, which a read can miss.)
  const gone = page.error instanceof Failure && (page.error.status === 0 || page.error.status >= 502);
  // This browser signed out: it's back on the backup already.
  const back = page.error instanceof Failure && page.error.status === 401;
  useEffect(() => {
    if (back || (gone && reached.at >= stages.indexOf("backing_up")))
      setReached((was) => ({ ...was, at: stages.indexOf("ready") }));
  }, [back, gone, reached.at]);
  useEffect(() => {
    const element = dialog.current;
    if (!element) return;
    if (!element.open) showModal(element);
    element.querySelector("h1")?.focus();
  }, []);
  // Restarting, or nothing heard of how far it is: said once it takes a while.
  const waiting = restored ? "restart" : gone || page.isPaused ? "word" : null;
  useEffect(() => {
    if (!waiting) return;
    const slow = setTimeout(() => setLonger(true), longerAfter);
    return () => {
      clearTimeout(slow);
      setLonger(false);
    };
  }, [waiting]);
  // Once it's ready, the server restarts: wait for it to come back with no sessions.
  useEffect(() => {
    if (!restored) return;
    const stop = new AbortController();
    void waitForRestart(sessionGone, stop.signal).then(() => {
      if (stop.signal.aborted) return;
      // What was shown came from the server as it was.
      client.clear();
      dropLook();
      navigate("/sign-in", { replace: true, state: { signedOut: "server_restored" } });
    });
    return () => {
      stop.abort();
    };
  }, [restored, client, navigate]);
  const keys = props.keys ?? restoringKeys ?? reached.keys;
  const steps: Step[] = [
    { title: t("steps.checking") },
    { title: keys === null ? t("steps.unlockingIfAny") : keys ? t("steps.unlocking") : t("steps.keeping") },
    { title: t("steps.placing") },
    {
      title: t("steps.backingUp"),
      detail: props.backedUpFirst ? t("steps.savedAs", { file: props.backedUpFirst }) : undefined,
    },
    // Restarted by hand: no telling how long that takes.
    { title: t("steps.restarting"), detail: byHand ? undefined : t("steps.underAMinute") },
  ];
  const name = server.data?.name;
  return (
    <dialog
      ref={dialog}
      aria-labelledby={titleId}
      onCancel={(event) => event.preventDefault()}
      // Shut by the browser all the same (a second Escape): the restore goes on, so it's shown again.
      onClose={(event) => {
        const element = event.currentTarget;
        if (!element.open && typeof element.showModal === "function") element.showModal();
      }}
      className="restore-screen fixed inset-0 m-0 grid h-dvh max-h-none w-screen max-w-none place-items-center overflow-auto border-0 bg-paper px-4 py-6 text-ink"
    >
      <div className="grid w-[min(100%,30rem)] justify-items-start gap-3">
        <span
          className="grid size-12 place-items-center rounded-full bg-tint-soft text-primary-strong"
          aria-hidden="true"
        >
          <Icon name="disk" className="size-6" />
        </span>
        <h1 id={titleId} tabIndex={-1} className="font-display text-heading focus:outline-none">
          {name ? t("screen.title", { server: name }) : t("screen.titleUnnamed")}
        </h1>
        <p className="text-lg text-ink-soft">
          {props.facts ? t("screen.lede", { when: madeAt(props.facts.made) }) : t("screen.ledeUnknown")}
        </p>
        <RestoreSteps steps={steps} at={restored ? ready : reached.at} />
        {restored && byHand && (
          <Notice tone="trouble" icon="restart" title={t("screen.byHand")} className="mt-2 w-full">
            {t("screen.byHandMore")}
          </Notice>
        )}
        {restored && !byHand && (
          <p className="mt-2 w-full rounded-md bg-well px-4 py-3 text-base">{t("screen.wait")}</p>
        )}
        {longer && !byHand && (
          <Notice tone="trouble" title={t("screen.longer")} className="mt-2 w-full">
            {t("screen.longerMore")}
          </Notice>
        )}
      </div>
    </dialog>
  );
}

/** Restore from a file: chosen or dropped, uploaded and checked. */
export function FileDialog(props: { gone?: boolean; onClose: () => void; onChecked: (uploaded: Uploaded) => void }) {
  const { t } = useTranslation("backups");
  const [file, setFile] = useState<File | null>(null);
  const [missing, setMissing] = useState(false);
  const inputId = useId();
  const upload = useMutation({
    mutationFn: (chosen: File) => uploadBackup(chosen),
    onSuccess: props.onChecked,
  });
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (upload.isPending) return;
    if (!file) return setMissing(true);
    upload.mutate(file);
  };
  const held = useHeldOpen(upload.isPending, props.onClose);
  return (
    <div ref={held.box} className="contents">
      <Dialog key={held.key} open onClose={held.close} title={t("file.title")} description={t("file.lede")}>
        {props.gone && !file && <Notice tone="problem" title={t("restore.uploadGone")} />}
        <form onSubmit={submit} noValidate className="flex flex-col gap-4">
          <FilePicker
            id={inputId}
            file={file}
            disabled={upload.isPending}
            missing={missing}
            onFile={(chosen) => {
              setFile(chosen);
              setMissing(false);
              upload.reset();
            }}
          />
          <div role="status">
            {upload.isPending && file && (
              <p className="flex items-center gap-2.5 text-base text-ink-soft">
                <Spinner />
                {t("file.uploading", { size: size(file.size) })}
              </p>
            )}
          </div>
          {upload.error != null && <CheckFailed error={upload.error} />}
          <div className="flex flex-wrap justify-end gap-3">
            <Button kind="secondary" onClick={props.onClose} disabled={upload.isPending}>
              {t("cancel")}
            </Button>
            <Button type="submit" kind="primary" busy={upload.isPending && t("file.checking")}>
              {t("file.check")}
            </Button>
          </div>
        </form>
      </Dialog>
    </div>
  );
}

/** A `.backup` file, chosen or dropped on its zone. */
export function FilePicker(props: {
  id: string;
  file: File | null;
  disabled?: boolean;
  missing?: boolean;
  onFile: (file: File) => void;
  hint?: string;
}) {
  const { t } = useTranslation("backups");
  const [over, setOver] = useState(false);
  const drop = (event: DragEvent) => {
    event.preventDefault();
    setOver(false);
    const chosen = event.dataTransfer.files[0];
    if (chosen && !props.disabled) props.onFile(chosen);
  };
  return (
    <div className="flex flex-col gap-1.5">
      <label
        htmlFor={props.id}
        onDragOver={(event) => {
          event.preventDefault();
          setOver(true);
        }}
        onDragLeave={() => setOver(false)}
        onDrop={drop}
        className={cx(
          "flex cursor-pointer items-center gap-3.5 rounded-md border-[1.5px] border-dashed bg-sunken p-5 has-[+input:focus-visible]:outline-3 has-[+input:focus-visible]:outline-offset-2 has-[+input:focus-visible]:outline-focus",
          over ? "border-primary" : props.missing ? "border-danger" : "border-line-control hover:border-ink-soft",
        )}
      >
        <Icon name="upload" className="size-7 shrink-0 text-ink-soft" />
        <span className="grid min-w-0">
          <strong className="font-semibold [overflow-wrap:anywhere]">
            {props.file ? props.file.name : t("file.choose")}
          </strong>
          <small className="text-sm text-muted">
            {props.file ? size(props.file.size) : (props.hint ?? t("file.orDrop"))}
          </small>
        </span>
      </label>
      <input
        id={props.id}
        type="file"
        accept=".backup"
        className="sr-only"
        disabled={props.disabled}
        aria-invalid={props.missing || undefined}
        aria-describedby={props.missing ? `${props.id}-error` : undefined}
        onChange={(event) => {
          const chosen = event.target.files?.[0];
          if (chosen) props.onFile(chosen);
        }}
      />
      {props.missing && (
        <span id={`${props.id}-error`} className="flex items-start gap-1.5 text-sm text-danger">
          <Icon name="alert" className="mt-px size-4" />
          {t("file.missing")}
        </span>
      )}
    </div>
  );
}
