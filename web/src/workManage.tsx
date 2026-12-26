// The same actions on a title's card and on its page. Opening a card menu
// doesn't need the rest of the page or its download and episode controls.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useId, useState, type FormEvent, type CSSProperties, type KeyboardEvent } from "react";
import { Trans, useTranslation } from "react-i18next";
import { useNavigate } from "react-router";
import { api, call, Failure, type WorkDetail, type WorkSummary } from "./api";
import type { components } from "./schema";
import { useMayWait } from "./waiting";
import { andList } from "./format";
import { locale, t } from "./i18n";
import { languageName } from "./names";
import { across, forward } from "./navigation/direction";
import {
  announce,
  BareButton,
  Button,
  Dialog,
  DialogFoot,
  DialogSave,
  Field,
  fieldsOf,
  Icon,
  Problem,
  Spinner,
} from "./ui";
import { refreshWatchState } from "./watchState";
import { awaitedKey } from "./queries";
import { EditDialog } from "./editDetails";
import { providerName, sourceName } from "./workFields";
import type { Flash } from "./work";

type Candidate = components["schemas"]["CandidateInfo"];
type ArtworkKind = components["schemas"]["ArtworkKind"];

/** What an administrator's Manage item opens: Fix (or Choose) the match, Edit details, Choose artwork. */
export type WorkDialog = "fix" | "edit" | "art";

function matchOf(ids: WorkDetail["ids"] = []) {
  const tmdb = ids.find((id) => id.provider === "tmdb")?.value;
  return { tmdb, local: !tmdb && ids.some((id) => id.provider === "local") };
}

/**
 * The administrators' items, in More or a card's Manage: Fix (or Choose)
 * the match, Edit details, Choose artwork, and Scan its folder. A
 * placeholder has only the match, while it waits for one (or may, as far
 * as can be told), and Scan.
 */
export function WorkManageItems({
  work,
  ids,
  scanning,
  onOpen,
  onScan,
}: {
  work: Pick<WorkSummary, "id" | "origin">;
  /** The provider's names for it, once its details are in. */
  ids: WorkDetail["ids"] | undefined;
  scanning?: boolean;
  onOpen: (which: WorkDialog) => void;
  onScan: () => void;
}) {
  const { t } = useTranslation("work");
  const { tmdb, local } = matchOf(ids);
  const details = work.origin !== "unidentified";
  const waiting = useMayWait()(work.id);
  return (
    <>
      {(details || waiting) && (
        <button type="button" onClick={() => onOpen("fix")}>
          <Icon name="match" />
          <span>
            {tmdb ? t("more.fixMatch") : t("more.chooseMatch")}
            <small>
              {tmdb ? t("more.matchedTo", { id: tmdb }) : local ? t("more.localMatch") : t("more.notMatched")}
            </small>
          </span>
        </button>
      )}
      {details && (
        <>
          <button type="button" onClick={() => onOpen("edit")}>
            <Icon name="pencil" />
            <span>
              {t("edit.title")}
              <small>{t("more.editHint")}</small>
            </span>
          </button>
          <button type="button" onClick={() => onOpen("art")}>
            <Icon name="image" />
            <span>
              {t("art.title")}
              <small>{t("more.artHint")}</small>
            </span>
          </button>
        </>
      )}
      <BareButton disabled={scanning} onClick={onScan}>
        <Icon name="scan" />
        <span>
          {t("more.scan")}
          <small>{t("more.scanHint")}</small>
        </span>
      </BareButton>
    </>
  );
}

