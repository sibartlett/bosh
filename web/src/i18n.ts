// From Pley's apps/desktop/src/i18n.ts (https://github.com/pley-media-server/pley,
// commit 63a0e7d90), Copyright (c) 2026 the Pley authors; AGPL-3.0-only.
// Changed for Bosh: the web client's areas as namespaces, the language
// the profile's rather than the device's, and its tag for `Intl`.
//
// The web client's words, with i18next (specs/web.md#languages): each
// area's in `locales/<language>/<area>.json`, all built in. Every word
// people read comes from here, never the code; `i18next.d.ts` makes a
// missing key a type error, and `i18n.test.ts` and the lint rule
// (`eslint/no-literal-words.js`) catch the rest.
//
// The language is the profile's. Dates, numbers and durations go
// through it (`locale()`), never the browser's default, and the server
// is asked for its words in it too (`Accept-Language`, api.ts).
import i18next from "i18next";
import { initReactI18next } from "react-i18next";
import { en } from "./locales/en";

/** The languages the client has: American English until version 1 (GEN-4). */
export const LANGUAGES = ["en"] as const;
export type Language = (typeof LANGUAGES)[number];

/** Each language's words, by area. */
export const CATALOGS = { en } satisfies Record<Language, typeof en>;

/** Each language as `Intl` and `Accept-Language` name it: which English. */
const TAGS: Record<Language, string> = { en: "en-US" };

/** The language the client has for a tag ("en-GB" → "en"), if any. */
export function supportedLanguage(tag: string | null | undefined): Language | undefined {
  const [base] = (tag ?? "").trim().toLowerCase().split(/[-_]/);
  return LANGUAGES.find((language) => language === base);
}

void i18next.use(initReactI18next).init({
  resources: Object.fromEntries(LANGUAGES.map((language) => [language, CATALOGS[language]])),
  ns: Object.keys(en),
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

/**
 * The single place the language is chosen. Once profiles carry a language
 * (phase 1b's accounts), the shell sets the profile's here as someone
 * signs in (`useProfileLanguage`, App.tsx); until then it's English.
 */
export function setLanguage(language: Language): void {
  if (i18next.language !== language) void i18next.changeLanguage(language);
  if (typeof document !== "undefined") document.documentElement.lang = TAGS[language];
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
/** Words outside a component (one rendering uses `useTranslation`'s). */
export const t = i18next.t.bind(i18next);
