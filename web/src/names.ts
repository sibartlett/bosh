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
function namer(type: "language" | "region"): Intl.DisplayNames {
  const key = `${locale()} ${type}`;
  let names = namers.get(key);
  if (!names) namers.set(key, (names = new Intl.DisplayNames([locale()], { type })));
  return names;
}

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