/** The administrators' dialogs from More, or a card's Manage: Fix (or Choose) the match, Edit details, Choose artwork. */
export function WorkManageDialog({
  work,
  which,
  onClose,
  onDone,
}: {
  work: WorkDetail;
  which: WorkDialog | null;
  onClose: () => void;
  onDone: (flash: Flash) => void;
}) {
  const { t } = useTranslation("work");
  const { tmdb, local } = matchOf(work.ids);
  const matchWord = tmdb ? t("more.fixMatch") : t("more.chooseMatch");
  return (
    <>
      <Dialog
        open={which === "fix"}
        onClose={onClose}
        title={matchWord}
        className="adm-dialog wide"
        description={
          tmdb ? (
            <Trans
              t={t}
              i18nKey="fix.now"
              components={{
                id: <>{tmdb}</>,
                work: (
                  <strong>
                    {work.year != null ? t("fix.titleYear", { title: work.title, year: work.year }) : work.title}
                  </strong>
                ),
              }}
            />
          ) : local ? (
            t("fix.local")
          ) : (
            t(work.kind === "show" ? "fix.noneShow" : "fix.none")
          )
        }
      >
        {which === "fix" && <FixBody work={work} local={local} onClose={onClose} onDone={onDone} />}
        <DialogFoot cancel={t("fix.cancel")} />
      </Dialog>
      {which === "edit" && <EditDialog work={work} onClose={onClose} />}
      {which === "art" && <ArtworkDialog work={work} onClose={onClose} />}
    </>
  );
}

/** Why a candidate scored as it did, for and against. */
function reasons(candidate: Candidate): [boolean, string][] {
  const why: [boolean, string][] = [
    [candidate.same_title, candidate.same_title ? t("work:fix.titleMatches") : t("work:fix.titleDiffers")],
  ];
  if (candidate.years_off != null) {
    why.push(
      candidate.years_off === 0
        ? [true, t("work:fix.yearMatches", { year: candidate.year })]
        : [false, t("work:fix.yearOff", { count: candidate.years_off })],
    );
  }
  return why;
}

/** A candidate's name: "Tenet (2020)". */
function candidateName(candidate: Candidate): string {
  return candidate.year != null
    ? t("work:fix.titleYear", { title: candidate.title, year: candidate.year })
    : candidate.title;
}

/**
 * Fix the match (DESIGN.md#the-candidate-list): the provider's candidates
 * for its title and year, best first with why, then searching again or
 * entering an id.
 */
