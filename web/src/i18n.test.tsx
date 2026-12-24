// The catalogs (specs/web.md#languages): every key the code uses is in
// English (`tsc` for keys written out, testSetup.ts for those made at run
// time), and these check the rest: plurals come in pairs, no key is left
// that nothing uses, the code shown first uses only words built in, each
// page loaded on demand fetches the words it shows, `Trans` makes elements
// only of what it's given, and the language chosen is the one `Intl` and
// the server hear.
//
// The code and the catalogs are read from disk, as they are now: a
// bundler's import (`import.meta.glob`) can be answered from Vite's cache,
// with files as they were before a rebase.
import { readdirSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { act, cleanup, render, screen } from "@testing-library/react";
import { Trans, useTranslation } from "react-i18next";
import { afterEach, describe, expect, it, vi } from "vitest";
import { count } from "./format";
import {
  i18n,
  LATER,
  locale,
  setLanguage,
  shipForTests,
  shippedLanguages,
  shownLanguage,
  supportedLanguage,
  t,
  useLanguage,
} from "./i18n";
import { me, serve, start } from "./testing";
import { LoadBoundary } from "./ui";

type Tree = { [key: string]: string | Tree };

/** Two parts of an area's words as one. */
function merged(a: Tree, b: Tree): Tree {
  const both: Tree = { ...a };
  for (const [key, value] of Object.entries(b)) {
    const was = both[key];
    both[key] = typeof was === "object" && typeof value === "object" ? merged(was, value) : value;
  }
  return both;
}

/** `src`, as a path: this file's folder. */
const here = fileURLToPath(import.meta.url).replace(/[^/\\]*$/, "");
/** Each file under `src`, as a path from it: "settings/SettingsPage.tsx". */
const files = readdirSync(here, { recursive: true, encoding: "utf8" }).map((path) => path.replaceAll("\\", "/"));
const read = (path: string) => readFileSync(here + path, "utf8");

/** A namespace's keys, dotted, as they are in its file. */
function keys(tree: Tree, prefix = ""): string[] {
  return Object.entries(tree).flatMap(([key, value]) =>
    typeof value === "string" ? [`${prefix}${key}`] : keys(value, `${prefix}${key}.`),
  );
}

/** Some words' entries, each its key from `prefix` on and its text. */
function leaves(tree: Tree, prefix: string): [string, string][] {
  return Object.entries(tree).flatMap(([key, value]) =>
    typeof value === "string" ? [[`${prefix}${key}`, value] as [string, string]] : leaves(value, `${prefix}${key}.`),
  );
}

// A plural, or an ordinal ("1st", "2nd": `_ordinal_one`, …), by its base key.
const plural = /(_ordinal)?_(zero|one|two|few|many|other)$/;
const later = new Set<string>(LATER);

/** English's words: each area's built-in part (an early one, for a later area) and its later part. */
const english = new Map<string, { built: string[]; later: string[]; tree: Tree }>();
for (const path of files.filter((path) => /^locales\/en\/(early\/)?\w+\.json$/.test(path))) {
  const area = path.replace(/^.*\/(\w+)\.json$/, "$1");
  const tree = JSON.parse(read(path)) as Tree;
  const was = english.get(area) ?? { built: [], later: [], tree: {} };
  const isLater = later.has(area) && !path.includes("/early/");
  english.set(area, {
    built: isLater ? was.built : keys(tree),
    later: isLater ? keys(tree) : was.later,
    tree: merged(was.tree, tree),
  });
}

/** The client's code, as text: what might name a key. */
const code = files
  .filter(
    (path) =>
      /\.tsx?$/.test(path) &&
      !/\.test\.tsx?$/.test(path) &&
      !["schema.d.ts", "i18next.d.ts", "node.d.ts"].includes(path),
  )
  .map((path) => [path, read(path)] as const);
const source = new Map(code);

/** A key, or a pattern of keys, and the area it names, if it says (`settings:title`). */
type Pattern = { area: string | undefined; pattern: string | RegExp };

/** Whether any of `patterns` names a key. Most are a key written out, looked up at once: trying each on every key takes most of a minute. */
function named(patterns: Pattern[]): (key: string) => boolean {
  const whole = new Set(patterns.map(({ pattern }) => pattern).filter((pattern) => typeof pattern === "string"));
  const made = new Map(
    patterns.flatMap(({ pattern }) => (typeof pattern === "string" ? [] : [[pattern.source, pattern] as const])),
  );
  return (key) => whole.has(key) || [...made.values()].some((pattern) => pattern.test(key));
}

/** What each string and template literal in some code can name (roughly: enough to find keys), quotes within templates too. */
function patterns(text: string): Pattern[] {
  const literals = [/"([^"\n]*)"/g, /'([^'\n]*)'/g, /`([^`]*)`/g].flatMap((quoted) =>
    [...text.matchAll(quoted)].map((m) => m[1] ?? ""),
  );
  return literals
    .filter((literal) => /[a-z]/i.test(literal) && /^[\w.:${}-]+$/.test(literal))
    .map((literal): Pattern | null => {
      const area = /^(\w+):/.exec(literal)?.[1];
      const bare = literal.replace(/^\w+:/, "");
      const parts = bare.split(/\$\{[^}]*\}/);
      // A template with no word of its own names nothing in particular.
      if (parts.length > 1 && !parts.some((part) => /[a-z]{2}/i.test(part))) return null;
      if (parts.length === 1) return { area, pattern: bare };
      return {
        area,
        pattern: new RegExp(`^${parts.map((part) => part.replace(/[.*+?^$()|[\]\\]/g, "\\$&")).join(".+")}$`),
      };
    })
    .filter((pattern): pattern is Pattern => pattern !== null)
    .concat(
      // And a key made in a template within a template, or of an expression
      // (`size.${units[unit]}`): its start, before what's put in.
      [...text.matchAll(/(?:(\w+):)?([A-Za-z][\w-]*(?:\.[\w-]+)*\.)\$\{/g)].map((m) => ({
        area: m[1],
        pattern: new RegExp(`^${(m[2] ?? "").replace(/\./g, "\\.")}.+`),
      })),
    );
}

