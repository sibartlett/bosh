// Seek previews in Settings (DESIGN.md#background-work,
// specs/scanning.md#background-work): Settings keeps only settings; how
// the work goes is Activity → Tasks's. Settings → Libraries has one line
// on how seek previews are going, with See Tasks; Settings → Server has
// quiet hours, learned or set, each choice saving on its own; a library's
// Edit page has a switch per kind it can have, and, with one off,
// removing what was made, which asks first.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { Trans, useTranslation } from "react-i18next";
import { Link, useLocation } from "react-router";
import { backgroundQuery, hourOf, noneMade } from "../activity/background";
import { api, call } from "../api";
import { count, size } from "../format";
import { libraryQuery } from "../folders";
import type { components } from "../schema";
import { librariesQuery } from "../shell";
import { AskFirst, Button, Icon, Problem, Skeleton, Switch } from "../ui";
import { asError, fieldError, NOTE_LINK, SavedMark, Section, useSay } from "./common";

type Answer = components["schemas"]["BackgroundAnswer"];
type Hours = components["schemas"]["QuietHoursView"];
type Detail = components["schemas"]["LibraryDetailInfo"];

const HOURS = ["quiet-hours"];

/**
 * Settings → Libraries' line under its tabs: how seek previews are going,
 * with See Tasks. A clock while some are to go; a check once all are made.
 */
export function PreviewsLine() {
  const { t } = useTranslation("settings");
  // Quicker while previews are being made, so the count keeps up.
  const background = useQuery({
    ...backgroundQuery,
    refetchInterval: (query) =>
      query.state.data?.kinds.some((k) => k.kind === "previews" && k.state === "making") ? 5_000 : 30_000,
  });
  const previews = background.data?.kinds.find((k) => k.kind === "previews");
  if (!previews || previews.state === "off" || previews.files === 0) return null;
  const done = count(previews.done);
  const files = count(previews.files);
  // Nothing to go isn't all of them made: some couldn't be, or are being tried again. Nor is the reverse: those an
  // older transcoder made are made again.
  const all = previews.to_go === 0 && previews.done >= previews.files;
  const what = () => {
    if (all) return t("background.line.all", { count: previews.files, files });
    if (previews.to_go === 0 && previews.failed > 0)
      return t("background.line.failed", { count: previews.failed, failed: count(previews.failed), done, files });
    if (previews.state === "paused") return t("background.line.paused", { done, files });
    if (previews.waiting === "transcoder") return t("background.line.transcoder", { done, files });
    if (previews.nights_left) return t("background.line.nights", { done, files, count: previews.nights_left });
    return t("background.line.made", { done, files });
  };
  return (
    <p className="flex max-w-[52rem] items-start gap-2 text-sm leading-[1.5] text-ink-soft">
      <Icon name={all ? "check" : "clock"} className="mt-0.5 size-4 shrink-0 text-muted" />
      <span>
        {what()}{" "}
        <Link to="/activity/tasks" className={NOTE_LINK}>
          {t("background.line.see")}
        </Link>
      </span>
    </p>
  );
}

/**
 * Settings → Server → Quiet hours: when heavy work that can wait is done.
 * Learned from when things play, or these hours, each choice saving on
 * its own.
 */
export function QuietHoursSection() {
  const { t } = useTranslation("settings");
  const background = useQuery(backgroundQuery);
  const [saved, setSaved] = useState(false);
  // Tasks' Change quiet hours links here: once it's drawn, it's brought into view.
  const { hash } = useLocation();
  const shown = Boolean(background.data);
  useEffect(() => {
    if (shown && hash === "#quiet-hours") document.getElementById("quiet-hours")?.scrollIntoView?.({ block: "start" });
  }, [shown, hash]);
  // A server without a transcoder makes no background work, and has no quiet hours to set.
  if (background.error && !background.data && noneMade(background.error)) return null;
  return (
    <Section id="quiet-hours" title={t("background.hours.title")} saved={saved}>
      <p className="text-base text-ink-soft">
        {t("background.hours.line")}{" "}
        <Link to="/activity/tasks" className={NOTE_LINK}>
          {t("background.hours.see")}
        </Link>
      </p>
      {background.error && !background.data && (
        <Problem error={background.error} retry={() => void background.refetch()} />
      )}
      {background.isPending && <Skeleton className="h-24 w-full max-w-[36rem]" />}
      {background.data && <QuietHours hours={background.data.quiet_hours} onSaved={setSaved} />}
    </Section>
  );
}

