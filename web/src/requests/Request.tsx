// The Request button and a request's state (DESIGN.md#requests):
// one control in three sizes, on a page's art, on a card and on a row. Where there's a
// choice to make (a show's episodes, or more than one library to go to) it
// opens a small form by it, focused on the chosen option; with none it
// asks at once. Once asked, the state takes its place: on a page its line,
// a bar while it's on its way, who asked and Remove beside My List; on a
// card one line. Not drawn at all where the profile may not request, or
// nothing takes the title's kind (an administrator is shown where to add
// Radarr or Sonarr instead).
import { useMutation } from "@tanstack/react-query";
import { useId, useRef, useState, type FormEvent, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { isAdmin, type Me } from "../api";
import { useFocusNearby } from "../focusNearby";
import { announce, BareButton, Button, buttonClass, cx, Icon, Menu, NamesLine } from "../ui";
import {
  placesFor,
  removeRequest,
  sendRequest,
  stateWords,
  useAfterRequest,
  useMe,
  useRequestOptions,
  whatAsked,
  whoAsked,
  type Asking,
  type RequestPlace,
  type RequestView,
} from "./data";
import "./requests.css";

/** What's requested: a work here, or a title that isn't. */
export type Subject = ({ work: string; library?: string | null } | { tmdb: string; library?: undefined }) & {
  kind: string;
  title: string;
  /** The library the profile's request for what has gone went to: asked for again, it goes there. */
  wentTo?: string;
};

/** For a show: what the choice offers. */
export interface ShowChoice {
  /** A show here: its seasons with episodes missing, each with how many and whether all are. */
  missing?: { number: number; missing: number; all: boolean }[];
  /** Coming episodes aren't offered: the profile's request follows the show already, or the choice is for another library. */
  withoutComing?: boolean;
  /** A show that isn't here: its seasons. */
  seasons?: number[];
}

/** The libraries a subject can go to: the one it's asked for again into, or a show here is in, when that can take it. */
export function usePlaces(subject: Subject): RequestPlace[] {
  const options = useRequestOptions();
  const places = placesFor(options, subject.kind);
  const one = [subject.wentTo, subject.library].map((id) => places.filter((p) => p.library === id));
  return one.find((of) => of.length > 0) ?? places;
}

/** Whether Request is offered for the subject: the profile may, and a library takes it. */
export function useCanRequest(subject: Subject): boolean {
  const options = useRequestOptions();
  const places = usePlaces(subject);
  if (!options?.may || places.length === 0) return false;
  // A title that isn't here only for a profile shown them.
  return "tmdb" in subject ? options.not_here === "on" : true;
}

/**
 * Request, or nothing where it isn't offered (for an administrator, Add
 * Radarr or Sonarr where nothing takes the kind, on a page). `size`:
 * `page` on the art, `card` under a card's title, `row` on All requests,
 * `quiet` the hero's secondary Request of a show here.
 */
export function RequestButton(props: {
  subject: Subject;
  size: "page" | "card" | "row" | "quiet";
  label?: string;
  show?: ShowChoice;
  /** What's asked, without a choice of it (Request season 2): the choice is then only of the library. */
  direct?: { seasons?: number[]; episodes?: "all" | "coming" };
  /** Asked for: the request made, to follow. */
  onRequested?: (made: RequestView) => void;
  /**
   * Whether, once asked for, the focus moves to what says its state (a
   * card's poster): then it isn't announced as well, unless it says which
   * library it went to, which that doesn't.
   */
  saysItself?: () => boolean;
  /** In Play's place: where the page starts (`data-page-start`). */
  pageStart?: boolean;
  className?: string;
}) {
  const { t } = useTranslation("requests");
  const me = useMe();
  const places = usePlaces(props.subject);
  const can = useCanRequest(props.subject);
  const options = useRequestOptions();
  const after = useAfterRequest();
  const [open, setOpen] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const { subject } = props;
  const ask = useMutation({
    mutationFn: (asking: Asking) => sendRequest(asking),
    onMutate: () => setProblem(null),
    onSuccess: (made) => {
      setOpen(false);
      const many = places.length > 1;
      const library = libraryName(places, made.library);
      if (many && library) announce(t("requestedFor", { title: subject.title, library }));
      else if (!props.saysItself?.()) announce(t("requestedSaid", { title: subject.title }));
      after();
      props.onRequested?.(made);
    },
    onError: (error: Error) => {
      setProblem(error.message);
      announce(error.message);
    },
  });
  // Asked for, it gives way to the request's state.
  useFocusNearby(ask.isPending, trigger);
  if (!can) {
    // Where nothing takes the kind, an administrator is shown where to add it.
    const admin = isAdmin(me);
    const none = options !== undefined && placesFor(options, subject.kind).length === 0;
    if (props.size !== "page" || !admin || !none || !("tmdb" in subject)) return null;
    const service = subject.kind === "show" ? "sonarr" : "radarr";
    return (
      <Link className="sheet-secondary rq-add" to={`/settings/automation/new/${service}`}>
        <Icon name="plus" />
        {t("addService", { service: service === "sonarr" ? "Sonarr" : "Radarr" })}
      </Link>
    );
  }
  const base: Asking = "work" in subject ? { work: subject.work } : { tmdb: subject.tmdb, kind: subject.kind };
  const choosing = (subject.kind === "show" && !props.direct) || places.length > 1;
  const label = props.label ?? t("request");
  const look = {
    card: "rq-small",
    row: buttonClass("secondary", "min-h-9 px-3"),
    quiet: "sheet-secondary rq-ask-quiet",
    page: "action rq-ask",
  }[props.size];
  const icon = <Icon name="request" className={props.size === "page" ? "rq-icon" : undefined} />;
  const busy = ask.isPending;
  const named = props.size === "card" || props.size === "row" ? t("requestTitle", { title: subject.title }) : undefined;
  return (
    <Asks error={problem} className={props.className}>
      {choosing ? (
        <>
          <button
            ref={trigger}
            type="button"
            className={look}
            data-page-start={props.pageStart ? "" : undefined}
            aria-label={named}
            aria-haspopup="dialog"
            aria-expanded={open}
            aria-busy={busy || undefined}
            onClick={() => setOpen(!open)}
          >
            {icon}
            {label}
            {props.size === "page" && <Icon name="down" className="rq-caret" />}
          </button>
          <Menu
            label={t("requestTitle", { title: subject.title })}
            title={t("requestTitle", { title: subject.title })}
            open={open}
            onClose={() => setOpen(false)}
            trigger={trigger}
            className="more-menu rq-menu"
          >
            <Choice
              kind={props.direct ? "movie" : subject.kind}
              show={props.show}
              places={places}
              busy={busy}
              onCancel={() => {
                setOpen(false);
                trigger.current?.focus();
              }}
              onSend={(choice) => ask.mutate({ ...base, ...props.direct, ...choice })}
            />
          </Menu>
        </>
      ) : (
        <BareButton
          className={look}
          data-page-start={props.pageStart ? "" : undefined}
          aria-label={named}
          busy={busy}
          onClick={() => ask.mutate({ ...base, ...props.direct, ...(places[0] ? { library: places[0].library } : {}) })}
        >
          {icon}
          {label}
        </BareButton>
      )}
    </Asks>
  );
}

function libraryName(places: RequestPlace[], library: string): string | undefined {
  return places.find((p) => p.library === library)?.name;
}

/** The choice a Request opens: a show's episodes, and the library when there's more than one. */
function Choice(props: {
  kind: string;
  show?: ShowChoice;
  places: RequestPlace[];
  busy: boolean;
  onCancel: () => void;
  onSend: (choice: Omit<Asking, "work" | "tmdb" | "kind">) => void;
}) {
  const { t } = useTranslation("requests");
  const id = useId();
  const missing = props.show?.missing ?? [];
  const seasons = props.show?.seasons ?? [];
  const first = missing[0];
  const [what, setWhat] = useState<string>(first ? `season-${first.number}` : "all");
  const [some, setSome] = useState<number[]>(seasons.length ? [seasons[seasons.length - 1]!] : []);
  const [library, setLibrary] = useState(props.places[0]?.library ?? "");
  const [problem, setProblem] = useState<string | null>(null);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const where = props.places.length > 1 ? { library } : props.places[0] ? { library: props.places[0].library } : {};
    if (props.kind !== "show") return props.onSend(where);
    if (what === "coming") return props.onSend({ ...where, episodes: "coming" });
    if (what === "everything") return props.onSend({ ...where, seasons: missing.map((m) => m.number) });
    if (what.startsWith("season-")) return props.onSend({ ...where, seasons: [Number(what.slice(7))] });
    if (what === "some") {
      if (some.length === 0) return setProblem(t("choice.pickSeason"));
      return props.onSend({ ...where, seasons: [...some].sort((a, b) => a - b) });
    }
    props.onSend({ ...where, episodes: "all" });
  };
  const option = (value: string, name: ReactNode, line?: string) => (
    <label className="rq-opt" key={value}>
      <input type="radio" name={`${id}-what`} value={value} checked={what === value} onChange={() => setWhat(value)} />
      <span>
        {name}
        {line && <small>{line}</small>}
      </span>
    </label>
  );
  return (
    <form className="rq-form" onSubmit={submit}>
      {props.kind === "show" && (
        <fieldset className="rq-field">
          <legend>{t("choice.which")}</legend>
          {missing.length > 0 ? (
            <>
              {missing.map((m) =>
                option(
                  `season-${m.number}`,
                  t("choice.season", { number: m.number }),
                  m.all ? t("choice.everyEpisode") : t("choice.missingEpisodes", { count: m.missing }),
                ),
              )}
              {missing.length > 1 &&
                option(
                  "everything",
                  t("choice.everything"),
                  missing.map((m) => t("choice.season", { number: m.number })).join(", "),
                )}
            </>
          ) : (
            option("all", t("choice.all"), t("choice.allLine"))
          )}
          {!props.show?.withoutComing && option("coming", t("choice.coming"), t("choice.comingLine"))}
          {missing.length === 0 && seasons.length > 1 && (
            <>
              {option("some", t("choice.some"))}
              {what === "some" && (
                <div className="rq-seasons" role="group" aria-label={t("choice.seasons")}>
                  {seasons.map((n) => (
                    <label className="rq-check" key={n}>
                      <input
                        type="checkbox"
                        checked={some.includes(n)}
                        onChange={(event) => {
                          setProblem(null);
                          setSome(event.target.checked ? [...some, n] : some.filter((s) => s !== n));
                        }}
                      />
                      <span>{t("choice.season", { number: n })}</span>
                    </label>
                  ))}
                </div>
              )}
            </>
          )}
        </fieldset>
      )}
      {props.places.length > 1 && (
        <fieldset className="rq-field">
          <legend>{t("choice.where")}</legend>
          {props.places.map((p) => (
            <label className="rq-opt" key={p.library}>
              <input
                type="radio"
                name={`${id}-library`}
                value={p.library}
                checked={library === p.library}
                onChange={() => setLibrary(p.library)}
              />
              <span dir="auto">{p.name}</span>
            </label>
          ))}
        </fieldset>
      )}
      {problem && (
        <p className="rq-problem" role="alert">
          {problem}
        </p>
      )}
      <div className="rq-form-actions">
        <Button type="submit" kind="primary" busy={props.busy && t("choice.sending")}>
          {t("choice.send")}
        </Button>
        <Button kind="quiet" onClick={props.onCancel}>
          {t("choice.cancel")}
        </Button>
      </div>
    </form>
  );
}

