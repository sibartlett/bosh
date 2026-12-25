import { expect, test } from "vitest";
import { t } from "./i18n";
import { knownCountry, languageCode, languageName } from "./names";

test("Norwegian's Bokmål and Nynorsk are one code each, as the server groups them", () => {
  for (const code of ["nob", "nb", "nb-NO", "nor-nob"]) expect(languageCode(code)).toBe("nob");
  for (const code of ["nno", "nn", "nor-nno"]) expect(languageCode(code)).toBe("nno");
  expect(languageCode("no")).toBe("no");
  expect(languageCode("nor")).toBe("no");
  expect(languageCode("zho-yue")).toBe("yue");
  expect(languageName("nob")).toBe(languageName("nb"));
});

test("a country is named as the browser names it, or not at all", () => {
  expect(knownCountry("GB")).toBe("United Kingdom");
  for (const code of [undefined, null, "", "ZZ", "XQ", "not a code"]) expect(knownCountry(code)).toBeNull();
});

test("a country in a sentence has English's article where its name takes one", () => {
  const said = (code: string) => t("work:edit.yourEditFor", { country: knownCountry(code) });
  for (const [code, name] of [
    ["US", "the United States"],
    ["GB", "the United Kingdom"],
    ["AE", "the United Arab Emirates"],
    ["NL", "the Netherlands"],
    ["PH", "the Philippines"],
    ["DO", "the Dominican Republic"],
    ["FO", "the Faroe Islands"],
    ["IM", "the Isle of Man"],
    ["DE", "Germany"],
    ["IE", "Ireland"],
    ["NZ", "New Zealand"],
  ] as const)
    expect(said(code)).toBe(`Your edit, for ${name}.`);
});
