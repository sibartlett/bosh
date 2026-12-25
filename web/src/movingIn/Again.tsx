// Moving in again (specs/moving-in.md#moving-in-again, DESIGN.md#moving-in):
// after a move that finished, "Catch up with Plex", with the Plex
// libraries the last move didn't bring offered to bring now; after one
// that stopped, "Pick up the move", from the step it stopped on. Either
// way the earlier choices hold, and PINs Plex asks for are typed again,
// since a restart or a catch-up forgets them.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { Trans, useTranslation } from "react-i18next";
import { Link, Navigate, useNavigate } from "react-router";
import { api, BACKGROUND, call, Failure } from "../api";
import { lost } from "../focusNearby";
import { andList } from "../format";
import { AreaHead } from "../settings/common";
import {
  Button,
  buttonClass,
  cx,
  Field,
  Icon,
  kindIcon,
  Notice,
  Problem,
  Skeleton,
  Spinner,
  Switch,
  useErrorFocus,
} from "../ui";
import {
  aboutOf,
  area,
  codeOf,
  lookingEvery,
  moveQuery,
  planQuery,
  signInQuery,
  underWay,
  type PersonProgress,
  type PlanAnswer,
  type PlanLibrary,
  type RunInfo,
} from "./data";
import { SignInButton, useBack, WrongAccount } from "./MovingInArea";
import { FolderAsk, FolderPair, SumItem, SumList } from "./Plan";
import { span } from "./Run";
import { itemsOf, stepInSentence } from "./words";

/** Who Plex asks a PIN of before their part can be read: a stopped move's, or anyone protected for a catch-up. */
function askedForPins(run: RunInfo, pickUp: boolean): PersonProgress[] {
  return run.progress.people.filter((p) => {
    if (p.state === "left_out") return false;
    if (pickUp) return p.why === "needs_pin" || (p.not_kept ?? []).includes("playlists_unread");
    return p.pin != null || p.why === "needs_pin";
  });
}

/** What the page goes by. */
interface Shown {
  run: RunInfo;
  pickUp: boolean;
  title: string;
  undoStarted: number | null;
  serverChosen: string | null;
}

export function Again() {
  const { t } = useTranslation("movingIn");
  const move = useQuery(moveQuery);
  const sign = useQuery(signInQuery);
  const back = useBack();
  // What the page showed as this move was asked for: it stays as it is until that's
  // answered, though an event says first that a move is under way.
  const [starting, setStarting] = useState<Shown | null>(null);
  // Found out here, where plex.tv didn't say as they signed in.
  const [notTheirs, setNotTheirs] = useState<{ takesFocus: boolean } | null>(null);
  const page = (shown: Shown) => (
    <AgainSignedIn
      {...shown}
      onStart={() => setStarting(shown)}
      onRefused={() => setStarting(null)}
      onNotTheirs={(takesFocus) => setNotTheirs({ takesFocus })}
    />
  );
  if (starting && !notTheirs) return page(starting);
  if (move.isPending || sign.isPending) {
    return (
      <div className="flex flex-col gap-section" aria-busy="true">
        <AreaHead area="moving-in" title={t("again.title")} back={back} />
        <Skeleton className="h-64 w-full max-w-[52rem]" />
      </div>
    );
  }
  if (move.error && !move.data) return <Problem error={move.error} retry={() => void move.refetch()} />;
  const state = move.data!;
  const run = state.run;
  if (!run || underWay(state.state) || state.state === "none") return <Navigate to={area} replace />;
  const pickUp = state.state === "stopped";
  const title = pickUp ? t("again.pickUpTitle") : t("again.title");
  if (!sign.data?.signed_in) {
    return (
      <div className="flex flex-col gap-section">
        <AreaHead area="moving-in" title={title} back={back} />
        <Notice
          tone="trouble"
          icon="key"
          title={t("again.signInTitle")}
          className="max-w-[52rem]"
          action={
            <div className="flex flex-wrap gap-3">
              <SignInButton after="again" />
            </div>
          }
        >
          {t("again.signInLine")}
        </Notice>
      </div>
    );
  }
  if (notTheirs || state.wrong_account)
    return <NotTheirs title={title} name={run.server_name} takesFocus={!!notTheirs?.takesFocus} />;
  return page({
    run,
    pickUp,
    title,
    undoStarted: state.undo?.started ?? null,
    serverChosen: sign.data.server?.id ?? null,
  });
}

