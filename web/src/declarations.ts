// A stylesheet's declarations, for the tests that check the stylesheets
// (tokens.test.ts, fields.test.ts): no more of CSS than they hold.

export type Declaration = { within: string[]; property: string; value: string };

/** Each declaration, with the selectors and at-rules it sits in, outermost first. */
export function declarations(css: string): Declaration[] {
  const text = css.replace(/\/\*[\s\S]*?\*\//g, "");
  const found: Declaration[] = [];
  const within: string[] = [];
  let run = "";
  for (const char of text) {
    if (char === "{") {
      // Long selectors wrap, one part a line: read them as one line.
      within.push(run.trim().replace(/\s+/g, " ").replace(/\( /g, "(").replace(/ \)/g, ")"));
      run = "";
    } else if (char === ";" || char === "}") {
      const colon = run.indexOf(":");
      if (within.length && colon > 0 && !within.at(-1)!.startsWith("@")) {
        found.push({ within: [...within], property: run.slice(0, colon).trim(), value: run.slice(colon + 1).trim() });
      }
      run = "";
      if (char === "}") within.pop();
    } else {
      run += char;
    }
  }
  return found;
}