/** The areas some code reads words of: its `useTranslation`'s, `Trans`'s and `t`'s, and those its keys name. */
function areasOf(text: string): Set<string> {
  const named = [
    ...[...text.matchAll(/useTranslation\(\s*\[([^\]]*)\]/g)].flatMap((m) =>
      [...(m[1] ?? "").matchAll(/"(\w+)"/g)].map((n) => n[1]),
    ),
    ...[...text.matchAll(/useTranslation\(\s*"(\w+)"/g)].map((m) => m[1]),
    ...[...text.matchAll(/\bns(?:=|:\s*)"(\w+)"/g)].map((m) => m[1]),
  ];
  const keyed = [...text.matchAll(/["'`](\w+):[\w.$]/g)].map((m) => m[1]);
  return new Set([...named, ...keyed].filter((area): area is string => !!area && english.has(area)));
}

/** The modules a module imports as it loads (not those it loads on demand, nor types). */
function imports(path: string): string[] {
  const text = source.get(path) ?? "";
  return [...text.matchAll(/^\s*(?:import|export)\s(?!type\s)[^;]*?\sfrom\s+"(\.[^"]+)"|^\s*import\s+"(\.[^"]+)"/gm)]
    .map((m) => resolve(path, m[1] ?? m[2] ?? ""))
    .filter((found): found is string => found !== undefined);
}

/** The module a relative import names, from `from`. */
function resolve(from: string, name: string): string | undefined {
  const parts = [...from.split("/").slice(0, -1), ...name.split("/")].reduce<string[]>(
    (path, part) => (part === ".." ? path.slice(0, -1) : part === "." ? path : [...path, part]),
    [],
  );
  const base = parts.join("/");
  return [base, `${base}.ts`, `${base}.tsx`, `${base}/index.ts`, `${base}/index.tsx`].find((path) => source.has(path));
}

/** A module and all it imports as it loads. */
function graph(start: string, without = new Set<string>()): Set<string> {
  const seen = new Set<string>();
  const visit = (path: string) => {
    if (seen.has(path) || without.has(path)) return;
    seen.add(path);
    imports(path).forEach(visit);
  };
  visit(start);
  return seen;
}

/** The code loaded first: everything `main.tsx` imports as it loads. */
const first = graph("main.tsx");

describe("the English catalog", () => {
  it("has each plural's one and other", () => {
    for (const [area, { tree }] of english) {
      const all = new Set(keys(tree));
      for (const key of all) {
        if (!plural.test(key)) continue;
        const base = key.replace(plural, "") + (key.includes("_ordinal_") ? "_ordinal" : "");
        expect(all, `${area}:${base}`).toContain(`${base}_one`);
        expect(all, `${area}:${base}`).toContain(`${base}_other`);
      }
    }
  });

  it("has no key that nothing uses", () => {
    const used = named(code.flatMap(([, text]) => patterns(text)));
    const unused = [...english].flatMap(([area, { tree }]) =>
      [...new Set(keys(tree).map((key) => key.replace(plural, "")))]
        .filter((key) => !used(key))
        .map((key) => `${area}:${key}`),
    );
    expect(unused).toEqual([]);
  });

  it("has no command or setting in an entry: those are the code's, the same in every language", () => {
    const commands = [...english].flatMap(([area, { tree }]) =>
      // An option (`--listen`), a device (`/dev/dri`), a setting (`network_mode: host`), or a file or folder in code.
      leaves(tree, `${area}:`)
        .filter(([, text]) => /(^|[\s(])--?[a-z]|\/dev\/|\b[a-z]+_[a-z]+:\s|<code>[^<]*[/:.][^<]*<\/code>/.test(text))
        .map(([key]) => key),
    );
    expect(commands).toEqual([]);
  });

  it("writes whose something is through `possessive`, never a name and an 's of its own", () => {
    const own = [...english].flatMap(([area, { tree }]) =>
      leaves(tree, `${area}:`)
        .filter(([, text]) => /\}\}(<\/\w+>)?['’]/.test(text))
        .map(([key]) => key),
    );
    expect(own).toEqual([]);
  });

  it("has a later area's words in a file of its own, and only a later area's early", () => {
    for (const area of LATER) expect(files, area).toContain(`locales/en/${area}.json`);
    const early = files
      .filter((path) => path.startsWith("locales/en/early/"))
      .map((path) => path.replace(/^.*\/(\w+)\.json$/, "$1"));
    expect(early.filter((area) => !later.has(area))).toEqual([]);
  });
});

describe("the words loaded later", () => {
  it("aren't asked for by the code loaded first: those it shows are in the area's early file", () => {
    const asked = [...first].flatMap((path) => {
      const text = source.get(path) ?? "";
      const areas = areasOf(text);
      const found = patterns(text);
      return LATER.flatMap((area) => {
        const asks = named(found.filter((one) => (one.area ? one.area === area : areas.has(area))));
        return (english.get(area)?.later ?? [])
          .map((key) => key.replace(plural, ""))
          .filter(asks)
          .map((key) => `${path}: ${area}:${key}`);
      });
    });
    expect([...new Set(asked)]).toEqual([]);
  });

  it("come with each page loaded on demand that shows them (withWords)", () => {
    const pages = code.flatMap(
      ([path, text]) =>
        text
          .split("\n")
          // Not a comment's, nor a type's (`type Invitation = import("../schema")…`).
          .filter((line) => !/^\s*(\/\/|\*|\/\*|(export )?type )/.test(line))
          .join("\n")
          .match(/(?:withWords\(\s*)?(?<!typeof )import\(\s*"\.[^"]+"\)[^;]*/g)
          ?.map((call) => {
            const page = resolve(path, /import\(\s*"([^"]+)"/.exec(call)?.[1] ?? "");
            const listed = call.startsWith("withWords")
              ? [...(/\[([^\]]*)\]\s*,?\s*\)/.exec(call)?.[1]?.matchAll(/"(\w+)"/g) ?? [])].map((m) => m[1])
              : [];
            return { path, page, listed: new Set(listed) };
          }) ?? [],
    );
    expect(pages.length).toBeGreaterThan(0);
    const wrong = pages.flatMap(({ path, page, listed }) => {
      if (!page) return [`${path}: a page that isn't the client's`];
      const shows = [
        ...new Set([...graph(page, first)].flatMap((module) => [...areasOf(source.get(module) ?? "")])),
      ].filter((area) => later.has(area));
      const said = [...listed].sort().join(", ");
      const right = shows.sort().join(", ");
      return said === right ? [] : [`${path}: ${page} asks for [${said}], shows [${right}]`];
    });
    expect(wrong).toEqual([]);
  });
});

describe("Trans", () => {
  it("makes elements only of the components it's given, and shows values as text", () => {
    const { container } = render(
      <p>
        <Trans
          ns="setup"
          i18nKey="rail.stepOf"
          values={{ at: '<name/><img src=x onerror="alert(1)">', all: "5" }}
          components={{ name: <code>Server</code> }}
        />
      </p>,
    );
    expect(container.querySelectorAll("code")).toHaveLength(1);
    expect(container.querySelector("img")).toBeNull();
    expect(container.textContent).toBe('Step <name/><img src=x onerror="alert(1)"> of 5: Server');
  });

  it("shows a component's own text as text", () => {
    const { container } = render(
      <p>
        <Trans ns="settings" i18nKey="connections.yoursEnding" components={{ ending: <span>{"<b>1234</b>"}</span> }} />
      </p>,
    );
    expect(container.querySelector("b")).toBeNull();
    expect(container.textContent).toBe("Yours, ending in <b>1234</b>");
  });

  it("takes a count for a plural", () => {
    const { container } = render(
      <p>
        <Trans
          ns="settings"
          i18nKey="attention.matchedAlike"
          count={2}
          values={{ shown: count(2) }}
          components={{ name: <strong>Heat</strong> }}
        />
      </p>,
    );
    expect(container.textContent).toBe(
      "Matched to Heat, with the 2 other files named alike. Bosh is fetching its details; it keeps playing meanwhile.",
    );
  });
});

describe("the language", () => {
  afterEach(async () => {
    cleanup();
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
    await act(() => setLanguage("en"));
  });

  // The client has only English, so another language here is i18next's
  // "cimode", which shows each key instead of its words.
  const other = () =>
    act(async () => {
      await i18n.changeLanguage("cimode");
      document.documentElement.lang = "x-keys";
    });

  it("redraws what's shown when it changes", async () => {
    function Broken(): never {
      throw new Error("a fault");
    }
    vi.spyOn(console, "error").mockImplementation(() => {});
    render(
      <LoadBoundary what="The player">
        <Broken />
      </LoadBoundary>,
    );
    expect(screen.getByRole("button").textContent).toBe("Reload");
    await other();
    expect(screen.getByRole("button").textContent).toBe("load.reload");
  });

  it("is shown before what waits for it draws", async () => {
    await other();
    const drawnIn: string[] = [];
    function Page() {
      useTranslation();
      drawnIn.push(i18n.language);
      return <p>{t("ui:load.reload")}</p>;
    }
    function Gate() {
      return useLanguage("en") ? <Page /> : null;
    }
    render(<Gate />);
    expect(await screen.findByText("Reload")).toBeTruthy();
    expect(new Set(drawnIn)).toEqual(new Set(["en"]));
  });

  it("is English again on signing out", async () => {
    await other();
    serve({ "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }) });
    start("/sign-in");
    expect(await screen.findByLabelText("Sign-in name")).toBeTruthy();
    expect(document.documentElement.lang).toBe("en-US");
  });

  it("is the profile's before the pages behind sign-in draw", async () => {
    await other();
    serve({
      "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
      "GET /api/v1/me": () => ({ status: 200, body: me }),
      "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
      "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
    });
    start();
    expect(await screen.findByRole("link", { name: "Settings" })).toBeTruthy();
    expect(i18n.language).toBe("en");
  });

  it("changes a page already drawn in place, rather than starting it over", async () => {
    serve({
      "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
      "GET /api/v1/me": () => ({ status: 200, body: me }),
      "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
      "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
    });
    start();
    const link = await screen.findByRole("link", { name: "Settings" });
    // Something else changes it: the page stays as the profile's comes back.
    await other();
    expect(link.isConnected).toBe(true);
    expect(await screen.findByRole("link", { name: "Settings" })).toBe(link);
  });

  it("is English, as en-US for Intl and the server", () => {
    setLanguage("en");
    expect(i18n.language).toBe("en");
    expect(locale()).toBe("en-US");
    expect(document.documentElement.lang).toBe("en-US");
    expect(t("common:list.and", { items: "a, b", last: "c" })).toBe("a, b and c");
    // A number in an entry is written in it too.
    expect(t("common:scanLeft.minutes", { count: 1234 })).toBe("About 1,234 minutes left");
  });

  it("is one the client has, from a tag", () => {
    expect(supportedLanguage("en-GB")).toBe("en");
    expect(supportedLanguage("EN_us")).toBe("en");
    expect(supportedLanguage("fr")).toBeUndefined();
    expect(supportedLanguage(undefined)).toBeUndefined();
  });

  it("is the profile's own, else its choice, else the browser's, else English, of those shipped", () => {
    // A second catalog, for the test alone.
    const unship = shipForTests("de");
    try {
      expect(shippedLanguages()).toEqual(["en", "de"]);
      expect(shownLanguage("de-AT", "en", ["en"])).toBe("de");
      expect(shownLanguage("nl", "de", ["en"])).toBe("de");
      expect(shownLanguage("nl", null, ["fr-FR", "de-CH", "en"])).toBe("de");
      expect(shownLanguage("nl", "sv", ["fr"])).toBe("en");
      expect(shownLanguage(null, null, [])).toBe("en");
    } finally {
      unship();
    }
    // Only English ships: always English.
    expect(shippedLanguages()).toEqual(["en"]);
    expect(shownLanguage("nl", "de", ["de"])).toBe("en");
  });
});

describe("whose something is", () => {
  const limits = (name: string) => t("limits:tabs.label", { name });
  const downloads = (name: string) => t("downloads:whose", { name });

  it("adds only an apostrophe to a name ending in s (DESIGN.md#the-limits-editor)", () => {
    expect(limits("Kids")).toBe("Kids' limits");
    expect(limits("Priya")).toBe("Priya's limits");
    // The apostrophe the entry's others are.
    expect(downloads("Kids")).toBe("Kids’");
    expect(downloads("Robin")).toBe("Robin’s");
  });

  it("ends a name in markup of its own the same way", () => {
    const warned = (name: string) => t("settings:address.away.step.certificateMore", { name });
    expect(warned("films.example.com")).toBe("The phone warned about <mono>films.example.com</mono>’s certificate");
    expect(warned("films.example.rs")).toBe("The phone warned about <mono>films.example.rs</mono>’ certificate");
  });

  it("ends every name as the server ends it, other letters and scripts included", () => {
    // The server's test's list too (crates/i18n/src/lib.rs), so the two keep one rule.
    const list = readFileSync(`${here}../../crates/i18n/tests/possessives.json`, "utf8");
    const names = Object.entries(JSON.parse(list) as Record<string, string>);
    expect(names.length).toBeGreaterThan(0);
    for (const [name, whose] of names) expect(limits(name)).toBe(`${whose} limits`);
  });
});
