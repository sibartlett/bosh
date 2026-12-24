// What was found on Plex, a step at a time, writing nothing
// (specs/moving-in.md#the-steps, DESIGN.md#moving-in): looking through
// Plex, then Libraries (where each goes, its folders asked for where Bosh
// couldn't find them), People (what each becomes, their limits, PINs
// checked with Plex), What to bring, and the last check before Move in now.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useRef, useState, type FormEvent, type ReactNode } from "react";
import { Trans, useTranslation } from "react-i18next";
import { Link, Navigate, useNavigate, useParams } from "react-router";
import { api, BACKGROUND, call, Failure, type Me } from "../api";
import { nameList, count } from "../format";
import { locale } from "../i18n";
import { initialOf } from "../initial";
import { AreaHead, asError, useFlash, useSay } from "../settings/common";
import {
  Badge,
  Button,
  cx,
  Field,
  FolderPicker,
  Icon,
  kindIcon,
  Notice,
  Problem,
  Spinner,
  Switch,
  type IconName,
  NamesIn,
  useErrorFocus,
} from "../ui";
import {
  aboutOf,
  area,
  chooseBring,
  chooseLibrary,
  choosePerson,
  codeOf,
  comes,
  forgetChoices,
  keepPlan,
  libraryChoice,
  lookingEvery,
  moveQuery,
  needsPin,
  personChoice,
  planQuery,
  setPin,
  signedOut,
  signInQuery,
  startRequest,
  useChoices,
  usePins,
  type Choices,
  type Plan,
  type PlanFolder,
  type PlanLibrary,
  type PlanPerson,
} from "./data";
import { ChoosingSteps, ForgotNotice, PlanFoot, useBack, type ChoosingStep } from "./MovingInArea";
import { itemsOf, notKeptLines, planNotKept, presetName } from "./words";

const planSteps = ["libraries", "people", "bring", "check"] as const;
type PlanStep = (typeof planSteps)[number];

function isPlanStep(step: string | undefined): step is PlanStep {
  return planSteps.includes(step as PlanStep);
}

/** The plan, asked for while looking goes on; the server chosen again where a restart forgot it. */
function usePlan() {
  const chosen = useChoices();
  const sign = useQuery(signInQuery);
  const plan = useQuery({
    ...planQuery,
    refetchInterval: (query) => (query.state.data && !query.state.data.ready ? lookingEvery : false),
  });
  const again = useMutation({
    // Nobody asked for it, so dropped as the profile is switched it isn't a change lost.
    mutationFn: (id: string) =>
      call(api.POST("/api/v1/moving-in/plex/server", { body: { id }, headers: { [BACKGROUND]: "1" } })),
    onSuccess: () => void plan.refetch(),
  });
  const noServer = codeOf(plan.error) === "conflict";
  useEffect(() => {
    if (noServer && sign.data?.signed_in && chosen.server && again.isIdle) again.mutate(chosen.server);
  }, [noServer, sign.data?.signed_in, chosen.server, again]);
  const found = plan.data?.plan;
  useEffect(() => {
    if (found) keepPlan(found);
  }, [found]);
  return {
    plan,
    again,
    noServer,
    signedOut: signedOut(plan.error) || sign.data?.signed_in === false,
    kept: chosen.plan,
  };
}

export function PlanPage({ me }: { me: Me }) {
  const { t } = useTranslation("movingIn");
  const { step } = useParams();
  const { plan, again, noServer, signedOut: forgot, kept } = usePlan();
  const say = useSay();
  const flash = useFlash();
  const back = useBack();
  const wasLooking = useRef(false);
  const answer = plan.data;
  useEffect(() => {
    if (answer && !answer.ready) wasLooking.current = true;
    if (answer?.ready && answer.plan && wasLooking.current) {
      wasLooking.current = false;
      say(
        t("looking.found", {
          libraries: answer.plan.libraries.length,
          people: answer.plan.people.length,
          name: answer.plan.server.name,
        }),
      );
    }
  }, [answer, say, t]);
  if (!isPlanStep(step)) return <Navigate to={`${area}/plan/libraries`} replace />;
  // A restart forgot the sign-in: what was found is kept, and the choices.
  const shown = forgot ? kept : answer?.plan;
  const title = shown ? t(`plan.titles.${step}`, { name: shown.server.name }) : t("looking.title");
  const head = <AreaHead area="moving-in" title={title} back={back} />;
  if (!shown) {
    if (forgot) return <Navigate to={area} replace />;
    if (noServer && !again.isPending && (again.isError || !kept)) return <Navigate to={`${area}/server`} replace />;
    if (plan.error && !noServer) {
      return (
        <div className="flex flex-col gap-section">
          {head}
          <ChoosingSteps at="libraries" />
          <Problem error={plan.error} retry={() => void plan.refetch()} />
        </div>
      );
    }
    return (
      <div className="flex flex-col gap-section">
        {head}
        <ChoosingSteps at="libraries" />
        <Looking checks={answer?.checks} />
      </div>
    );
  }
  return (
    <div className="flex flex-col gap-section">
      {head}
      <ChoosingSteps at={step as ChoosingStep} />
      {flash && <Notice tone="good" title={flash} className="max-w-[52rem]" />}
      {forgot && <ForgotNotice />}
      {step === "libraries" && <Libraries plan={shown} />}
      {step === "people" && <People plan={shown} me={me} />}
      {step === "bring" && <BringPage plan={shown} />}
      {step === "check" && <Check plan={shown} forgot={forgot} />}
    </div>
  );
}

