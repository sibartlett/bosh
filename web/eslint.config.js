// The web client's lint (`bun run lint`, part of `bun run check`): words
// written into the code instead of the catalogs (specs/web.md#languages).
// Types are tsc's, and formatting Prettier's (`bun run format`).
import tsParser from "@typescript-eslint/parser";
import noLiteralWords from "./eslint/no-literal-words.js";

export default [
  { ignores: ["dist/", "src/schema.d.ts"] },
  {
    files: ["src/**/*.{ts,tsx}"],
    // Tests say what they expect to read, in English.
    ignores: [
      "src/**/*.test.{ts,tsx}",
      "src/testing.tsx",
      "src/*/testing.ts",
      "src/testSetup.ts",
      "src/declarations.ts",
    ],
    languageOptions: { parser: tsParser, parserOptions: { ecmaFeatures: { jsx: true } } },
    linterOptions: { reportUnusedDisableDirectives: "error" },
    plugins: { bosh: { rules: { "no-literal-words": noLiteralWords } } },
    // The product's name is the same in every language.
    rules: {
      "bosh/no-literal-words": ["error", { allow: ["Bosh"] }],
      // The client runs in a browser: Node's modules are the tests' alone (src/node.d.ts).
      "no-restricted-imports": [
        "error",
        {
          paths: ["fs", "path", "url", "os", "child_process", "crypto", "stream", "buffer", "process"].map((name) => ({
            name,
            message: "The client runs in a browser; only tests read files.",
          })),
          patterns: [{ group: ["node:*", "fs/*"], message: "The client runs in a browser; only tests read files." }],
        },
      ],
    },
  },
];
