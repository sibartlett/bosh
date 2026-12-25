// Settings → Backups (specs/ops.md#backups; DESIGN.md#restoring;
// mockups/web/backups.js): the last good backup and the next, Back up now
// and its progress, what failed since the last good one, the backups to
// restore with each one's size and health, when they run and where they
// go, the passphrase that carries the server's keys and what losing it
// means, and what a backup leaves out. Restoring is RestoreFlow's.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useRef, useState, type FormEvent, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { useLocation, useNavigate } from "react-router";
import { api, call } from "../api";
import { daysFrom, size, timeOfDay, when } from "../format";
import { locale, t as translate } from "../i18n";
import {
  Badge,
  Button,
  cx,
  Dialog,
  DialogCancel,
  DialogSave,
  Field,
  Icon,
  Notice,
  Problem,
  Skeleton,
  useErrorFocus,
} from "../ui";
import {
  backupsQuery,
  madeAt,
  nextAt,
  clockTime,
  type BackupEntry,
  type BackupFailure,
  type BackupsPage,
  type Uploaded,
} from "./backups";
import { AreaHead, asError, Choose, fieldError, Section, useEdited, useSaving, useSay } from "./common";
import { backupProblem, FileDialog, RestoreFlow, RestoreScreen, type Target } from "./RestoreFlow";
import { useHeldOpen } from "./restoring";
import { SetByEnvironment } from "./setBy";

/** How often the page asks again while a backup is being made, besides the events. */
const whileRunning = 2000;
/** How long after a run is over its backup or failure is waited for. */
const recordedWithin = 10_000;
/** How long a run asked for is waited for, never seen under way and leaving nothing. */
const neverStarted = 60_000;

