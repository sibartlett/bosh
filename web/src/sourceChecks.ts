// What the tests that read the client's own source use: a stylesheet's
// declarations (tokens.test.ts, fields.test.ts) and a component's tags and
// their classes (titles.test.ts, fields.test.ts). No more of CSS or TSX
// than they hold.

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

/** The end of the string starting at `at` (a quote): where its closing quote is. */
function skipString(text: string, at: number) {
  const quote = text[at];
  for (let i = at + 1; i < text.length; i++) {
    if (text[i] === "\\") i++;
    else if (text[i] === quote) return i;
  }
  return text.length;
}

/** Each opening tag `<name …>` in `text`, whole: braces and strings may hold `>`. */
export function tags(text: string, name: string) {
  const found: string[] = [];
  for (const start of text.matchAll(new RegExp(`<${name}\\b`, "g"))) {
    let depth = 0;
    let end = -1;
    for (let at = start.index; at < text.length && end < 0; at++) {
      const c = text[at];
      if (c === '"' || c === "'" || c === "`") at = skipString(text, at);
      // A comment in the tag may hold a quote or a `>` of its own.
      else if (c === "/" && text[at + 1] === "/" && /\s/.test(text[at - 1] ?? " ")) at = text.indexOf("\n", at) >>> 0;
      else if (c === "/" && text[at + 1] === "*") at = text.indexOf("*/", at) >>> 0;
      else if (c === "{") depth++;
      else if (c === "}") depth--;
      else if (c === ">" && depth === 0) end = at;
    }
    if (end < 0) throw new Error(`an unclosed <${name} …`);
    found.push(text.slice(start.index, end + 1));
  }
  return found;
}

/**
 * The classes a tag always has: its className string, or the first string
 * in its expression unless a condition comes before it (none, then).
 */
export function classes(tag: string) {
  const m = /className=(?:"([^"]*)"|\{([^"'`]*)["'`]([^"'`]*)["'`])/.exec(tag);
  if (!m || /\?|&&|\|\|/.test(m[2] ?? "")) return null;
  return (m[1] ?? m[3] ?? "").split(/\s+/);
}
