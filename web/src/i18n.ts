// From Pley's apps/desktop/src/i18n.ts (https://github.com/pley-media-server/pley,
// commit 63a0e7d90), Copyright (c) 2026 the Pley authors; AGPL-3.0-only.
// Changed for Bosh: the web client's areas as namespaces, the language
// the profile's rather than the device's, and its tag for `Intl`.
//
// The web client's words, with i18next (specs/web.md#languages): each
// area's in `locales/<language>/<area>.json`. Words for the
// areas seen only on pages loaded on demand come with those pages
// (`LATER`, `withWords`). Every word people read comes from here, never
// the code; `i18next.d.ts` makes a missing key a type error, and
// `i18n.test.tsx` and the lint rule (`eslint/no-literal-words.js`) catch
// the rest.
//
// The language is the profile's. Dates, numbers and durations go
// through it (`locale()`), never the browser's default, and the server
// is asked for its words in it too (`Accept-Language`, api.ts).
import i18next from "i18next";
import { useEffect } from "react";
import { initReactI18next, useTranslation } from "react-i18next";
import { en } from "./locales/en";

/**
 * The languages the client ships, the one list of them: American English
 * until version 1 (GEN-4). A language added here, with its catalogs, is
 * offered wherever Bosh isn't in someone's own (Account → Profile).
 */
export const LANGUAGES = ["en"] as const;
export type Language = (typeof LANGUAGES)[number];

/** `LANGUAGES`, widened by a test (`shipForTests`): what the rest reads. */
let shipped: readonly Language[] = LANGUAGES;

/** The languages the client ships. */
export function shippedLanguages(): readonly Language[] {
  return shipped;
}

/**
 * Tests only: `language` shipped too, with no words of its own (English's
 * stand in), until the function returned is called. Never a language
 * shipped for real: that's `LANGUAGES`, with its catalogs.
 */
export function shipForTests(language: string): () => void {
  const supported = i18next.options.supportedLngs;
  const tags: Record<string, string> = TAGS;
  shipped = [...LANGUAGES, language as Language];
  tags[language] = language;
  i18next.options.supportedLngs = [...shipped, "cimode"];
  return () => {
    shipped = LANGUAGES;
    delete tags[language];
    i18next.options.supportedLngs = supported;
  };
}

/** Each language's built-in words, by area. */
export const CATALOGS = { en } satisfies Record<Language, typeof en>;

/**
 * The areas whose words (or most of them) come with the pages that show
 * them, such as a title's page, Downloads, the player and Settings
 * (specs/web.md#performance). What of them shows before is built in
 * (`locales/<language>/early/`).
 */
export const LATER = [
  "collections",
  "downloads",
  "signin",
  "work",
  "player",
  "settings",
  "setup",
  "backups",
  "account",
  "users",
  "limits",
  "activity",
  "live",
  "movingIn",
] as const;
export type LaterArea = (typeof LATER)[number];

type Tree = { [key: string]: string | Tree };

/** Each language's later words, a chunk each, fetched when first wanted. */
const LATER_WORDS = import.meta.glob<Tree>(
  "./locales/*/{collections,downloads,signin,work,player,settings,setup,backups,account,users,limits,activity,live,movingIn}.json",
  { import: "default" },
);

/** Each language as `Intl` and `Accept-Language` name it: which English. */
const TAGS: Record<Language, string> = { en: "en-US" };

/** The language the client has for a tag ("en-GB" → "en"), if any. */
export function supportedLanguage(tag: string | null | undefined): Language | undefined {
  const [base] = (tag ?? "").trim().toLowerCase().split(/[-_]/);
  return shipped.find((language) => language === base);
}

/**
 * The language Bosh is shown in (specs/web.md#languages): the profile's
 * own (`own`: its language, else the server's) where the client has it;
 * else the one it chose for when Bosh isn't in its own (`chosen`); else
 * the first of the browser's (`browser`) the client has; else English.
 * Before anyone signs in, the browser's alone.
 */
export function shownLanguage(
  own: string | null | undefined,
  chosen: string | null | undefined,
  browser: readonly string[] = browserLanguages(),
): Language {
  for (const tag of [own, chosen, ...browser]) {
    const language = supportedLanguage(tag);
    if (language) return language;
  }
  return "en";
}

