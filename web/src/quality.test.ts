import { expect, test } from "vitest";
import { qualityLabel } from "./quality";

test("a quality is named by the copy's lines, or by its bitrate alone when the copy's size isn't known", () => {
  expect(qualityLabel("8m", [{ id: "8m", kbps: 8_000, lines: 720 }])).toBe("8 Mbps 720p");
  expect(qualityLabel("30m", [{ id: "30m", kbps: 30_000, lines: 2160 }])).toBe("30 Mbps 4K");
  expect(qualityLabel("8m", [{ id: "8m", kbps: 8_000, lines: null }])).toBe("8 Mbps");
  expect(qualityLabel("4m", [])).toBe("4 Mbps 720p");
});
