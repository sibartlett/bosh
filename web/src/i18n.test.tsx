// The catalogs (specs/web.md#languages): every key the code uses is in
// English (`tsc` for keys written out, testSetup.ts for those made at run
// time), and these check the rest: plurals come in pairs, no key is left
// that nothing uses, `Trans` makes elements only of what it's given, and
// the language chosen is the one `Intl` and the server hear.
import { render } from "@testing-library/react";
import { Trans } from "react-i18next";
import { describe, expect, it } from "vitest";
import { count } from "./format";
import { CATALOGS, i18n, locale, setLanguage, supportedLanguage, t } from "./i18n";

type Tree = { [key: string]: string | Tree };

/** A namespace's keys, dotted, as they are in its file. */
function keys(tree: Tree, prefix = ""): string[] {
  return Object.entries(tree).flatMap(([key, value]) =>
    typeof value === "string" ? [`${prefix}${key}`] : keys(value, `${prefix}${key}.`),
  );
}

const plural = /_(zero|one|two|few|many|other)$/;

/** The client's code, as text: what might name a key. */
const code = Object.entries(
  import.meta.glob<string>(["./**/*.{ts,tsx}", "!./**/*.test.{ts,tsx}", "!./schema.d.ts", "!./i18next.d.ts"], {
    query: "?raw",
    import: "default",
    eager: true,
  }),
);

/** Each string and template literal in the code (roughly: enough to find keys), quotes within templates too. */
const literals = code.flatMap(([, text]) =>
  [/"([^"\n]*)"/g, /'([^'\n]*)'/g, /`([^`]*)`/g].flatMap((quoted) => [...text.matchAll(quoted)].map((m) => m[1] ?? "")),
);

/** A literal as what it can name, without its namespace: `${id}` matches one key's part or more. */
const patterns = literals
  .filter((literal) => /[a-z]/i.test(literal) && /^[\w.:${}-]+$/.test(literal))
  .map((literal) => {
    const bare = literal.replace(/^\w+:/, "");
    const parts = bare.split(/\$\{[^}]*\}/);
    // A template with no word of its own names nothing in particular.
    if (parts.length > 1 && !parts.some((part) => /[a-z]{2}/i.test(part))) return null;
    return new RegExp(`^${parts.map((part) => part.replace(/[.*+?^$()|[\]\\]/g, "\\$&")).join(".+")}$`);
  })
  .filter((pattern): pattern is RegExp => pattern !== null)
  // And a key made in a template within a template, or of an expression
  // (`size.${units[unit]}`): its start, before what's put in.
  .concat(
    code.flatMap(([, text]) =>
      [...text.matchAll(/([A-Za-z][\w-]*(?:\.[\w-]+)*\.)\$\{/g)].map(
        (m) => new RegExp(`^${(m[1] ?? "").replace(/^\w+:/, "").replace(/\./g, "\\.")}.+`),
      ),
    ),
  );

describe("the English catalog", () => {
  const namespaces = Object.entries(CATALOGS.en) as [string, Tree][];

  it("has each plural's one and other", () => {
    for (const [namespace, tree] of namespaces) {
      const all = new Set(keys(tree));
      for (const key of all) {
        if (!plural.test(key)) continue;
        const base = key.replace(plural, "");
        expect(all, `${namespace}:${base}`).toContain(`${base}_one`);
        expect(all, `${namespace}:${base}`).toContain(`${base}_other`);
      }
    }
  });

  it("has no key that nothing uses", () => {
    const unused = namespaces.flatMap(([namespace, tree]) =>
      [...new Set(keys(tree).map((key) => key.replace(plural, "")))]
        .filter((key) => !patterns.some((pattern) => pattern.test(key)))
        .map((key) => `${namespace}:${key}`),
    );
    expect(unused).toEqual([]);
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
        <Trans ns="settings" i18nKey="attention.matchedAlike" count={2} values={{ shown: count(2) }} components={{ name: <strong>Heat</strong> }} />
      </p>,
    );
    expect(container.textContent).toBe("Matched to Heat, with the 2 other files named alike. Bosh is fetching its details; it keeps playing meanwhile.");
  });
});

describe("the language", () => {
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
});
