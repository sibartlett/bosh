import { expect, test } from "vitest";
import { faces } from "./aboutWork";
import type { components } from "./schema";

type Credit = components["schemas"]["CreditInfo"];
const credit = (person: string, role: string, character?: string): Credit =>
  ({ person, name: person.toUpperCase(), role, character: character ?? null }) as Credit;

test("who acts in what they made is one face, with their part in the cast", () => {
  const { row, total } = faces([
    credit("a", "cast", "Fleabag"),
    credit("b", "cast", "Claire"),
    credit("a", "creator"),
    credit("c", "director"),
  ]);
  expect(row.map((face) => face.person)).toEqual(["a", "b", "c"]);
  expect(row[0]?.part).toBe("Fleabag");
  // See all lists the cast and the crew apart, so it counts her twice.
  expect(total).toBe(4);
});

test("credits with no cast and no one who made it are still a row of faces", () => {
  const { row, total } = faces([credit("p", "producer"), credit("m", "composer")]);
  expect(row.map((face) => face.person)).toEqual(["p", "m"]);
  expect(total).toBe(2);
});