export function BackupsArea() {
  const { t } = useTranslation("backups");
  const client = useQueryClient();
  const say = useSay();
  // Back up now was pressed: the backups listed then, and the last failure, to tell when it's done.
  const [asked, setAsked] = useState<{
    ids: ReadonlySet<string>;
    failed: string | null;
    seenRunning: boolean;
    askedAt: number;
    overAt?: number;
  } | null>(null);
  const page = useQuery({
    ...backupsQuery,
    refetchInterval: (query) => (query.state.data?.running || asked ? whileRunning : false),
  });
  const [flash, setFlash] = useState<ReactNode>(null);
  const [fresh, setFresh] = useState<string | null>(null);
  const [passphrase, setPassphrase] = useState(false);
  const [file, setFile] = useState<false | "choose" | "gone">(false);
  const [target, setTarget] = useState<Target | null>(null);
  const [following, setFollowing] = useState(false);
  const [stopped, setStopped] = useState(false);
  const backUp = useMutation({
    mutationFn: () => call(api.POST("/api/v1/server/backups")),
    onMutate: () => {
      setFlash(null);
      setStopped(false);
      setAsked({
        ids: new Set(page.data?.backups.map((b) => b.id)),
        failed: page.data?.failures[0]?.at ?? null,
        seenRunning: false,
        askedAt: Date.now(),
      });
    },
    onSuccess: () => {
      say(t("now.started"));
      void client.invalidateQueries({ queryKey: backupsQuery.queryKey });
    },
    onError: () => setAsked(null),
  });
  const data = page.data;
  // A restore under way that this page didn't start (opened, or reloaded,
  // meanwhile): followed on its screen; one that stops part-way says so.
  const restoring = data?.restoring ?? null;
  useEffect(() => {
    if (target) return;
    // Only as read now, not a stage left from a restore of this page's that failed.
    if (page.isFetching) return;
    if (restoring && !following) {
      setFollowing(true);
      setStopped(false);
    } else if (!restoring && following && page.isSuccess) {
      setFollowing(false);
      setStopped(true);
    }
  }, [restoring, following, target, page.isSuccess, page.isFetching]);
  // Back up now's end: a backup that wasn't listed before, or a new failure;
  // or, failing both, the run seen under way and over.
  useEffect(() => {
    if (!asked || !data) return;
    if (data.running) {
      if (!asked.seenRunning) setAsked({ ...asked, seenRunning: true });
      return;
    }
    const made = data.backups.find((b) => !asked.ids.has(b.id));
    const failure = data.failures[0];
    if (made) {
      setAsked(null);
      setFresh(made.id);
      setFlash(
        <Notice tone="good" title={t("now.done")} live={false}>
          <span className="font-mono text-sm">{made.id}</span>
        </Notice>,
      );
    } else if (failure && failure.at !== asked.failed) {
      setAsked(null);
      say(t("now.failedSaid", { why: failedBecause(failure) }));
    } else if (asked.seenRunning) {
      // Over, with neither yet: the server records how it went just after,
      // so a few more answers are waited for before giving up quietly.
      if (asked.overAt === undefined) setAsked({ ...asked, overAt: Date.now() });
      else if (Date.now() - asked.overAt > recordedWithin) setAsked(null);
    } else if (Date.now() - asked.askedAt > neverStarted) setAsked(null);
  }, [asked, data, page.dataUpdatedAt, say, t]);

  // Sent here to restore one (Moving in's Undo): its restore opens once it's listed, with the question every restore asks.
  const location = useLocation();
  const navigate = useNavigate();
  const wanted = (location.state as { restore?: unknown } | null)?.restore;
  // Judged on a list asked for since this page opened: one cached from before may not have it yet.
  const listedSince = page.isFetchedAfterMount && !page.isFetching && !page.isError;
  const askFailed = page.isFetchedAfterMount && !page.isFetching && page.isError ? page.error : null;
  useEffect(() => {
    if (typeof wanted !== "string") return;
    // The list couldn't be asked for again: said, rather than waiting quietly.
    if (askFailed) {
      navigate(location.pathname, { replace: true, state: null });
      setFlash(<Problem error={askFailed} />);
      return;
    }
    if (!data || !listedSince) return;
    navigate(location.pathname, { replace: true, state: null });
    const entry = data.backups.find((b) => b.id === wanted && b.health === "checked");
    if (entry) {
      setStopped(false);
      setTarget({ backup: entry });
    } else setFlash(<Notice tone="problem" title={t("list.restoreGone")} live={false} />);
  }, [wanted, data, listedSince, askFailed, navigate, location.pathname, t]);

  const running = Boolean(data?.running) || asked !== null || backUp.isPending;
  return (
    <div className="flex flex-col gap-section" aria-busy={page.isPending || undefined}>
      <AreaHead
        area="backups"
        action={
          data && (
            <Button
              kind="primary"
              icon={running ? undefined : "disk"}
              busy={running && t("now.busy")}
              onClick={() => {
                if (!running) backUp.mutate();
              }}
            >
              {t("now.button")}
            </Button>
          )
        }
      />
      {/* Always in the page, so what fills it is heard: `say` would have it heard twice. */}
      <div role="status" className="contents">
        {flash && <div className="max-w-[44rem]">{flash}</div>}
      </div>
      {backUp.error != null && <Problem error={asError(backUp.error)} className="max-w-[44rem]" />}
      {stopped && <Notice tone="problem" title={t("screen.stopped")} className="max-w-[44rem]" />}
      {page.error && !data && <Problem error={page.error} retry={() => void page.refetch()} />}
      {page.isPending && <Skeleton className="h-64 w-full max-w-[44rem]" />}
      {data && (
        <>
          <Status data={data} running={running} />
          {!data.passphrase && (
            <Notice
              tone="trouble"
              icon="key"
              title={t("keys.leftOutTitle")}
              className="max-w-[44rem]"
              action={
                <Button kind="secondary" onClick={() => setPassphrase(true)}>
                  {t("keys.set")}
                </Button>
              }
            >
              {t("keys.leftOutMore")}
            </Notice>
          )}
          {data.passphrase && !data.passphrase.current && (
            <Notice
              tone="problem"
              title={t("keys.notCurrentTitle")}
              className="max-w-[44rem]"
              action={
                <Button kind="secondary" onClick={() => setPassphrase(true)}>
                  {t("keys.setAgain")}
                </Button>
              }
            >
              {t("keys.notCurrentMore")}
            </Notice>
          )}
          <List
            data={data}
            fresh={fresh}
            onRestore={(entry) => {
              setStopped(false);
              setTarget({ backup: entry });
            }}
            onFile={() => setFile("choose")}
          />
          <When data={data} />
          <Where data={data} />
          <Keys data={data} onSet={() => setPassphrase(true)} />
          <NotIn />
        </>
      )}
      {passphrase && data && (
        <PassphraseDialog
          changing={Boolean(data.passphrase)}
          onClose={() => setPassphrase(false)}
          onSet={() => {
            setPassphrase(false);
            // Once the page is reachable again behind the dialog, and its own each time, so it's always heard.
            requestAnimationFrame(() =>
              setFlash(<Notice key={Date.now()} tone="good" title={t("passphrase.setDone")} live={false} />),
            );
          }}
        />
      )}
      {file && (
        <FileDialog
          gone={file === "gone"}
          onClose={() => setFile(false)}
          onChecked={(uploaded: Uploaded) => {
            setFile(false);
            setStopped(false);
            setTarget({ upload: uploaded });
          }}
        />
      )}
      {following && !target && <RestoreScreen facts={null} keys={null} restored={false} backedUpFirst={null} />}
      {target && (
        <RestoreFlow
          target={target}
          onCancel={() => setTarget(null)}
          onStopped={() => {
            setTarget(null);
            setStopped(true);
          }}
          onUploadGone={() => {
            setTarget(null);
            setFile("gone");
          }}
        />
      )}
    </div>
  );
}

