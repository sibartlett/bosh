// A dialog, or a panel drawn as one, is no taller than the window on a TV
// (shell/tv.css): the TV's zoom draws vh and dvh half as large again, so
// its height is said in --dvh, which is divided by the zoom.
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test } from "vitest";
import { declarations } from "./sourceChecks";

const src = join(fileURLToPath(import.meta.url), "..");
const heights = readdirSync(src, { recursive: true, encoding: "utf8" })
  .filter((name) => name.endsWith(".css"))
  .flatMap((name) =>
    declarations(readFileSync(join(src, name), "utf8")).map((d) => ({ file: name.replaceAll("\\", "/"), ...d })),
  )
  .filter((d) => /^(min-|max-)?height$/.test(d.property));

test("a dialog's height, and a TV's own, leave the TV's zoom out", () => {
  const dialogs = heights.filter(
    (d) =>
      /dialog|-dlg|\.tv\b|lv-menu-list/.test(d.within.at(-1)!) &&
      // Phones have no zoom.
      !d.within.some((at) => /max-width: 680px/.test(at)),
  );
  // It finds what it's for: the recording rule's, the guide's Groups, Choose artwork's.
  for (const of of ["dialog.lv-dialog", "dialog.lv-picker-dlg", ".adm-dialog.wide"])
    expect(
      dialogs.some((d) => d.within.at(-1) === of && d.value.includes("var(--dvh)")),
      of,
    ).toBe(true);
  for (const d of dialogs) {
    const zoomed = /\d(d|s|l)?vh/.test(d.value) && !d.value.includes("var(--tv-zoom");
    expect(zoomed, `${d.file} ${d.within.join(" ")}: ${d.value}`).toBe(false);
  }
});
