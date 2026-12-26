// A recording rule (DESIGN.md#live-tv, "A recording rule"), a dialog: what
// it records in a box; Record as a segmented choice (This episode or The
// series; This airing or The movie, at any airing, for a film); for a
// series, Episodes (every one, or new only) and Channel; Start early and
// End late; Keep (all, the latest n, until watched); Priority; the library
// it goes into. The foot stays in view: Stop recording… (asking in place),
// Cancel and Save. A rule made can't change its kind, so an open rule
// says its kind rather than offering it.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useRef, useState, type FormEvent, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { api, call } from "../../api";
import { asError } from "../../settings/common";
import { librariesQuery } from "../../shell";
import {
  BareButton,
  DialogHead,
  DiscardQuestion,
  PHONE,
  useMediaQuery,
  Icon,
  NamesLine,
  Problem,
  showModal,
  Spinner,
  Unseen,
  useBackOut,
  useErrorFocus,
  useModal,
} from "../../ui";
import { ChannelLogo } from "../logo";
import { programLine } from "../player/data";
import { channelLabel, type ChannelView, type ProgramView } from "../watch";
import {
  isMovie,
  kindWords,
  recordingsKey,
  whenWords,
  type Keep,
  type Priority,
  type Rule,
  type RuleKind,
} from "./data";
import { priorities as order } from "./priorities";
// Its look is the guide's dialog: the player opens it without the guide loaded.
import "../guide/guide.css";

/** Padding offered, in minutes. */
const PADS = [0, 1, 2, 5, 10, 15, 30, 60];
/** How many the latest keeps, offered. */
const LATEST = [1, 2, 3, 5, 10, 20];
const PRIORITIES: Priority[] = ["low", "normal", "high"];

export type RuleOpening =
  | { kind: "new"; channel: ChannelView; program: ProgramView; record: RuleKind }
  | { kind: "edit"; rule: Rule; channel?: { name: string; number?: string | null } | null };