/** Looking through Plex: the dry run, its checks ticked off. */
function Looking({
  checks,
}: {
  checks: { libraries: boolean; folders: boolean; people: boolean; watched: boolean } | undefined;
}) {
  const { t } = useTranslation("movingIn");
  const rows = (["libraries", "folders", "people", "watched"] as const).map((id) => ({
    id,
    done: Boolean(checks?.[id]),
  }));
  const now = rows.find((r) => !r.done)?.id;
  return (
    <div className="flex max-w-[44rem] flex-col gap-4 rounded-lg bg-sunken p-6" role="status" aria-busy="true">
      <p className="text-base text-ink-soft">{t("looking.line")}</p>
      <ul className="flex flex-col gap-3">
        {rows.map((row) => (
          <li
            key={row.id}
            className={cx(
              "flex items-center gap-3 text-base",
              row.done ? "text-ink" : row.id === now ? "font-medium text-ink" : "text-muted",
            )}
          >
            {row.done ? (
              <Icon name="check" className="size-5 text-primary" />
            ) : row.id === now ? (
              <Spinner />
            ) : (
              <Icon name="clock" className="size-5" />
            )}
            <span>
              {t(`looking.checks.${row.id}`)}
              <span className="sr-only">
                {row.done ? t("looking.doneMark") : row.id === now ? t("looking.nowMark") : ""}
              </span>
            </span>
          </li>
        ))}
      </ul>
    </div>
  );
}

// Libraries -------------------------------------------------------------

/** Where Plex and Bosh see the same files, where they differ: Plex `/data/media`, Bosh `/volume1/media`. */
function seenAt(plan: Plan): [string, string] | "same" | null {
  const folders = plan.libraries.flatMap((l) => l.folders);
  const trim = (path: string) => path.replace(/(.)\/+$/, "$1");
  for (const folder of folders) {
    if (!folder.path || trim(folder.path) === trim(folder.plex_path)) continue;
    const a = trim(folder.plex_path).split("/");
    const b = trim(folder.path).split("/");
    // Only a folder that ends alike says where the two see the same files.
    if (a.at(-1) !== b.at(-1)) continue;
    while (a.length > 1 && b.length > 1 && a.at(-1) === b.at(-1)) {
      a.pop();
      b.pop();
    }
    return [a.join("/") || "/", b.join("/") || "/"];
  }
  // The same only where some folder says so; nothing said where none does.
  const placed = folders.filter((f) => f.path);
  return placed.length > 0 && placed.every((f) => trim(f.path!) === trim(f.plex_path)) ? "same" : null;
}

function Libraries({ plan }: { plan: Plan }) {
  const { t } = useTranslation("movingIn");
  const chosen = useChoices();
  const paths = seenAt(plan);
  const found = plan.libraries.filter((l) => l.status === "new").length;
  const look = plan.libraries.filter((l) => l.status === "check_this").length;
  const ask = plan.libraries.filter((l) => l.status === "where_is_it").length;
  const list = useRef<HTMLUListElement>(null);
  // Keep a library in place while the owner fixes its folders.
  const [order] = useState(() => {
    const statuses = ["where_is_it", "check_this", "new", "already_here", "stays_behind"];
    return new Map(plan.libraries.map((library) => [library.section, statuses.indexOf(library.status)]));
  });
  const [tried, setTried] = useState(false);
  // Brought without its folder found: the move would leave it out.
  const unplaced = plan.libraries.filter((l) => l.status === "where_is_it" && libraryChoice(l, chosen).bring).length;
  const lines = [
    found ? t("libraries.found", { count: found }) : null,
    look ? t("libraries.needLook", { count: look }) : null,
    ask ? t("libraries.notFound", { count: ask }) : null,
  ].filter((x): x is string => Boolean(x));
  return (
    <>
      <p className="max-w-[52rem] text-base text-ink-soft">
        {Array.isArray(paths) ? (
          <Trans
            t={t}
            i18nKey="libraries.paths"
            values={{ plex: paths[0], here: paths[1] }}
            components={{ code: <span className="font-mono text-sm" /> }}
          />
        ) : paths === "same" ? (
          `${t("libraries.samePaths")} `
        ) : null}
        {Array.isArray(paths) && " "}
        {lines.join(" ")}
      </p>
      {plan.libraries.length === 0 ? (
        <p className="text-base text-muted">{t("libraries.none")}</p>
      ) : (
        <ul ref={list} className="flex max-w-[52rem] flex-col gap-3">
          {[...plan.libraries]
            .sort((a, b) => (order.get(a.section) ?? 5) - (order.get(b.section) ?? 5))
            .map((library) => (
              <LibraryCard key={library.section} library={library} chosen={chosen} tried={tried} />
            ))}
        </ul>
      )}
      <PlanFoot
        back={`${area}/server`}
        next={{
          to: `${area}/plan/people`,
          label: t("continue"),
          onClick: (event) => {
            if (unplaced === 0) return;
            event.preventDefault();
            setTried(true);
            list.current?.querySelector<HTMLElement>("[data-folder-ask] button[aria-expanded]")?.focus();
          },
        }}
        status={tried && unplaced > 0 ? t("libraries.unplaced", { count: unplaced }) : ""}
      />
    </>
  );
}