/** The last good backup, and the next; a backup being made. */
function Status({ data, running }: { data: BackupsPage; running: boolean }) {
  const { t } = useTranslation("backups");
  const next = t("status.next", { when: nextAt(data.next) });
  // Two days without a good one is worth a look.
  const stale = !data.last_good || Date.now() - new Date(data.last_good).getTime() > 2 * 86_400_000;
  const stage = data.running === "copying" ? 1 : data.running === "checking" ? 2 : 0;
  return (
    <div className="grid max-w-[44rem] gap-3">
      <p
        className={cx(
          "m-0 flex items-start gap-3 rounded-md px-4 py-3.5 text-base",
          stale ? "bg-well" : "bg-tint-soft",
        )}
      >
        <Icon
          name={stale ? "alert" : "shield"}
          className={cx("mt-0.5 size-5 shrink-0", stale ? "text-caution" : "text-primary-strong")}
        />
        <span>
          <strong className="font-semibold">
            {data.last_good ? t("status.lastGood", { when: when(data.last_good) }) : t("status.noneYet")}
          </strong>{" "}
          {data.last_good && t("status.checked")} {next}
        </span>
      </p>
      {running && (
        <div className="grid gap-2">
          <p className="m-0 text-sm font-semibold">
            {data.running === "copying"
              ? t("now.copying")
              : data.running === "checking"
                ? t("now.checking")
                : t("now.starting")}
          </p>
          <progress
            className="h-1.5 w-full max-w-[32rem] accent-primary"
            max={3}
            value={stage}
            aria-label={t("now.progress")}
          />
        </div>
      )}
      {data.failures.length > 0 && (
        <Notice tone="problem" title={t("failed.title", { count: data.failures.length })}>
          <ul className="mt-1 grid gap-1.5">
            {data.failures.map((failure) => (
              <li key={`${failure.at}-${failure.kind}`} className="text-sm">
                <span className="font-semibold">{cap(when(failure.at))}</span>
                {t("failed.separator")}
                {failedBecause(failure)}
              </li>
            ))}
          </ul>
        </Notice>
      )}
    </div>
  );
}

