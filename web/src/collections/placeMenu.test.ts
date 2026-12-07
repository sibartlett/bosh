import { expect, test } from "vitest";
import { placeMenu, type Edges } from "./placeMenu";

// A 1440 × 900 window, the sidebar's edge at 245, and a menu 300 wide and 400 tall.
const base = { width: 300, height: 400, column: { left: 245, right: 1440 }, view: { width: 1440, height: 900 } };
const card = (left: number, right: number): Edges => ({ left, right, top: 0, bottom: 0 });
const more = (right: number, top: number): Edges => ({ left: right - 36, right, top, bottom: top + 36 });

test("under the ⋯, its end at the ⋯'s, when the whole menu fits there, never over the sidebar", () => {
  expect(placeMenu({ ...base, card: card(600, 780), more: more(784, 300) })).toEqual({
    side: "below",
    left: 484,
    top: 340,
    max: 548,
  });
  expect(placeMenu({ ...base, card: card(257, 437), more: more(441, 300) })).toMatchObject({
    side: "below",
    left: 257,
  });
});

test("else beside the card, on the right, its top level with the caption line", () => {
  expect(placeMenu({ ...base, card: card(257, 437), more: more(441, 470) })).toEqual({
    side: "right",
    left: 449,
    top: 470,
    max: 876,
  });
});

test("on the left for a card in the last column", () => {
  expect(placeMenu({ ...base, card: card(1240, 1420), more: more(1424, 470) })).toMatchObject({
    side: "left",
    left: 932,
    top: 470,
  });
});

test("slid up near the window's foot only as far as the whole menu needs", () => {
  expect(placeMenu({ ...base, card: card(257, 437), more: more(441, 820) })).toMatchObject({
    side: "right",
    top: 488,
  });
});

test("above the caption line only when neither side has room, the sidebar counting as none", () => {
  // A wide card, the room on its left the sidebar's.
  expect(placeMenu({ ...base, card: card(300, 1250), more: more(1254, 820) })).toEqual({
    side: "above",
    left: 954,
    bottom: 84,
    max: 804,
  });
});

test("clearing the ⋯ where it hangs past its card's edge", () => {
  expect(placeMenu({ ...base, card: card(257, 437), more: more(447, 470) })).toMatchObject({
    side: "right",
    left: 455,
  });
});

test("scrolling within itself only where it fits nowhere, in no less than a little room", () => {
  expect(placeMenu({ ...base, height: 1000, card: card(257, 437), more: more(441, 470) })).toEqual({
    side: "right",
    left: 449,
    top: 12,
    max: 876,
  });
  expect(
    placeMenu({
      ...base,
      height: 1000,
      view: { width: 1440, height: 500 },
      card: card(300, 1250),
      more: more(1254, 100),
    }),
  ).toMatchObject({ side: "below", max: 348 });
  expect(
    placeMenu({
      ...base,
      height: 1000,
      view: { width: 1440, height: 300 },
      card: card(300, 1250),
      more: more(1254, 120),
    }),
  ).toMatchObject({ side: "below", top: 128, max: 160 });
});

test("a second level keeps a side beside the card, re-fitted up and down; under the ⋯, only while all of it fits", () => {
  expect(placeMenu({ ...base, height: 600, was: "right", card: card(257, 437), more: more(441, 470) })).toMatchObject({
    side: "right",
    top: 288,
  });
  // Too tall to fit whole under the ⋯: beside the card, all of it showing.
  expect(placeMenu({ ...base, height: 450, was: "below", card: card(257, 437), more: more(441, 470) })).toMatchObject({
    side: "right",
    top: 438,
  });
  // Under the ⋯ when it fits.
  expect(placeMenu({ ...base, height: 200, was: "below", card: card(257, 437), more: more(441, 470) })).toMatchObject({
    side: "below",
  });
});

test("right to left: the left side first, the ⋯ where it is on the card", () => {
  expect(placeMenu({ ...base, rtl: true, card: card(600, 780), more: more(784, 300) })).toMatchObject({
    side: "below",
    left: 484,
  });
  expect(placeMenu({ ...base, rtl: true, card: card(600, 780), more: more(784, 470) })).toMatchObject({
    side: "left",
    left: 292,
  });
});

test("once settled, under the ⋯ it stays, scrolling, though a note makes it taller", () => {
  expect(
    placeMenu({ ...base, height: 450, was: "below", hold: true, card: card(257, 437), more: more(441, 470) }),
  ).toMatchObject({ side: "below", top: 510, max: 378 });
});

test("the page scrolling keeps the side while the whole menu fits there, and otherwise chooses again", () => {
  expect(placeMenu({ ...base, was: "right", card: card(600, 780), more: more(784, 300) })).toMatchObject({
    side: "right",
  });
  expect(placeMenu({ ...base, was: "below", card: card(257, 437), more: more(441, 470) })).toMatchObject({
    side: "right",
  });
});

test("never beside a card a shelf has scrolled behind the sidebar", () => {
  expect(placeMenu({ ...base, card: card(-30, 150), more: more(154, 470) }).side).not.toBe("right");
});

test("kept inside the window when the page scrolls its ⋯ out of it", () => {
  expect(placeMenu({ ...base, height: 200, was: "below", card: card(600, 780), more: more(784, -300) })).toMatchObject({
    side: "below",
    top: 12,
  });
});

test("a playlist's row: under or over the row, not its ⋯ in the middle of it", () => {
  const row = { left: 257, right: 1428, top: 760, bottom: 840 };
  // Never beside it, though a narrow list leaves room on its right.
  expect(
    placeMenu({ ...base, card: { ...row, right: 1097 }, row: true, caption: 760, more: more(1093, 782) }).side,
  ).toBe("above");
  expect(placeMenu({ ...base, card: row, row: true, caption: 760, more: more(1424, 782) })).toEqual({
    side: "above",
    left: 1124,
    bottom: 144,
    max: 744,
  });
  expect(
    placeMenu({
      ...base,
      height: 200,
      card: { ...row, top: 300, bottom: 380 },
      row: true,
      caption: 300,
      more: more(1424, 322),
    }),
  ).toMatchObject({
    side: "below",
    top: 384,
  });
});
