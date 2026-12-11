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
export const notFound = (message: string) => json({ code: "not_found", message }, { status: 404 });
export const noContent = () => new Response(null, { status: 204 });