function LibraryCard({ library, chosen, tried }: { library: PlanLibrary; chosen: Choices; tried: boolean }) {
  const { t } = useTranslation("movingIn");
  const choice = libraryChoice(library, chosen);
  const behind = library.status === "stays_behind";
  const off = !behind && !choice.bring;
  const looks = !off && (library.status === "check_this" || library.status === "where_is_it");
  const pill: Record<PlanLibrary["status"], ReactNode> = {
    already_here: <Badge tone="ok">{t("libraries.status.already_here")}</Badge>,
    new: <Badge tone="ok">{t("libraries.status.new")}</Badge>,
    check_this: <Badge className="bg-caution-soft text-ink">{t("libraries.status.check_this")}</Badge>,
    where_is_it: <Badge className="bg-caution-soft text-ink">{t("libraries.status.where_is_it")}</Badge>,
    stays_behind: <Badge>{t("libraries.status.stays_behind")}</Badge>,
  };
  const headingId = useId();
  return (
    <li
      tabIndex={-1}
      aria-labelledby={headingId}
      className={cx(
        "flex flex-col gap-3 rounded-lg border p-4",
        behind ? "border-dashed border-line-control" : off ? "border-line bg-transparent" : "border-line bg-raised",
        looks && "border-[color-mix(in_srgb,var(--color-caution)_45%,var(--color-line))]",
      )}
    >
      <div className="flex flex-wrap items-center gap-3">
        <span
          className={cx(
            "grid size-10 place-items-center rounded-md",
            off || behind ? "bg-well text-muted" : "bg-tint-soft text-primary-soft",
          )}
        >
          <Icon name={library.kind === "photos" ? "image" : kindIcon(library.kind)} className="size-5" />
        </span>
        <div className="flex min-w-0 flex-1 flex-col">
          <h3 id={headingId} className="font-sans text-md font-semibold">
            {library.title}
          </h3>
          <p className="text-sm text-muted">{itemsOf(library.kind, library.items)}</p>
        </div>
        <div className="flex items-center gap-4 max-wide:basis-full max-wide:justify-between">
          {pill[library.status]}
          {!behind && (
            <Switch
              label={t("libraries.bring")}
              name={t("libraries.bringNamed", { name: library.title })}
              labelClass="text-sm"
              checked={choice.bring}
              onChange={(bring) => chooseLibrary(library.section, { bring }, choice)}
            />
          )}
        </div>
      </div>
      <div className="flex flex-col gap-3 pl-13 max-wide:pl-0">
        {off ? (
          <Dest icon="minus" quiet>
            {t("libraries.leftOut")}
          </Dest>
        ) : (
          <Where library={library} chosen={chosen} tried={tried} />
        )}
      </div>
    </li>
  );
}

function Dest({
  icon,
  children,
  caution,
  quiet,
}: {
  icon: IconName;
  children: ReactNode;
  caution?: boolean;
  quiet?: boolean;
}) {
  return (
    <p className={cx("flex items-start gap-2 text-base", quiet ? "text-ink-soft" : "text-ink")}>
      <Icon
        name={icon}
        className={cx("mt-0.5 size-5 shrink-0", caution ? "text-caution" : quiet ? "text-muted" : "text-primary")}
      />
      <span>{children}</span>
    </p>
  );
}

function Where({ library, chosen, tried }: { library: PlanLibrary; chosen: Choices; tried: boolean }) {
  const { t } = useTranslation("movingIn");
  const choice = libraryChoice(library, chosen);
  const plexPaths = nameList(library.folders.map((f) => f.plex_path));
  const checked = library.folders.reduce((n, f) => n + f.checked, 0);
  const sampled = library.folders.reduce((n, f) => n + f.sampled, 0);
  switch (library.status) {
    case "already_here":
      return (
        <Dest icon="check">
          <Trans
            t={t}
            i18nKey="libraries.into"
            values={{ name: library.into_name ?? "" }}
            components={{ strong: <strong className="font-semibold" /> }}
          />{" "}
          <small className="text-sm text-muted">
            {t("libraries.intoCheck", { paths: plexPaths, checked, sampled })}
          </small>
        </Dest>
      );
    case "check_this": {
      const value = choice.asNew ? "new" : (choice.into ?? "");
      return (
        <>
          <Dest icon="alert" caution>
            {t("libraries.split", {
              split: nameList(
                (library.split ?? []).map((s) => t("libraries.splitPart", { count: s.files, name: s.name })),
              ),
            })}
          </Dest>
          <Field label={t("libraries.goesInto")} hint={t("libraries.goesIntoHint")} className="max-w-[24rem]">
            {(control) => (
              <select
                {...control}
                value={value}
                onChange={(event) =>
                  chooseLibrary(
                    library.section,
                    event.target.value === "new" ? { asNew: true } : { asNew: false, into: event.target.value },
                    choice,
                  )
                }
              >
                {(library.split ?? []).map((s) => (
                  <option key={s.library} value={s.library}>
                    {s.name}
                  </option>
                ))}
                <option value="new">{t("libraries.aNewOne", { name: library.title })}</option>
              </select>
            )}
          </Field>
        </>
      );
    }
    case "new":
      return (
        <>
          <Dest icon="plus">
            <Trans
              t={t}
              i18nKey={
                library.kind === "shows"
                  ? "libraries.newShows"
                  : library.kind === "music"
                    ? "libraries.newMusic"
                    : "libraries.newMovies"
              }
              values={{ name: library.title }}
              components={{ strong: <strong className="font-semibold" /> }}
            />
          </Dest>
          {library.folders.map((folder) => (
            <FolderPair key={folder.plex_path} folder={folder} />
          ))}
        </>
      );
    case "where_is_it":
      return (
        <>
          <Dest icon="folder" caution>
            {t("libraries.cantFind")}
          </Dest>
          {library.folders.map((folder) =>
            folder.path ? (
              <FolderPair key={folder.plex_path} folder={folder} />
            ) : (
              <FolderAsk key={folder.plex_path} folder={folder} example={library.example} required={tried} />
            ),
          )}
        </>
      );
    default:
      return (
        <Dest icon="minus" quiet>
          {t("libraries.photos")}
        </Dest>
      );
  }
}