/** A sentence's first letter as a capital: "Today at 3:00 AM". */
function cap(text: string): string {
  return text.charAt(0).toLocaleUpperCase(locale()) + text.slice(1);
}

type Group = { id: string; keptAs: string[]; title: string; line: string };

/** The backups, in the groups rotation keeps them in, each with its size and health. */
function List(props: {
  data: BackupsPage;
  fresh: string | null;
  onRestore: (entry: BackupEntry) => void;
  onFile: () => void;
}) {
  const { t } = useTranslation("backups");
  const { data } = props;
  const groups: Group[] = [
    { id: "manual", keptAs: ["until_next_backup"], title: t("list.manual"), line: t("list.manualLine") },
    { id: "daily", keptAs: ["daily"], title: t("list.daily"), line: t("list.dailyLine", { count: data.keep_daily }) },
    {
      id: "weekly",
      keptAs: ["weekly"],
      title: t("list.weekly"),
      line: t("list.weeklyLine", { count: data.keep_weekly }),
    },
    { id: "upgrade", keptAs: ["until_next_upgrade"], title: t("list.upgrade"), line: t("list.upgradeLine") },
    { id: "moving", keptAs: ["a_month"], title: t("list.moving"), line: t("list.movingLine") },
    { id: "restore", keptAs: ["until_next_restore"], title: t("list.restore"), line: t("list.restoreLine") },
    { id: "alone", keptAs: ["left_alone"], title: t("list.alone"), line: t("list.aloneLine") },
  ];
  const known = groups.flatMap((g) => g.keptAs);
  // A reason to keep that this version doesn't know goes with the daily ones.
  const inGroup = (entry: BackupEntry, group: Group) =>
    group.keptAs.includes(entry.kept_as) || (group.id === "daily" && !known.includes(entry.kept_as));
  return (
    <section aria-labelledby="backups-list" className="flex flex-col gap-2">
      <div className="flex flex-wrap items-center justify-between gap-3">
        {/* The area's own heading says Backups: this one is for screen readers. */}
        <h2 id="backups-list" className="sr-only">
          {t("list.title")}
        </h2>
        <Button kind="quiet" icon="upload" onClick={props.onFile} className="-ml-2">
          {t("list.fromFile")}
        </Button>
      </div>
      {data.backups.length === 0 && <p className="text-base text-muted">{t("list.none")}</p>}
      {groups.map((group) => {
        const entries = data.backups.filter((entry) => inGroup(entry, group));
        if (entries.length === 0) return null;
        return (
          <div key={group.id} className="max-w-[54rem]">
            <h3 className="mt-4 mb-1.5 flex flex-wrap items-baseline gap-2 font-sans text-base font-medium">
              {group.title} <small className="text-sm font-normal text-muted">{group.line}</small>
            </h3>
            <ul className="@container border-t border-line">
              {entries.map((entry) => (
                <Row
                  key={entry.id}
                  entry={entry}
                  fresh={entry.id === props.fresh}
                  onRestore={() => props.onRestore(entry)}
                />
              ))}
            </ul>
          </div>
        );
      })}
    </section>
  );
}

