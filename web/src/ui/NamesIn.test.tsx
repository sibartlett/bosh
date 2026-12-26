import { cleanup, render } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import { directionOf, NAME_SHOWS, NamesIn, NamesLine, shortName } from "./NamesIn";

afterEach(cleanup);

const long = "Not for anyone under sixteen, whatever the rating on the box says";
const longer = `${long} and then some`;

/** What's seen, and what a screen reader hears. */
function read(text: string, names: string[]) {
  const { container } = render(
    <p>
      <NamesIn text={text} names={names} />
    </p>,
  );
  const without = (selector: string) => {
    const copy = container.cloneNode(true) as HTMLElement;
    copy.querySelectorAll(selector).forEach((e) => e.remove());
    return copy.textContent;
  };
  return { seen: without(".sr-only"), heard: without("[aria-hidden]"), container };
}

test("a long name is cut and the sentence isn't; a screen reader hears it whole", () => {
  const text = `Never anything labeled Scary, ${long}, Too sad.`;
  const { seen, heard } = read(text, ["Scary", long, "Too sad"]);
  expect(seen).toBe("Never anything labeled Scary, Not for anyone under sixteen, whatever…, Too sad.");
  expect(heard).toBe(text);
});

test("a sentence with short names stays plain text", () => {
  const { container } = read("Hides “Scary”", ["Scary", "a".repeat(NAME_SHOWS)]);
  expect(container.querySelector("p")!.innerHTML).toBe("Hides “Scary”");
});

test("one name that begins another doesn't cut into it", () => {
  const { heard, container } = read(`${longer} or ${long}`, [long, longer]);
  expect(heard).toBe(`${longer} or ${long}`);
  expect([...container.querySelectorAll(".sr-only")].map((e) => e.textContent)).toEqual([longer, long]);
});

test("the server may say a label as the work has it, in another case", () => {
  const { heard } = read(`It's labeled ${long.toUpperCase()}.`, [long]);
  expect(heard).toBe(`It's labeled ${long.toUpperCase()}.`);
});

test("names with a pattern's characters are found as they're written", () => {
  const odd = `(${"a+b? [x] $& ".repeat(6)})`;
  expect(read(`Hides ${odd}.`, [odd]).seen).toBe(`Hides ${shortName(odd)}.`);
});

test("a name written right to left is kept apart from what's around it", () => {
  const { container } = read("Hides “للعائلة”, “أفلام”", ["للعائلة", "أفلام"]);
  expect([...container.querySelectorAll("bdi")].map((e) => e.textContent)).toEqual(["للعائلة", "أفلام"]);
});

test("a short name isn't found inside another word", () => {
  const { container, heard } = read("It's labeled كيد, which كيدز never sees.", ["كيد"]);
  expect([...container.querySelectorAll("bdi")].map((e) => e.textContent)).toEqual(["كيد"]);
  expect(heard).toBe("It's labeled كيد, which كيدز never sees.");
});

test("a cut falls between characters as they're seen", () => {
  const family = "\u{1F468}\u200d\u{1F469}\u200d\u{1F467}";
  expect(shortName(family.repeat(NAME_SHOWS))).toBe(family.repeat(NAME_SHOWS));
  expect(shortName(family.repeat(NAME_SHOWS + 1))).toBe(`${family.repeat(NAME_SHOWS - 1)}…`);
});

test("a name is written the way its first letter is, whatever's before it", () => {
  for (const name of ["חדשות הערב", "نشرة الأخبار", "24 שעות", "«أفلام» BBC", "𞤀𞤣𞤤𞤢𞤥", "\u200fBBC عربي"])
    expect(directionOf(name), name).toBe("rtl");
  for (const name of ["Late News", "BBC عربي", "おはよう", "٢٤ Hours", "24/7", "", "\u200eעברית"])
    expect(directionOf(name), name).toBe("ltr");
});

test("in a line that's cut, a name written right to left is by itself and what's around it stays in its order", () => {
  const { container } = render(
    <NamesLine lead={<b>8:00 PM</b>} text=" S2 E3 · הפרק השלישי · 30 min" names={["הפרק השלישי", null]} />,
  );
  expect(container.textContent).toBe("8:00 PM S2 E3 · הפרק השלישי · 30 min");
  expect([...container.querySelectorAll("[dir]")].map((e) => e.textContent)).toEqual(["הפרק השלישי"]);
  // The dot before a name goes with it where there's no room for the name.
  expect([...container.firstElementChild!.children].map((e) => e.textContent)).toEqual([
    "8:00 PM",
    " S2 E3",
    " · הפרק השלישי",
    " · 30 min",
  ]);
});

test("a line with only names written left to right is left as it was", () => {
  const { container } = render(<NamesLine lead={<b>8:00</b>} text=" Seven · Привет" names={["Seven", "Привет"]} />);
  expect(container.innerHTML).toBe("<b>8:00</b> Seven · Привет");
});

test("a line that wraps isn't cut in runs: its names only keep their places", () => {
  const { container } = render(<NamesLine wraps text="S1 E2 · الحلقة · قناة · 2.4 GB" names={["الحلقة", "قناة"]} />);
  expect(container.innerHTML).toBe("S1 E2 · <bdi>الحلقة</bdi> · <bdi>قناة</bdi> · 2.4 GB");
});

test("what leads to a name goes with it where the name has no room", () => {
  const { container } = render(<NamesLine text="101 Seven · on סלון" names={["Seven", "סלון"]} />);
  expect([...container.firstElementChild!.children].map((e) => e.textContent)).toEqual(["101 Seven", " · on סלון"]);
});

test("a name a guide broke over two lines is drawn on one", () => {
  const { container } = render(<NamesLine text={"8:00\u202fPM · שעה\n  שלישית · 1 hr"} names={["שעה\n  שלישית"]} />);
  expect(container.textContent).toBe("8:00\u202fPM · שעה שלישית · 1 hr");
  expect(container.querySelector("[dir]")!.textContent).toBe("שעה שלישית");
});