function FixBody({
  work,
  local,
  onClose,
  onDone,
}: {
  work: WorkDetail;
  local: boolean;
  onClose: () => void;
  onDone: (flash: Flash) => void;
}) {
  const { t } = useTranslation("work");
  const client = useQueryClient();
  const navigate = useNavigate();
  const [search, setSearch] = useState<{ title: string; year: number | null }>({
    title: work.title,
    year: work.year ?? null,
  });
  const [asked, setAsked] = useState<"list" | "id" | null>(null);
  const library = work.library?.id;
  // A show's candidates are shows, and TheTVDB knows them by id too.
  const show = work.kind === "show";
  const candidates = useQuery({
    queryKey: ["candidates", search.title, search.year, library, work.kind],
    queryFn: () =>
      call(
        api.GET("/api/v1/metadata/candidates", {
          params: {
            query: {
              title: search.title,
              ...(search.year != null ? { year: search.year } : {}),
              ...(library ? { library } : {}),
              ...(show ? { kind: "show" } : {}),
            },
          },
        }),
      ),
    // Each search is the provider's answer now.
    staleTime: 0,
    gcTime: 0,
  });
  const match = useMutation({
    mutationKey: awaitedKey(),
    mutationFn: (to: { provider: string; id: string; name?: string }) =>
      call(
        api.POST("/api/v1/works/{id}/match", {
          params: { path: { id: work.id } },
          body: { provider: to.provider, id: to.id },
        }),
      ),
    onSuccess: (result, to) => {
      const said = t("fix.matched", {
        name: to.name ?? t("fix.providerId", { provider: providerName(to.provider), id: to.id }),
      });
      onClose();
      // Its details, its place in lists and searches: all of it changes.
      void client.invalidateQueries();
      if (result.merged) {
        navigate(`/works/${result.work}`, { state: { flash: t("fix.merged", { said }) } });
      } else {
        onDone({ tone: "good", title: said });
      }
    },
  });
  const failed = match.error;
  const idError = failed instanceof Failure ? failed.fields.id : undefined;
  const lookUp = (event: FormEvent<HTMLFormElement>) => {
    const { provider = "tmdb", id = "" } = fieldsOf(event);
    if (!id.trim()) return;
    setAsked("id");
    match.mutate({ provider, id: id.trim() });
  };
  const searchAgain = (event: FormEvent<HTMLFormElement>) => {
    const { title = "", year = "" } = fieldsOf(event);
    const number = Number.parseInt(year, 10);
    if (!title.trim()) return;
    setSearch({ title: title.trim(), year: Number.isFinite(number) ? number : null });
  };
  const list = candidates.data?.items ?? [];
  return (
    <>
      {failed && !(asked === "id" && idError) && <Problem error={failed} />}
      <div aria-busy={candidates.isFetching} aria-live="polite">
        {candidates.isPending ? (
          <Spinner />
        ) : candidates.error ? (
          <Problem error={candidates.error} retry={() => void candidates.refetch()} />
        ) : list.length === 0 ? (
          <p className="cand-none">{t("fix.noCandidates")}</p>
        ) : (
          <ol className="cand-list" aria-label={t("fix.candidates")}>
            {list.map((c, i) => {
              const isCurrent = work.ids.some(({ provider, value }) => provider === c.provider && value === c.id);
              const why = reasons(c);
              return (
                <li key={`${c.provider}-${c.id}`} className={isCurrent ? "cand is-current" : "cand"}>
                  <span className="cand-poster">
                    {c.poster ? <img src={c.poster} alt="" loading="lazy" /> : <Icon name={show ? "tv" : "movie"} />}
                  </span>
                  <div>
                    <h3 className="cand-title">
                      {c.title}
                      {c.year != null && <span>{c.year}</span>}
                    </h3>
                    <p className="cand-meta">
                      {t(show ? "fix.metaShow" : "fix.meta", { provider: providerName(c.provider), id: c.id })}
                      {c.original_title && c.original_title !== c.title && ` · ${c.original_title}`}
                    </p>
                    <p className="cand-score">
                      <span className="score-bar" aria-hidden="true">
                        <span style={{ width: `${c.score}%` }} />
                      </span>
                      <span>
                        {t("fix.score", { score: c.score })}
                        <span className="sr-only"> {t("fix.outOf100")}</span>
                      </span>
                      {i === 0 && !isCurrent && <span className="pill">{t("fix.best")}</span>}
                      {isCurrent && <span className="pill ok">{t("fix.current")}</span>}
                    </p>
                    <ul className="why" aria-label={t("fix.why", { score: c.score })}>
                      {why.map(([good, text]) => (
                        <li key={text} className={good ? "for" : "against"}>
                          <Icon name={good ? "check" : "minus"} />
                          <span className="sr-only">{good ? t("fix.for") : t("fix.against")} </span>
                          {text}
                        </li>
                      ))}
                    </ul>
                  </div>
                  {!isCurrent && (
                    <Button
                      aria-label={t("fix.chooseName", { name: candidateName(c) })}
                      busy={
                        match.isPending && match.variables?.id === c.id && asked === "list" ? t("fix.choosing") : false
                      }
                      disabled={match.isPending}
                      onClick={() => {
                        setAsked("list");
                        match.mutate({ provider: c.provider, id: c.id, name: candidateName(c) });
                      }}
                    >
                      {t("fix.choose")}
                    </Button>
                  )}
                </li>
              );
            })}
          </ol>
        )}
      </div>
      <div className="other-ways">
        <form className="other-way" onSubmit={searchAgain} noValidate>
          <h4>{t("fix.searchAgain")}</h4>
          <div className="row">
            <Field
              label={t("fix.title")}
              name="title"
              defaultValue={search.title}
              autoComplete="off"
              className="grow"
            />
            <Field
              label={t("fix.year")}
              name="year"
              defaultValue={search.year ?? ""}
              inputMode="numeric"
              autoComplete="off"
              required={false}
              className="year"
            />
            <Button type="submit" icon="search">
              {t("fix.search")}
            </Button>
          </div>
        </form>
        {!local && (
          <form className="other-way" onSubmit={lookUp} noValidate>
            <h4>{t("fix.enterId")}</h4>
            <div className="row">
              <Field label={t("fix.provider")}>
                {(control) => (
                  <select {...control} name="provider" defaultValue="tmdb">
                    <option value="tmdb">{t("providers.tmdb")}</option>
                    <option value="imdb">{t("providers.imdb")}</option>
                    {show && <option value="tvdb">{t("providers.tvdb")}</option>}
                  </select>
                )}
              </Field>
              <Field
                label={t("fix.id")}
                name="id"
                autoComplete="off"
                spellCheck={false}
                className="grow"
                hint={t(show ? "fix.idHintShow" : "fix.idHint")}
                error={asked === "id" ? idError : undefined}
              />
              <Button type="submit" busy={match.isPending && asked === "id" ? t("fix.lookingUp") : false}>
                {t("fix.lookUp")}
              </Button>
            </div>
          </form>
        )}
      </div>
    </>
  );
}