/**
 * The two ways to set them, as radio rows; From and To once These hours is
 * chosen. A choice made while another is saved is sent after it.
 */
function QuietHours({ hours: saved, onSaved }: { hours: Hours; onSaved: (saved: boolean) => void }) {
  const { t } = useTranslation("settings");
  const client = useQueryClient();
  const say = useSay();
  const set = useMutation({
    mutationKey: HOURS,
    scope: { id: "quiet-hours" },
    mutationFn: ({ learned, from, to }: Hours) =>
      call(api.PUT("/api/v1/libraries/background/hours", { body: learned ? { learned } : { learned, from, to } })),
    onMutate: () => onSaved(false),
    onSuccess: (_none, now) => {
      say(
        now.learned
          ? t("background.hours.saidLearned")
          : t("background.hours.saidSet", { from: hourOf(now.from), to: hourOf(now.to) }),
      );
      client.setQueryData<Answer>(backgroundQuery.queryKey, (was) => was && { ...was, quiet_hours: now });
    },
    onSettled: async (_none, refused) => {
      // Read back once, after the last of them.
      if (client.isMutating({ mutationKey: HOURS }) > 1) return;
      onSaved(!refused);
      const read = client.invalidateQueries({ queryKey: backgroundQuery.queryKey });
      // Saving until then: learned ones are the server's to say.
      if (!refused) await read;
    },
  });
  // Shown as chosen at once, so a second choice builds on the first.
  const hours = set.isPending ? set.variables : saved;
  const all = Array.from({ length: 24 }, (_, h) => h);
  return (
    <fieldset className="flex max-w-[62ch] flex-col gap-1">
      <legend className="sr-only">{t("background.hours.title")}</legend>
      <label className="choice">
        <input
          type="radio"
          name="quiet-hours"
          checked={hours.learned}
          onChange={() => set.mutate({ ...hours, learned: true })}
        />
        <span>
          {t("background.hours.learn")}
          <small className="text-muted">
            {hours.learned && !set.isPending ? (
              <Trans
                t={t}
                i18nKey="background.hours.learnNow"
                values={{ from: hourOf(hours.from), to: hourOf(hours.to) }}
                components={{ b: <span className="tabular-nums" /> }}
              />
            ) : (
              t("background.hours.learnLine")
            )}
          </small>
        </span>
      </label>
      <label className="choice">
        <input
          type="radio"
          name="quiet-hours"
          checked={!hours.learned}
          onChange={() => set.mutate({ ...hours, learned: false })}
        />
        <span>
          {t("background.hours.these")}
          <small className="text-muted">{t("background.hours.theseLine", { zone: hours.zone })}</small>
        </span>
      </label>
      {!hours.learned && (
        <div className="ml-7 flex flex-wrap items-center gap-2 text-base">
          {(["from", "to"] as const).map((which) => (
            <label key={which} className="flex items-center gap-2">
              {t(`background.hours.${which}`)}
              <select
                className="min-h-10 rounded-sm border border-line-control bg-raised px-2.5 py-1.5 text-ink tabular-nums"
                value={hours[which]}
                onChange={(event) => set.mutate({ ...hours, learned: false, [which]: Number(event.target.value) })}
              >
                {all.map((h) => (
                  <option key={h} value={h}>
                    {hourOf(h)}
                  </option>
                ))}
              </select>
            </label>
          ))}
        </div>
      )}
      {set.error &&
        (fieldError(set.error, "hours") ? (
          <p role="alert" className="flex items-start gap-1.5 text-sm text-danger">
            <Icon name="alert" className="mt-px size-4" />
            {fieldError(set.error, "hours")}
          </p>
        ) : (
          <Problem error={asError(set.error)} />
        ))}
    </fieldset>
  );
}

/** Whether a library of `kind` can have seek previews: videos only. */
export function canHavePreviews(kind: string): boolean {
  return kind === "movies" || kind === "shows" || kind === "videos";
}