/** The page for an account that doesn't own the server: nothing on it could be started. */
function NotTheirs({ title, name, takesFocus }: { title: string; name: string; takesFocus: boolean }) {
  const page = useRef<HTMLDivElement>(null);
  // It took the place of the button just pressed, and its focus.
  useEffect(() => {
    if (takesFocus && lost()) page.current?.querySelector("button")?.focus();
  }, [takesFocus]);
  return (
    <div ref={page} className="flex flex-col gap-section">
      <AreaHead area="moving-in" title={title} back={useBack()} />
      <WrongAccount name={name} after="again" />
    </div>
  );
}

function AgainSignedIn({
  run,
  pickUp,
  title,
  undoStarted,
  serverChosen,
  onStart,
  onRefused,
  onNotTheirs,
}: Shown & {
  /** Asked for, until it's answered: the page goes on by itself once it's started, and stays when it's refused. */
  onStart: () => void;
  onRefused: () => void;
  /** Refused, as the account signed in doesn't own the server: whether the page in its place takes the focus. */
  onNotTheirs: (takesFocus: boolean) => void;
}) {
  const { t } = useTranslation("movingIn");
  const back = useBack();
  const navigate = useNavigate();
  const client = useQueryClient();
  const [pins, setPins] = useState<Record<string, string>>({});
  const [chosen, setChosen] = useState<Record<string, boolean>>({});
  const [shape, setShape] = useState<string | null>(null);
  const ifNotTheirs = (error: unknown, asked: boolean) => {
    if (codeOf(error) === "plex_not_owned") onNotTheirs(asked || !lost());
  };
  // A catch-up looks through the same Plex server again, for libraries not brought before.
  // `byItself`: nobody asked for it, so dropped as the profile is switched it isn't a change lost.
  const choose = useMutation({
    mutationFn: ({ byItself }: { byItself: boolean }) =>
      call(
        api.POST("/api/v1/moving-in/plex/server", {
          body: { id: run.server_id },
          headers: byItself ? { [BACKGROUND]: "1" } : {},
        }),
      ),
    onSuccess: () => void client.invalidateQueries({ queryKey: planQuery.queryKey }),
    onError: (error, { byItself }) => ifNotTheirs(error, !byItself),
  });
  // Another server's, looked through before this one was chosen again, isn't offered: its libraries aren't this one's.
  const lookedThrough = (of: PlanAnswer) => (of.ready && of.plan?.server.id === run.server_id ? of.plan : undefined);
  const ready = pickUp || serverChosen === run.server_id || choose.isSuccess;
  useEffect(() => {
    if (!pickUp && serverChosen !== run.server_id && choose.isIdle) choose.mutate({ byItself: true });
  }, [pickUp, serverChosen, run.server_id, choose]);
  const plan = useQuery({
    ...planQuery,
    enabled: !pickUp && ready,
    refetchInterval: (query) => (query.state.data && !lookedThrough(query.state.data) ? lookingEvery : false),
  });
  const looked = plan.data && lookedThrough(plan.data);
  const brought = new Set(run.progress.libraries.map((l) => l.section));
  const fresh: PlanLibrary[] =
    looked?.libraries.filter((l) => !brought.has(l.section) && l.status !== "stays_behind") ?? [];
  const asked = askedForPins(run, pickUp);
  const start = useMutation({
    mutationFn: () =>
      call(
        api.POST("/api/v1/moving-in/plex/start", {
          body: {
            again: true,
            bring: null,
            pin: null,
            libraries: fresh
              .filter((l) => chosen[l.section] && l.status !== "where_is_it")
              .map((l) => ({ section: l.section, bring: true, new: false })),
            people: asked
              .filter((p) => pins[p.plex_user])
              .map((p) => ({ plex_user: p.plex_user, becomes: p.becomes ?? "profile", pin: pins[p.plex_user] })),
          },
        }),
      ),
    onSuccess: () => void client.invalidateQueries({ queryKey: moveQuery.queryKey }),
    onError: (error) => ifNotTheirs(error, true),
  });
  const about = aboutOf(start.error);
  const fieldOf = (plexUser: string) =>
    about === plexUser && start.error instanceof Failure
      ? (start.error.fields.people ?? start.error.message)
      : undefined;
  const stepAt = run.steps.indexOf(run.step);
  const still = run.steps.slice(Math.max(0, stepAt)).filter((s) => s !== "report");
  const comesList = pickUp
    ? [
        ...asked.map((p) => ({ icon: "played" as const, text: t("again.theirHistory", { name: p.name }) })),
        { icon: "stack" as const, text: t("again.stillToDo", { what: andList(still.map(stepInSentence)) }) },
        { icon: "tag" as const, text: t("again.nothingTwiceStop") },
      ]
    : [
        { icon: "played" as const, text: t("again.newWatched") },
        { icon: "stack" as const, text: t("again.newCollections") },
        { icon: "pencil" as const, text: t("again.newEdits") },
        { icon: "record" as const, text: t("again.newRules") },
        { icon: "tag" as const, text: t("again.nothingTwice") },
      ];
  const submit = () => {
    const bad = Object.entries(pins).find(([, pin]) => pin && !/^\d{4}$/.test(pin));
    setShape(bad?.[0] ?? null);
    if (bad) return toError();
    onStart();
    start.mutate(undefined, {
      onError: onRefused,
      // Not once the page has been left.
      onSuccess: () =>
        navigate(area, {
          replace: true,
          state: { said: pickUp ? t("again.pickedUpSaid") : t("again.startedSaid") },
        }),
    });
  };
  const [pinFields, toError] = useErrorFocus<HTMLElement>(start);
  return (
    <div className="flex flex-col gap-section">
      <AreaHead area="moving-in" title={title} back={back} />
      <p className="max-w-[52rem] text-base text-ink-soft">
        {pickUp
          ? t("again.pickUpLede", { step: stepInSentence(run.step), when: run.ended ? span(run.ended, null) : "" })
          : t("again.lede", { name: run.server_name, span: span(run.started, null) })}
      </p>
      <SumList id="mv-new" title={pickUp ? t("again.stillTitle") : t("again.newTitle")} items={comesList} />
      {!pickUp && (
        <section aria-labelledby="mv-new-libs" className="flex max-w-[52rem] flex-col gap-3">
          <h2 id="mv-new-libs" className="font-display text-subheading">
            {t("again.librariesTitle")}
          </h2>
          {choose.error != null ? (
            <Problem
              error={choose.error instanceof Error ? choose.error : new Error(String(choose.error))}
              retry={() => choose.mutate({ byItself: false })}
            />
          ) : plan.error ? (
            <Problem error={plan.error} retry={() => void plan.refetch()} />
          ) : !looked ? (
            <p className="flex items-center gap-3 text-base text-ink-soft" role="status">
              <Spinner />
              {t("again.looking", { name: run.server_name })}
            </p>
          ) : fresh.length === 0 ? (
            <p className="text-base text-ink-soft">{t("again.noNewLibraries")}</p>
          ) : (
            <>
              <p className="text-base text-ink-soft">{t("again.newLibrariesLine")}</p>
              <ul className="flex flex-col gap-3">
                {fresh.map((library) => (
                  <li
                    tabIndex={-1}
                    key={library.section}
                    className={cx(
                      "flex flex-col gap-3 rounded-lg border p-4",
                      chosen[library.section] ? "border-line bg-raised" : "border-line",
                    )}
                  >
                    <div className="flex flex-wrap items-center gap-3">
                      <span className="grid size-10 place-items-center rounded-md bg-tint-soft text-primary-soft">
                        <Icon name={kindIcon(library.kind)} className="size-5" />
                      </span>
                      <div className="flex min-w-0 flex-1 flex-col">
                        <h3 className="font-sans text-md font-semibold">{library.title}</h3>
                        <p className="text-sm text-muted">{itemsOf(library.kind, library.items)}</p>
                      </div>
                      <Switch
                        label={t("libraries.bring")}
                        name={t("libraries.bringNamed", { name: library.title })}
                        labelClass="text-sm"
                        disabled={library.status === "where_is_it"}
                        checked={Boolean(chosen[library.section]) && library.status !== "where_is_it"}
                        onChange={(on) => setChosen((was) => ({ ...was, [library.section]: on }))}
                      />
                    </div>
                    {library.status === "where_is_it"
                      ? library.folders.map((folder) =>
                          folder.path ? (
                            <FolderPair key={folder.plex_path} folder={folder} />
                          ) : (
                            <FolderAsk key={folder.plex_path} folder={folder} example={library.example} />
                          ),
                        )
                      : chosen[library.section] && (
                          <p className="text-sm text-ink-soft">
                            {library.status === "new"
                              ? t("again.libraryNew", { name: library.title })
                              : t("again.libraryInto", { into: library.into_name ?? "" })}
                          </p>
                        )}
                  </li>
                ))}
              </ul>
            </>
          )}
        </section>
      )}
      {asked.length > 0 && (
        <section ref={pinFields} aria-labelledby="mv-pins" className="flex max-w-[52rem] flex-col gap-3">
          <h2 id="mv-pins" className="font-display text-subheading">
            {t("again.pinsTitle")}
          </h2>
          <p className="text-base text-ink-soft">{t("again.pinsLine")}</p>
          <div className="flex flex-col gap-4">
            {asked.map((person) => (
              <Field
                key={person.plex_user}
                label={t("pin.label", { name: person.name })}
                required={false}
                value={pins[person.plex_user] ?? ""}
                onChange={(event) =>
                  setPins((was) => ({ ...was, [person.plex_user]: event.target.value.replace(/\D/g, "").slice(0, 4) }))
                }
                inputMode="numeric"
                autoComplete="off"
                className="max-w-[12rem] [&_input]:font-mono [&_input]:tracking-[.3em]"
                hint={t("again.pinHint", { name: person.name })}
                error={shape === person.plex_user ? t("pin.shape") : fieldOf(person.plex_user)}
              />
            ))}
          </div>
        </section>
      )}
      <section aria-labelledby="mv-first" className="flex max-w-[52rem] flex-col gap-3 rounded-lg bg-sunken p-5">
        <h2 id="mv-first" className="sr-only">
          {t("check.whatHappens")}
        </h2>
        <ul className="flex flex-col gap-3">
          <SumItem icon="archive">
            {pickUp ? (
              undoStarted ? (
                t("again.noBackup", { when: span(undoStarted, null) })
              ) : (
                t("again.noBackupYet")
              )
            ) : (
              <Trans t={t} i18nKey="again.backup" components={{ strong: <strong className="font-semibold" /> }} />
            )}
          </SumItem>
          <SumItem icon="shield">
            <Trans t={t} i18nKey="check.plexUnchanged" components={{ strong: <strong className="font-semibold" /> }} />
          </SumItem>
          <SumItem icon="clock">{t("check.keepsGoing")}</SumItem>
        </ul>
      </section>
      {codeOf(start.error) === "conflict" && (
        // The server no longer has this one chosen (a restart, or another chosen since): looked through again when asked.
        <Notice
          tone="trouble"
          icon="refresh"
          title={t("again.chooseAgainTitle", { name: run.server_name })}
          className="max-w-[52rem]"
          action={
            <Button
              kind="secondary"
              onClick={() => {
                start.reset();
                choose.mutate({ byItself: false });
              }}
            >
              {t("again.chooseAgain", { name: run.server_name })}
            </Button>
          }
        >
          {t("again.chooseAgainLine", { name: run.server_name })}
        </Notice>
      )}
      {start.error != null &&
        !asked.some((p) => p.plex_user === about) &&
        !["plex_signed_out", "conflict"].includes(codeOf(start.error) ?? "") && (
          <Problem
            error={start.error instanceof Error ? start.error : new Error(String(start.error))}
            className="max-w-[52rem]"
          />
        )}
      {codeOf(start.error) === "plex_signed_out" && (
        <Notice
          tone="trouble"
          icon="key"
          title={t("again.signInTitle")}
          className="max-w-[52rem]"
          action={
            <div className="flex flex-wrap gap-3">
              <SignInButton after="again" />
            </div>
          }
        >
          {t("again.signInLine")}
        </Notice>
      )}
      <div className="flex max-w-[52rem] flex-wrap items-center justify-between gap-3 border-t border-line pt-5 max-wide:flex-col-reverse max-wide:items-stretch">
        <Link className={buttonClass("quiet", "max-wide:justify-center")} to={area}>
          {t("cancel")}
        </Link>
        <Button kind="primary" icon="move" busy={start.isPending && t("check.starting")} onClick={submit}>
          {pickUp ? t("again.pickUpNow") : t("again.catchUpNow")}
        </Button>
      </div>
    </div>
  );
}
