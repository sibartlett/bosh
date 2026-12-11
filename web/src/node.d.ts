// The little of Node the client's tests read its own files with
// (i18n.test.tsx, fields.test.ts), and its build compresses them with (vite.config.ts):
// the client runs in a browser, so it has no Node types.
declare module "node:fs" {
  export function readFileSync(path: string, encoding: "utf8"): string;
  export function readFileSync(path: string): Uint8Array;
  export function readdirSync(path: string, options: { recursive: true; encoding: "utf8" }): string[];
  export function writeFileSync(path: string, data: Uint8Array): void;
  export function statSync(path: string): { isFile(): boolean };
}
declare module "node:url" {
  export function fileURLToPath(url: string): string;
}
declare module "node:path" {
  export function join(...parts: string[]): string;
  export function resolve(...parts: string[]): string;
  export const posix: { join(...parts: string[]): string; dirname(path: string): string };
}
declare module "node:zlib" {
  export const constants: {
    BROTLI_PARAM_QUALITY: number;
    BROTLI_PARAM_SIZE_HINT: number;
    BROTLI_MAX_QUALITY: number;
    BROTLI_PARAM_MODE: number;
    BROTLI_MODE_TEXT: number;
  };
  export function brotliCompressSync(data: Uint8Array, options?: { params?: Record<number, number> }): Uint8Array;
  export function gzipSync(data: Uint8Array, options?: { level?: number }): Uint8Array;
}
declare module "node:crypto" {
  interface Hash {
    update(data: string | Uint8Array): Hash;
    digest(encoding: "hex"): string;
  }
  export function createHash(algorithm: "sha256"): Hash;
}
