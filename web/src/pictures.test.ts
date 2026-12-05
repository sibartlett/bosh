import { expect, test } from "vitest";
import { sized, srcSet, wideWidths } from "./pictures";

test("a card's picture is offered at the card widths smaller than it, and as it is", () => {
  expect(srcSet("/api/v1/works/1/artwork/poster?v=abc", 780)).toBe(
    "/api/v1/works/1/artwork/poster?v=abc&width=240 240w, /api/v1/works/1/artwork/poster?v=abc&width=480 480w, /api/v1/works/1/artwork/poster?v=abc 780w",
  );
  // Without a hash in its address, `width` starts the query.
  expect(srcSet("/p", 300)).toBe("/p?width=240 240w, /p 300w");
});

test("a picture no wider than the smallest, or of no known width, is offered as it is", () => {
  expect(srcSet("/p?v=a", 240)).toBeUndefined();
  expect(srcSet("/p?v=a", null)).toBeUndefined();
  expect(sized({ address: "/p?v=a" })).toEqual({});
});

test("a backdrop is offered at the wide widths", () => {
  expect(srcSet("/b?v=a", 1280, wideWidths)).toBe("/b?v=a&width=720 720w, /b?v=a&width=1080 1080w, /b?v=a 1280w");
  expect(sized({ address: "/p?v=a", width: 500 }, "auto, 88px").sizes).toBe("auto, 88px");
});
