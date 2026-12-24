import { expect, test } from "vitest";
import { caseless } from "./caseless";
import { finds } from "./live/region";

test("names are alike whatever their case, Turkish's dotted and dotless i too", () => {
  expect(caseless("İSTANBUL")).toBe("istanbul");
  expect(caseless("ıstanbul")).toBe("istanbul");
  expect(caseless("IŞIK")).toBe(caseless("Işık"));
});

test("a group search finds names with the dotted İ", () => {
  expect(finds(" NEWS ", "UK", "News")).toBe(true);
  expect(finds("istanbul", "TR", "İSTANBUL")).toBe(true);
  expect(finds("IŞIK", "TR", "Işıklar")).toBe(true);
  expect(finds("türkiye", "", "TÜRKİYE")).toBe(true);
  expect(finds("sport", "UK", "News")).toBe(false);
  // A country by its two letters or its tag, however it's written.
  for (const [find, region] of [
    ["us", "USA"],
    ["DE", "DEU"],
    ["gb", "UK"],
    ["uk", "GBR"],
    ["usa", "US"],
    ["ara", "ARA"],
    ["sd", "SDN"],
    ["sd", "SD"],
    ["gbr", "GBR"],
    ["united st", "USA"],
  ] as const)
    expect(finds(find, region)).toBe(true);
  expect(finds("us", "UK")).toBe(false);
  expect(finds("sdn", "SD")).toBe(false);
});
