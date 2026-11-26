// The little of Node the client's tests read its own files with
// (i18n.test.tsx): the client runs in a browser, so it has no Node types.
declare module "node:fs" {
  export function readFileSync(path: string, encoding: "utf8"): string;
  export function readdirSync(path: string, options: { recursive: true; encoding: "utf8" }): string[];
}
declare module "node:url" {
  export function fileURLToPath(url: string): string;
}