/** The bar under a state on a page: measured while on its way, a slow sweep while it's looked for or added. */
export function StateBar({ request, label }: { request: Pick<RequestView, "state" | "progress">; label: string }) {
  if (request.state === "downloading")
    return <progress max={100} value={Math.round((request.progress ?? 0) * 100)} aria-label={label} />;
  if (request.state === "searching" || request.state === "importing")
    return <span className="rq-busy" aria-hidden="true" />;
  return null;
}

/**
 * A request's state on a page, in place of Request: its words, a bar, then
 * a quiet line: what's next, what was asked, who asked, and the library
 * when there's more than one. Couldn't get it adds Request again.
 */
export function RequestState(props: {
  request: Pick<RequestView, "state" | "progress" | "done_at" | "failure" | "note" | "episodes" | "library"> &
    Partial<Pick<RequestView, "by" | "names" | "kind" | "seasons" | "id" | "work">>;
  subject: Subject;
  date?: string | null;
  /** Only the line: no who asked (a want no request of the profile's makes). */
  plain?: boolean;
}) {
  const { t } = useTranslation("requests");
  const me = useMe();
  const places = usePlaces(props.subject);
  const mayAgain = useMayAskAgain();
  const { request } = props;
  const many = places.length > 1;
  const library = libraryName(places, request.library);
  const words = stateWords(request, { admin: isAdmin(me), library, date: props.date });
  const asked =
    request.kind && request.seasons
      ? whatAsked({ kind: request.kind, episodes: request.episodes, seasons: request.seasons })
      : null;
  const who =
    !props.plain && request.by && request.names ? whoAsked({ by: request.by, names: request.names }, me) : null;
  const where = many && library ? t("forLibrary", { library }) : null;
  const tail = [asked, who, where].filter(Boolean).join(" · ");
  return (
    <div className={`rq-status is-${words.tone}`}>
      <div className="rq-status-said" role="status">
        <p className="rq-status-head">
          <Icon name={words.icon} className="rq-icon" />
          <span>
            <NamesLine text={words.head} names={[library]} wraps />
          </span>
        </p>
        <StateBar request={request} label={words.head} />
        {(words.sub || tail) && (
          <p className="rq-status-sub">
            {words.sub}
            {words.sub && tail && <br />}
            <NamesLine text={tail} names={[library, ...(request.names ?? [])]} wraps />
          </p>
        )}
      </div>
      {request.state === "failed" && mayAgain && request.work && request.kind && (
        <div className="rq-status-actions">
          <AgainButton
            request={{ ...request, work: request.work, kind: request.kind }}
            title={props.subject.title}
            pageStart
          />
        </div>
      )}
    </div>
  );
}

