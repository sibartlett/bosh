import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { FOCUSED_FOR, pageAt, POINTED_FOR, titleAt, useFetchAhead } from "./ahead";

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

function show(count = 3) {
  return render(
    <QueryClientProvider client={client}>
      <Cards count={count} />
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
});

describe("fetching ahead", () => {
  it("asks for a title's details once a card has been pointed at for a moment", () => {
    const cards = show().querySelectorAll("a");
    pointer("pointerover", cards[1]!.querySelector("span")!);
    vi.advanceTimersByTime(POINTED_FOR - 1);
    expect(asked()).toEqual([]);
    vi.advanceTimersByTime(1);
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

  it("doesn't on a touch, which opens it at once, nor for other links", () => {
    const container = show();
    pointer("pointerover", container.querySelector("a")!, "touch");
    pointer("pointerover", container.querySelector('a[href="/people/p1"]')!);
    vi.advanceTimersByTime(1000);
    expect(asked()).toEqual([]);
  });
});

describe("addresses", () => {
  it("name a title's page, or a page loaded on demand", () => {
    expect(titleAt("/works/abc")).toBe("abc");
    expect(titleAt("/works/abc/season-2")).toBeNull();
    expect(titleAt("/people/abc")).toBeNull();
    expect(titleAt("/works/50%")).toBeNull();
    expect(pageAt("/settings/libraries")).toBe("settings");
    expect(pageAt("/activity")).toBe("activity");
    expect(pageAt("/account/profile")).toBe("account");
    expect(pageAt("/live/channels")).toBe("live");
    expect(pageAt("/live/watch/c1")).toBeNull();
    expect(pageAt("/")).toBeNull();
  });
});