/**
 * A library's own kinds, on its Edit page: a switch for each it can have,
 * saving on its own. Off, what was made is kept, and can be removed after
 * a question.
 */
export function LibraryBackground({ library }: { library: Detail }) {
  const { t } = useTranslation("settings");
  const client = useQueryClient();
  const say = useSay();
  const [saved, setSaved] = useState(false);
  const [removing, setRemoving] = useState(false);
  const switchRef = useRef<HTMLDivElement>(null);
  const background = library.background;
  const key = libraryQuery(library.id).queryKey;
  const toggle = useMutation({
    scope: { id: `library-${library.id}` },
    mutationFn: (previews: boolean) =>
      call(
        api.PATCH("/api/v1/libraries/{id}", {
          params: { path: { id: library.id } },
          body: { background: { previews } },
        }),
      ),
    onMutate: () => setSaved(false),
    onSuccess: (answer: Detail, previews) => {
      client.setQueryData(key, answer);
      void client.invalidateQueries({ queryKey: backgroundQuery.queryKey });
      setSaved(true);
      say(
        previews
          ? t("background.library.saidOn", { name: library.name })
          : t("background.library.saidOff", { name: library.name }),
      );
    },
  });
  const remove = useMutation({
    mutationFn: () =>
      call(
        api.DELETE("/api/v1/libraries/{id}/background/{kind}", {
          params: { path: { id: library.id, kind: "previews" } },
        }),
      ),
    onSuccess: (answer) => {
      setRemoving(false);
      client.setQueryData<Detail>(key, (was) =>
        was?.background ? { ...was, background: { ...was.background, previews_bytes: 0 } } : was,
      );
      void client.invalidateQueries({ queryKey: key });
      void client.invalidateQueries({ queryKey: librariesQuery.queryKey });
      void client.invalidateQueries({ queryKey: backgroundQuery.queryKey });
      setSaved(true);
      switchRef.current?.querySelector<HTMLButtonElement>("[role=switch]")?.focus();
      say(t("background.library.removedSaid", { size: size(answer.bytes) }));
    },
  });
  if (!background || !canHavePreviews(library.kind)) return null;
  const on = toggle.isPending ? Boolean(toggle.variables) : background.previews;
  const kept = background.previews_bytes;
  const hint = on
    ? t("background.library.on")
    : kept > 0
      ? t("background.library.offKept", { size: size(kept) })
      : t("background.library.offNone", { name: library.name });
  return (
    <section
      aria-labelledby="library-background"
      className="flex max-w-[44rem] flex-col gap-4 border-t border-line pt-6"
    >
      <div className="flex flex-wrap items-center gap-3">
        <h2 id="library-background" className="font-display text-subheading">
          {t("background.title")}
        </h2>
        <SavedMark shown={saved && !toggle.error} />
      </div>
      <p className="text-base text-ink-soft">
        {t("background.library.line", { name: library.name })}{" "}
        <Link to="/activity/tasks" className={NOTE_LINK}>
          {t("background.library.see")}
        </Link>
      </p>
      <div ref={switchRef} className="flex flex-col gap-2">
        <Switch
          label={t("background.kinds.previews.name")}
          checked={on}
          disabled={toggle.isPending}
          hint={hint}
          onChange={(checked) => toggle.mutate(checked)}
        />
        {!on && kept > 0 && (
          <Button kind="danger" className="self-start" onClick={() => setRemoving(true)}>
            {t("background.library.remove", { size: size(kept) })}
          </Button>
        )}
        {toggle.error && <Problem error={asError(toggle.error)} />}
      </div>
      {removing && (
        <AskFirst
          title={t("background.library.ask.title", { name: library.name })}
          confirm={t("background.library.ask.confirm", { size: size(kept) })}
          busy={remove.isPending && t("background.library.ask.busy")}
          error={remove.error}
          onConfirm={() => remove.mutate()}
          onCancel={() => {
            setRemoving(false);
            remove.reset();
          }}
        >
          <p>{t("background.library.ask.frees", { size: size(kept) })}</p>
          <p>{t("background.library.ask.without")}</p>
        </AskFirst>
      )}
    </section>
  );
}
