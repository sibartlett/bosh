import { expect, test } from "vitest";
import { languageCode, languageName } from "./names";

test("Norwegian's Bokmål and Nynorsk are one code each, as the server groups them", () => {
  for (const code of ["nob", "nb", "nb-NO", "nor-nob"]) expect(languageCode(code)).toBe("nob");
  for (const code of ["nno", "nn", "nor-nno"]) expect(languageCode(code)).toBe("nno");
  expect(languageCode("no")).toBe("no");
  expect(languageCode("nor")).toBe("no");
  expect(languageCode("zho-yue")).toBe("yue");
  expect(languageName("nob")).toBe(languageName("nb"));
});