/** The browser's languages, first to last. */
export function browserLanguages(): readonly string[] {
  const navigator = globalThis.navigator;
  return navigator?.languages?.length ? navigator.languages : navigator?.language ? [navigator.language] : [];
}

void i18next.use(initReactI18next).init({
  resources: Object.fromEntries(LANGUAGES.map((language) => [language, CATALOGS[language]])),
  ns: [...new Set([...Object.keys(en), ...LATER])],
  defaultNS: "common",
  lng: "en",
  fallbackLng: "en",
  supportedLngs: [...LANGUAGES],
  // React writes text, never HTML, so i18next needn't escape it.
  interpolation: { escapeValue: false },
  // `Trans` makes elements only of what it's given in `components`, never
  // of HTML in a catalog or a value.
  react: { transSupportBasicHtmlNodes: false, transKeepBasicHtmlNodesFor: [] },
  returnNull: false,
  initAsync: false,
});

// A number in an entry (`{{count, number}}`) in the language shown, as
// `Intl` names it ("en-US"), like every number `format.ts` writes. Its
// options aren't Intl's (they're all of `t`'s), so none are passed on.
const numbers = new Map<string, Intl.NumberFormat>();
i18next.services.formatter?.add("number", (value: number) => {
  const tag = locale();
  let format = numbers.get(tag);
  if (!format) numbers.set(tag, (format = new Intl.NumberFormat(tag)));
  return format.format(value);
});

// A word put into a sentence lowercased, where the language's entry says
// so (`Show {{label, lowercase}}`): whether it changes case is the
// language's to say, not the code's.
i18next.services.formatter?.add("lowercase", (value: string, lng: string | undefined) =>
  value.toLocaleLowerCase(TAGS[supportedLanguage(lng) ?? currentLanguage()]),
);

// Whose something is (`{{name, possessive}} limits`): "Priya's", and "Kids'"
// for a name ending in s (DESIGN.md#the-limits-editor). `mark` is the
// apostrophe, where the entry's others are curly (`possessive(mark: ’)`).
// `possessiveEnding` is the ending alone, after a name in markup of its own.
// Only English's entries ask for them: another language words it its own way.
type Mark = { mark?: string };
const ending = (name: string, { mark = "'" }: Mark) => (/s$/i.test(name) ? mark : `${mark}s`);
i18next.services.formatter?.add("possessive", (name: string, _, options: Mark) => name + ending(name, options));
i18next.services.formatter?.add("possessiveEnding", (name: string, _, options: Mark) => ending(name, options));

// A country in a sentence (`for {{country, withThe}}`): English says "the"
// before some ("the United States", "the Netherlands"), told by the name's
// own words. Another language words it its own way.
const TAKES_THE =
  /^(United|Isle of) |(^| )(Republic|Islands|Territory|Territories|Netherlands|Philippines|Bahamas|Maldives|Comoros|Gambia)$/;
i18next.services.formatter?.add("withThe", (name: string) => (TAKES_THE.test(name) ? `the ${name}` : name));

/** The later areas asked for so far: a new language fetches them too, before it shows. */
const wanted = new Set<LaterArea>();
/** Each language's later area fetched, or being fetched: "en/settings". */
const fetched = new Map<string, Promise<void>>();
/** The language being changed to, while its words are fetched. */
let changingTo: Language | undefined;

function fetchLater(language: Language, area: LaterArea): Promise<void> {
  const name = `${language}/${area}`;
  let fetching = fetched.get(name);
  if (!fetching) {
    const load = LATER_WORDS[`./locales/${name}.json`];
    // English has every area; another language may lack one, and has English's instead.
    if (!load && language === "en") return Promise.reject(new Error(`LATER_WORDS lacks ${name}`));
    fetching = (load ? load() : Promise.resolve({})).then(
      (words) => void i18next.addResourceBundle(language, area, words, true, true),
      (error: unknown) => {
        // Asked again next time: the network may be back.
        fetched.delete(name);
        throw error;
      },
    );
    fetched.set(name, fetching);
  }
  return fetching;
}

/** Areas' words in a language and in English, which stands in for any it lacks; each settles, come or not. */
function fetchIn(language: Language, areas: readonly LaterArea[]): Promise<PromiseSettledResult<void>[]> {
  const languages = new Set<Language>([language, "en"]);
  return Promise.allSettled([...languages].flatMap((each) => areas.map((area) => fetchLater(each, area))));
}