/** A backup: four columns, or, on a phone and in a list too narrow for them, two lines. */
function Row({ entry, fresh, onRestore }: { entry: BackupEntry; fresh: boolean; onRestore: () => void }) {
  const { t } = useTranslation("backups");
  const damaged = entry.health !== "checked";
  const said = when(entry.made);
  // Today's and yesterday's say their time; older ones add it.
  const then = new Date(entry.made);
  const time = daysFrom(then, new Date()) > 1 ? timeOfDay(then) : "";
  const kind =
    // Its group says it was made with Back up now.
    entry.kept_as === "until_next_backup"
      ? null
      : entry.kind === "manual"
        ? t("kind.manual")
        : entry.kind === "before_upgrade"
          ? entry.version
            ? t("kind.beforeUpgradeFrom", { version: entry.version })
            : t("kind.beforeUpgrade")
          : entry.kind === "before_restore"
            ? t("kind.beforeRestore")
            : entry.kind === "before_moving_in"
              ? t("kind.beforeMovingIn")
              : entry.kind === "before_catching_up"
                ? t("kind.beforeCatchingUp")
                : null;
  return (
    <li
      id={`backup-${entry.id}`}
      className={cx(
        "grid min-h-15 grid-cols-[minmax(0,1fr)_auto] items-center gap-x-4 gap-y-1.5 border-b border-line py-2 wide:@min-[480px]:grid-cols-[minmax(0,1fr)_12rem_5rem_7.5rem]",
        fresh && "bg-tint-soft",
      )}
    >
      <span className="grid gap-0.5">
        <strong className="font-medium">
          {cap(said)}
          {time && <span className="font-normal text-ink-soft">{t("list.atTime", { time })}</span>}
        </strong>
        {kind && <small className="text-sm text-muted">{kind}</small>}
      </span>
      <span className="col-start-1 row-start-2 flex flex-wrap items-center gap-x-3 gap-y-1.5 wide:@min-[480px]:col-auto wide:@min-[480px]:row-auto">
        {damaged ? <Badge tone="bad">{t("health.damaged")}</Badge> : <Badge tone="ok">{t("health.checked")}</Badge>}
        {!damaged && (
          <small className={cx("inline-flex items-center gap-1 text-xs", entry.keys ? "text-ink-soft" : "text-muted")}>
            <Icon name={entry.keys ? "key" : "minus"} className="size-3.5" />
            {entry.keys ? t("health.withKeys") : t("health.withoutKeys")}
          </small>
        )}
      </span>
      <span className="col-start-2 row-start-1 text-right text-sm text-ink-soft tabular-nums wide:@min-[480px]:col-auto wide:@min-[480px]:row-auto">
        {size(entry.size)}
      </span>
      <span className="col-start-2 row-start-2 justify-self-end wide:@min-[480px]:col-auto wide:@min-[480px]:row-auto">
        {!damaged && (
          <Button
            kind="secondary"
            className="min-h-9 px-3"
            aria-label={t("list.restoreNamed", { when: madeAt(entry.made) })}
            onClick={onRestore}
          >
            {t("list.restoreAction")}
          </Button>
        )}
      </span>
      {damaged && (entry.problem_reason || entry.problem) && (
        <p className="col-span-full m-0 mb-1 flex gap-2 rounded-sm bg-danger-soft px-3 py-2.5 text-sm">
          <Icon name="alert" className="mt-px size-4 shrink-0 text-danger" />
          {backupProblem(entry.problem_reason, entry.problem_values, entry.problem ?? t("check.damaged"))}
        </p>
      )}
      {entry.uploads_left_out > 0 && (
        <p className="col-span-full m-0 mb-1 text-sm text-ink-soft">
          {t("list.uploadsLeftOut", { count: entry.uploads_left_out })}
        </p>
      )}
    </li>
  );
}

/** The hour and the folder save one after another: each is answered with both. */
const SETTINGS = { id: "backups-settings" };

/** When the daily backup runs: an hour of the day, saved as it changes, one change after another. */
function When({ data }: { data: BackupsPage }) {
  const { t } = useTranslation("backups");
  const client = useQueryClient();
  const save = useSaving({
    scope: SETTINGS,
    mutationFn: (daily_at: string) => call(api.PATCH("/api/v1/server/backups/settings", { body: { daily_at } })),
    said: (answer) => {
      client.setQueryData(backupsQuery.queryKey, answer);
      return t("when.saved", { time: clockTime(answer.daily_at) });
    },
  });
  const hours = Array.from({ length: 24 }, (_, h) => `${String(h).padStart(2, "0")}:00`);
  if (!hours.includes(data.daily_at)) hours.push(data.daily_at);
  hours.sort();
  return (
    <Section id="backups-when" title={t("when.title")} saved={save.saved}>
      <div className="max-w-[16rem]">
        <Choose
          label={t("when.label")}
          value={save.isPending ? save.variables : data.daily_at}
          choices={hours.map((hh) => ({ value: hh, label: clockTime(hh) }))}
          onChange={(value) => save.mutate(value)}
          error={fieldError(save.error, "daily_at")}
        />
      </div>
      <p className="text-sm text-muted">
        {t("when.inZone", { zone: data.time_zone })} {t("when.also")}
      </p>
      <p className="text-sm text-muted">{t("when.manual")}</p>
      {save.error != null && !fieldError(save.error, "daily_at") && <Problem error={asError(save.error)} />}
    </Section>
  );
}