/** Where Plex and Bosh see one of a new library's folders, and what was checked there. */
export function FolderPair({ folder }: { folder: PlanFolder }) {
  const { t } = useTranslation("movingIn");
  const all = folder.sampled > 0 && folder.checked === folder.sampled;
  return (
    <dl className="grid gap-x-6 gap-y-2 rounded-md bg-sunken px-4 py-3 text-base wide:grid-cols-2">
      <div className="flex min-w-0 flex-col gap-0.5">
        <dt className="text-sm text-muted">{t("libraries.plexSees")}</dt>
        <dd className="font-mono text-sm break-all">{folder.plex_path}</dd>
      </div>
      <div className="flex min-w-0 flex-col gap-0.5">
        <dt className="text-sm text-muted">{t("libraries.boshSees")}</dt>
        <dd className="flex flex-col gap-1">
          <span className="font-mono text-sm break-all">{folder.path}</span>
          <small className="flex items-center gap-1.5 text-sm text-primary-strong">
            <Icon name="check" className="size-4" />
            {folder.sampled === 0
              ? t("libraries.thereNoFiles")
              : all
                ? t(folder.how === "looked_for" ? "libraries.foundAll" : "libraries.thereAll", {
                    count: folder.sampled,
                  })
                : t(folder.how === "looked_for" ? "libraries.foundSome" : "libraries.thereSome", {
                    count: folder.sampled,
                    checked: folder.checked,
                  })}
          </small>
        </dd>
      </div>
    </dl>
  );
}

/** A folder Bosh couldn't find, chosen on the server's disk, and checked by Plex's own files. */
export function FolderAsk({
  folder,
  example,
  required,
}: {
  folder: PlanFolder;
  example?: string | null;
  required?: boolean;
}) {
  const { t } = useTranslation("movingIn");
  const client = useQueryClient();
  const say = useSay();
  const id = useId();
  const [path, setPath] = useState<string | null>(null);
  const [missing, setMissing] = useState(false);
  const [notThere, setNotThere] = useState<{ path: string; example?: string | null } | null>(null);
  const check = useMutation({
    mutationFn: (chosen: string) =>
      call(api.POST("/api/v1/moving-in/plex/folder", { body: { plex_path: folder.plex_path, path: chosen } })),
    onSuccess: (result, chosen) => {
      if (!result.found) {
        setNotThere({ path: chosen, example: result.example ?? example });
        return;
      }
      setNotThere(null);
      say(t("libraries.foundSaid", { path: chosen, count: result.sampled, checked: result.checked }));
      const card = document.getElementById(`${id}-q`)?.closest("li");
      void client.invalidateQueries({ queryKey: planQuery.queryKey }).then(() => {
        if (card) requestAnimationFrame(() => card.focus());
      });
    },
  });
  const choose = (chosen: string) => {
    setPath(chosen);
    setMissing(false);
    setNotThere(null);
    check.mutate(chosen);
  };
  const fieldError =
    check.error instanceof Failure ? (check.error.fields.path ?? check.error.fields.plex_path) : undefined;
  const error =
    missing || (required && path === null)
      ? t("libraries.askMissing")
      : notThere
        ? notThere.example
          ? t("libraries.notThereExample", { path: notThere.path, example: notThere.example })
          : t("libraries.notThere", { path: notThere.path })
        : fieldError;
  return (
    <div role="group" aria-labelledby={`${id}-q`} data-folder-ask className="flex flex-col gap-2">
      <p id={`${id}-q`} className="text-sm font-semibold text-ink-soft">
        {t("libraries.ask", { path: folder.plex_path })}
      </p>
      <FolderPicker
        label={t("libraries.ask", { path: folder.plex_path })}
        near={path ?? folder.plex_path}
        chosen={path}
        error={error}
        busy={check.isPending && t("libraries.checking")}
        onChoose={choose}
        onCancel={() => setMissing(path === null)}
      />
      {check.error != null && !fieldError && <Problem error={asError(check.error)} />}
    </div>
  );
}

// People ----------------------------------------------------------------

function People({ plan, me }: { plan: Plan; me: Me }) {
  const { t } = useTranslation("movingIn");
  const chosen = useChoices();
  const checked = usePins();
  return (
    <>
      <p className="max-w-[52rem] text-base text-ink-soft">{t("people.lede")}</p>
      {plan.people.length === 0 ? (
        <p className="text-base text-muted">{t("people.none")}</p>
      ) : (
        <ul className="flex max-w-[52rem] flex-col gap-3">
          {plan.people.map((person) => (
            <PersonCard key={person.plex_user} person={person} plan={plan} chosen={chosen} checked={checked} me={me} />
          ))}
        </ul>
      )}
      {plan.friends > 0 && (
        <p className="flex max-w-[52rem] items-start gap-2 text-base text-ink-soft">
          <Icon name="person" className="mt-0.5 size-5 shrink-0 text-muted" />
          <span>
            <Trans
              t={t}
              i18nKey="people.friends"
              count={plan.friends}
              values={{ n: count(plan.friends) }}
              components={{ users: <Link to="/settings/users" className="tap-line font-semibold" /> }}
            />
          </span>
        </p>
      )}
      <PlanFoot back={`${area}/plan/libraries`} next={{ to: `${area}/plan/bring`, label: t("continue") }} />
    </>
  );
}

/** A person's avatar: Plex's initial on a tone. */
export function Avatar({ name, small }: { name: string; small?: boolean }) {
  const tone = (([...name].reduce((n, c) => n + (c.codePointAt(0) ?? 0), 0) % 4) + 1) as 1 | 2 | 3 | 4;
  const tones = {
    1: "bg-tint text-primary-strong",
    2: "bg-spring-soft text-on-spring",
    3: "bg-well text-ink",
    4: "bg-caution-soft text-ink",
  };
  return (
    <span
      className={cx(
        "grid shrink-0 place-items-center rounded-full font-semibold",
        small ? "size-8 text-sm" : "size-10 text-md",
        tones[tone],
      )}
      aria-hidden="true"
    >
      {initialOf(name, locale())}
    </span>
  );
}

