// The editor (DESIGN.md#collections-and-playlists): a page, not a dialog,
// so a rule has the room it needs and a phone gets the whole screen. Name;
// for a collection, Summary; What's in it (Titles you choose, or
// Whatever a rule finds); the rule; for a collection, the rows it shows on;
// then Make the collection (or Save) and Cancel. Beside the form from
// 901px, the preview: how many it finds for whoever is asking, the rule in
// words and the first posters; below that it follows the form, and the
// count rides in the sticky foot beside Save.
//
// Save checks first (a missing name on its field; a condition with nothing
// chosen on its row, focus on the first); then the server checks the rule,
// and what it refuses is a notice at the rule's head in its words, with
// its fix when it has one, and the row itself marked with the same words.
//
// A rule this version of the server can't read stays as it is: a notice is
// in the builder's place, and Save leaves the rule alone, until Give it a
// new rule.
import { keepPreviousData, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useMemo, useRef, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { Link, useNavigate, useParams, useSearchParams } from "react-router";
import { api, call, Failure, isAdmin, usesServerTransport, type Me } from "../api";
import { movedOnFrom, noteIfMovedOn, profileNow, savedBeforeSwitching } from "../askedAs";
import { libraryKindOf, MissingArt, Picture } from "../browse";
import { CollectionArtworkDialog, collectionArtworkQuery, savedPick, type ArtworkDraft } from "./artwork";
import { CollectionCover } from "./covers";
import { count } from "../format";
import { NothingHere } from "../nothingHere";
import { librariesQuery, useSetCurrentLibrary } from "../shell";
import { accountsQuery, askedAccountsQuery } from "../users/data";
import { sortsFor, startsDescending, type Sort } from "../workSorts";
import {
  Button,
  buttonClass,
  EmptyState,
  Icon,
  kindIcon,
  NamesIn,
  Notice,
  Problem,
  Spinner,
  Switch,
  usePageTitle,
} from "../ui";
import {
  change,
  collectionQuery,
  libraryCollectionsQuery,
  madeKind,
  playlistQuery,
  refreshCollections,
  refreshPlaylists,
  rowsQuery,
  seesLabels,
  toolName,
  type Collection,
  type Playlist,
} from "./data";
import { GroupBox, type BuilderContext } from "./RuleBuilder";
import { useLeaving } from "./leaving";
import {
  conditions,
  fieldName,
  firstIncomplete,
  forTheViewer,
  keyAt,
  KINDS,
  kindsIn,
  kindWord,
  libraryNames,
  newRule,
  readRule,
  ruleWords,
  sortWords,
  writeRule,
  complete,
  type Rule,
} from "./rules";
import { UnreadableRule } from "./UnreadableRule";
import "./collections.css";

/** What the editor makes or changes. */
type Target = { kind: "collection"; library: string; id?: string } | { kind: "playlist"; id?: string };

export function NewCollectionPage({ me }: { me: Me }) {
  const { id = "" } = useParams();
  if (!isAdmin(me)) return <NothingHere />;
  return <Editor key={`new-${id}`} me={me} target={{ kind: "collection", library: id }} />;
}

export function EditCollectionPage({ me }: { me: Me }) {
  const { id = "" } = useParams();
  const [search] = useSearchParams();
  const info = useQuery(collectionQuery(id));
  if (!isAdmin(me) || (info.error instanceof Failure && info.error.status === 404)) return <NothingHere />;
  // Read again while it's edited, a failure leaves what's typed where it is.
  if (info.error && !info.data) return <Problem error={info.error} retry={() => void info.refetch()} />;
  if (!info.data) return <Spinner />;
  return (
    <Editor
      key={id}
      me={me}
      target={{ kind: "collection", library: info.data.library, id }}
      collection={info.data}
      startSmart={search.get("rule") === "1"}
    />
  );
}

export function NewPlaylistPage({ me }: { me: Me }) {
  return <Editor key="new-playlist" me={me} target={{ kind: "playlist" }} />;
}

export function EditPlaylistPage({ me }: { me: Me }) {
  const { id = "" } = useParams();
  const [search] = useSearchParams();
  const info = useQuery(playlistQuery(id));
  if (info.error instanceof Failure && info.error.status === 404) return <NothingHere />;
  // Read again while it's edited, a failure leaves what's typed where it is.
  if (info.error && !info.data) return <Problem error={info.error} retry={() => void info.refetch()} />;
  if (!info.data) return <Spinner />;
  return (
    <Editor
      key={id}
      me={me}
      target={{ kind: "playlist", id }}
      playlist={info.data}
      startSmart={search.get("rule") === "1"}
    />
  );
}

/** The kinds a rule may list here: a library's own, any for a playlist. */
function kindsFor(target: Target, libraryKind: string | undefined): readonly string[] {
  if (target.kind === "playlist") return KINDS;
  return libraryKind === "shows" ? kindsIn(libraryKind) : ["movie"];
}

/** A sentence's first letter in capitals, for a sort's name in its select. */
function capital(words: string): string {
  return words ? words.charAt(0).toLocaleUpperCase() + words.slice(1) : words;
}

function Editor(props: {
  me: Me;
  target: Target;
  collection?: Collection;
  playlist?: Playlist;
  /** Opens on Whatever a rule finds (Make it update itself, Give it a new rule). */ startSmart?: boolean;
}) {
  const { t } = useTranslation("collections");
  const { me, target } = props;
  const client = useQueryClient();
  const navigate = useNavigate();
  const libraries = useQuery(librariesQuery);
  const library = target.kind === "collection" ? libraries.data?.items.find((l) => l.id === target.library) : undefined;
  useSetCurrentLibrary(target.kind === "collection" ? target.library : null);
  const list = useQuery({
    ...libraryCollectionsQuery(target.kind === "collection" ? target.library : ""),
    enabled: target.kind === "collection",
  });
  const existing = props.collection ?? props.playlist;
  // How many rows each place has, for "Row 2 of 6".
  const pinnable = target.kind === "collection" && !!target.id;
  const homeRows = useQuery({ ...rowsQuery("home"), enabled: pinnable });
  const libraryRows = useQuery({
    ...rowsQuery("library", target.kind === "collection" ? target.library : ""),
    enabled: pinnable,
  });
  const existingRule = props.collection?.made?.rule ?? props.playlist?.rule;
  const wasSmart = props.collection ? madeKind(props.collection) === "smart" : !!props.playlist?.smart;
  const unreadable = !!(props.collection?.made ?? props.playlist)?.rule_unreadable;
  // A rule that can't be read is kept as it is, whatever else is saved, till it's given a new one here.
  const [keepsRule, setKeepsRule] = useState(unreadable && !props.startSmart);
  // A tool that keeps the collection puts back what's changed here.
  const keptBy = props.collection ? toolName(props.collection, t) : null;
  const kinds = kindsFor(target, library?.kind);
  const [name, setName] = useState(existing?.title ?? "");
  const [summary, setSummary] = useState(props.collection?.summary ?? "");
  const [smart, setSmart] = useState<boolean>(
    props.startSmart || (existing ? wasSmart : target.kind === "collection" && usesServerTransport()),
  );
  const [rule, setRule] = useState<Rule>(() => (existingRule ? readRule(existingRule) : newRule(kinds[0] ?? "movie")));
  const [onHome, setOnHome] = useState(!!props.collection?.made?.home_row);
  const [onLibrary, setOnLibrary] = useState(!!props.collection?.made?.library_row);
  // Choose artwork's Use these: written by Save, dropped by Cancel.
  const [art, setArt] = useState<ArtworkDraft>({});
  const [errors, setErrors] = useState<{ name?: string }>({});
  const [problems, setProblems] = useState<Record<string, string>>({});
  const [refused, setRefused] = useState<{ message: string; key?: string; suggestion?: string } | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  // Why it can't be made a list, in the server's words.
  const [notAList, setNotAList] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [seeAs, setSeeAs] = useState<string>("");
  const [profilesWanted, setProfilesWanted] = useState(false);
  const nameRef = useRef<HTMLInputElement>(null);
  const ruleHead = useRef<HTMLHeadingElement>(null);
  const newRuleButton = useRef<HTMLButtonElement>(null);
  // Set as Give it a new rule goes, having had focus.
  const ruleFocus = useRef(false);
  // The way on from the refusal, once it's drawn, clear of a phone's Save bar.
  useEffect(() => {
    if (!notAList) return;
    newRuleButton.current?.focus();
    newRuleButton.current?.scrollIntoView?.({ block: "center" });
  }, [notAList]);
  const formId = useId();
  // What's shown under Whatever a rule finds: the kept rule's notice, or the builder.
  const keeping = smart && keepsRule;
  const building = smart && !keepsRule;
  // What's on the page, to tell whether anything has changed since it opened.
  const shown = JSON.stringify({
    name: name.trim(),
    summary: summary.trim(),
    smart,
    rule: building ? writeRule(rule).json : null,
    onHome,
    onLibrary,
    art,
  });
  const opened = useRef(shown);
  // A kind the library doesn't hold (a rule from elsewhere) is kept as it is.
  useEffect(() => {
    if (!existingRule && library && !kinds.includes(rule.kind)) {
      const kind = kinds[0] ?? rule.kind;
      setRule((r) => ({ ...r, kind }));
      // Put right as it opened: not a change of the person's.
      const was = JSON.parse(opened.current) as { rule: { kind?: string } | null };
      if (was.rule) opened.current = JSON.stringify({ ...was, rule: { ...was.rule, kind } });
    }
  }, [library?.kind]);
  // Read again and the rule can be read (the server was updated, or it was
  // given a new one elsewhere): it takes the notice's place. A new one
  // begun here stays.
  useEffect(() => {
    if (unreadable) return;
    ruleFocus.current = !!newRuleButton.current && document.activeElement === newRuleButton.current;
    setNotAList(null);
    if (!keepsRule) return;
    const now = existingRule ? readRule(existingRule) : null;
    setKeepsRule(false);
    if (now) {
      setRule(now);
      setAsked(writeRule(now, true));
    }
    setSmart((chosen) => chosen && wasSmart);
    // What it is now: not a change of the person's.
    const was = JSON.parse(opened.current) as object;
    opened.current = JSON.stringify({ ...was, smart: wasSmart, rule: now ? writeRule(now).json : null });
  }, [unreadable]);
  // Where Give it a new rule was: the builder in its place, or the choice made.
  useEffect(() => {
    if (!ruleFocus.current) return;
    ruleFocus.current = false;
    (ruleHead.current ?? document.querySelector<HTMLElement>(".cl-seg input:checked"))?.focus();
  }, [building, keepsRule, notAList]);
  const back =
    target.kind === "collection"
      ? target.id
        ? `/collections/${target.id}`
        : `/libraries/${target.library}/collections`
      : target.id
        ? `/playlists/${target.id}`
        : "/playlists";
  const leaving = useLeaving(
    !saving && shown !== opened.current,
    existing
      ? t("leave.changes", { name: existing.title })
      : target.kind === "collection"
        ? t("leave.newCollection")
        : t("leave.newPlaylist"),
    back,
  );

  const collections = list.data?.items.filter((c) => c.id !== props.collection?.id) ?? [];
  const libraryName = libraryNames(libraries.data?.items);
  const names = (id: string) => list.data?.items.find((c) => c.id === id)?.title ?? libraryName(id);
  const context: BuilderContext = {
    library: target.kind === "collection" ? target.library : undefined,
    labels: seesLabels(me),
    kind: rule.kind,
    collections,
    libraries: libraries.data?.items,
    names,
    problems,
  };

  // The preview: counted as the rule stands, a moment after it last changed.
  const counting = useMemo(() => writeRule(rule, true), [rule]);
  const [asked, setAsked] = useState(counting);
  useEffect(() => {
    const timer = setTimeout(() => setAsked(counting), 350);
    return () => clearTimeout(timer);
  }, [counting]);
  const countKey = JSON.stringify(asked.json);
  const preview = useQuery({
    queryKey: ["rule-count", countKey, target.kind === "collection" ? target.library : "", seeAs],
    queryFn: () =>
      change.count({
        rule: asked.json as never,
        ...(target.kind === "collection" ? { library: target.library } : {}),
        ...(seeAs ? { profile: seeAs } : {}),
      }),
    enabled: building,
    placeholderData: keepPreviousData,
    retry: false,
  });
  // What the count refuses is drawn on its row as the rule is built.
  const countProblem = preview.error instanceof Failure && preview.error.status === 422 ? preview.error : null;
  const countKeyAt = countProblem ? keyAt(asked.places, countProblem.details.condition) : undefined;
  const shownProblems = { ...(countProblem && countKeyAt ? { [countKeyAt]: countProblem.message } : {}), ...problems };
  context.problems = shownProblems;
  const profiles = useQuery({ ...accountsQuery, enabled: isAdmin(me) && profilesWanted });
  // Focus reads the profiles without asking; opening "See as" is the person
  // asking, so its read may ask for the password, once till it's left.
  // Asked first, so the query's own read joins it; one of those already on
  // its way is dropped for it.
  const askedForProfiles = useRef(false);
  const wantProfiles = () => {
    setProfilesWanted(true);
    const key = askedAccountsQuery.queryKey;
    if (askedForProfiles.current || client.getQueryData(key)) return;
    askedForProfiles.current = true;
    if (client.isFetching({ queryKey: key, exact: true }) > 0)
      void client.cancelQueries({ queryKey: key, exact: true }).then(() => client.prefetchQuery(askedAccountsQuery));
    else void client.prefetchQuery(askedAccountsQuery);
  };
  const profileName = seeAs
    ? (profiles.data?.flatMap((a) => a.profiles).find((p) => p.id === seeAs)?.name ?? "")
    : me.profile.name;
  const left = conditions(rule.match)
    .filter(({ condition }) => !complete(condition))
    .map(({ condition }) => fieldName(condition.field));
  const words = ruleWords(rule, names, true);
  const total = preview.data?.total;
  const countWords =
    total !== undefined ? t("preview.count", { counted: kindWord(rule.kind, total), name: profileName }) : null;

  const firstProblem = () => {
    setTimeout(() => {
      const bad = document.querySelector<HTMLElement>(".cl-cond.bad select, .cl-cond.bad input, .cl-cond.bad button");
      bad?.focus();
    }, 0);
  };

  const save = async (event: FormEvent) => {
    event.preventDefault();
    setFailed(null);
    setRefused(null);
    setNotAList(null);
    const title = name.trim();
    const next: typeof errors = {};
    if (!title) next.name = t("editor.nameNeeded");
    setErrors(next);
    const incomplete = building ? firstIncomplete(rule.match) : undefined;
    const rowProblems: Record<string, string> = {};
    if (incomplete) {
      for (const { condition } of conditions(rule.match))
        if (!complete(condition))
          rowProblems[condition.key] = t("editor.chooseValue", {
            field: fieldName(condition.field).toLocaleLowerCase(),
          });
    }
    setProblems(rowProblems);
    if (next.name) return nameRef.current?.focus();
    if (incomplete) return firstProblem();
    const written = writeRule(rule);
    setSaving(true);
    const whose = profileNow();
    /** Its new pictures, written after the rest: not sent yet. */
    let picturesLeft = !!(art.poster || art.backdrop);
    /** Writes all of it: the page of what was saved. */
    const write = async (): Promise<string> => {
      if (target.kind === "collection") {
        if (!target.id) {
          const made = await change.newCollection(target.library, {
            title,
            ...(summary.trim() ? { summary: summary.trim() } : {}),
            ...(building ? { rule: written.json as never } : { works: [] }),
            on_home: onHome,
            on_library_home: onLibrary,
          });
          return `/collections/${made.id}`;
        }
        await change.collection(target.id, {
          title,
          summary: summary.trim() || null,
          ...(building ? { rule: written.json as never } : wasSmart && !smart ? { rule: null } : {}),
          ...(onHome !== !!props.collection?.made?.home_row ? { on_home: onHome } : {}),
          ...(onLibrary !== !!props.collection?.made?.library_row ? { on_library_home: onLibrary } : {}),
        });
        if (picturesLeft) {
          picturesLeft = false;
          await call(api.PATCH("/api/v1/collections/{id}/artwork", { params: { path: { id: target.id } }, body: art }));
          void client.invalidateQueries({ queryKey: collectionArtworkQuery(target.id).queryKey });
        }
        return `/collections/${target.id}`;
      }
      if (!target.id) {
        const made = await change.newPlaylist({
          title,
          ...(building ? { rule: written.json as never } : { works: [] }),
        });
        return `/playlists/${made.id}`;
      }
      await change.playlist(target.id, {
        title,
        ...(building ? { rule: written.json as never } : wasSmart && !smart ? { rule: null } : {}),
      });
      return `/playlists/${target.id}`;
    };
    try {
      // Another profile chosen meanwhile waits for all of it.
      const path = await savedBeforeSwitching(write());
      await (target.kind === "collection" ? refreshCollections : refreshPlaylists)(client);
      // What was saved, unless the page is another profile's by now.
      if (!movedOnFrom(whose)) void navigate(path, { replace: true });
    } catch (error) {
      // Switched in another tab between the two: the pictures can't be saved as whoever chose them.
      if (picturesLeft) noteIfMovedOn(whose);
      if (error instanceof Failure && error.status === 422 && error.details.part) {
        const key = keyAt(written.places, error.details.condition);
        const suggestion = typeof error.details.suggestion === "string" ? error.details.suggestion : undefined;
        setRefused({ message: error.message, ...(key ? { key } : {}), ...(suggestion ? { suggestion } : {}) });
        if (key) setProblems({ [key]: error.message });
        setTimeout(() => ruleHead.current?.focus(), 0);
      } else if (error instanceof Failure && error.code === "rule_unreadable") {
        // The list it's about, whatever was chosen as it was saved.
        setSmart(false);
        setNotAList(error.message);
      } else if (error instanceof Failure && error.fields.title) {
        setErrors({ name: error.fields.title });
        nameRef.current?.focus();
      } else {
        setFailed((error as Error).message);
      }
    } finally {
      setSaving(false);
    }
  };

  /** Give it a new rule: the builder, in place of the rule that can't be read. */
  const newRuleAction = (
    <Button
      ref={newRuleButton}
      kind="secondary"
      onClick={() => {
        setKeepsRule(false);
        setSmart(true);
        setNotAList(null);
        ruleFocus.current = true;
      }}
    >
      {t("unreadable.newRule")}
    </Button>
  );

  /** The refused condition's place in words: "Director, condition 3". */
  const refusedPlace = (() => {
    if (!refused?.key) return null;
    const all = conditions(rule.match);
    const at = all.findIndex(({ condition }) => condition.key === refused.key);
    const found = all[at];
    return found ? t("editor.conditionAt", { field: fieldName(found.condition.field), n: count(at + 1) }) : null;
  })();
  const useSuggestion = () => {
    if (!refused?.key || !refused.suggestion) return;
    const all = conditions(rule.match);
    const found = all.find(({ condition }) => condition.key === refused.key)?.condition;
    if (!found) return;
    const wrong = found.values.find((v) => refused.message.includes(`“${String(v)}”`)) ?? found.values[0];
    const values = found.values.map((v) => (v === wrong ? refused.suggestion! : v));
    setRule((r) => ({ ...r, match: changeCondition(r.match, found.key, values) }));
    setProblems({});
    setRefused(null);
  };

  const heading = target.id
    ? t("editor.edit", { name: existing?.title ?? "" })
    : target.kind === "collection"
      ? t("editor.newCollection", { name: library?.name ?? "" })
      : t("editor.newPlaylist");
  // A new collection's library named in the title once it's known.
  usePageTitle(target.kind === "collection" && !target.id && !library ? undefined : heading);
  if (target.kind === "collection" && libraries.data && !library) return <NothingHere />;
  const sortOptions: { by: string; descending: boolean }[] = sortsFor(rule.kind === "show").flatMap(
    (by): { by: string; descending: boolean }[] =>
      by === "random"
        ? [{ by, descending: false }]
        : [
            { by, descending: startsDescending(by) },
            { by, descending: !startsDescending(by) },
          ],
  );
  const previewBody = (
    <>
      <p className="cl-count" aria-live="polite">
        {total !== undefined ? <b>{count(total)}</b> : <b aria-hidden="true">–</b>}
        <span>{countWords && countWords.replace(/^\S+\s/, "")}</span>
      </p>
      {left.length > 0 && (
        <p className="cl-prev-wait">
          {t("preview.leftOut", { fields: [...new Set(left)].join(t("preview.separator")) })}
        </p>
      )}
      {(preview.data?.for_whoever_is_looking ?? forTheViewer(rule.match)) && (
        <p className="cl-viewer-note">
          <Icon name="person" />
          {t("preview.viewer")}
        </p>
      )}
      {isAdmin(me) && (preview.data?.for_whoever_is_looking ?? forTheViewer(rule.match)) && (
        <div className="cl-as">
          <label htmlFor={`${formId}-as`}>{t("preview.seeAs")}</label>
          <select
            id={`${formId}-as`}
            value={seeAs}
            onFocus={() => setProfilesWanted(true)}
            onBlur={() => (askedForProfiles.current = false)}
            onPointerDown={wantProfiles}
            onKeyDown={(event) => {
              // The keys that open a select, or move through one (opening it on a Mac).
              if ([" ", "Enter", "ArrowDown", "ArrowUp", "F4"].includes(event.key)) wantProfiles();
            }}
            onChange={(event) => setSeeAs(event.target.value)}
          >
            <option value="">{t("preview.yourself", { name: me.profile.name })}</option>
            {(profiles.data ?? [])
              .flatMap((account) => account.profiles)
              .filter((p) => p.id !== me.profile.id)
              .map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name}
                </option>
              ))}
          </select>
        </div>
      )}
      <div className="cl-words">
        <span className="cl-rule-lead">{words.lead}</span>
        {words.lines.length > 0 && (
          <ul className="cl-rule-list">
            {words.lines.map((line, i) => (
              <li key={i}>
                <NamesIn text={line} names={words.named} />
              </li>
            ))}
          </ul>
        )}
      </div>
      {countProblem && !countKeyAt && <p className="pick-err">{countProblem.message}</p>}
      {preview.error && !countProblem && <p className="pick-err">{preview.error.message}</p>}
    </>
  );
  return (
    <div className={building ? "cl-editor has-preview" : "cl-editor"}>
      {leaving}
      <form id={formId} className="cl-ed-main" onSubmit={(event) => void save(event)} noValidate>
        <Link className="cl-back" to={back} data-discards>
          <Icon name="left" />
          {t("editor.cancel")}
        </Link>
        <h1>
          <bdi>{heading}</bdi>
        </h1>
        {failed && <Notice tone="problem" alert title={failed} />}
        <div className="cl-field">
          <label htmlFor={`${formId}-name`}>{t("editor.name")}</label>
          <input
            ref={nameRef}
            id={`${formId}-name`}
            type="text"
            value={name}
            maxLength={200}
            aria-invalid={errors.name ? true : undefined}
            aria-describedby={errors.name ? `${formId}-name-error` : undefined}
            onChange={(event) => setName(event.target.value)}
          />
          {errors.name && (
            <p className="field-error" id={`${formId}-name-error`}>
              <Icon name="alert" />
              {errors.name}
            </p>
          )}
          {keptBy && <small>{t("more.toolPutsBack", { name: keptBy })}</small>}
        </div>
        {target.kind === "collection" && (
          <div className="cl-field">
            <label htmlFor={`${formId}-summary`}>{t("editor.summary")}</label>
            <textarea
              id={`${formId}-summary`}
              value={summary}
              maxLength={4000}
              onChange={(event) => setSummary(event.target.value)}
            />
          </div>
        )}
        {props.collection && (
          <ArtworkField collection={props.collection} libraryKind={library?.kind} draft={art} onUse={setArt} />
        )}
        <fieldset className="cl-seg">
          <legend className="sr-only">{t("editor.whatsInIt")}</legend>
          {[false, true].map((rule) => (
            <label key={String(rule)}>
              <input
                type="radio"
                name={`${formId}-what`}
                checked={smart === rule}
                onChange={() => {
                  setSmart(rule);
                  setNotAList(null);
                }}
              />
              <span>{rule ? t("editor.byRule") : t("editor.byHand")}</span>
            </label>
          ))}
        </fieldset>
        {!keeping && !notAList && (
          <p className="cl-what-hint">
            {smart
              ? t("editor.byRuleHint")
              : target.kind === "collection"
                ? t("editor.byHandHintCollection")
                : t("editor.byHandHintPlaylist")}
            {existingRule && !smart && ` ${t("editor.becomesList")}`}
          </p>
        )}
        {notAList && <Notice tone="problem" alert title={notAList} action={newRuleAction} />}
        {/* Heard as it comes; no box of its own, so empty it leaves no gap. */}
        <div role="status" className="contents">
          {keeping && (
            <section className="cl-rule" aria-labelledby={`${formId}-rule`}>
              <h2 id={`${formId}-rule`}>{t("editor.theRule")}</h2>
              <UnreadableRule action={newRuleAction} />
            </section>
          )}
        </div>
        {building && (
          <section className="cl-rule" aria-labelledby={`${formId}-rule`}>
            <h2 id={`${formId}-rule`} ref={ruleHead} tabIndex={-1}>
              {t("editor.theRule")}
            </h2>
            <details className="cl-rule-sum">
              <summary>{total !== undefined ? <b>{countWords}</b> : t("preview.counting")}</summary>
              <div className="cl-words">
                <span className="cl-rule-lead">{words.lead}</span>
                {words.lines.length > 0 && (
                  <ul className="cl-rule-list">
                    {words.lines.map((line, i) => (
                      <li key={i}>
                        <NamesIn text={line} names={words.named} />
                      </li>
                    ))}
                  </ul>
                )}
              </div>
            </details>
            {refused && (
              <Notice
                tone="problem"
                alert
                className="cl-rule-problem"
                title={refused.message}
                action={
                  refused.suggestion ? (
                    <Button kind="secondary" onClick={useSuggestion}>
                      {t("editor.useSuggestion", { name: refused.suggestion })}
                    </Button>
                  ) : undefined
                }
              >
                {refusedPlace && refused.key && (
                  <a
                    className="cl-problem-link"
                    href={`#cond-${refused.key}`}
                    onClick={(event) => {
                      event.preventDefault();
                      document.querySelector<HTMLElement>(`#cond-${refused.key} select`)?.focus();
                    }}
                  >
                    {refusedPlace}
                  </a>
                )}
              </Notice>
            )}
            <div className="cl-rule-top">
              <div className="cl-field">
                <label htmlFor={`${formId}-kind`}>{t("editor.itLists")}</label>
                <select
                  id={`${formId}-kind`}
                  value={rule.kind}
                  onChange={(event) => {
                    const kind = event.target.value;
                    // By their episodes' dates becomes by their own.
                    const keeps = sortsFor(kind === "show").includes(rule.sort as Sort);
                    setRule({ ...rule, kind, ...(keeps ? {} : { sort: "released", descending: true }) });
                  }}
                >
                  {[...new Set([...kinds, rule.kind])].map((kind) => (
                    <option key={kind} value={kind}>
                      {capital(kindWord(kind))}
                    </option>
                  ))}
                </select>
              </div>
            </div>
            <GroupBox
              group={rule.match}
              depth={1}
              context={context}
              onChange={(match) => setRule({ ...rule, match })}
            />
            <div className="cl-rule-foot">
              <div className="cl-field">
                <label htmlFor={`${formId}-sort`}>{t("editor.inOrderOf")}</label>
                <select
                  id={`${formId}-sort`}
                  value={`${rule.sort}:${rule.descending ? "desc" : "asc"}`}
                  onChange={(event) => {
                    const [by = "title", way] = event.target.value.split(":");
                    setRule({ ...rule, sort: by, descending: way === "desc" });
                  }}
                >
                  {sortOptions.map((o) => (
                    <option
                      key={`${o.by}:${o.descending ? "desc" : "asc"}`}
                      value={`${o.by}:${o.descending ? "desc" : "asc"}`}
                    >
                      {capital(sortWords(o.by, o.descending))}
                    </option>
                  ))}
                </select>
              </div>
              <div className="cl-limit">
                <Switch
                  label={t("editor.onlyFirst")}
                  checked={rule.limit !== null}
                  onChange={(on) => setRule({ ...rule, limit: on ? (rule.limit ?? 20) : null })}
                />
                {rule.limit !== null && (
                  <span className="cl-limit-n">
                    <input
                      type="number"
                      min={1}
                      max={1000}
                      aria-label={t("editor.howMany")}
                      value={rule.limit}
                      onChange={(event) =>
                        setRule({ ...rule, limit: Math.max(1, Math.min(1000, Number(event.target.value) || 1)) })
                      }
                    />
                    <span>{kindWord(rule.kind)}</span>
                  </span>
                )}
              </div>
            </div>
          </section>
        )}
        {target.kind === "collection" && (
          <fieldset className="cl-pins">
            <legend>{t("editor.showAsRow")}</legend>
            <label>
              <input type="checkbox" checked={onHome} onChange={(event) => setOnHome(event.target.checked)} />
              <span>
                {t("more.home")}
                <small>
                  {props.collection?.made?.home_row
                    ? t("more.rowOf", {
                        row: count(props.collection.made.home_row),
                        of: count(homeRows.data?.items.length ?? props.collection.made.home_row),
                      })
                    : t("editor.goesLast")}
                </small>
              </span>
            </label>
            <label>
              <input type="checkbox" checked={onLibrary} onChange={(event) => setOnLibrary(event.target.checked)} />
              <span>
                {t("more.libraryHome", { name: library?.name ?? "" })}
                <small>
                  {props.collection?.made?.library_row
                    ? t("more.rowOf", {
                        row: count(props.collection.made.library_row),
                        of: count(libraryRows.data?.items.length ?? props.collection.made.library_row),
                      })
                    : t("editor.goesLast")}
                </small>
              </span>
            </label>
          </fieldset>
        )}
        <div className="cl-ed-foot">
          <Button kind="primary" type="submit" busy={saving && t("editor.saving")}>
            {target.id
              ? t("editor.save")
              : target.kind === "collection"
                ? t("editor.makeCollection")
                : t("editor.makePlaylist")}
          </Button>
          <Link className={buttonClass("quiet")} to={back} data-discards>
            {t("editor.cancel")}
          </Link>
          {building && (
            <span className="cl-ed-count" aria-hidden="true">
              {countWords && <b>{countWords}</b>}
            </span>
          )}
        </div>
      </form>
      {building && (
        <aside className="cl-preview" aria-label={t("preview.label")}>
          <h2>{t("preview.title")}</h2>
          {previewBody}
          {preview.data && preview.data.items.length > 0 && (
            <>
              <div className="cl-prev-art" aria-hidden="true">
                {preview.data.items.slice(0, 8).map((work) => (
                  <span key={work.id} className="cover">
                    {work.poster ? (
                      <Picture src={work.poster.address} />
                    ) : (
                      <MissingArt icon={kindIcon(libraryKindOf(work.kind))} />
                    )}
                  </span>
                ))}
              </div>
              {preview.data.total > 8 && (
                <p className="cl-prev-more">
                  {t("preview.more", { count: preview.data.total - 8, shown: count(preview.data.total - 8) })}
                </p>
              )}
            </>
          )}
          {preview.data && preview.data.total === 0 && (
            <EmptyState icon="sliders" title={t("preview.nothing")} level={2} />
          )}
        </aside>
      )}
    </div>
  );
}