/** Where backups go: the data folder's, or a full path on the server, which its environment may set. */
function Where({ data }: { data: BackupsPage }) {
  const { t } = useTranslation("backups");
  if (!data.folder_set_by) return <WhereForm data={data} />;
  const problem = data.folder_problem;
  return (
    <Section id="backups-where" title={t("where.title")}>
      {problem && (
        <Notice tone="problem" title={t("where.cantBackUp")}>
          <span className="[overflow-wrap:anywhere]">{failedBecause(problem)}</span>
        </Notice>
      )}
      <dl className="flex flex-col gap-1">
        <dt className="text-sm font-semibold text-ink-soft">{t("where.label")}</dt>
        <dd className="font-mono text-md [overflow-wrap:anywhere]">{data.folder}</dd>
      </dl>
      <SetByEnvironment variables={["BOSH_BACKUP_DIR"]} />
      <p className="text-sm text-muted">
        <EachSize data={data} /> {t("where.share")}
      </p>
    </Section>
  );
}

/** About how large each backup is, once there's one to tell by. */
function EachSize({ data }: { data: BackupsPage }) {
  const { t } = useTranslation("backups");
  const newest = data.backups.find((b) => b.health === "checked");
  return newest ? t("where.eachSize", { size: size(newest.size) }) : null;
}

function WhereForm({ data }: { data: BackupsPage }) {
  const { t } = useTranslation("backups");
  const client = useQueryClient();
  const [problem, setProblem] = useState<string | undefined>(undefined);
  const save = useSaving({
    scope: SETTINGS,
    mutationFn: (folder: string | null) => call(api.PATCH("/api/v1/server/backups/settings", { body: { folder } })),
    said: (answer) => {
      client.setQueryData(backupsQuery.queryKey, answer);
      setTyped(answer.folder);
      setProblem(undefined);
      return t("where.saved");
    },
  });
  // Follows the saved folder (another administrator's change) until it's edited here.
  const [typed, setTyped] = useEdited(data.folder, save.isPending ? (save.variables ?? undefined) : undefined);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const folder = typed.trim();
    const now =
      !folder.startsWith("/") && !/^[A-Za-z]:[\\/]/.test(folder) && !folder.startsWith("\\\\")
        ? t("where.fullPath")
        : undefined;
    setProblem(now);
    if (now) return toError();
    if (!save.isPending) save.mutate(folder);
  };
  const [form, toError] = useErrorFocus(save);
  const error = problem ?? fieldError(save.error, "folder");
  return (
    <Section id="backups-where" title={t("where.title")} saved={save.saved}>
      <form ref={form} onSubmit={submit} noValidate className="flex flex-wrap items-end gap-3">
        <Field
          label={t("where.label")}
          value={typed}
          spellCheck={false}
          autoCapitalize="none"
          autoCorrect="off"
          autoComplete="off"
          className="min-w-[14rem] flex-1 [&_input]:font-mono"
          error={error}
          onChange={(event) => {
            setTyped(event.target.value);
            setProblem(undefined);
          }}
        />
        <Button type="submit" kind="secondary" busy={save.isPending && t("where.saving")}>
          {t("where.save")}
        </Button>
      </form>
      <p className="-mt-2 text-sm text-muted">
        {data.folder_is_default ? t("where.inData") : null} <EachSize data={data} /> {t("where.share")}
      </p>
      {!data.folder_is_default && (
        <Button kind="quiet" className="-ml-2 self-start" onClick={() => save.mutate(null)} disabled={save.isPending}>
          {t("where.backToData")}
        </Button>
      )}
      {save.error != null && !fieldError(save.error, "folder") && <Problem error={asError(save.error)} />}
      <p className="text-sm text-muted">{t("where.stay")}</p>
    </Section>
  );
}

