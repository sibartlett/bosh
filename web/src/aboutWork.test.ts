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

test("a director with a part far down the cast is still one of its faces", () => {
  const cast = Array.from({ length: 30 }, (_, i) => credit(`c${i}`, "cast", `Part ${i}`));
  const { row, more } = faces([...cast, credit("c25", "director")]);
  expect(row.filter((face) => face.person === "c25")).toHaveLength(1);
  expect(row).toHaveLength(20);
  expect(more).toBe(true);
});

test("See all isn't offered when the row already has everyone", () => {
  const { row, more } = faces([credit("a", "cast", "Herself"), credit("a", "director")]);
  expect(row.map((face) => face.person)).toEqual(["a"]);
  expect(more).toBe(false);
});

test("a director billed within the cast's places keeps their part, in billing order", () => {
  const cast = Array.from({ length: 20 }, (_, i) => credit(`c${i}`, "cast", `Part ${i}`));
  const { row } = faces([...cast, credit("c17", "director")]);
  expect(row.map((face) => face.person)).toEqual(cast.map((c) => c.person));
  expect(row[17]?.part).toBe("Part 17");
});