function PersonCard({
  person,
  plan,
  chosen,
  checked,
  me,
}: {
  person: PlanPerson;
  plan: Plan;
  chosen: Choices;
  checked: Record<string, string>;
  me: Me;
}) {
  const { t } = useTranslation("movingIn");
  const choice = personChoice(person, chosen);
  const out = choice.becomes === "leave_out";
  const missingPin = needsPin(person, chosen, checked);
  const headingId = useId();
  const preset = presetName(person.restriction);
  const what =
    person.kind === "you"
      ? t("people.kinds.you")
      : person.kind === "member"
        ? t("people.kinds.member")
        : preset
          ? t("people.kinds.managedPreset", { preset })
          : t("people.kinds.managed");
  return (
    <li
      aria-labelledby={headingId}
      className={cx(
        "flex flex-col gap-3 rounded-lg border p-4",
        out ? "border-line bg-transparent" : "border-line bg-raised",
        missingPin && "border-[color-mix(in_srgb,var(--color-caution)_45%,var(--color-line))]",
      )}
    >
      <div className="flex flex-wrap items-center gap-3">
        <Avatar name={person.name} />
        <div className="flex min-w-0 flex-1 flex-col">
          <h3 id={headingId} className="font-sans text-md font-semibold">
            {person.name}
          </h3>
          <p className="text-sm text-muted">{what}</p>
        </div>
        {missingPin && <Badge className="bg-caution-soft text-ink">{t("people.needsPin")}</Badge>}
      </div>
      <div className="flex flex-col gap-3 pl-13 max-wide:pl-0">
        {person.kind === "you" ? (
          <You me={me} checked={checked} pin={person.protected} />
        ) : (
          <BecomesField person={person} choice={choice} />
        )}
        {choice.becomes === "profile" && person.kind !== "you" && !person.found_again && (
          <Limits person={person} plan={plan} />
        )}
        {!out && person.kind !== "you" && person.protected && (
          <PinRow
            person={person}
            becomes={choice.becomes}
            joined={choice.becomes === "join" ? person.profile_name : null}
            checked={checked}
          />
        )}
      </div>
    </li>
  );
}

/** The owner's own card: a PIN offered only where their Plex profile has one. */
function You({ me, checked, pin }: { me: Me; checked: Record<string, string>; pin: boolean }) {
  const { t } = useTranslation("movingIn");
  const [open, setOpen] = useState(checked[""] !== undefined);
  // One typed before, too short, says so without being left again.
  const [blurred, setBlurred] = useState(checked[""] !== undefined);
  const field = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (open && checked[""] === undefined) field.current?.focus();
  }, [open, checked]);
  return (
    <>
      <Dest icon="person">
        <Trans
          t={t}
          i18nKey="people.yourProfile"
          values={{ name: me.profile.name }}
          components={{ strong: <strong className="font-semibold" /> }}
        />
      </Dest>
      {!pin ? null : open ? (
        <Field
          ref={field}
          label={t("people.ownPin")}
          required={false}
          value={checked[""] ?? ""}
          onChange={(event) => setPin("", event.target.value.replace(/\D/g, "").slice(0, 6) || null)}
          inputMode="numeric"
          autoComplete="off"
          className="max-w-[16rem] [&_input]:font-mono"
          hint={t("people.ownPinHint")}
          onFocus={() => setBlurred(false)}
          onBlur={() => setBlurred(true)}
          error={blurred && checked[""] && checked[""].length < 4 ? t("people.ownPinShape") : undefined}
        />
      ) : (
        <Button kind="quiet" icon="lock" className="-ml-2 self-start" onClick={() => setOpen(true)}>
          {t("people.giveOwnPin")}
        </Button>
      )}
    </>
  );
}

function BecomesField({
  person,
  choice,
}: {
  person: PlanPerson;
  choice: { becomes: PlanPerson["becomes"]; profile?: string };
}) {
  const { t } = useTranslation("movingIn");
  const options: { value: string; label: string }[] = [];
  if (person.found_again)
    options.push({
      value: "profile",
      label: t("people.becomes.foundAgain", { name: person.profile_name ?? person.name }),
    });
  else {
    if (person.profile && person.profile_name)
      options.push({ value: "join", label: t("people.becomes.join", { name: person.profile_name }) });
    options.push({
      value: "profile",
      label: person.profile ? t("people.becomes.newProfile") : t("people.becomes.profile"),
    });
  }
  if (person.can_be_account) options.push({ value: "account", label: t("people.becomes.account") });
  options.push({ value: "leave_out", label: t("people.becomes.leaveOut") });
  const hint =
    choice.becomes === "account"
      ? t("people.accountHint", { name: person.name })
      : choice.becomes === "join" || (choice.becomes === "profile" && person.found_again)
        ? t("people.joinHint", { name: person.profile_name ?? person.name })
        : choice.becomes === "leave_out"
          ? t("people.leaveOutHint", { name: person.name })
          : undefined;
  return (
    <Field label={t("people.becomesLabel")} hint={hint} className="max-w-[24rem]">
      {(control) => (
        <select
          {...control}
          value={choice.becomes}
          onChange={(event) => {
            const becomes = event.target.value as PlanPerson["becomes"];
            choosePerson(person.plex_user, {
              becomes,
              profile: becomes === "join" ? (person.profile ?? undefined) : undefined,
            });
          }}
        >
          {options.map((o) => (
            <option key={o.value} value={o.value}>
              {o.label}
            </option>
          ))}
        </select>
      )}
    </Field>
  );
}