/** The server's keys: whether backups carry them, the passphrase, and what losing it means. */
function Keys({ data, onSet }: { data: BackupsPage; onSet: () => void }) {
  const { t } = useTranslation("backups");
  const carried = data.passphrase?.current === true;
  return (
    <Section
      id="backups-keys"
      title={t("keys.title")}
      badge={carried ? <Badge tone="ok">{t("keys.inBackups")}</Badge> : <Badge>{t("keys.leftOut")}</Badge>}
    >
      <p className="text-base text-ink-soft">{t("keys.line")}</p>
      {data.passphrase && (
        <dl className="grid border-t border-line text-base">
          <div className="grid gap-x-3 gap-y-0.5 border-b border-line py-2 wide:grid-cols-[7.5rem_minmax(0,1fr)]">
            <dt className="text-sm text-muted">{t("keys.passphrase")}</dt>
            <dd className="m-0">{t("keys.setWhen", { when: when(data.passphrase.set) })}</dd>
          </div>
        </dl>
      )}
      <div className="rounded-md border border-line-strong px-4 py-3.5">
        <h3 className="mb-1.5 flex items-center gap-2 font-sans text-base font-semibold">
          <Icon name="alert" className="size-4 text-caution" />
          {t("keys.lostTitle")}
        </h3>
        <p className="text-base text-ink-soft">{t("keys.lostMore")}</p>
      </div>
      <div>
        <Button kind={data.passphrase ? "secondary" : "primary"} onClick={onSet}>
          {data.passphrase ? t("keys.change") : t("keys.set")}
        </Button>
      </div>
    </Section>
  );
}

/** What a backup leaves out. */
function NotIn() {
  const { t } = useTranslation("backups");
  const strong = "font-medium text-ink";
  return (
    <Section id="backups-not" title={t("notIn.title")}>
      <ul className="grid list-disc gap-1.5 pl-5 text-base text-ink-soft">
        <li>
          <strong className={strong}>{t("notIn.media")}</strong> {t("notIn.mediaMore")}
        </li>
        <li>
          <strong className={strong}>{t("notIn.made")}</strong> {t("notIn.madeMore")}
        </li>
        <li>
          <strong className={strong}>{t("notIn.recordings")}</strong> {t("notIn.recordingsMore")}
        </li>
      </ul>
    </Section>
  );
}