export function RuleDialog(props: {
  opening: RuleOpening;
  /** The profile signed in, and whether it's an administrator's. */
  me: { profile: string; admin: boolean };
  onClose: () => void;
  /** Done: what to say, and the rule made or changed (none once stopped). */
  onDone: (words: string, rule: Rule | null) => void;
}) {
  const { t } = useTranslation("live");
  const client = useQueryClient();
  const id = useId();
  const { ref: dialog } = useModal({
    // Opening, focus goes to the chosen kind (else the first choice).
    opened: (element) =>
      (
        element.querySelector<HTMLElement>("input[name$='-kind']:checked") ??
        element.querySelector<HTMLElement>("input, select, button.lv-btn")
      )?.focus({ preventScroll: true }),
  });
  const { opening } = props;
  const isNew = opening.kind === "new";
  const program = isNew ? opening.program : null;
  const rule = isNew ? null : opening.rule;
  const libraries = useQuery(librariesQuery);
  // Which libraries it can go into: a movie's into movies, a series' into
  // shows, a one-off program's into the kind it went into when it was made.
  const movie = isNew
    ? isMovie(opening.program)
    : rule!.kind === "movie"
      ? true
      : rule!.kind === "program"
        ? (() => {
            const kind = libraries.data?.items.find((l) => l.id === rule!.library)?.kind;
            return kind === undefined ? undefined : kind === "movies";
          })()
        : false;
  const [kind, setKind] = useState<RuleKind>(isNew ? opening.record : rule!.kind);
  const [onlyHere, setOnlyHere] = useState(isNew ? false : rule!.channel != null);
  const [before, setBefore] = useState(Math.round((rule?.padding_before ?? 0) / 60));
  const [after, setAfter] = useState(Math.round((rule?.padding_after ?? 0) / 60));
  const [keep, setKeep] = useState<Keep>(rule?.keep ?? "all");
  const [latest, setLatest] = useState(rule?.keep_latest ?? 5);
  const [priority, setPriority] = useState<Priority>(rule?.priority ?? "normal");
  // A rule whose library was removed has none, till another is chosen.
  const removed = rule?.reason === "library_gone";
  const [library, setLibrary] = useState<string>(removed ? "" : (rule?.library ?? ""));
  // Chosen by hand, rather than the first that fits.
  const [libraryPicked, setLibraryPicked] = useState(false);
  // Asked to save without the library it needs.
  const [askedWithout, setAskedWithout] = useState(false);
  const [stopping, setStopping] = useState(false);
  const series = kind === "series" || kind === "new";
  // The libraries it can go into: a movies library for a movie, a shows library for anything else.
  const choices = (libraries.data?.items ?? []).filter((l) =>
    movie === undefined ? l.kind === "movies" || l.kind === "shows" : movie ? l.kind === "movies" : l.kind === "shows",
  );
  const offers = (id: string) => choices.some((l) => l.id === id);
  // A library this profile doesn't see is shown as none chosen, not as the first, and stays unless another is.
  const noneChosen = removed || (!isNew && !offers(rule!.library));
  const missingLibrary = askedWithout && !library;
  useEffect(() => {
    if (isNew && !library && choices[0]) setLibrary(choices[0].id);
  }, [choices[0]?.id]);

  // What it opened with, to tell a change (DESIGN.md#saving-in-a-dialog).
  const opened = useRef({ kind, onlyHere, before, after, keep, latest, priority, library: rule?.library });
  const o = opened.current;
  const keepChanged = keep !== o.keep || (keep === "latest" && latest !== o.latest);
  const keepLatest = keep === "latest" ? latest : null;
  // Only what was changed here, which is all a rule being edited is sent: the rest stays as someone else may
  // have saved it since.
  const changes = {
    ...(libraryPicked && library && library !== (o.library ?? choices[0]?.id) ? { library } : {}),
    ...(onlyHere !== o.onlyHere ? { only_this_channel: onlyHere } : {}),
    ...(before !== o.before ? { padding_before: before * 60 } : {}),
    ...(after !== o.after ? { padding_after: after * 60 } : {}),
    // One choice, so whole: how many are kept is no use without that the latest are.
    ...(keepChanged ? { keep, keep_latest: keepLatest } : {}),
    ...(priority !== o.priority ? { priority } : {}),
  };
  const dirty = kind !== o.kind || Object.keys(changes).length > 0;

  const owner = rule && rule.profile !== props.me.profile ? rule.profile_name || t("rec.someone") : null;
  const save = useMutation({
    mutationFn: async (): Promise<Rule> => {
      if (opening.kind === "new") {
        return call(
          api.POST("/api/v1/live/rules", {
            body: {
              kind,
              channel: opening.channel.id,
              start: opening.program.start,
              library,
              only_this_channel: series ? onlyHere : true,
              padding_before: before * 60,
              padding_after: after * 60,
              keep,
              keep_latest: keepLatest,
              priority,
            },
          }),
        );
      }
      return call(
        api.PATCH("/api/v1/live/rules/{id}", {
          params: { path: { id: opening.rule.id } },
          body: changes,
        }),
      );
    },
    onSuccess: async (made) => {
      await client.invalidateQueries({ queryKey: recordingsKey });
      props.onDone(
        isNew
          ? series
            ? t("rule.madeSeries", { title: made.title })
            : t("rule.made", { title: made.title })
          : t("rule.saved", { title: made.title }),
        made,
      );
    },
  });
  const stop = useMutation({
    mutationFn: () => call(api.DELETE("/api/v1/live/rules/{id}", { params: { path: { id: rule!.id } } })),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: recordingsKey });
      props.onDone(t("rule.stopped", { title: rule!.title }), null);
    },
  });
  const busy = save.isPending || stop.isPending;
  const [form, toError] = useErrorFocus(save);
  // Backing out with changes asks first; while it saves, it can't be closed.
  const out = useBackOut(dialog, true, { dirty, saving: busy, onClose: props.onClose });
  // Without the library it needs it says so, where there's one to choose.
  const savable = !busy && (!!library || (removed && choices.length > 0));
  // A new one can be recorded as it opens; one being edited is saved once it's changed.
  const unchanged = !isNew && !dirty;
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (!savable || unchanged) return;
    if (!library) {
      setAskedWithout(true);
      toError();
      return;
    }
    save.mutate();
  };

  // ---- What it records ----
  const title = program?.title ?? rule?.title ?? "";
  const channelName = isNew ? channelLabel(opening.channel) : opening.channel ? channelLabel(opening.channel) : null;
  const whatLine = isNew
    ? [programLine(opening.program), t("rule.onAt", { when: whenWords(opening.program.start), channel: channelName })]
        .filter(Boolean)
        .join(" · ")
    : [
        kindWords(rule!.kind),
        rule!.channel
          ? channelName
            ? t("rule.onlyOn", { channel: channelName })
            : t("rule.oneChannel")
          : t("rule.anyChannel"),
      ].join(" · ");
  const kinds: [RuleKind, string][] = movie
    ? [
        ["program", t("rule.kinds.airing")],
        ["movie", t("rule.kinds.movie")],
      ]
    : [
        ["program", t("rule.kinds.episode")],
        ["series", t("rule.kinds.series")],
      ];
  const pad = (n: number) => (n === 0 ? t("rule.onTime") : t("rule.minutes", { count: n }));
  const padChoices = (value: number) => (PADS.includes(value) ? PADS : [...PADS, value].sort((a, b) => a - b));
  const priorities = PRIORITIES.includes(priority) ? PRIORITIES : [...PRIORITIES, priority];
  priorities.sort((a, b) => order.indexOf(a) - order.indexOf(b));

  const segment = (
    name: string,
    legend: string,
    values: [string, string][],
    value: string,
    onChange: (v: string) => void,
    hint?: ReactNode,
  ) => (
    <fieldset className="lv-seg">
      <legend>{legend}</legend>
      <div className="lv-seg-track">
        {values.map(([v, label]) => (
          <label key={v}>
            <input type="radio" name={`${id}-${name}`} value={v} checked={value === v} onChange={() => onChange(v)} />
            <span>{label}</span>
          </label>
        ))}
      </div>
      {hint && <p className="lv-hint">{hint}</p>}
    </fieldset>
  );

  // On a phone it's under the rest, for Tab and a screen reader too (as in `DialogFoot`).
  const stopUnder = useMediaQuery(PHONE);
  const stopButton =
    !isNew &&
    (stopping ? (
      <BareButton className="lv-btn danger lv-rule-stop" disabled={busy} onClick={() => stop.mutate()}>
        {stop.isPending ? <Spinner /> : null}
        {t("rule.stopYes")}
      </BareButton>
    ) : (
      // The same button to React, which keeps focus as it asks.
      <BareButton className="lv-btn danger lv-rule-stop" disabled={busy} onClick={() => setStopping(true)}>
        {rule!.kind === "series" || rule!.kind === "new" ? t("rule.stopSeries") : t("rule.stop")}
      </BareButton>
    ));
  return (
    <dialog
      ref={dialog}
      data-nav-rows=""
      className="lv-dialog"
      aria-labelledby={`${id}-title`}
      onCancel={out.handlers.onCancel}
      onClose={(event) => {
        // Closed by the browser itself (a second Escape): shown again and
        // asked, when it has changes or is saving; else it's gone.
        const element = event.currentTarget;
        if (element.open) return;
        if (dirty || busy) {
          showModal(element);
          out.backOut();
        } else props.onClose();
      }}
      onPointerDown={out.handlers.onPointerDown}
      onClick={out.handlers.onClick}
    >
      <form ref={form} className="lv-rule" onSubmit={submit} noValidate>
        <DialogHead className="lv-rule-head">
          <h2 id={`${id}-title`}>{isNew ? t("rule.titleNew") : t("rule.title")}</h2>
          <BareButton
            className="lv-dlg-x on-paper"
            aria-label={t("program.close")}
            disabled={busy}
            onClick={out.backOut}
          >
            <Icon name="close" className="lv-icon" />
          </BareButton>
        </DialogHead>
        <p className="lv-rule-what relative">
          {isNew && (
            <ChannelLogo
              id={opening.channel.id}
              name={opening.channel.name}
              logo={opening.channel.logo}
              plate={opening.channel.logo_plate}
              offline={opening.channel.offline}
              className="lv-logo"
            />
          )}
          <span>
            <strong dir="auto">{title}</strong>
            <small>
              <NamesLine wraps text={whatLine} names={[program?.subtitle, opening.channel?.name]} />
              <Unseen>{isNew && opening.channel.offline && t("guide.offline")}</Unseen>
            </small>
          </span>
        </p>
        {owner && (
          <p className="lv-rule-owner">
            <Icon name="lock" className="lv-icon" />
            {t("rule.owner", { name: owner })}
          </p>
        )}
        {isNew &&
          segment("kind", t("rule.record"), kinds, kind === "new" ? "series" : kind, (v) => setKind(v as RuleKind))}
        {series && (
          <div className="lv-rule-series">
            {isNew && (
              <fieldset className="lv-choice">
                <legend>{t("rule.episodes")}</legend>
                <label>
                  <input
                    type="radio"
                    name={`${id}-eps`}
                    checked={kind === "series"}
                    onChange={() => setKind("series")}
                  />
                  <span>
                    {t("rule.every")}
                    <small>{t("rule.everyLine")}</small>
                  </span>
                </label>
                <label>
                  <input type="radio" name={`${id}-eps`} checked={kind === "new"} onChange={() => setKind("new")} />
                  <span>
                    {t("rule.newOnly")}
                    <small>{t("rule.newOnlyLine")}</small>
                  </span>
                </label>
              </fieldset>
            )}
            <fieldset className="lv-choice">
              <legend>{t("rule.channel")}</legend>
              <label>
                <input type="radio" name={`${id}-ch`} checked={!onlyHere} onChange={() => setOnlyHere(false)} />
                <span>{t("rule.anyChannelLong")}</span>
              </label>
              <label>
                <input type="radio" name={`${id}-ch`} checked={onlyHere} onChange={() => setOnlyHere(true)} />
                <span>{channelName ? t("rule.onlyOn", { channel: channelName }) : t("rule.onlyFirst")}</span>
              </label>
            </fieldset>
          </div>
        )}
        <div className="lv-pads">
          <label className="lv-field">
            <span>{t("rule.before")}</span>
            <select value={before} onChange={(event) => setBefore(Number(event.target.value))}>
              {padChoices(before).map((n) => (
                <option key={n} value={n}>
                  {pad(n)}
                </option>
              ))}
            </select>
          </label>
          <label className="lv-field">
            <span>{t("rule.after")}</span>
            <select value={after} onChange={(event) => setAfter(Number(event.target.value))}>
              {padChoices(after).map((n) => (
                <option key={n} value={n}>
                  {pad(n)}
                </option>
              ))}
            </select>
          </label>
        </div>
        <fieldset className="lv-choice">
          <legend>{t("rule.keep")}</legend>
          <label>
            <input type="radio" name={`${id}-keep`} checked={keep === "all"} onChange={() => setKeep("all")} />
            <span>{t("rule.keepAll")}</span>
          </label>
          <label className="lv-keep-n">
            <input type="radio" name={`${id}-keep`} checked={keep === "latest"} onChange={() => setKeep("latest")} />
            <span>
              {t("rule.keepLatest")}{" "}
              <select
                aria-label={t("rule.keepHowMany")}
                value={latest}
                onChange={(event) => {
                  setLatest(Number(event.target.value));
                  setKeep("latest");
                }}
              >
                {(LATEST.includes(latest) ? LATEST : [...LATEST, latest].sort((a, b) => a - b)).map((n) => (
                  <option key={n} value={n}>
                    {n}
                  </option>
                ))}
              </select>
            </span>
          </label>
          <label>
            <input type="radio" name={`${id}-keep`} checked={keep === "watched"} onChange={() => setKeep("watched")} />
            <span>
              {owner ? t("rule.keepWatchedBy", { name: owner }) : t("rule.keepWatched")}
              <small>{t("rule.keepWatchedLine")}</small>
            </span>
          </label>
        </fieldset>
        {segment(
          "pri",
          t("rule.priority"),
          priorities.map((p) => [p, t(`rec.priority.${p}`)]),
          priority,
          (v) => setPriority(v as Priority),
          t("rule.priorityHint"),
        )}
        {removed && (
          <p id={`${id}-library-gone`} className="lv-notice trouble">
            <Icon name="alert" className="lv-icon" />
            <span>{t("rule.libraryGone")}</span>
          </p>
        )}
        <label className="lv-field">
          <span>{t("rule.library")}</span>
          {libraries.isPending ? (
            <Spinner />
          ) : choices.length === 0 ? (
            <small className="lv-rule-none">{movie ? t("rule.noMovies") : t("rule.noShows")}</small>
          ) : (
            <select
              value={offers(library) ? library : ""}
              aria-invalid={missingLibrary || undefined}
              aria-describedby={
                [removed && `${id}-library-gone`, missingLibrary && `${id}-library-error`].filter(Boolean).join(" ") ||
                undefined
              }
              onChange={(event) => {
                setLibrary(event.target.value || (removed ? "" : rule!.library));
                setLibraryPicked(true);
              }}
            >
              {noneChosen && <option value="">{t("rule.libraryChoose")}</option>}
              {choices.map((l) => (
                <option key={l.id} value={l.id}>
                  {l.name}
                </option>
              ))}
            </select>
          )}
          <small className="lv-hint">{t("rule.libraryHint")}</small>
        </label>
        {missingLibrary && (
          <p id={`${id}-library-error`} className="lv-rule-error flex items-start gap-1.5 text-sm text-danger">
            <Icon name="alert" className="mt-px size-4" />
            {t("rule.libraryNeeded")}
          </p>
        )}
        {save.error != null && <Problem error={asError(save.error)} />}
        {stop.error != null && <Problem error={asError(stop.error)} />}
        {/* Its last row for a remote, wherever the choices have scrolled (navigation/rows.ts). */}
        <div className="dialog-save lv-rule-foot">
          {!stopUnder && stopButton}
          <span className="lv-grow" />
          <BareButton className="lv-btn quiet" onClick={out.backOut} disabled={busy}>
            {t("cancel")}
          </BareButton>
          <BareButton type="submit" className="lv-btn primary" disabled={!savable} aria-disabled={unchanged}>
            {save.isPending ? <Spinner /> : null}
            {isNew ? (series ? t("rule.recordSeries") : t("rule.recordOne")) : t("rule.save")}
          </BareButton>
          {stopUnder && stopButton}
        </div>
      </form>
      <DiscardQuestion open={out.asking} onKeep={out.keep} onDiscard={out.discard} />
    </dialog>
  );
}
