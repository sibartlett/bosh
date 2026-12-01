// A backup copied into place by hand (specs/ops.md#restoring, "By hand";
// mockups/web/signin.html, #restore/keys): the server started from it and
// waits for its keys before anything else. The setup code from the log and
// the backup's passphrase unlock them, or it goes on without them and makes
// new ones; then it starts, and sign-in says it was restored.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useRef, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { Navigate } from "react-router";
import { api, call, Failure } from "../api";
import { callWithCode, codeOf, madeAt, noteRestored, type BackupFacts } from "../settings/backups";
import { asError } from "../settings/common";
import { Facts } from "../settings/restoring";
import { Door, Lede, Panel, Title } from "../signin/Door";
import { setupQuery } from "../signin/session";
import { Button, Field, Notice, Problem, Skeleton } from "../ui";
import { codeProblem, formatCode, refusal, type Refused } from "./FirstAccount";
import { Going, WithoutKeys } from "./RestoreAtStart";

const keysQuery = {
  queryKey: ["setup", "keys"],
  queryFn: () => call(api.GET("/api/v1/auth/setup/keys")),
};

type Stage = "ask" | "nokeys" | "going";

export function UnlockKeys() {
  const { t } = useTranslation("setup");
  const client = useQueryClient();
  const state = useQuery(keysQuery);
  const [stage, setStage] = useState<Stage>("ask");
  const [code, setCode] = useState("");
  // Kept through a refused code; what's typed goes after a wrong passphrase.
  const [passphrase, setPassphrase] = useState("");
  const [refused, setRefused] = useState<Refused | null>(null);
  // A wait the server set ends on its own: the lock goes with it.
  const until = refused !== null && "locked" in refused ? refused.until : null;
  useEffect(() => {
    if (until === null) return;
    // At most what a timer can wait (about 24 days); longer, the lock stays.
    const left = until - Date.now();
    if (left > 2 ** 31 - 1) return;
    const wait = setTimeout(() => setRefused(null), Math.max(0, left));
    return () => clearTimeout(wait);
  }, [until]);
  const unlock = useMutation({
    mutationFn: (answer: { passphrase?: string; without_keys?: boolean }) =>
      callWithCode(api.POST("/api/v1/auth/setup/keys", { body: { code, ...answer } })),
    onMutate: () => setStage("going"),
    onSuccess: () => {
      if (state.data?.backup) noteRestored(state.data.backup.made);
    },
    onError: (error) => {
      const status = error instanceof Failure ? error.status : 0;
      if (status === 403 || status === 429) setRefused(refusal(error));
      if (codeOf(error) === "wrong_passphrase") setPassphrase("");
      setStage("ask");
    },
  });
  // No longer waiting (started by another tab, or from the command line):
  // sign-in, told so, so it doesn't send it back here.
  const done = Boolean(state.data && !state.data.needed && stage !== "going");
  useEffect(() => {
    if (done) client.setQueryData(setupQuery.queryKey, { needed: false, keys_needed: false });
  }, [client, done]);
  if (done) return <Navigate to="/sign-in" replace />;
  const backup = state.data?.backup;
  return (
    <Door steps screen={stage}>
      <title>{t("keys.pageTitle")}</title>
      {state.error && !state.data && (
        <Panel width="wide">
          <Problem error={state.error} retry={() => void state.refetch()} />
        </Panel>
      )}
      {state.isPending && <Skeleton className="h-80 w-full max-w-[34rem]" />}
      {backup && stage === "ask" && (
        <Ask
          backup={backup}
          code={code}
          setCode={(typed) => {
            setCode(typed);
            if (refused && !("locked" in refused && refused.until !== null)) setRefused(null);
          }}
          passphrase={passphrase}
          setPassphrase={setPassphrase}
          refused={refused}
          error={unlock.error}
          onUnlock={(passphrase) => unlock.mutate({ passphrase })}
          onWithoutKeys={() => setStage("nokeys")}
        />
      )}
      {backup && stage === "nokeys" && (
        <WithoutKeys
          title={t("keys.nokeysTitle")}
          lede={t("restore.nokeysLede")}
          go={t("keys.nokeysGo")}
          onGo={() => {
            if (codeProblem(code)) {
              setStage("ask");
              return;
            }
            unlock.mutate({ without_keys: true });
          }}
          onBack={() => setStage("ask")}
        />
      )}
      {backup && stage === "going" && (
        <Going facts={backup} keys={!unlock.variables?.without_keys} ready={unlock.isSuccess} from={0} unlockOnly />
      )}
    </Door>
  );
}