/** Setting the passphrase, or a new one: twice, 12 characters at least. */
function PassphraseDialog(props: { changing: boolean; onClose: () => void; onSet: () => void }) {
  const { t } = useTranslation("backups");
  const client = useQueryClient();
  const [first, setFirst] = useState("");
  const [again, setAgain] = useState("");
  const [problems, setProblems] = useState<{ first?: string; again?: string }>({});
  const form = useRef<HTMLFormElement>(null);
  const formId = useId();
  const set = useMutation({
    mutationFn: (passphrase: string) => call(api.PUT("/api/v1/server/backups/passphrase", { body: { passphrase } })),
    onSuccess: (passphrase) => {
      client.setQueryData(backupsQuery.queryKey, (was: BackupsPage | undefined) =>
        was ? { ...was, passphrase } : was,
      );
      void client.invalidateQueries({ queryKey: backupsQuery.queryKey });
      props.onSet();
    },
  });
  // The first field has focus once the dialog is open.
  useEffect(() => {
    requestAnimationFrame(() => form.current?.querySelector("input")?.focus());
  }, []);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (set.isPending) return;
    const now = {
      first: [...first].length < 12 ? t("passphrase.tooShort") : undefined,
      again: first !== again ? t("passphrase.noMatch") : undefined,
    };
    if (now.first) now.again = undefined;
    setProblems(now);
    if (!now.first && !now.again) set.mutate(first);
  };
  const serverSaid = fieldError(set.error, "passphrase");
  const held = useHeldOpen(set.isPending, props.onClose);
  return (
    <div ref={held.box} className="contents">
      <Dialog
        key={held.key}
        open
        onClose={held.close}
        editor={{ saving: set.isPending }}
        title={props.changing ? t("passphrase.changeTitle") : t("passphrase.setTitle")}
        description={`${props.changing ? t("passphrase.changeLede") : t("passphrase.setLede")} ${t("passphrase.writeDown")}`}
        actions={
          <>
            <DialogCancel kind="secondary">{t("cancel")}</DialogCancel>
            <DialogSave form={formId} busy={set.isPending && t("passphrase.setting")}>
              {props.changing ? t("passphrase.useNew") : t("passphrase.set")}
            </DialogSave>
          </>
        }
      >
        <form ref={form} id={formId} onSubmit={submit} noValidate className="flex flex-col gap-4">
          <Field
            label={t("passphrase.label")}
            type="password"
            autoComplete="new-password"
            value={first}
            hint={t("passphrase.hint")}
            error={problems.first ?? serverSaid}
            onChange={(event) => {
              setFirst(event.target.value);
              setProblems((was) => ({ ...was, first: undefined }));
              if (serverSaid) set.reset();
            }}
          />
          <Field
            label={t("passphrase.again")}
            type="password"
            autoComplete="new-password"
            value={again}
            error={problems.again}
            onChange={(event) => {
              setAgain(event.target.value);
              setProblems((was) => ({ ...was, again: undefined }));
            }}
          />
        </form>
        {set.error != null && !serverSaid && <Problem error={asError(set.error)} />}
      </Dialog>
    </div>
  );
}

/**
 * Why a backup failed, in words: its reason worded here, with the folder
 * and what the system said put in as they are (specs/api.md#languages);
 * a reason not known here, by the server's English.
 */
export function failedBecause(failure: Pick<BackupFailure, "error" | "reason" | "reason_values">): string {
  const values: Record<string, string | undefined> = failure.reason_values ?? {};
  const said = values.said ?? "";
  switch (failure.reason) {
    case "no_folder":
      return translate("backups:failed.reasons.noFolder", { folder: values.folder ?? "" });
    case "folder_unusable":
      return translate("backups:failed.reasons.folderUnusable", { folder: values.folder ?? "", said });
    case "cant_write":
      return translate("backups:failed.reasons.cantWrite", { path: values.path ?? "", said });
    case "upload_unreadable":
      return translate("backups:failed.reasons.uploadUnreadable", { path: values.path ?? "", said });
    case "check_failed":
      // Nothing said where the check found it isn't a backup at all.
      return backupProblem(
        values.problem,
        values,
        said
          ? translate("backups:failed.reasons.checkFailed", { said })
          : translate("backups:failed.reasons.checkFailedPlain"),
      );
    case "database":
      return translate("backups:failed.reasons.database", { said });
    case "uploads":
      return translate("backups:failed.reasons.uploads", { said });
    case "no_keys":
      return translate("backups:failed.reasons.noKeys");
    case "busy":
      return translate("backups:failed.reasons.busy");
    default:
      // The server's English, a clause: a sentence of its own here.
      return sentence(failure.error);
  }
}

/** `clause` as a sentence: a capital first, and a full stop at the end where it has none. */
function sentence(clause: string): string {
  const text = clause.trim();
  if (!text) return text;
  const capital = text.charAt(0).toUpperCase() + text.slice(1);
  return /[.!?…]$/.test(capital) ? capital : `${capital}.`;
}