/** Whether Request again is offered: only while the profile may request, as its page stays for the requests it made while it could. */
export function useMayAskAgain(): boolean {
  return !!useRequestOptions()?.may;
}

/** A button beside a title, and why what it asked for wasn't done, under it. */
export function Asks(props: { error?: string | null; className?: string; children: ReactNode }) {
  return (
    <div className={cx("rq-control", props.className)}>
      {props.children}
      {props.error && (
        <p className="rq-problem" role="alert">
          {props.error}
        </p>
      )}
    </div>
  );
}

/** Request again: the failed request sent again as it was asked. */
export function AgainButton({
  request,
  title,
  className = "action rq-ask",
  label,
  pageStart,
}: {
  request: Pick<RequestView, "work" | "kind" | "episodes" | "library"> & Partial<Pick<RequestView, "seasons">>;
  title: string;
  className?: string;
  label?: string;
  /** In Play's place: where the page starts (`data-page-start`). */
  pageStart?: boolean;
}) {
  const { t } = useTranslation("requests");
  const after = useAfterRequest();
  const again = useMutation({
    mutationFn: () =>
      sendRequest({
        work: request.work,
        library: request.library,
        ...(request.kind !== "show"
          ? {}
          : request.episodes === "seasons" && request.seasons?.length
            ? { seasons: request.seasons }
            : { episodes: request.episodes === "coming" ? "coming" : "all" }),
      }),
    onSuccess: () => {
      announce(t("requestedSaid", { title }));
      after();
    },
  });
  useFocusNearby(again.isPending);
  return (
    <Asks error={again.error?.message}>
      <BareButton
        className={className}
        data-page-start={pageStart ? "" : undefined}
        aria-label={label ? t("row.againLabel", { title }) : undefined}
        busy={again.isPending}
        onClick={() => again.mutate()}
      >
        <Icon name="again" />
        {label ?? t("requestAgain")}
      </BareButton>
    </Asks>
  );
}

