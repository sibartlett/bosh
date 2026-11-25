// What the client's tests share: a server answering from a list of
// routes, and the client started at an address.
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render } from "@testing-library/react";
import { Fragment, StrictMode } from "react";
import { vi } from "vitest";
import { MemoryRouter, useLocation } from "react-router";
import { App } from "./App";

export type Handler = (body: unknown, url: URL) => { status: number; body?: unknown; raw?: string; headers?: Record<string, string> };

/** A server answering `routes` ("METHOD /path"), and what it was sent. */
export function serve(routes: Record<string, Handler>) {
  const sent: { route: string; body: unknown; headers: Headers }[] = [];
  vi.stubGlobal("fetch", async (request: Request) => {
    const route = `${request.method} ${new URL(request.url).pathname}`;
    const text = await request.text();
    const body = text ? JSON.parse(text) : undefined;
    sent.push({ route, body, headers: request.headers });
    const answer = routes[route]?.(body, new URL(request.url)) ?? { status: 404, body: { code: "not_found", message: "There's nothing here." } };
    return new Response(answer.raw ?? (answer.body === undefined ? null : JSON.stringify(answer.body)), {
      status: answer.status,
      headers: { "Content-Type": "application/json", ...answer.headers },
    });
  });
  return sent;
}

/** Where the client is, as its address bar would show it. */
export const at: { current: string; state: unknown } = { current: "", state: null };

function Where() {
  const location = useLocation();
  at.current = location.pathname + location.search;
  at.state = location.state;
  return null;
}

/**
 * The client at `path`, with `state` as a link would leave it; `strict`
 * runs it in StrictMode, as `bun run dev` does, effects twice on mount.
 */
export function start(path = "/", { strict = false, state }: { strict?: boolean; state?: unknown } = {}) {
  const Wrap = strict ? StrictMode : Fragment;
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <Wrap>
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={[{ pathname: new URL(path, "http://x").pathname, search: new URL(path, "http://x").search, state }]}>
          <App />
          <Where />
        </MemoryRouter>
      </QueryClientProvider>
    </Wrap>,
  );
  return { client };
}

export const me = { account: { id: "a", name: "Sam" }, profile: { id: "p", name: "Sam", role: "owner" } };