/**
 * The words of later areas in the language shown (and English's, standing
 * in), which a page waits for; and, as they come, in the language it's
 * changing to.
 */
export function loadWords(areas: readonly LaterArea[]): Promise<void> {
  for (const area of areas) wanted.add(area);
  if (changingTo) void fetchIn(changingTo, areas);
  const shown = currentLanguage();
  // English's too, standing in for any the language shown lacks: waited
  // for, so they're there as the page draws, but not needed to draw it.
  return Promise.all(
    areas.flatMap((area) => [
      fetchLater(shown, area),
      shown === "en" ? undefined : fetchLater("en", area).catch(() => {}),
    ]),
  ).then(() => undefined);
}

/**
 * A page's code, loaded on demand, with the later areas' words it shows,
 * in parallel, for `once` or `onDemand` (onDemand.tsx):
 * `once(() => withWords(import("./person"), ["work"]))`. i18n.test.tsx checks the areas listed are all it uses.
 */
export function withWords<T>(code: Promise<T>, areas: readonly LaterArea[]): Promise<T> {
  return Promise.all([code, loadWords(areas)]).then(([loaded]) => loaded);
}

/** The latest language asked for: one asked before it, still fetching, gives way. */
let asked = 0;

/**
 * The single place the language is set: the browser's until someone signs
 * in, their profile's then (`shownLanguage`, `useLanguage`, App.tsx). Any later area's
 * words already wanted are fetched in it first, so nothing shows half
 * in one language; until then, the one before stays. Words that don't
 * come (the network's down) don't hold it back: English's stand in, as
 * for any a language lacks.
 */
export async function setLanguage(language: Language): Promise<void> {
  const mine = ++asked;
  changingTo = i18next.language !== language ? language : undefined;
  if (changingTo) {
    // Until no area is wanted that it hasn't fetched: a page may ask for one meanwhile.
    for (let done = 0; done < wanted.size && mine === asked;) {
      const areas = [...wanted];
      done = areas.length;
      await fetchIn(language, areas);
    }
    if (mine !== asked) return;
    changingTo = undefined;
    await i18next.changeLanguage(language);
  }
  if (mine === asked && typeof document !== "undefined") document.documentElement.lang = TAGS[language];
}

/**
 * Shows `language` (when one is given), and whether it's shown yet: a
 * page waits for it rather than drawing in the one before. Every
 * component that reads words redraws when it changes, with
 * `useTranslation`'s `t`.
 */
export function useLanguage(language: Language | undefined): boolean {
  // Drawn again once the language changes.
  const { i18n: shown } = useTranslation();
  const now = shown.language;
  useEffect(() => {
    // Asked again if something else changes it meanwhile; asked even when
    // shown, so a change still on its way to another gives way.
    if (language) void setLanguage(language);
  }, [language, now]);
  return !language || now === language;
}

/** The language shown. */
export function currentLanguage(): Language {
  return supportedLanguage(i18next.language) ?? "en";
}

/** The language shown as a BCP 47 tag, for `Intl` and `Accept-Language`: "en-US". */
export function locale(): string {
  return TAGS[currentLanguage()];
}

export const i18n = i18next;
/**
 * Words outside a component: a helper's, a message's. A component uses
 * `useTranslation`'s, so it redraws when the language changes.
 */
export const t = i18next.t.bind(i18next);

/**
 * A sentence kept in a component's state (a notice, what became of a
 * press), worded each time it's drawn rather than once as it's kept, so a
 * change of language redraws it in the new one. `words` is given the `t`
 * above, which follows the language: a component's own `t` keeps the one
 * it was made in.
 */
export interface Sentence {
  readonly words: (say: typeof t) => string;
}

/** A sentence to word as it's drawn, by the function given: it's handed the `t` to word it with. */
export function sentence(words: (say: typeof t) => string): Sentence {
  return { words };
}

/** Words that came worded already (the server's, in the language asked for): shown as they are. */
export function asSaid(text: string): Sentence {
  return { words: () => text };
}

/** A kept sentence's words, in the language shown now. */
export function worded(said: Sentence): string {
  return said.words(t);
}
