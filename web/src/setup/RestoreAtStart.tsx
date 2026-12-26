// Restoring on a new server's first start (specs/ops.md#restoring;
// DESIGN.md#restoring; mockups/web/signin.html, screens.restore): the setup
// code from the log proves it's the one running the server; then the file,
// uploaded and checked; its facts and passphrase, or going on without the
// keys; and the steps while it restarts on the backup, then sign-in.
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useRef, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { Link, useNavigate } from "react-router";
import { api, call, Failure, wasUnsent } from "../api";
import { size } from "../format";
import {
  codeOf,
  longerAfter,
  madeAt,
  noteRestored,
  startedOnBackup,
  uploadBackup,
  waitForRestart,
  type Uploaded,
} from "../settings/backups";
import { asError, useSay } from "../settings/common";
import { CheckFailed, FilePicker } from "../settings/RestoreFlow";
import { Facts, RestoreSteps } from "../settings/restoring";
import { Door, Lede, Panel, Title } from "../signin/Door";
import { setupQuery } from "../signin/session";
import { Button, Field, Icon, Notice, Problem, Spinner, useUntil, WindowTitle } from "../ui";
import { codeProblem, formatCode, refusal, type Refused } from "./FirstAccount";

type Stage = "start" | "check" | "nokeys" | "going";

/** Going on without the keys, beside the form's button: 44px to a finger, its padding let out of the line so nothing moves. */
export const withoutClass =
  "cursor-pointer py-2 text-base font-medium text-ink-soft underline underline-offset-[.2em] hover:text-accent max-wide:w-full max-wide:text-center pointer-coarse:-my-[5px] pointer-coarse:py-[calc(--spacing(2)+5px)]";

export function RestoreAtStart() {
  const { t } = useTranslation("setup");
  const [stage, setStage] = useState<Stage>("start");
  const [code, setCode] = useState("");
  const [uploaded, setUploaded] = useState<Uploaded | null>(null);
  // What sent it back to the start: the code refused, or the upload gone.
  const [refused, setRefused] = useState<Refused | null>(null);
  const [gone, setGone] = useState(false);
  // Kept through a refused restore; a wrong one goes.
  const [passphrase, setPassphrase] = useState("");
  // A wait the server set ends on its own: the lock goes with it.
  const until = refused !== null && "locked" in refused ? refused.until : null;
  useUntil(until, () => setRefused(null));
  const restore = useMutation({
    mutationFn: (answer: { passphrase?: string; without_keys?: boolean }) =>
      call(api.POST("/api/v1/auth/setup/restore", { body: { code, upload: uploaded!.upload, ...answer } })),
    onMutate: () => setStage("going"),
    onSuccess: () => noteRestored(uploaded!.backup.made),
    onError: (error) => {
      const status = error instanceof Failure ? error.status : 0;
      // No answer: it may be restoring all the same, so it's waited for.
      if (status === 0 && !wasUnsent(error)) {
        noteRestored(uploaded!.backup.made);
        return;
      }
      if (status === 403 || status === 429) {
        setRefused(refusal(error));
        setStage("start");
      } else if (status === 404) {
        setGone(true);
        setUploaded(null);
        setStage("start");
      } else {
        if (codeOf(error) === "wrong_passphrase") setPassphrase("");
        setStage("check");
      }
    },
  });
  const title =
    stage === "start"
      ? t("restore.startPageTitle")
      : stage === "going"
        ? t("restore.goingPageTitle")
        : t("restore.checkPageTitle");
  return (
    <Door steps screen={stage}>
      <WindowTitle title={title} />
      {stage === "start" && (
        <Start
          code={code}
          setCode={setCode}
          refused={refused}
          gone={gone}
          onUploaded={(answer) => {
            setUploaded(answer);
            setRefused(null);
            setGone(false);
            restore.reset();
            setStage("check");
          }}
          onRefused={setRefused}
        />
      )}
      {stage === "check" && uploaded && (
        <Check
          uploaded={uploaded}
          error={restore.error}
          passphrase={passphrase}
          setPassphrase={setPassphrase}
          onRestore={(passphrase) => restore.mutate(passphrase === undefined ? {} : { passphrase })}
          onWithoutKeys={() => setStage("nokeys")}
          onAnother={() => {
            setUploaded(null);
            restore.reset();
            setStage("start");
          }}
        />
      )}
      {stage === "nokeys" && (
        <WithoutKeys
          title={t("restore.nokeysTitle")}
          lede={t("restore.nokeysLede")}
          go={t("restore.nokeysGo")}
          onGo={() => restore.mutate({ without_keys: true })}
          onBack={() => setStage("check")}
        />
      )}
      {stage === "going" && uploaded && (
        <Going
          facts={uploaded.backup}
          keys={uploaded.backup.keys && !restore.variables?.without_keys}
          ready={restore.isSuccess || (restore.error instanceof Failure && restore.error.status === 0)}
          byHand={restore.data?.restarts === false}
          from={1}
        />
      )}
    </Door>
  );
}

