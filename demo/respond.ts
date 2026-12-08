/**
 * A JSON answer. Not `Response.json`, which Safari only has from 17 while
 * the client supports 16.4.
 */
export function json(body: unknown, init: ResponseInit = {}) {
  const headers = new Headers(init.headers);
  headers.set("Content-Type", "application/json");
  return new Response(JSON.stringify(body), { ...init, headers });
}
