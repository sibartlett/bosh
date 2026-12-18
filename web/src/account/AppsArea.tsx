// Account → Apps and devices (specs/accounts.md#apps-and-devices,
// mockups/web/account.js): this browser's name, which the account's other
// devices list it by when casting (specs/web.md#casting-and-remote-control),
// and what's signed in to the account that isn't a browser. Jellyfin apps, with how each signed in, and app passwords, each
// ended on its own after asking; New app password names one and shows it
// once, with where to type it. The account's main profile sees the
// account's; another profile, its own. App grants and tool tokens join as
// they come.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useRef, useState, type FormEvent, type ReactNode } from "react";
import { Trans, useTranslation } from "react-i18next";
import { api, call, type Me } from "../api";
import { when } from "../format";
import { PlaceLine, PlacesCredit } from "../places";
import { t as translate } from "../i18n";
import { deviceId } from "../profile";
import { browserCodes, wordedName } from "../remote/socket";
import { aboutFields, asError, fieldError, useEdited, useSay } from "../settings/common";
import { AskFirst, Button, Dialog, DialogCancel, Field, Icon, type IconName, Problem, Skeleton, Stale } from "../ui";
import { appsQuery, type AppPassword, type Apps, type JellyfinApp } from "./data";
import { AccountHead, useHeldOpen } from "./parts";

/** What's being ended, once asked. */
type Ending = { kind: "jellyfin"; app: JellyfinApp } | { kind: "password"; password: AppPassword };

/** An app password just made: its password, shown this once. */
type Made = { name: string; password: string };

export function AppsArea({ me }: { me: Me }) {
  const { t } = useTranslation("account");
  const client = useQueryClient();
  const say = useSay();
  const apps = useQuery(appsQuery);
  const [ending, setEnding] = useState<Ending | null>(null);
  const [making, setMaking] = useState(false);
  const [made, setMade] = useState<Made | null>(null);
  const page = useRef<HTMLDivElement>(null);
  const end = useMutation({
    mutationFn: (what: Ending) =>
      what.kind === "jellyfin"
        ? call(api.DELETE("/api/v1/account/jellyfin-apps/{id}", { params: { path: { id: what.app.id } } }))
        : call(api.DELETE("/api/v1/account/app-passwords/{id}", { params: { path: { id: what.password.id } } })),
    onSuccess: (_answer, what) => {
      const id = what.kind === "jellyfin" ? what.app.id : what.password.id;
      // Focus stays in the list: on the next row's End (else the one before), or the section's heading.
      const rows = [...(page.current?.querySelectorAll<HTMLElement>("li[data-app]") ?? [])];
      const at = rows.findIndex((row) => row.dataset.app === id);
      const near = [...rows.slice(at + 1), ...rows.slice(0, Math.max(at, 0)).reverse()].map((row) => row.dataset.app);
      client.setQueryData<Apps>(
        appsQuery.queryKey,
        (was) =>
          was && {
            jellyfin: was.jellyfin.filter((a) => a.id !== id && !(what.kind === "password" && signedInWith(a) === id)),
            app_passwords: was.app_passwords.filter((p) => p.id !== id),
          },
      );
      say(t("apps.endedSaid", { name: what.kind === "jellyfin" ? appName(what.app) : what.password.name }));
      setEnding(null);
      requestAnimationFrame(() => {
        const next = near
          .map((n) => page.current?.querySelector<HTMLButtonElement>(`li[data-app="${n}"] button:not(:disabled)`))
          .find(Boolean);
        (next ?? document.querySelector<HTMLElement>("main h1"))?.focus();
      });
    },
    // One that ended already, or anything else that changed: the list as it is now.
    onSettled: () => void client.invalidateQueries({ queryKey: appsQuery.queryKey }),
  });
  const data = apps.data;
  return (
    <div ref={page} className="flex flex-col gap-6" aria-busy={apps.isPending || undefined}>
      <AccountHead title={t("areas.apps.name")} line={me.profile.main ? t("apps.line") : t("apps.lineOwn")} />
      {made && (
        <Shown
          // A new one is a new panel: nothing said of the last carries over.
          key={made.password}
          made={made}
          me={me}
          onDone={() => {
            setMade(null);
            // Focus stays near: on the way to make another.
            requestAnimationFrame(() =>
              (
                page.current?.querySelector<HTMLElement>("button[data-app-new]") ??
                document.querySelector<HTMLElement>("main h1")
              )?.focus(),
            );
          }}
        />
      )}
      <div className="has-[>div:empty]:absolute">
        <Stale error={data ? apps.error : null} retry={() => void apps.refetch()} className="max-w-[44rem]" />
      </div>
      {apps.error && !data && <Problem error={apps.error} retry={() => void apps.refetch()} />}
      {apps.isPending && <Skeleton className="h-64 w-full max-w-[52rem]" />}
      <BrowserName />
      {data && (
        <>
          <Group
            id="apps-jellyfin"
            title={t("apps.jellyfin")}
            count={data.jellyfin.length}
            line={t("apps.jellyfinLine")}
          >
            {data.jellyfin.map((app) => (
              <JellyfinRow
                key={app.id}
                app={app}
                me={me}
                held={end.isPending}
                onEnd={() => setEnding({ kind: "jellyfin", app })}
              />
            ))}
          </Group>
          <Group
            id="apps-passwords"
            title={t("apps.passwords")}
            count={data.app_passwords.length}
            line={t("apps.passwordsLine")}
          >
            {data.app_passwords.map((password) => (
              <PasswordRow
                key={password.id}
                password={password}
                held={end.isPending}
                onEnd={() => setEnding({ kind: "password", password })}
              />
            ))}
          </Group>
          <div className="-mt-2">
            <Button data-app-new icon="plus" onClick={() => setMaking(true)}>
              {t("apps.new")}
            </Button>
          </div>
          <PlacesCredit places={data.jellyfin.map((app) => app.place)} />
        </>
      )}
      {ending && (
        <AskFirst
          kind="primary"
          title={t("apps.endTitle", { name: endingName(ending) })}
          confirm={t("apps.endConfirm", { name: endingName(ending) })}
          busy={end.isPending && t("apps.ending")}
          error={end.error}
          onConfirm={() => end.mutate(ending)}
          onCancel={() => {
            end.reset();
            setEnding(null);
          }}
        >
          <p>
            {ending.kind === "jellyfin"
              ? t("apps.endAppBody", { name: endingName(ending) })
              : ending.password.apps > 0
                ? t("apps.endPasswordBody", { name: endingName(ending), count: ending.password.apps })
                : t("apps.endPasswordBodyUnused", { name: endingName(ending) })}
          </p>
        </AskFirst>
      )}
      {making && (
        <NewAppPassword
          me={me}
          onClose={() => setMaking(false)}
          onMade={(made) => {
            setMaking(false);
            setMade(made);
            say(t("apps.madeSaid"));
          }}
        />
      )}
    </div>
  );
}