function Ask(props: {
  backup: BackupFacts;
  code: string;
  setCode: (code: string) => void;
  passphrase: string;
  setPassphrase: (passphrase: string) => void;
  refused: Refused | null;
  error: unknown;
  onUnlock: (passphrase: string) => void;
  onWithoutKeys: () => void;
}) {
  const { t } = useTranslation("setup");
  const { passphrase, setPassphrase } = props;
  const [problems, setProblems] = useState<{ code?: string; passphrase?: string }>({});
  const codeField = useRef<HTMLDivElement>(null);
  const passField = useRef<HTMLDivElement>(null);
  const noticeId = useId();
  const refused = props.refused;
  const wrongCode = refused !== null && "wrong" in refused;
  const locked = refused !== null && "locked" in refused;
  const wrongPassphrase = codeOf(props.error) === "wrong_passphrase";
  useEffect(() => {
    if (wrongCode) codeField.current?.querySelector("input")?.focus();
    else if (wrongPassphrase) passField.current?.querySelector("input")?.focus();
  }, [wrongCode, wrongPassphrase, props.error]);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (locked) return;
    const now = { code: codeProblem(props.code), passphrase: !passphrase ? t("restore.enterPassphrase") : undefined };
    setProblems(now);
    if (now.code) return codeField.current?.querySelector("input")?.focus();
    if (now.passphrase) return passField.current?.querySelector("input")?.focus();
    props.onUnlock(passphrase);
  };
  const other =
    props.error != null &&
    !wrongPassphrase &&
    !(props.error instanceof Failure && [403, 429].includes(props.error.status));
  const name = props.backup.server_name;
  return (
    <Panel width="wide">
      <Title>{t("keys.title")}</Title>
      <Lede>
        {name
          ? t("keys.ledeNamed", { server: name, when: madeAt(props.backup.made) })
          : t("keys.lede", { when: madeAt(props.backup.made) })}
      </Lede>
      <div role="alert" id={noticeId} className={locked || "problem" in (refused ?? {}) ? "mt-6" : undefined}>
        {refused && "locked" in refused && <Notice tone="problem" title={refused.locked} live={false} />}
        {refused && "problem" in refused && <Notice tone="problem" title={refused.problem} live={false} />}
      </div>
      <Facts facts={props.backup} className="mt-6" />
      <form onSubmit={submit} noValidate className="mt-6 flex flex-col gap-5">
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
            error={problems.code ?? (wrongCode ? t("account.wrongCode") : undefined)}
            hint={t("keys.codeHint")}
            onChange={(event) => {
              props.setCode(formatCode(event.target.value));
              setProblems((was) => ({ ...was, code: undefined }));
            }}
          />
        </div>
        <div ref={passField}>
          <Field
            label={t("restore.passphrase")}
            type="password"
            autoComplete="off"
            value={passphrase}
            error={problems.passphrase ?? (wrongPassphrase ? t("restore.wrongPassphrase") : undefined)}
            hint={t("restore.passphraseHint")}
            onChange={(event) => {
              setPassphrase(event.target.value);
              setProblems((was) => ({ ...was, passphrase: undefined }));
            }}
          />
        </div>
        {other && <Problem error={asError(props.error)} />}
        <div className="mt-3 flex flex-wrap items-center gap-4 max-wide:gap-2">
          <Button
            type="submit"
            kind="primary"
            aria-disabled={locked || undefined}
            className="min-h-12 px-6 text-base max-wide:w-full"
          >
            {t("keys.unlock")}
          </Button>
          <button
            type="button"
            className="cursor-pointer py-2 text-base font-medium text-ink-soft underline underline-offset-[.2em] hover:text-accent max-wide:w-full max-wide:text-center"
            aria-disabled={locked || undefined}
            onClick={() => {
              if (locked) return;
              // The code is needed either way: asked for first.
              const problem = codeProblem(props.code);
              setProblems({ code: problem });
              if (problem) return codeField.current?.querySelector("input")?.focus();
              props.onWithoutKeys();
            }}
          >
            {t("keys.without")}
          </button>
        </div>
      </form>
    </Panel>
  );
}