/** A picture's label: "TMDB · English", "The file · No text". */
function pictureLabel(option: components["schemas"]["ArtworkOptionInfo"], provider: string): string {
  // A choice whose picture the work no longer lists.
  if (option.source === "owner") return t("work:art.yourChoice");
  const from = sourceName(option.source, provider);
  const named = from.charAt(0).toLocaleUpperCase(locale()) + from.slice(1);
  return `${named} · ${option.language ? languageName(option.language) : t("work:art.noText")}`;
}

/** Each kind of picture's tab ("Poster") and its name in a sentence ("poster"). */
const kindWords = {
  poster: ["work:art.poster", "work:art.kinds.poster"],
  backdrop: ["work:art.backdrop", "work:art.kinds.backdrop"],
  logo: ["work:art.logo", "work:art.kinds.logo"],
} as const;

function kindLabel(kind: string): string {
  return t((kindWords[kind as keyof typeof kindWords] ?? kindWords.backdrop)[0]);
}

function kindName(kind: string): string {
  return t((kindWords[kind as keyof typeof kindWords] ?? kindWords.backdrop)[1]);
}

/** The choice of none: the title as text, for a logo. */
const NONE = "none";

/**
 * Choose artwork: the poster, backdrop and logo, each a grid of what the
 * work has, by language where the provider says, with the automatic
 * choice first; a logo also offers none, the title as text. Choices are a
 * draft, written together on Save.
 */
