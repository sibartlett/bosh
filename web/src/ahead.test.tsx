import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render } from "@testing-library/react";
import { MemoryRouter } from "react-router";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { FOCUSED_FOR, pageAt, pages, POINTED_FOR, titleAt, useFetchAhead, useIdleAhead } from "./ahead";

function Cards({ count }: { count: number }) {
  useFetchAhead();
  return (
    <div>
      {Array.from({ length: count }, (_, i) => (
        <a key={i} href={`/works/w${i}`}>
          <span>{`Card ${i}`}</span>
        </a>
      ))}
      <a href="/people/p1">Someone</a>
    </div>
  );
}

function pointer(type: "pointerover" | "pointerout", target: Element, pointerType = "mouse", related?: Element) {
  const event = new MouseEvent(type, { bubbles: true, relatedTarget: related ?? null });
  Object.defineProperty(event, "pointerType", { value: pointerType });
  target.dispatchEvent(event);
}

let client: QueryClient;
let prefetch: ReturnType<typeof vi.spyOn>;

function show(count = 3, base = "/") {
  return render(
    <QueryClientProvider client={client}>
      <MemoryRouter basename={base} initialEntries={[base]}>
        <Cards count={count} />
      </MemoryRouter>
    </QueryClientProvider>,
  ).container;
}

const asked = () => prefetch.mock.calls.map((call: unknown[]) => (call[0] as { queryKey: unknown[] }).queryKey);

beforeEach(() => {
  vi.useFakeTimers();
  client = new QueryClient();
  prefetch = vi.spyOn(client, "prefetchQuery").mockResolvedValue(undefined);
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("fetching ahead", () => {
  it("respects Save Data at idle time and cancels the fallback on leaving", () => {
    const load = vi.spyOn(pages, "downloads").mockImplementation(() => new Promise(() => {}));
    vi.stubGlobal("requestIdleCallback", undefined);
    const connection = { saveData: false };
    vi.stubGlobal("navigator", { connection });
    function Ready() {
      useIdleAhead("downloads", true);
      return null;
    }
    const first = render(<Ready />);
    connection.saveData = true;
    vi.advanceTimersByTime(1000);
    expect(load).not.toHaveBeenCalled();
    first.unmount();
    connection.saveData = false;
    render(<Ready />).unmount();
    vi.advanceTimersByTime(1000);
    expect(load).not.toHaveBeenCalled();
    render(<Ready />);
    vi.advanceTimersByTime(1000);
    expect(load).toHaveBeenCalledOnce();
  });

  it("asks for a title's details once a card has been pointed at for a moment", () => {
    const load = vi.spyOn(pages, "work").mockImplementation(() => new Promise(() => {}));
    const cards = show().querySelectorAll("a");
    pointer("pointerover", cards[1]!.querySelector("span")!);
    vi.advanceTimersByTime(POINTED_FOR - 1);
    expect(asked()).toEqual([]);
    expect(load).not.toHaveBeenCalled();
    vi.advanceTimersByTime(1);
    expect(load).toHaveBeenCalledOnce();
    expect(asked()).toEqual([["work", "w1"]]);
  });

  it("only loads links under the router's base, as in the demo", () => {
    const load = vi.spyOn(pages, "work").mockImplementation(() => new Promise(() => {}));
    const link = show(1, "/demo/").querySelector("a")!;
    pointer("pointerover", link);
    vi.advanceTimersByTime(POINTED_FOR);
    expect(load).not.toHaveBeenCalled();
    expect(asked()).toEqual([]);
    link.href = "/demo/works/w1";
    pointer("pointerover", link);
    vi.advanceTimersByTime(POINTED_FOR);
    expect(load).toHaveBeenCalledOnce();
    expect(asked()).toEqual([["work", "w1"]]);
  });

  it("asks for nothing while a pointer passes over cards, nor for one it left", () => {
    const cards = [...show(20).querySelectorAll("a")];
    for (const card of cards.slice(0, 19)) {
      pointer("pointerover", card);
      vi.advanceTimersByTime(20);
    }
    pointer("pointerout", cards[18]!, "mouse", document.body);
    vi.advanceTimersByTime(1000);
    expect(asked()).toEqual([]);
  });

  it("asks only for the card focus rests on, as an arrow held down moves it on", () => {
    const cards = [...show(20).querySelectorAll('a[href^="/works/"]')] as HTMLElement[];
    for (const card of cards) {
      card.focus();
      vi.advanceTimersByTime(40);
    }
    vi.advanceTimersByTime(FOCUSED_FOR);
    expect(asked()).toEqual([["work", "w19"]]);
  });

  it("loads a person's page on focus without asking for title details", () => {
    const load = vi.spyOn(pages, "person").mockImplementation(() => new Promise(() => {}));
    show().querySelector<HTMLAnchorElement>('a[href="/people/p1"]')!.focus();
    vi.advanceTimersByTime(FOCUSED_FOR - 1);
    expect(load).not.toHaveBeenCalled();
    vi.advanceTimersByTime(1);
    expect(load).toHaveBeenCalledOnce();
    expect(asked()).toEqual([]);
  });

  it.each(["offline", "saving data", "touch"])("skips code and details for %s", (why) => {
    if (why === "offline") vi.spyOn(navigator, "onLine", "get").mockReturnValue(false);
    if (why === "saving data") vi.stubGlobal("navigator", { connection: { saveData: true } });
    const load = vi.spyOn(pages, "work").mockImplementation(() => new Promise(() => {}));
    const container = show();
    pointer("pointerover", container.querySelector("a")!, why === "touch" ? "touch" : "mouse");
    vi.advanceTimersByTime(POINTED_FOR);
    expect(load).not.toHaveBeenCalled();
    expect(asked()).toEqual([]);
  });
});

describe("addresses", () => {
  it("name a title's page, or a page loaded on demand", () => {
    expect(titleAt("/works/abc")).toBe("abc");
    expect(titleAt("/works/abc/season-2")).toBeNull();
    expect(titleAt("/people/abc")).toBeNull();
    expect(titleAt("/works/50%")).toBeNull();
    expect(pageAt("/works/abc")).toBe("work");
    expect(pageAt("/works/abc/season-2/episode-4")).toBe("work");
    expect(pageAt("/works/abc/cast")).toBe("cast");
    expect(pageAt("/people/p1/actor")).toBe("person");
    expect(pageAt("/libraries/l/collections")).toBe("library");
    expect(pageAt("/libraries/l/collections/new")).toBe("editor");
    expect(pageAt("/libraries/l/rows")).toBe("rows");
    expect(pageAt("/collections/c/edit")).toBe("editor");
    expect(pageAt("/playlists/new")).toBe("editor");
    expect(pageAt("/playlists/p")).toBe("playlists");
    expect(pageAt("/downloads/other")).toBe("downloads");
    expect(pageAt("/settings/libraries")).toBe("settings");
    expect(pageAt("/activity")).toBe("activity");
    expect(pageAt("/account/profile")).toBe("account");
    expect(pageAt("/live/channels")).toBe("live");
    expect(pageAt("/live/watch/c1")).toBeNull();
    expect(pageAt("/")).toBeNull();
  });
});