/** A rule's group with one condition's values changed. */
function changeCondition(
  group: Rule["match"],
  key: string,
  values: Rule["match"]["items"][number] extends infer _ ? (string | number | boolean)[] : never,
): Rule["match"] {
  return {
    ...group,
    items: group.items.map((clause) =>
      "items" in clause ? changeCondition(clause, key, values) : clause.key === key ? { ...clause, values } : clause,
    ),
  };
}

/**
 * Artwork, in a collection's editor: its cover, a line saying what it
 * shows, and Choose artwork, whose Use these hands the choice back to be
 * written by the editor's Save.
 */
function ArtworkField({
  collection,
  libraryKind,
  draft,
  onUse,
}: {
  collection: Collection;
  libraryKind?: string;
  draft: ArtworkDraft;
  onUse: (draft: ArtworkDraft) => void;
}) {
  const { t } = useTranslation("collections");
  const [open, setOpen] = useState(false);
  const button = useRef<HTMLButtonElement>(null);
  const art = useQuery(collectionArtworkQuery(collection.id));
  const id = useId();
  const poster = draft.poster ?? (art.data ? savedPick(art.data.poster) : undefined);
  const backdrop = draft.backdrop ?? (art.data ? savedPick(art.data.backdrop) : undefined);
  const line =
    poster && backdrop
      ? `${poster.kind === "automatic" ? t("art.showsAutomatic") : t("art.showsChosen")}, ${
          backdrop.kind === "none"
            ? t("art.withNoBackdrop")
            : backdrop.kind === "automatic"
              ? t("art.withFirstBackdrop")
              : t("art.withChosenBackdrop")
        }`
      : null;
  const changed = !!(draft.poster || draft.backdrop);
  return (
    <div className="cl-field cl-art-field">
      <span className="cl-label" id={`${id}-label`}>
        {t("art.artwork")}
      </span>
      <div className="cl-art-row">
        <CollectionCover collection={collection} libraryKind={libraryKind} className="cl-art-thumb" />
        <div className="cl-art-text">
          {line && <p>{line}</p>}
          {changed && <small>{t("art.changesOnSave")}</small>}
          <Button
            ref={button}
            kind="secondary"
            icon="image"
            onClick={() => setOpen(true)}
            aria-describedby={`${id}-label`}
          >
            {t("art.chooseArtwork")}
          </Button>
        </div>
      </div>
      {open && (
        <CollectionArtworkDialog
          collection={collection}
          initial={draft}
          onUse={onUse}
          onClose={() => {
            setOpen(false);
            button.current?.focus();
          }}
        />
      )}
    </div>
  );
}