function ArtworkDialog({ work, onClose }: { work: WorkDetail; onClose: () => void }) {
  const { t } = useTranslation("work");
  const client = useQueryClient();
  const art = useQuery({
    queryKey: ["artwork", work.id],
    queryFn: () => call(api.GET("/api/v1/works/{id}/artwork", { params: { path: { id: work.id } } })),
    staleTime: 0,
  });
  const [tab, setTab] = useState("poster");
  // Each kind chosen anew: a picture's id, null for the automatic choice,
  // or none (a logo).
  const [draft, setDraft] = useState<Record<string, string | null>>({});
  const ids = useId();
  const provider = work.ids.find((id) => id.provider === "tmdb") ? "tmdb" : "provider";
  const kinds = art.data?.kinds ?? [];
  const savedOf = (k: ArtworkKind) =>
    k.none ? NONE : k.by_owner ? (k.options.find((o) => o.chosen)?.id ?? null) : null;
  const changed = kinds.filter((k) => k.kind in draft && draft[k.kind] !== savedOf(k));
  const save = useMutation({
    mutationFn: () =>
      call(
        api.PATCH("/api/v1/works/{id}/artwork", {
          params: { path: { id: work.id } },
          body: { choose: Object.fromEntries(changed.map((k) => [k.kind, draft[k.kind] ?? null])) },
        }),
      ),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: ["artwork", work.id] });
      // Its page, and every card that shows it, with its new poster.
      void refreshWatchState(client, work.id);
      const chose = (k: ArtworkKind) => draft[k.kind];
      // A logo that won't be drawn over art (none, or a dark one) shows the title as text.
      const asText = changed.some(
        (k) => k.kind === "logo" && (chose(k) === NONE || k.options.find((o) => o.id === chose(k))?.tone === "dark"),
      );
      const shown = changed.filter((k) => chose(k) != null && !(k.kind === "logo" && asText)).map((k) => k.kind);
      const auto = changed.filter((k) => chose(k) == null).map((k) => k.kind);
      const words = [t("art.saved")];
      if (shown.length > 0) words.push(t("art.shows", { count: shown.length, pictures: andList(shown.map(kindName)) }));
      if (asText) words.push(t("art.asText"));
      if (auto.length > 0) words.push(t("art.auto", { pictures: andList(auto.map(kindName)) }));
      onClose();
      announce(words.join(" "));
    },
  });
  const move = (event: KeyboardEvent<HTMLDivElement>) => {
    const at = kinds.findIndex((k) => k.kind === tab);
    if (!across(event.key)) return;
    const by = forward(event.currentTarget, event.key) ? 1 : -1;
    event.preventDefault();
    const next = kinds[(at + by + kinds.length) % kinds.length];
    if (!next) return;
    setTab(next.kind);
    document.getElementById(`${ids}-tab-${next.kind}`)?.focus();
  };
  return (
    <Dialog
      open
      onClose={onClose}
      title={t("art.title")}
      className="adm-dialog wide"
      description={t("art.description")}
      closeButton
      editor={{
        dirty: changed.length > 0,
        saving: save.isPending,
        discard: t("art.discard", { title: work.title }),
      }}
    >
      {art.error && !art.data ? (
        <Problem error={art.error} retry={() => void art.refetch()} />
      ) : !art.data ? (
        <Spinner />
      ) : (
        <>
          <div className="art-tabs" role="tablist" aria-label={t("art.kind")} onKeyDown={move}>
            {kinds.map((k) => (
              <button
                key={k.kind}
                type="button"
                role="tab"
                id={`${ids}-tab-${k.kind}`}
                aria-selected={tab === k.kind}
                aria-controls={`${ids}-panel-${k.kind}`}
                tabIndex={tab === k.kind ? 0 : -1}
                onClick={() => setTab(k.kind)}
              >
                {kindLabel(k.kind)}
              </button>
            ))}
          </div>
          {kinds.map((k) => (
            <div
              key={k.kind}
              role="tabpanel"
              id={`${ids}-panel-${k.kind}`}
              aria-labelledby={`${ids}-tab-${k.kind}`}
              hidden={tab !== k.kind}
            >
              <ArtGrid
                kind={k}
                title={work.title}
                provider={provider}
                busy={save.isPending}
                chosen={k.kind in draft ? (draft[k.kind] ?? null) : savedOf(k)}
                onChoose={(option) => setDraft((now) => ({ ...now, [k.kind]: option }))}
              />
            </div>
          ))}
        </>
      )}
      {save.error && <Problem error={save.error} />}
      <DialogFoot cancel={t("cancel")}>
        <DialogSave type="button" busy={save.isPending && t("saving")} onClick={() => save.mutate()}>
          {t("save")}
        </DialogSave>
      </DialogFoot>
    </Dialog>
  );
}

/** A logo's size and tone, as Choose artwork says it: "Light · 612 × 236". */
function logoWords(option: components["schemas"]["ArtworkOptionInfo"]): string | null {
  const size = option.width && option.height ? `${option.width} × ${option.height}` : null;
  if (option.tone === "dark") return [t("work:art.darkHint"), size].filter(Boolean).join(" · ");
  return [option.tone === "light" ? t("work:art.light") : null, size].filter(Boolean).join(" · ") || null;
}