/** A request's state on a card: its icon and words, one line. */
export function RequestLine({
  request,
  library,
  focusable = false,
}: {
  request: Pick<RequestView, "state" | "progress" | "done_at" | "failure" | "note" | "episodes" | "library">;
  library?: string;
  /** The line can take the focus it's given (Request's, once it gives way to it). */
  focusable?: boolean;
}) {
  const me = useMe();
  const words = stateWords(request, { admin: isAdmin(me), library });
  return (
    <p className={`rq-line is-${words.tone}`} tabIndex={focusable ? -1 : undefined}>
      <Icon name={words.icon} />
      <span>
        <NamesLine text={request.state === "importing" ? words.short : words.head} names={[library]} />
      </span>
    </p>
  );
}

/** The 4px line along a card's poster while it's on its way. */
export function CardBar({ request }: { request: Pick<RequestView, "state" | "progress"> | undefined }) {
  if (request?.state !== "downloading") return null;
  return (
    <progress className="rq-card-bar" max={100} value={Math.round((request.progress ?? 0) * 100)} aria-hidden="true" />
  );
}

/**
 * Remove request, beside My List: for the one who asked, or an
 * administrator. Immediate, announced, with no confirmation: asking again
 * undoes it.
 */
export function RemoveRequest({
  request,
  title,
  me,
  className = "sheet-secondary",
  label,
  onRemoved,
}: {
  request: Pick<RequestView, "id" | "profile">;
  title: string;
  me: Me | undefined;
  className?: string;
  label?: string;
  onRemoved?: () => void;
}) {
  const { t } = useTranslation("requests");
  const after = useAfterRequest();
  const own = me?.profile.id;
  const mayRemove = isAdmin(me) || request.profile === own;
  const remove = useMutation({
    mutationFn: () => removeRequest(request.id),
    onSuccess: () => {
      announce(t("removedSaid", { title }));
      after();
      onRemoved?.();
    },
  });
  useFocusNearby(remove.isPending);
  if (!mayRemove) return null;
  return (
    <Asks error={remove.error?.message}>
      <BareButton
        className={className}
        aria-label={label ? t("row.removeLabel", { title }) : undefined}
        busy={remove.isPending}
        onClick={() => remove.mutate()}
      >
        <Icon name="close" />
        {label ?? t("remove")}
      </BareButton>
    </Asks>
  );
}