/** A person's limits from Plex, as one quiet row of icons and words: for a new profile, as one already here keeps its own. */
function Limits({ person, plan }: { person: PlanPerson; plan: Plan }) {
  const { t } = useTranslation("movingIn");
  const l = person.limits;
  const labelsReplaceAge = Boolean(l.shown?.length && l.show !== "as_well");
  const items: { icon: IconName; text: string; labels?: string[] }[] = [];
  const preset = presetName(person.restriction);
  if (l.age != null && !labelsReplaceAge)
    items.push({
      icon: "lock",
      text: preset ? t("limits.agePreset", { age: l.age, preset }) : t("limits.age", { age: l.age }),
    });
  if (l.sections) {
    const names = l.sections
      .map((s) => plan.libraries.find((x) => x.section === s)?.title)
      .filter((x): x is string => Boolean(x));
    items.push({
      icon: "folder",
      text: names.length ? t("limits.opens", { libraries: nameList(names) }) : t("limits.opensNone"),
    });
  } else if (l.age != null || l.hidden?.length || labelsReplaceAge)
    items.push({ icon: "folder", text: t("limits.opensAll") });
  if (l.hidden?.length)
    items.push({ icon: "tag", text: t("limits.hidden", { labels: nameList(l.hidden) }), labels: l.hidden });
  // Beside a rating on Plex, labels show past the age as well; with no age, they change nothing.
  if (labelsReplaceAge && l.shown)
    items.push({ icon: "tag", text: t("limits.shown", { labels: nameList(l.shown) }), labels: l.shown });
  else if (l.shown?.length && l.age != null)
    items.push({ icon: "tag", text: t("limits.shownAsWell", { labels: nameList(l.shown) }), labels: l.shown });
  for (const code of notKeptLines(l.not_kept)) {
    const text = planNotKept(code);
    if (text) items.push({ icon: "alert", text });
  }
  if (items.length === 0) items.push({ icon: "check", text: t("limits.none") });
  return (
    <ul
      className="flex flex-wrap gap-x-5 gap-y-1.5 text-sm text-ink-soft"
      aria-label={t("limits.label", { name: person.name })}
    >
      {items.map((item) => (
        <li key={item.text} className="flex items-start gap-1.5">
          <Icon name={item.icon} className="mt-0.5 size-4 shrink-0 text-muted" />
          <span className="min-w-0 [overflow-wrap:anywhere]">
            <NamesIn text={item.text} names={item.labels ?? []} />
          </span>
        </li>
      ))}
    </ul>
  );
}

/** A protected Home user's Plex PIN, typed and checked with Plex. */
function PinRow({
  person,
  becomes,
  joined,
  checked,
}: {
  person: PlanPerson;
  becomes: PlanPerson["becomes"];
  joined?: string | null;
  checked: Record<string, string>;
}) {
  const { t } = useTranslation("movingIn");
  const [pin, setTyped] = useState("");
  const [wrongShape, setWrongShape] = useState(false);
  const say = useSay();
  const input = useRef<HTMLInputElement>(null);
  const change = useRef<HTMLButtonElement>(null);
  const check = useMutation({
    mutationFn: (typed: string) =>
      call(api.POST("/api/v1/moving-in/plex/pin", { body: { plex_user: person.plex_user, pin: typed } })),
    onSuccess: (_, typed) => {
      setPin(person.plex_user, typed);
      setTyped("");
      say(t("pin.checkedSaid", { name: person.name }));
      requestAnimationFrame(() => change.current?.focus());
    },
  });
  const [form, toError] = useErrorFocus(check);
  if (checked[person.plex_user]) {
    const line = becomes === "account" ? "pin.checkedAccount" : becomes === "join" ? "pin.checkedJoin" : "pin.checked";
    return (
      <p className="flex flex-wrap items-start gap-2 text-base">
        <Icon name="check" className="mt-0.5 size-5 shrink-0 text-primary" />
        <span className="flex-1">{t(line, { name: person.name, profile: joined ?? "" })}</span>
        <button
          ref={change}
          type="button"
          className="tap-line cursor-pointer text-sm font-semibold text-ink-soft underline hover:text-ink"
          onClick={() => {
            setPin(person.plex_user, null);
            requestAnimationFrame(() => input.current?.focus());
          }}
        >
          {t("pin.change")}
          <span className="sr-only">{t("pin.changeOf", { name: person.name })}</span>
        </button>
      </p>
    );
  }
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const wrong = !/^\d{4}$/.test(pin);
    setWrongShape(wrong);
    if (wrong) return toError();
    check.mutate(pin);
  };
  const fieldError = check.error instanceof Failure ? check.error.fields.pin : undefined;
  return (
    <form ref={form} className="flex flex-col gap-2" noValidate onSubmit={submit}>
      <div className="flex items-end gap-2 max-wide:flex-col max-wide:items-stretch">
        <Field
          ref={input}
          label={t("pin.label", { name: person.name })}
          value={pin}
          onChange={(event) => setTyped(event.target.value.replace(/\D/g, "").slice(0, 4))}
          inputMode="numeric"
          autoComplete="off"
          className="max-w-[12rem] [&_input]:font-mono [&_input]:tracking-[.3em]"
          hint={
            becomes === "account" ? t("pin.hintAccount", { name: person.name }) : t("pin.hint", { name: person.name })
          }
          error={wrongShape ? t("pin.shape") : fieldError}
        />
        <Button
          type="submit"
          kind="secondary"
          busy={check.isPending && t("pin.checking")}
          className="mb-[1.6rem] max-wide:mb-0"
        >
          {t("pin.check")}
        </Button>
      </div>
      {check.error != null && !fieldError && <Problem error={asError(check.error)} />}
    </form>
  );
}

// What to bring ---------------------------------------------------------

/** The people coming, and what they watched on Plex in all. */
function coming(plan: Plan, chosen: Choices, checked: Record<string, string>) {
  const people = plan.people.filter((p) => personChoice(p, chosen).becomes !== "leave_out");
  const read = people.filter((p) => p.counts && !needsPin(p, chosen, checked));
  const sum = (key: "watched" | "in_progress" | "ratings") => read.reduce((n, p) => n + (p.counts?.[key] ?? 0), 0);
  return { people, watched: sum("watched"), inProgress: sum("in_progress"), ratings: sum("ratings") };
}