/** The setup code, and the file: uploaded and checked. */
function Start(props: {
  code: string;
  setCode: (code: string) => void;
  refused: Refused | null;
  gone: boolean;
  onUploaded: (uploaded: Uploaded) => void;
  onRefused: (refused: Refused | null) => void;
}) {
  const { t } = useTranslation("setup");
  const say = useSay();
  const [file, setFile] = useState<File | null>(null);
  const [problem, setProblem] = useState<{ code?: string; file?: boolean }>({});
  const codeField = useRef<HTMLDivElement>(null);
  const fileId = useId();
  const noticeId = useId();
  const upload = useMutation({
    mutationFn: (sent: { file: File; code: string }) => uploadBackup(sent.file, sent.code),
    onMutate: () => say(t("restore.uploadingSaid")),
    onSuccess: props.onUploaded,
    onError: (error) => {
      const status = error instanceof Failure ? error.status : 0;
      if (status === 403 || status === 429) props.onRefused(refusal(error));
    },
  });
  const refused = props.refused;
  const wrong = refused !== null && "wrong" in refused;
  const locked = refused !== null && "locked" in refused;
  useEffect(() => {
    if (wrong) codeField.current?.querySelector("input")?.focus();
  }, [wrong, refused]);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (upload.isPending || locked) return;
    const now = { code: codeProblem(props.code), file: !file };
    setProblem(now);
    if (now.code) return codeField.current?.querySelector("input")?.focus();
    if (now.file || !file) return document.getElementById(fileId)?.focus();
    props.onRefused(null);
    upload.mutate({ file, code: props.code });
  };
  const status = upload.error instanceof Failure ? upload.error.status : 0;
  const checkFailed = upload.error != null && status !== 403 && status !== 429;
  return (
    <Panel width="wide">
      <Title>{t("restore.startTitle")}</Title>
      <Lede>{t("restore.startLede")}</Lede>
      <div role="alert" id={noticeId} className={locked || props.gone || checkFailed ? "mt-6" : undefined}>
        {refused && "locked" in refused && <Notice tone="problem" title={refused.locked} live={false} />}
        {refused && "problem" in refused && <Notice tone="problem" title={refused.problem} live={false} />}
        {props.gone && <Notice tone="problem" title={t("restore.gone")} live={false} />}
        {checkFailed && <CheckFailed error={upload.error} live={false} />}
      </div>
      <form onSubmit={submit} noValidate aria-busy={upload.isPending || undefined} className="mt-8 flex flex-col gap-5">
        <div ref={codeField}>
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
            readOnly={upload.isPending}
            error={problem.code ?? (wrong ? t("account.wrongCode") : undefined)}
            hint={t("restore.codeHint")}
            onChange={(event) => {
              props.setCode(formatCode(event.target.value));
              setProblem((was) => ({ ...was, code: undefined }));
              if (wrong) props.onRefused(null);
            }}
          />
        </div>
        <div className="flex flex-col gap-1.5">
          <span className="text-sm font-semibold text-ink-soft">{t("restore.fileLabel")}</span>
          <FilePicker
            id={fileId}
            file={file}
            disabled={upload.isPending}
            missing={problem.file}
            hint={t("restore.fileHint")}
            onFile={(chosen) => {
              setFile(chosen);
              setProblem((was) => ({ ...was, file: false }));
              upload.reset();
            }}
          />
        </div>
        <div role="status">
          {upload.isPending && file && (
            <p className="flex items-center gap-2.5 text-base text-ink-soft">
              <Spinner />
              {t("restore.uploading", { size: size(file.size) })}
            </p>
          )}
        </div>
        <div className="mt-3 flex flex-wrap items-center gap-4">
          <Button
            type="submit"
            kind="primary"
            busy={upload.isPending && t("restore.checking")}
            aria-disabled={locked || undefined}
            className="min-h-12 px-6 text-base max-wide:w-full"
          >
            {t("restore.check")}
          </Button>
        </div>
      </form>
      <Link
        to="/setup"
        className="mt-8 inline-flex min-h-11 items-center gap-1 text-sm font-semibold text-ink-soft no-underline hover:text-ink"
      >
        <Icon name="left" className="size-5" />
        {t("restore.setUpInstead")}
      </Link>
    </Panel>
  );
}