/** This browser's name query: the one the account gave it, or null for its own. */
const browserNameQuery = () => ({
  queryKey: ["account", "browser", deviceId()],
  queryFn: () => call(api.GET("/api/v1/account/browsers/{id}", { params: { path: { id: deviceId() } } })),
});

/**
 * This browser's name, as the account's other devices list it when casting:
 * empty for its own ("Safari on Mac"), saved as it's left.
 */
function BrowserName() {
  const { t } = useTranslation("account");
  const say = useSay();
  const client = useQueryClient();
  const query = useQuery(browserNameQuery());
  const saved = query.data?.name ?? "";
  const change = useMutation({
    mutationFn: (name: string) =>
      call(
        api.PUT("/api/v1/account/browsers/{id}", {
          params: { path: { id: deviceId() } },
          body: { name: name || null },
        }),
      ),
    onSuccess: (answer) => {
      client.setQueryData(browserNameQuery().queryKey, answer);
      say(answer.name ? t("apps.browserNamed", { name: answer.name }) : t("apps.browserUnnamed"));
    },
  });
  const [name, setName] = useEdited(saved, change.isPending ? change.variables : undefined);
  const save = () => {
    const next = name.trim();
    if (!query.data || next === (change.isPending ? change.variables : saved)) return;
    if (change.isError && next === change.variables) return;
    change.mutate(next);
  };
  return (
    <section aria-labelledby="apps-browser" className="flex max-w-[52rem] flex-col gap-2 border-t border-line pt-6">
      <h2 id="apps-browser" tabIndex={-1} className="font-display text-subheading focus:outline-none">
        {t("apps.browser")}
      </h2>
      <p className="max-w-[44rem] text-base text-ink-soft">{t("apps.browserLine")}</p>
      {query.error && !query.data ? (
        <Problem error={query.error} retry={() => void query.refetch()} />
      ) : (
        <Field
          className="mt-2 max-w-[26rem]"
          label={t("apps.browserName")}
          value={name}
          required={false}
          disabled={!query.data}
          placeholder={wordedName(browserCodes())}
          maxLength={64}
          autoComplete="off"
          error={fieldError(change.error, "name") ?? (change.error ? asError(change.error).message : undefined)}
          onChange={(event) => setName(event.target.value)}
          onBlur={save}
          onKeyDown={(event) => {
            if (event.key === "Enter") save();
          }}
        />
      )}
    </section>
  );
}

