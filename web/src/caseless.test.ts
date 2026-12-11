import { expect, test } from "vitest";
import { caseless } from "./caseless";
import { finds } from "./live/data";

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
});