function BringPage({ plan }: { plan: Plan }) {
  const { t } = useTranslation("movingIn");
  const chosen = useChoices();
  const checked = usePins();
  const c = coming(plan, chosen, checked);
  const rows: { key: keyof Choices["bring"]; icon: IconName; line: string }[] = [
    {
      key: "watch_history",
      icon: "played",
      line: t("bring.historyLine", {
        watched: count(c.watched),
        inProgress: count(c.inProgress),
        ratings: count(c.ratings),
        count: c.people.length,
        people: count(c.people.length),
      }),
    },
    { key: "collections_and_playlists", icon: "stack", line: t("bring.collectionsLine") },
    { key: "matches_and_edits", icon: "pencil", line: t("bring.editsLine") },
    { key: "recording_rules", icon: "record", line: t("bring.rulesLine") },
  ];
  return (
    <>
      <ul className="flex max-w-[52rem] flex-col border-t border-line">
        {rows.map((row) => (
          <li
            key={row.key}
            className={cx(
              "flex items-start gap-4 border-b border-line py-4",
              !chosen.bring[row.key] && "text-ink-soft",
            )}
          >
            <span className="grid size-10 shrink-0 place-items-center rounded-md bg-tint-soft text-primary-soft">
              <Icon name={row.icon} className="size-5" />
            </span>
            <Switch
              className="flex-1"
              label={t(`bring.parts.${row.key}`)}
              hint={row.line}
              checked={chosen.bring[row.key]}
              onChange={(on) => chooseBring({ [row.key]: on })}
            />
          </li>
        ))}
      </ul>
      <PlanFoot back={`${area}/plan/people`} next={{ to: `${area}/plan/check`, label: t("continue") }} />
    </>
  );
}

// Check, then move in -----------------------------------------------------