/** The app password a Jellyfin app signed in with, if it did. */
function signedInWith(app: JellyfinApp): string | null {
  return app.signed_in_by.by === "app_password" ? app.signed_in_by.app_password.id : null;
}

function appName(app: JellyfinApp): string {
  return app.app || app.device || translate("account:apps.anApp");
}

function endingName(ending: Ending): string {
  return ending.kind === "jellyfin" ? appName(ending.app) : ending.password.name;
}

/** A kind of thing signed in: its heading with how many, what it is, and its rows (or None). */
function Group(props: { id: string; title: string; count: number; line: string; children: ReactNode[] }) {
  const { t } = useTranslation("account");
  return (
    <section aria-labelledby={props.id} className="flex max-w-[52rem] flex-col gap-2 border-t border-line pt-6">
      <div className="flex flex-wrap items-baseline gap-3">
        <h2 id={props.id} tabIndex={-1} className="font-display text-subheading focus:outline-none">
          {props.title}
        </h2>
        <small className="text-sm font-medium text-muted tabular-nums">{props.count}</small>
      </div>
      <p className="max-w-[44rem] text-base text-ink-soft">{props.line}</p>
      {props.count > 0 ? (
        <ul className="mt-2 border-t border-line [&>li:last-child]:border-b-0">{props.children}</ul>
      ) : (
        <p className="text-base text-muted">{t("apps.none")}</p>
      )}
    </section>
  );
}

function Row(props: {
  id: string;
  icon: IconName;
  name: string;
  lines: string[];
  /** Where it was last, under its lines. */
  place?: ReactNode;
  endLabel: string;
  held: boolean;
  onEnd: () => void;
}) {
  const { t } = useTranslation("account");
  return (
    <li data-app={props.id} className="flex flex-wrap items-center gap-x-3.5 gap-y-2 border-b border-line py-4">
      <span className="grid size-10 shrink-0 place-items-center rounded-md bg-tint-soft text-primary-strong">
        <Icon name={props.icon} className="size-5" />
      </span>
      <span className="flex min-w-0 flex-1 basis-56 flex-col gap-0.5">
        <strong className="font-medium break-words">{props.name}</strong>
        {props.lines.map((line) => (
          <small key={line} className="text-sm break-words text-muted">
            {line}
          </small>
        ))}
        {props.place && <small className="text-sm break-words text-muted">{props.place}</small>}
      </span>
      <Button className="max-sm:ml-[3.375rem]" disabled={props.held} aria-label={props.endLabel} onClick={props.onEnd}>
        {t("apps.end")}
      </Button>
    </li>
  );
}

/** How a Jellyfin app signed in, as people say it. */
function how(app: JellyfinApp, me: Me): string {
  const by = app.signed_in_by;
  if (by.by === "quick_connect") {
    return by.approved_by
      ? translate("account:apps.byQuickConnect", {
          name: by.approved_by.id === me.profile.id ? me.profile.name : by.approved_by.name,
        })
      : translate("account:apps.byQuickConnectGone");
  }
  if (by.by === "app_password") return translate("account:apps.byAppPassword", { name: by.app_password.name });
  return translate("account:apps.byPassword");
}

function JellyfinRow({ app, me, held, onEnd }: { app: JellyfinApp; me: Me; held: boolean; onEnd: () => void }) {
  const { t } = useTranslation("account");
  const name = appName(app);
  const first = when(app.created);
  const last = when(app.last_used);
  const where = [app.device && app.device !== name ? app.device : null, t("apps.as", { name: app.profile.name })];
  return (
    <Row
      id={app.id}
      icon="tv"
      name={name}
      lines={[where.filter(Boolean).join(" · "), `${how(app, me)} · ${t("apps.firstLast", { first, last })}`]}
      place={app.address ? <PlaceLine place={app.place} address={app.address} /> : undefined}
      endLabel={t("apps.endNamed", { name, last })}
      held={held}
      onEnd={onEnd}
    />
  );
}

function PasswordRow({ password, held, onEnd }: { password: AppPassword; held: boolean; onEnd: () => void }) {
  const { t } = useTranslation("account");
  const first = when(password.created);
  const apps = password.apps > 0 ? t("apps.signedIn", { count: password.apps }) : t("apps.noneSignedIn");
  const used = password.last_used
    ? t("apps.madeLast", { first, last: when(password.last_used) })
    : t("apps.madeNotUsed", { first });
  return (
    <Row
      id={password.id}
      icon="key"
      name={password.name}
      lines={[`${t("apps.as", { name: password.profile.name })} · ${apps}`, used]}
      endLabel={t("apps.endPasswordNamed", { name: password.name })}
      held={held}
      onEnd={onEnd}
    />
  );
}