/** The backup checked: its facts, its passphrase, and what comes after. */
function Check(props: {
  uploaded: Uploaded;
  error: unknown;
  passphrase: string;
  setPassphrase: (passphrase: string) => void;
  onRestore: (passphrase?: string) => void;
  onWithoutKeys: () => void;
  onAnother: () => void;
}) {
  const { t } = useTranslation("setup");
  const facts = props.uploaded.backup;
  const { passphrase, setPassphrase } = props;
  const [missing, setMissing] = useState(false);
  const field = useRef<HTMLDivElement>(null);
  const code = codeOf(props.error);
  const wrong = code === "wrong_passphrase";
  const needed = code === "passphrase_needed";
  useEffect(() => {
    if (wrong || needed) field.current?.querySelector("input")?.focus();
  }, [wrong, needed, props.error]);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (facts.keys && !passphrase) {
      setMissing(true);
      return field.current?.querySelector("input")?.focus();
    }
    props.onRestore(facts.keys ? passphrase : undefined);
  };
  const other = props.error != null && !wrong && !needed;
  const name = facts.server_name;
  return (
    <Panel width="wide">
      <Title>{t("restore.checkTitle")}</Title>
      <Lede>{facts.opens === "older" ? t("restore.checkLedeOlder") : t("restore.checkLede")}</Lede>
      <Facts facts={facts} className="mt-4" opens={false} />
      <form onSubmit={submit} noValidate className="mt-6 flex flex-col gap-5">
        {facts.keys ? (
          <div ref={field}>
            <Field
              label={t("restore.passphrase")}
              type="password"
              autoComplete="off"
              value={passphrase}
              error={
                missing || needed ? t("restore.enterPassphrase") : wrong ? t("restore.wrongPassphrase") : undefined
              }
              hint={t("restore.passphraseHint")}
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
        <div className="rounded-md bg-well px-4 py-3.5 text-base">
          <strong className="font-semibold">{t("restore.afterward")}</strong>
          <ul className="mt-1.5 grid list-disc gap-1 pl-5">
            <li>{t("restore.afterSignIn")}</li>
            <li>{t("restore.afterPaths")}</li>
          </ul>
        </div>
        {other &&
          (code === "backup_newer" || code === "backup_damaged" ? (
            <CheckFailed error={props.error} />
          ) : (
            <Problem error={asError(props.error)} />
          ))}
        <div className="mt-3 flex flex-wrap items-center gap-4 max-wide:gap-2">
          <Button type="submit" kind="primary" className="min-h-12 px-6 text-base max-wide:w-full">
            {name ? t("restore.restoreNamed", { server: name }) : t("restore.restore")}
          </Button>
          {facts.keys && (
            <button type="button" className={withoutClass} onClick={props.onWithoutKeys}>
              {t("restore.noPassphrase")}
            </button>
          )}
        </div>
      </form>
      <button
        type="button"
        onClick={props.onAnother}
        className="mt-8 inline-flex min-h-11 cursor-pointer items-center gap-1 text-sm font-semibold text-ink-soft hover:text-ink"
      >
        <Icon name="left" className="size-5" />
        {t("restore.another")}
      </button>
    </Panel>
  );
}

/** Going on without a backup's keys: what that means, then go, or back to the passphrase. */
export function WithoutKeys(props: {
  title: string;
  lede: string;
  go: string;
  busy?: string | false;
  onGo: () => void;
  onBack: () => void;
}) {
  const { t } = useTranslation("setup");
  return (
    <Panel width="wide">
      <Title>{props.title}</Title>
      <Lede>{props.lede}</Lede>
      <ul className="mt-4 grid list-disc gap-1 pl-9 text-base">
        <li>{t("restore.nokeysPair")}</li>
        <li>{t("restore.nokeysSecrets")}</li>
        <li>{t("restore.nokeysTwoStep")}</li>
      </ul>
      <div className="mt-8 flex flex-wrap items-center gap-4 max-wide:gap-2">
        <Button
          kind="primary"
          busy={props.busy}
          onClick={props.onGo}
          className="min-h-12 px-6 text-base max-wide:w-full"
        >
          {props.go}
        </Button>
        <Button
          kind="secondary"
          onClick={props.onBack}
          className="min-h-12 rounded-full px-6 text-base max-wide:w-full"
        >
          {t("restore.backToPassphrase")}
        </Button>
      </div>
    </Panel>
  );
}

/**
 * The restore under way, then the wait while the server starts on the
 * backup: steps before `from` were done already. Once it answers with its
 * accounts, sign-in says it was restored.
 */
export function Going(props: {
  facts: Uploaded["backup"];
  keys: boolean;
  ready: boolean;
  /** The server can't restart itself: someone restarts it to finish. */
  byHand?: boolean;
  from: number;
  unlockOnly?: boolean;
}) {
  const { t } = useTranslation("setup");
  const { t: tb } = useTranslation("backups");
  const client = useQueryClient();
  const navigate = useNavigate();
  const [longer, setLonger] = useState(false);
  useEffect(() => {
    if (!props.ready) return;
    const stop = new AbortController();
    const slow = setTimeout(() => setLonger(true), longerAfter);
    void waitForRestart(startedOnBackup, stop.signal).then(() => {
      if (stop.signal.aborted) return;
      client.setQueryData(setupQuery.queryKey, { needed: false, keys_needed: false });
      void client.invalidateQueries({ queryKey: ["server"] });
      navigate("/sign-in", { replace: true, state: { signedOut: "server_restored" } });
    });
    return () => {
      stop.abort();
      clearTimeout(slow);
    };
  }, [props.ready, client, navigate]);
  const steps = props.unlockOnly
    ? [
        { title: props.keys ? tb("steps.unlocking") : t("restore.makingKeys") },
        { title: t("restore.starting"), detail: tb("steps.underAMinute") },
      ]
    : [
        {
          title: tb("steps.checking"),
          detail: props.facts.opens === "older" ? t("restore.opensOlder") : t("restore.opensHere"),
        },
        { title: props.keys ? tb("steps.unlocking") : t("restore.makingKeys") },
        { title: t("restore.putting") },
        // Restarted by hand: no telling how long that takes.
        { title: t("restore.starting"), detail: props.byHand ? undefined : tb("steps.underAMinute") },
      ];
  const name = props.facts.server_name;
  return (
    <Panel width="wide">
      <Title>{name ? tb("screen.title", { server: name }) : tb("screen.titleUnnamed")}</Title>
      <Lede>{t("restore.goingLede", { when: madeAt(props.facts.made) })}</Lede>
      <RestoreSteps steps={steps} at={props.ready ? steps.length - 1 : props.from} />
      {props.ready && props.byHand && (
        <Notice tone="trouble" icon="restart" title={tb("screen.byHand")} className="mt-5">
          {tb("screen.byHandMore")}
        </Notice>
      )}
      {props.ready && !props.byHand && (
        <p className="mt-5 rounded-md bg-well px-4 py-3 text-base">{tb("screen.wait")}</p>
      )}
      {longer && !props.byHand && (
        <Notice tone="trouble" title={tb("screen.longer")} className="mt-5">
          {tb("screen.longerMore")}
        </Notice>
      )}
    </Panel>
  );
}
