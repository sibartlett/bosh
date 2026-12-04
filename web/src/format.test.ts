import { expect, test } from "vitest";
import { size as sized } from "./format";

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