/** The app password just made, this once (DESIGN.md#shown-once). Leaving the page forgets it. */
function Shown({ made, me, onDone }: { made: Made; me: Me; onDone: () => void }) {
  const { t } = useTranslation("account");
  const id = useId();
  const field = useRef<HTMLInputElement>(null);
  const [copied, setCopied] = useState("");
  useEffect(() => {
    field.current?.focus();
    field.current?.select();
  }, [made]);
  const copy = async () => {
    field.current?.select();
    try {
      await navigator.clipboard.writeText(made.password);
      setCopied(t("apps.copied"));
    } catch {
      setCopied(t("apps.copyByHand"));
    }
  };
  return (
    <section aria-labelledby={`${id}-h`} className="flex max-w-[40rem] flex-col gap-3 rounded-lg bg-tint-soft p-5">
      <h2 id={`${id}-h`} className="flex items-center gap-2.5 font-display text-subheading">
        <Icon name="key" className="size-5 shrink-0 text-primary-strong" />
        {t("apps.shownTitle", { name: made.name })}
      </h2>
      <div className="flex flex-col gap-1.5">
        <label htmlFor={id} className="sr-only">
          {t("apps.shownLabel")}
        </label>
        <div className="flex gap-2 max-sm:flex-col">
          <input
            ref={field}
            id={id}
            readOnly
            value={made.password}
            spellCheck={false}
            autoComplete="off"
            onFocus={(event) => event.currentTarget.select()}
            className="block h-12 min-w-0 flex-1 rounded-sm border border-line-control bg-raised px-3 font-mono text-md tracking-[0.06em] text-ink"
          />
          <Button icon="copy" onClick={() => void copy()}>
            {t("apps.copy")}
          </Button>
        </div>
        <p role="status" className="min-h-5 text-sm font-medium text-primary-strong">
          {copied}
        </p>
      </div>
      <p className="text-base">
        <Trans
          t={t}
          i18nKey="apps.shownWhere"
          values={{ app: made.name, profile: me.profile.name, name: me.account.name }}
          components={{ name: <bdi className="font-mono" /> }}
        />
      </p>
      <p className="text-base text-ink">
        <strong>{t("apps.shownOnce")}</strong> {t("apps.shownLost")}
      </p>
      <div>
        <Button kind="primary" onClick={onDone}>
          {t("apps.done")}
        </Button>
      </div>
    </section>
  );
}

function NewAppPassword({ me, onClose, onMade }: { me: Me; onClose: () => void; onMade: (made: Made) => void }) {
  const { t } = useTranslation("account");
  const client = useQueryClient();
  const [name, setName] = useState("");
  const [problem, setProblem] = useState<string | undefined>();
  const make = useMutation({
    mutationFn: (value: string) => call(api.POST("/api/v1/account/app-passwords", { body: { name: value } })),
    onSuccess: (answer) => {
      client.setQueryData<Apps>(
        appsQuery.queryKey,
        (was) => was && { ...was, app_passwords: [answer.app_password, ...was.app_passwords] },
      );
      void client.invalidateQueries({ queryKey: appsQuery.queryKey });
      onMade({ name: answer.app_password.name, password: answer.password });
    },
  });
  const held = useHeldOpen(make.isPending, onClose);
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const value = name.trim();
    if (!value) {
      setProblem(t("apps.nameNeeded"));
      const input = event.currentTarget.querySelector("input");
      requestAnimationFrame(() => input?.focus());
      return;
    }
    setProblem(undefined);
    make.mutate(value);
  };
  return (
    <Dialog
      key={held.key}
      open
      onClose={held.onClose}
      editor={{ saving: make.isPending }}
      title={t("apps.newTitle")}
      description={t("apps.newLine", { name: me.profile.name })}
    >
      <form noValidate onSubmit={submit} className="flex flex-col gap-4">
        <Field
          label={t("apps.newName")}
          hint={t("apps.newNameHint")}
          placeholder={t("apps.newNamePlaceholder")}
          autoComplete="off"
          maxLength={64}
          autoFocus
          value={name}
          error={problem ?? fieldError(make.error, "name")}
          onChange={(event) => setName(event.target.value)}
        />
        {make.error && !aboutFields(make.error) && <Problem error={asError(make.error)} />}
        <div className="flex flex-wrap justify-end gap-3">
          <DialogCancel kind="quiet">{t("cancel")}</DialogCancel>
          <Button type="submit" kind="primary" busy={make.isPending && t("apps.making")}>
            {t("apps.make")}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}
