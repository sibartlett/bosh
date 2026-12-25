import { expect, test } from "vitest";
import { caseless, foundBy } from "./caseless";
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

test("a search finds a name as the server's finds a title", () => {
  // As crates/catalog/src/alike.rs has it.
  const name = "Amélie & l’été";
  for (const query of ["Amélie", "amelie", "AMELIE LETE", "lete amelie", "l'ete", "ame", "élie", "& l’"])
    expect(foundBy(name, query), query).toBe(true);
  for (const query of ["elie", "ete amelie", "amelie paris", "&&"]) expect(foundBy(name, query), query).toBe(false);
  for (const [other, query] of [
    ["Ame\u0301lie", "amelie"],
    ["Straße", "strasse"],
    ["Cœur", "coeur"],
    ["Coeur", "cœur"],
    ["Spider-Man", "spider man"],
    ["İSTANBUL", "istanbul"],
    ["北京", "北"],
    ["Heat", "ＨＥＡＴ"],
    ["Οδος Αθηνων", "αθηνων οδοσ"],
    ["Paradiſe Loſt", "lost paradise"],
  ] as const)
    expect(foundBy(other, query), query).toBe(true);
  // Other scripts' letters are kept as they are.
  expect(foundBy("Йога", "иога")).toBe(false);
});