function ArtGrid({
  kind,
  title,
  provider,
  busy,
  chosen,
  onChoose,
}: {
  kind: ArtworkKind;
  title: string;
  provider: string;
  busy: boolean;
  /** The picture checked in the draft, null for the automatic choice, or none. */
  chosen: string | null;
  onChoose: (option: string | null) => void;
}) {
  const name = useId();
  const { t } = useTranslation("work");
  const poster = kind.kind === "poster";
  return (
    <fieldset className={`art-grid art-${kind.kind}`} disabled={busy}>
      <legend className="sr-only">{kindLabel(kind.kind)}</legend>
      <label className="art-opt">
        <input type="radio" name={name} checked={chosen === null} onChange={() => onChoose(null)} />
        <span className="art-auto">
          <Icon name="refresh" />
        </span>
        <span>
          <strong>{t("art.automatic")}</strong>
          <small>{t("art.automaticHint")}</small>
        </span>
      </label>
      {kind.kind === "logo" ? (
        <LogoOptions kind={kind} name={name} title={title} provider={provider} chosen={chosen} onChoose={onChoose} />
      ) : (
        <>
          {kind.options.map((option) => (
            <label key={option.id} className="art-opt">
              <input
                type="radio"
                name={name}
                checked={chosen === option.id}
                onChange={() => onChoose(option.id)}
                aria-label={`${pictureLabel(option, provider)}${option.width && option.height ? `, ${option.width} × ${option.height}` : ""}`}
              />
              <img src={option.address} alt="" loading="lazy" />
              <span>
                <strong>{pictureLabel(option, provider)}</strong>
                <small>
                  {[
                    option.width && option.height ? `${option.width} × ${option.height}` : null,
                    !kind.by_owner && option.chosen ? t("art.shownNow") : null,
                  ]
                    .filter(Boolean)
                    .join(" · ")}
                </small>
              </span>
            </label>
          ))}
          {kind.options.length === 0 && (
            <p className="text-sm text-muted">{poster ? t("art.noPosters") : t("art.noBackdrops")}</p>
          )}
        </>
      )}
    </fieldset>
  );
}

/**
 * Choose artwork's Logo tab (DESIGN.md#title-logos): each logo on night,
 * as it shows over art, with its tone and size (a dark one says the title
 * shows as text over art); then no logo, the title as text.
 */
function LogoOptions({
  kind,
  name,
  title,
  provider,
  chosen,
  onChoose,
}: {
  kind: ArtworkKind;
  name: string;
  title: string;
  provider: string;
  chosen: string | null;
  onChoose: (option: string | null) => void;
}) {
  const { t } = useTranslation("work");
  const shown = (on: boolean) => (!kind.by_owner && on ? t("art.shownNow") : null);
  return (
    <>
      {kind.options.map((option) => {
        const said = logoWords(option);
        const words = [said, shown(option.chosen)].filter(Boolean).join(" · ");
        return (
          <label key={option.id} className="art-opt logo-opt">
            <input
              type="radio"
              name={name}
              checked={chosen === option.id}
              onChange={() => onChoose(option.id)}
              aria-label={[pictureLabel(option, provider), said].filter(Boolean).join(", ")}
            />
            <span className="logo-tile">
              <img
                src={option.address}
                alt=""
                loading="lazy"
                style={
                  option.width && option.height
                    ? ({ "--ratio": `${option.width} / ${option.height}` } as CSSProperties)
                    : undefined
                }
              />
            </span>
            <span>
              <strong>{pictureLabel(option, provider)}</strong>
              {words && <small>{words}</small>}
            </span>
          </label>
        );
      })}
      <label className="art-opt logo-opt">
        <input type="radio" name={name} checked={chosen === NONE} onChange={() => onChoose(NONE)} />
        <span className="logo-tile">
          <bdi className="logo-as-text">{title}</bdi>
        </span>
        <span>
          <strong>{t("art.noLogo")}</strong>
          <small>{t("art.noLogoHint")}</small>
        </span>
      </label>
      {kind.options.length === 0 && <p className="text-sm text-muted">{t("art.noLogos")}</p>}
    </>
  );
}
