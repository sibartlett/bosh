import { afterEach, expect, test, vi } from "vitest";
import { audioLabel, size as sized, timeOfDay } from "./format";

// The catalog keeps the number and its unit together with a no-break space.
const size = (bytes: number) => sized(bytes).replace(/\u00a0/g, " ");

test("a size is rounded before its unit and decimals are chosen", () => {
  expect(size(0)).toBe("0 bytes");
  expect(size(1)).toBe("1 byte");
  expect(size(999)).toBe("999 bytes");
  expect(size(1_000)).toBe("1.0 KB");
  expect(size(99_940)).toBe("99.9 KB");
  // 99.96 KB is shown as 100 KB, whole as every size from 100 is.
  expect(size(99_960)).toBe("100 KB");
  expect(size(812_400)).toBe("812 KB");
  // 999.96 KB is 1.0 MB, not 1,000 KB.
  expect(size(999_960)).toBe("1.0 MB");
  expect(size(999_400)).toBe("999 KB");
  expect(size(23_400_000_000)).toBe("23.4 GB");
  expect(size(5e15)).toBe("5,000 TB");
});

test("an audio track says the marks the server names, in its order", () => {
  const track = { id: 1, language: "en", channels: 6, label_marks: [] };
  expect(audioLabel(track)).toBe("English 5.1");
  expect(audioLabel({ ...track, label_marks: ["audio_description"] })).toBe("English 5.1 · Audio description");
  // The server names no mark its title already says.
  expect(audioLabel({ ...track, title: "Descriptive audio" })).toBe("English 5.1 · Descriptive audio");
  expect(audioLabel({ ...track, channels: 2, label_marks: ["commentary"] })).toBe("English Stereo · Commentary");
  expect(audioLabel({ ...track, label_marks: ["hearing_impaired"] })).toBe("English 5.1 · Hearing impaired");
  expect(audioLabel({ ...track, label_marks: ["original"] })).toBe("English 5.1 · Original");
  expect(audioLabel({ ...track, label_marks: ["original"] }, { original: false })).toBe("English 5.1");
  expect(audioLabel({ id: 3, label_marks: ["audio_description", "commentary"] })).toBe(
    "Track 3 · Audio description · Commentary",
  );
});

afterEach(() => vi.unstubAllEnvs());

test("a time follows the device into another zone", () => {
  const at = Date.UTC(2026, 5, 1, 12);
  vi.stubEnv("TZ", "UTC");
  expect(timeOfDay(at)).toMatch(/^12:00/);
  vi.stubEnv("TZ", "America/New_York");
  expect(timeOfDay(at)).toMatch(/^8:00/);
  // The same time in winter, but not in summer.
  vi.stubEnv("TZ", "America/Denver");
  expect(timeOfDay(at)).toMatch(/^6:00/);
  vi.stubEnv("TZ", "America/Phoenix");
  expect(timeOfDay(at)).toMatch(/^5:00/);
});
