// Languages and countries by name, in the language shown, from the codes
// files and the server give.
import { locale } from "./i18n";

/** The three-letter codes files carry most (ISO 639-2, both forms), as two. */
const THREE: Record<string, string> = {
  ara: "ar",
  chi: "zh",
  dan: "da",
  deu: "de",
  dut: "nl",
  eng: "en",
  fin: "fi",
  fra: "fr",
  fre: "fr",
  ger: "de",
  heb: "he",
  hin: "hi",
  ita: "it",
  jpn: "ja",
  kor: "ko",
  nld: "nl",
  nno: "nn",
  nob: "nb",
  nor: "no",
  pol: "pl",
  por: "pt",
  rus: "ru",
  spa: "es",
  swe: "sv",
  tur: "tr",
  zho: "zh",
};

const namers = new Map<string, Intl.DisplayNames>();

/** Names of `type` in the language shown, made once for each language. */
export function namer(type: "language" | "region" | "dateTimeField"): Intl.DisplayNames {
  const key = `${locale()} ${type}`;
  let names = namers.get(key);
  if (!names) namers.set(key, (names = new Intl.DisplayNames([locale()], { type })));
  return names;
}

/**
 * A language's code as one code whichever a file gives ("eng", "en-GB", "cze", "ces" → "en", "cs"), as the
 * server's `language::normalized` tells them alike: ISO 639's codes by the browser's own aliases, downloaders'
 * "pb" and "pob" as Portuguese, and a language its group's code names with it as its own ("zho-yue", "nb" →
 * "yue", "nob").
 */
export function languageCode(code: string): string {
  const [language = "", next] = code.trim().toLowerCase().replace(/_/g, "-").split("-");
  if (language === "pb" || language === "pob") return "pt";
  // A language ISO 639-3 names that 639-2 groups is its own, as the server keeps it (`cmn`, `zh-yue`).
  if (GROUPED[language]) return language;
  if (language === "sh") return "hr";
  let base = language;
  try {
    base = new Intl.Locale(THREE[language] ?? language).language;
  } catch {
    // Not a code the browser takes.
  }
  return GROUPED_BY_TWO[base] ?? (next && GROUPED[next] === base ? next : base);
}

/** ISO 639-3's languages that 639-2 groups, by group: as the server's `language::GROUPED`. */
const GROUPED: Record<string, string> = {
  cmn: "zh",
  yue: "zh",
  wuu: "zh",
  hak: "zh",
  nan: "zh",
  pes: "fa",
  prs: "fa",
  arz: "ar",
  ckb: "ku",
  kmr: "ku",
  nob: "no",
  nno: "no",
};

/** Of those, the ones ISO 639-1 names by a code of their own, which the browser gives: Bokmål and Nynorsk. */
const GROUPED_BY_TWO: Record<string, string> = { nb: "nob", nn: "nno" };

/** A language's name in the language shown, from the code a file gives ("eng", "fre", "en"); the code where the browser can't name it. */
export function languageName(code: string): string {
  try {
    const name = namer("language").of(THREE[code] ?? code);
    if (name && name.toLowerCase() !== code.toLowerCase()) return name;
  } catch {
    // Not a code the browser takes.
  }
  return code;
}

/** A country's name in the language shown ("United Kingdom"), from its ISO code; the code where the browser has none. */
export function countryName(code: string): string {
  try {
    return namer("region").of(code.toUpperCase()) ?? code;
  } catch {
    return code;
  }
}

/** A country's name in the language shown; null for none given, or one the browser can't name. */
export function knownCountry(code: string | null | undefined): string | null {
  if (!code || code.toUpperCase() === UNKNOWN_REGION) return null;
  const name = countryName(code);
  return name.toUpperCase() === code.toUpperCase() ? null : name;
}

/** The code that names no country, which browsers call "Unknown Region". */
const UNKNOWN_REGION = "ZZ";
