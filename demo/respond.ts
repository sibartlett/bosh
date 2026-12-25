/**
 * A JSON answer. Not `Response.json`, which Safari only has from 17 while
 * the client supports 16.4.
 */
export function json(body: unknown, init: ResponseInit = {}) {
  const headers = new Headers(init.headers);
  headers.set("Content-Type", "application/json");
  return new Response(JSON.stringify(body), { ...init, headers });
}

export const badRequest = (message: string) => json({ code: "bad_request", message }, { status: 400 });
/** A field that can't be used as it is, named as the server names it. */
export const invalid = (field: string, message: string, more: object = {}) =>
  json({ code: "invalid", message, details: { fields: { [field]: message }, ...more } }, { status: 422 });
export const notFound = (message: string) => json({ code: "not_found", message }, { status: 404 });
export const noContent = () => new Response(null, { status: 204 });

export const isObject = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value);