function Check({ plan, forgot }: { plan: Plan; forgot: boolean }) {
  const { t } = useTranslation("movingIn");
  const chosen = useChoices();
  const checked = usePins();
  const navigate = useNavigate();
  const client = useQueryClient();
  const c = coming(plan, chosen, checked);
  const libraries = plan.libraries.filter((l) => comes(l, chosen));
  const start = useMutation({
    mutationFn: () => call(api.POST("/api/v1/moving-in/plex/start", { body: startRequest(plan, chosen, checked) })),
    onSuccess: () => {
      forgetChoices();
      void client.invalidateQueries({ queryKey: moveQuery.queryKey });
    },
  });
  const moveIn = () =>
    start.mutate(undefined, {
      // Not once the page has been left.
      onSuccess: () => navigate(area, { replace: true, state: { said: t("check.startedSaid") } }),
      onError: (error) => {
        if (codeOf(error) === "move_running") navigate(area, { replace: true });
      },
    });
  const comesList: { icon: IconName; text: string }[] = [
    ...(libraries.length ? [{ icon: "movie" as const, text: nameList(libraries.map((l) => l.title)) }] : []),
    ...(c.people.length ? [{ icon: "person" as const, text: nameList(c.people.map((p) => p.name)) }] : []),
  ];
  if (chosen.bring.watch_history)
    comesList.push({
      icon: "played",
      text: t("check.history", {
        watched: count(c.watched),
        inProgress: count(c.inProgress),
        ratings: count(c.ratings),
      }),
    });
  if (chosen.bring.collections_and_playlists) comesList.push({ icon: "stack", text: t("check.collections") });
  if (chosen.bring.matches_and_edits) comesList.push({ icon: "pencil", text: t("check.edits") });
  if (chosen.bring.recording_rules) comesList.push({ icon: "record", text: t("check.rules") });
  const [fix, setFix] = useState<{ folder: PlanFolder; library: PlanLibrary } | { person: PlanPerson } | null>(null);
  const move = useRef<HTMLButtonElement>(null);
  const position = useRef(0);
  const editor = useRef<HTMLDivElement>(null);
  const returnToReview = () => {
    setFix(null);
    requestAnimationFrame(() => {
      const buttons = document.querySelectorAll<HTMLButtonElement>('[aria-labelledby="mv-attention"] button');
      (buttons[position.current] ?? buttons[0] ?? move.current)?.focus();
    });
  };
  useEffect(() => {
    if (!fix) return;
    if (
      "person" in fix
        ? checked[fix.person.plex_user]
        : plan.libraries
            .find((l) => l.section === fix.library.section)
            ?.folders.some((f) => f.plex_path === fix.folder.plex_path && f.path)
    ) {
      returnToReview();
    }
  }, [fix, checked, plan]);
  useEffect(() => {
    if (!fix) return;
    const control = editor.current?.querySelector<HTMLElement>("input,button[aria-expanded]");
    control?.focus();
    if (control?.getAttribute("aria-expanded") === "false") control.click();
  }, [fix]);
  const attention: NonNullable<typeof fix>[] = [];
  for (const library of plan.libraries) {
    if (library.status !== "where_is_it" || !libraryChoice(library, chosen).bring) continue;
    for (const folder of library.folders) if (!folder.path) attention.push({ library, folder });
  }
  if (chosen.bring.watch_history) {
    for (const person of plan.people) if (needsPin(person, chosen, checked)) attention.push({ person });
  }
  const missingFolder = attention.some((item) => "folder" in item);
  const stays: ReactNode[] = [
    ...plan.libraries
      .filter((l) => l.status === "stays_behind" || !libraryChoice(l, chosen).bring)
      .map((l) => t(l.status === "stays_behind" ? "check.staysPhotos" : "check.staysLeftOut", { name: l.title })),
    ...plan.people
      .filter((p) => personChoice(p, chosen).becomes === "leave_out")
      .map((p) => t("check.staysLeftOut", { name: p.name })),
    ...(plan.friends > 0 ? [t("check.staysFriends", { count: plan.friends, n: count(plan.friends) })] : []),
  ];
  const error = start.error;
  const about = aboutOf(error);
  const aboutName = about
    ? (plan.people.find((p) => p.plex_user === about)?.name ?? plan.libraries.find((l) => l.section === about)?.title)
    : undefined;
  const fields = error instanceof Failure ? error.fields : {};
  const fixAt = fields.people || fields.pin ? "people" : fields.libraries ? "libraries" : null;
  const signedOutNow = forgot || codeOf(error) === "plex_signed_out";
  if (fix)
    return (
      <div ref={editor} className="flex max-w-[52rem] flex-col gap-4">
        <h2 className="font-display text-subheading">{"person" in fix ? fix.person.name : fix.library.title}</h2>
        {"person" in fix ? (
          <PinRow
            person={fix.person}
            becomes={personChoice(fix.person, chosen).becomes}
            joined={fix.person.profile_name}
            checked={checked}
          />
        ) : (
          <FolderAsk folder={fix.folder} example={fix.library.example} />
        )}
        <Button kind="quiet" className="self-start" onClick={returnToReview}>
          {t("check.back")}
        </Button>
      </div>
    );
  return (
    <>
      <p className="max-w-[52rem] text-base text-ink-soft">{t("check.lede", { name: plan.server.name })}</p>
      {attention.length > 0 && (
        <SumList
          id="mv-attention"
          title={t("check.attention")}
          items={attention.map((item, index) => {
            const name = "person" in item ? item.person.name : item.library.title;
            return {
              icon: "alert",
              text: (
                <>
                  {t("person" in item ? "check.staysPin" : "check.staysWhere", { name })}
                  <button
                    type="button"
                    className="link-button block min-h-11 underline"
                    onClick={() => {
                      position.current = index;
                      setFix(item);
                    }}
                  >
                    {t("person" in item ? "check.enterPin" : "check.chooseFolder")}
                    <span className="sr-only"> {name}</span>
                    {"folder" in item && (
                      <span className={item.library.folders.length > 1 ? "break-all" : "sr-only"}>
                        {" "}
                        {item.folder.plex_path}
                      </span>
                    )}
                  </button>
                </>
              ),
            };
          })}
        />
      )}
      <SumList id="mv-comes" pageStart title={t("check.comesTitle")} items={comesList} />
      {stays.length > 0 && (
        <SumList
          id="mv-stays"
          title={t("check.staysTitle")}
          items={stays.map((text) => ({ icon: "minus" as const, text }))}
          quiet
        />
      )}
      <section aria-labelledby="mv-first" className="flex max-w-[52rem] flex-col gap-3 rounded-lg bg-sunken p-5">
        <h2 id="mv-first" className="sr-only">
          {t("check.whatHappens")}
        </h2>
        <ul className="flex flex-col gap-3">
          <SumItem icon="archive">
            <Trans t={t} i18nKey="check.backup" components={{ strong: <strong className="font-semibold" /> }} />
          </SumItem>
          <SumItem icon="shield">
            <Trans t={t} i18nKey="check.plexUnchanged" components={{ strong: <strong className="font-semibold" /> }} />
          </SumItem>
          <SumItem icon="clock">{t("check.time")}</SumItem>
        </ul>
      </section>
      {error != null && !signedOutNow && codeOf(error) !== "move_running" && (
        <Problem
          error={new Error(aboutName ? t("check.about", { name: aboutName, message: error.message }) : error.message)}
          className="max-w-[52rem]"
        />
      )}
      {error != null && fixAt && (
        <p className="text-base">
          <Link to={`${area}/plan/${fixAt}`} className="font-semibold">
            {t(`check.fixAt.${fixAt}`)}
          </Link>
        </p>
      )}
      <PlanFoot back={`${area}/plan/bring`}>
        <div className="flex flex-col items-end gap-1 max-wide:items-stretch">
          {attention.length > 0 && (
            <p role="status" id="mv-unresolved" className="text-sm text-ink-soft">
              {missingFolder ? t("check.missingFolder") : t("check.unresolved", { count: attention.length })}
            </p>
          )}
          <Button
            ref={move}
            kind="primary"
            icon="move"
            busy={start.isPending && t("check.starting")}
            aria-disabled={signedOutNow || missingFolder || undefined}
            aria-describedby={signedOutNow ? "mv-start-why" : attention.length ? "mv-unresolved" : undefined}
            onClick={() => {
              if (!signedOutNow && !missingFolder) moveIn();
            }}
          >
            {t("check.moveIn")}
          </Button>
          {signedOutNow && (
            <p id="mv-start-why" className="text-sm text-muted">
              {t("check.signInFirst")}
            </p>
          )}
        </div>
      </PlanFoot>
    </>
  );
}

export function SumList({
  id,
  title,
  items,
  quiet,
  pageStart,
}: {
  id: string;
  title: string;
  items: { icon: IconName; text: ReactNode }[];
  quiet?: boolean;
  /** Its heading is where the page starts, so the check is read from the top (`data-page-start`). */
  pageStart?: boolean;
}) {
  return (
    <section aria-labelledby={id} className="flex max-w-[52rem] flex-col gap-3">
      <h2 id={id} tabIndex={-1} data-page-start={pageStart ? "" : undefined} className="font-display text-subheading">
        {title}
      </h2>
      <ul className={cx("flex flex-col gap-2.5", quiet && "text-ink-soft")}>
        {items.map((item, n) => (
          <SumItem key={n} icon={item.icon} quiet={quiet}>
            {item.text}
          </SumItem>
        ))}
      </ul>
    </section>
  );
}

export function SumItem({
  icon,
  children,
  quiet,
  caution,
}: {
  icon: IconName;
  children: ReactNode;
  quiet?: boolean;
  caution?: boolean;
}) {
  return (
    <li className="flex items-start gap-3 text-base">
      <Icon
        name={icon}
        className={cx("mt-0.5 size-5 shrink-0", caution ? "text-caution" : quiet ? "text-muted" : "text-primary")}
      />
      <span className="min-w-0">{children}</span>
    </li>
  );
}
