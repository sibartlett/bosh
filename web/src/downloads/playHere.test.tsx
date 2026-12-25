// Play and a download kept here (specs/web.md#offline-downloads): which
// way Play plays, what it says, what its ▾ offers, and what plays after an
// episode played from the download.
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MemoryRouter, Route, Routes, useLocation } from "react-router";
import { OfflinePage } from "../offline/OfflinePage";
import { PlayButton } from "../play";
import { noteLost } from "../shell/serverReach";
import { serve, textTracks } from "../testing";
import { forgetCollecting, seeHere } from "./collector";
import { episodeAfter, nextToPlay } from "./DownloadedRoute";
import type { Kept, Played } from "./kept";
import { OfflinePlayer } from "./OfflinePlayer";
import { playsFrom, type NextPlay } from "./playHere";
import { forgetStored, keptDownload, storeKept, storePlayed, stored } from "./testing";

// What the player finds kept here: IndexedDB and the private storage, stood in for (testing.ts); what it plays isn't noted.
vi.mock("./kept", async (actual) => ({
  ...(await import("./testing")).keptInMemory(await actual<typeof import("./kept")>()),
  notePlayed: async () => undefined,
}));

const kept = (work: string, more: Partial<Kept> = {}): Kept =>
  keptDownload({
    id: `d-${work}`,
    work,
    copy: `c-${work}`,
    audio: "en",
    keepUntil: Number.MAX_SAFE_INTEGER,
    ...more,
  });

const slowHorses = (season: number, number: number) => ({ id: "show", title: "Slow Horses", season, number });

let onLine = true;
beforeEach(() => {
  onLine = true;
  vi.spyOn(navigator, "onLine", "get").mockImplementation(() => onLine);
});
afterEach(() => {
  cleanup();
  forgetStored();
  forgetCollecting();
  noteLost(false);
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("which way Play plays", () => {
  const here = { kept: true, casting: false, reachable: true, away: false };
  it("streams at home, with Bosh answering, though a download is kept", () => {
    expect(playsFrom(here)).toBe("stream");
  });
  it("plays the download offline, or with the server out of reach", () => {
    expect(playsFrom({ ...here, reachable: false })).toBe("downloaded");
  });
  it("plays the download away from home, with Bosh answering", () => {
    expect(playsFrom({ ...here, away: true })).toBe("downloaded");
  });
  it("streams with no download kept here", () => {
    expect(playsFrom({ ...here, kept: false, reachable: false, away: true })).toBe("stream");
  });
  it("streams when it casts, always", () => {
    expect(playsFrom({ ...here, casting: true, reachable: false, away: true })).toBe("stream");
  });
});

/** Where the player went, and what it was asked. */
function Opened() {
  const location = useLocation();
  return (
    <p data-testid="opened">
      {location.pathname} {JSON.stringify(location.state)}
    </p>
  );
}

function draw(props: Partial<Parameters<typeof PlayButton>[0]> = {}, home?: boolean) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  // Who's signed in, as `/me` says: at home or away.
  if (home !== undefined) client.setQueryData(["me"], { server: { home } });
  render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={["/works/w1"]}>
        <Routes>
          <Route path="/works/:id" element={<PlayButton work="w1" title="Heat" available {...props} />} />
          <Route path="/play/*" element={<Opened />} />
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

const play = () => screen.getAllByRole("button")[0]!;
const opened = () => screen.getByTestId("opened").textContent;

describe("Play on a work's page", () => {
  beforeEach(() => serve({}));

  it("with no download kept, says Play and offers no download", async () => {
    draw();
    expect(play().textContent).toBe("Play");
    await userEvent.click(screen.getByRole("button", { name: "More ways to play" }));
    expect(screen.queryByRole("button", { name: /downloaded copy/ })).toBeNull();
    expect(screen.queryByRole("button", { name: /^Stream/ })).toBeNull();
  });

  it("at home, streams, and its ▾ offers the downloaded copy, at its size", async () => {
    seeHere([kept("w1")]);
    draw({ resume: { position_ms: 30_000, duration_ms: 60_000 } });
    expect(play().textContent).toBe("Resume");
    await userEvent.click(screen.getByRole("button", { name: "More ways to play" }));
    const other = screen.getByRole("button", { name: /Resume the downloaded copy/ });
    expect(other.textContent).toContain("Downloaded · 720p");
    await userEvent.click(other);
    // From where the page says it got to.
    expect(opened()).toBe('/play/w1/downloaded {"fromStart":false,"fromMs":30000,"back":true}');
  });

  it("offline, says the place Play passed by to the download of a show's next episode", async () => {
    onLine = false;
    seeHere([kept("w1", { show: slowHorses(1, 2) })]);
    draw({ code: "S1 E2", inTurn: true });
    expect(play().textContent).toBe("Play S1 E2 · downloaded");
    await userEvent.click(play());
    expect(opened()).toBe('/play/w1/downloaded {"fromStart":false,"turn":{"finished":false},"back":true}');
    // Bosh answering, away from home, the page's word goes: it begins.
    cleanup();
    onLine = true;
    draw({ code: "S1 E2", inTurn: true }, false);
    await waitFor(() => expect(play().textContent).toBe("Play S1 E2 · downloaded"));
    await userEvent.click(play());
    expect(opened()).toContain('"turn":{"finished":false,"told":{"watched":false,"begins":true}}');
    // One it resumes is come to in turn too, so a finish here since is known.
    cleanup();
    draw({ code: "S1 E2", inTurn: true, resume: { position_ms: 30_000, duration_ms: 60_000 } }, false);
    await waitFor(() => expect(play().textContent).toBe("Resume S1 E2 · downloaded"));
    await userEvent.click(play());
    expect(opened()).toContain('"fromMs":30000,"turn":{"finished":false,"told":{"watched":false,"begins":false}}');
  });

  it("offline, plays the download, saying so, and its ▾ offers no stream", async () => {
    onLine = false;
    seeHere([kept("w1")]);
    draw({ resume: { position_ms: 30_000, duration_ms: 60_000 } });
    expect(play().textContent).toBe("Resume · downloaded");
    await userEvent.click(screen.getByRole("button", { name: "More ways to play" }));
    expect(screen.queryByRole("button", { name: /downloaded copy/ })).toBeNull();
    // From the start plays the download from the start.
    expect(screen.getByRole("button", { name: /From the start/ }).textContent).toContain("Here, downloaded");
    expect(screen.queryByRole("button", { name: /^Stream/ })).toBeNull();
  });

  it("away from home, plays the download, and its ▾ offers the stream", async () => {
    seeHere([kept("w1")]);
    draw({ resume: { position_ms: 30_000, duration_ms: 60_000 } }, false);
    expect(play().textContent).toBe("Resume · downloaded");
    await userEvent.click(screen.getByRole("button", { name: "More ways to play" }));
    expect(screen.queryByRole("button", { name: /downloaded copy/ })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: /^Stream/ }));
    expect(opened()).toBe('/play/w1 {"title":"Heat","resume":true}');
  });

  it("away from home with no copy the server can reach, its ▾ offers no stream", async () => {
    seeHere([kept("w1")]);
    draw({ available: false }, false);
    expect(play().textContent).toBe("Play · downloaded");
    await userEvent.click(screen.getByRole("button", { name: "More ways to play" }));
    expect(screen.queryByRole("button", { name: /^Stream/ })).toBeNull();
  });

  it("at home as the server says, streams", () => {
    seeHere([kept("w1")]);
    draw({}, true);
    expect(play().textContent).toBe("Play");
  });

  it("away from home and then out of reach, its ▾ drops the stream", async () => {
    seeHere([kept("w1")]);
    draw({}, false);
    await userEvent.click(screen.getByRole("button", { name: "More ways to play" }));
    expect(screen.getByRole("button", { name: /^Stream/ })).toBeTruthy();
    act(() => noteLost(true));
    expect(screen.queryByRole("button", { name: /^Stream/ })).toBeNull();
  });

  it("with the server out of reach, plays the download from where it got to", async () => {
    seeHere([kept("w1")]);
    draw();
    act(() => noteLost(true));
    expect(play().textContent).toBe("Play · downloaded");
    await userEvent.click(play());
    expect(opened()).toBe('/play/w1/downloaded {"fromStart":false,"back":true}');
  });

  it("From the start plays the download from the start", async () => {
    onLine = false;
    seeHere([kept("w1")]);
    draw({ resume: { position_ms: 30_000, duration_ms: 60_000 } });
    await userEvent.click(screen.getByRole("button", { name: "More ways to play" }));
    await userEvent.click(screen.getByRole("button", { name: /From the start/ }));
    expect(opened()).toBe('/play/w1/downloaded {"fromStart":true,"back":true}');
  });

  it("plays the download offline though the server last said no copy can be reached", async () => {
    onLine = false;
    seeHere([kept("w1")]);
    draw({ available: false });
    expect(play().getAttribute("aria-disabled")).toBeNull();
    expect(screen.queryByText("Can't play right now.")).toBeNull();
  });

  it("with Bosh answering but no copy it can reach, says why, and its ▾ still offers the download", async () => {
    seeHere([kept("w1")]);
    draw({ available: false });
    expect(play().getAttribute("aria-disabled")).toBe("true");
    expect(screen.getByText("Can't play right now.")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "More ways to play" }));
    // Nothing of the server's here: From the start would do nothing.
    expect(screen.queryByRole("button", { name: /From the start/ })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: /Play the downloaded copy/ }));
    expect(opened()).toContain("/play/w1/downloaded");
  });

  it("doesn't count a download past its offline limit", () => {
    onLine = false;
    seeHere([kept("w1", { keepUntil: 1 })]);
    draw();
    expect(play().textContent).toBe("Play");
  });

  it("an episode's Play names it, and plays its download", async () => {
    onLine = false;
    seeHere([kept("e2", { title: "Two", show: slowHorses(1, 2) })]);
    draw({ work: "e2", title: "Slow Horses S1 E2", code: "S1 E2", resume: { position_ms: 1, duration_ms: 60_000 } });
    expect(play().textContent).toBe("Resume S1 E2 · downloaded");
    await userEvent.click(play());
    expect(opened()).toBe('/play/e2/downloaded {"fromStart":false,"fromMs":1,"back":true}');
  });
});

describe("what plays after an episode played from its download", () => {
  beforeEach(() => {
    vi.spyOn(HTMLMediaElement.prototype, "play").mockImplementation(() => Promise.resolve());
    vi.spyOn(HTMLMediaElement.prototype, "pause").mockImplementation(() => undefined);
    URL.createObjectURL ??= () => "";
    URL.revokeObjectURL ??= () => undefined;
    vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:x");
    vi.spyOn(URL, "revokeObjectURL").mockReturnValue(undefined);
  });

  it.each(["/play/e1", "/play/e1/downloaded"])(
    "keeps the video mounted across connection changes at %s",
    async (path) => {
      storeKept(kept("e1"));
      const reconnect = vi.fn();
      let answers = false;
      const ask = vi.fn(async () => answers);
      const client = new QueryClient();
      render(
        <QueryClientProvider client={client}>
          <MemoryRouter initialEntries={[path]}>
            <OfflinePage profile="p" ask={ask} reconnect={reconnect} />
          </MemoryRouter>
        </QueryClientProvider>,
      );
      await waitFor(() => expect(document.querySelector("video")).toBeTruthy());
      const video = document.querySelector("video")!;
      for (answers of [true, false, true]) {
        await act(async () => {
          window.dispatchEvent(new Event(answers ? "online" : "offline"));
          await waitFor(() => expect(client.getQueryData(["offline", "reachable"])).toBe(answers));
        });
        expect(document.querySelector("video")).toBe(video);
        expect(reconnect).not.toHaveBeenCalled();
      }
      fireEvent.ended(video);
      await waitFor(() => expect(reconnect).toHaveBeenCalledOnce());
    },
  );

  async function player(
    list: Kept[],
    props: {
      online: boolean;
      whatNext?: (k: Kept, next: Kept | null) => Promise<NextPlay | "unreached">;
      state?: object;
    },
  ) {
    stored.kept.clear();
    storeKept(...list);
    const onStream = vi.fn();
    const onStreamNext = vi.fn();
    const leave = vi.fn();
    render(
      <MemoryRouter initialEntries={[{ pathname: "/play/e1/downloaded", state: props.state ?? null }]}>
        <Routes>
          <Route
            path="/play/:work/downloaded"
            element={
              <OfflinePlayer
                profile="p"
                work="e1"
                online={props.online}
                pathOf={(w) => `/next/${w}`}
                leave={leave}
                onStream={onStream}
                whatNext={props.whatNext}
                onStreamNext={onStreamNext}
              />
            }
          />
          <Route path="*" element={<Opened />} />
        </Routes>
      </MemoryRouter>,
    );
    const video = await waitFor(() => {
      const found = document.querySelector("video");
      expect(found).toBeTruthy();
      return found!;
    });
    // The video shows once its file is read, outside act(): the effects that
    // listen to it are let run, so an event fired next isn't missed.
    await act(async () => {});
    return { video, onStream, onStreamNext, leave };
  }
  const one = kept("e1", { title: "One", show: slowHorses(1, 1) });

  describe("where it starts", () => {
    const at = async (state: object, played: Played[] = []) => {
      stored.played.clear();
      storePlayed(...played);
      const { video } = await player([{ ...one, resumeMs: 5_000 }], { online: true, state });
      fireEvent(video, new Event("loadedmetadata"));
      await waitFor(() => expect(video.currentTime).toBeGreaterThan(0));
      return video.currentTime;
    };
    const unsent = (positionMs: number): Played => ({
      profile: "p",
      work: "e1",
      copy: "c-e1",
      positionMs,
      playedMs: 1,
      at: 1,
    });

    it("from where the page said it got to, watched elsewhere since", async () => {
      expect(await at({ fromMs: 20_000 })).toBe(20);
    });
    it("from this device's unsent play, the newest it did", async () => {
      expect(await at({ fromMs: 10_000 }, [unsent(15_000)])).toBe(15);
      cleanup();
      expect(await at({ fromMs: 20_000 }, [unsent(3_000)])).toBe(3);
    });
    it("from where it got to when kept, where that's later", async () => {
      expect(await at({})).toBe(5);
      cleanup();
      expect(await at({ fromMs: 1_000 })).toBe(5);
    });
  });

  it("gives focus back to a panel's button as it closes, by Escape or Done", async () => {
    await player([one], { online: false });
    for (const name of ["Audio and subtitles", "Settings"]) {
      const button = screen.getByRole("button", { name });
      fireEvent.click(button);
      const panel = screen.getByRole("dialog", { name });
      within(panel).getByRole("button", { name: "Done" }).focus();
      await act(async () => void fireEvent.keyDown(document.activeElement!, { key: "Escape" }));
      expect(document.activeElement).toBe(button);
      fireEvent.click(button);
      const done = within(screen.getByRole("dialog", { name })).getByRole("button", { name: "Done" });
      done.focus();
      await act(async () => void fireEvent.click(done));
      expect(document.activeElement).toBe(button);
    }
  });

  it("plays the next episode's download, kept here", async () => {
    const { video } = await player([one, kept("e2", { title: "Two", show: slowHorses(1, 2) })], { online: false });
    fireEvent(video, new Event("ended"));
    await waitFor(() => expect(opened()).toContain("/next/e2"));
  });

  it("with nothing more kept and Bosh out of reach, stops, saying so", async () => {
    const { video } = await player([one], { online: false });
    fireEvent(video, new Event("ended"));
    // The status is in the page, empty, from the start: it fills once it stops.
    await waitFor(() =>
      expect(screen.getByRole("status").textContent).toBe(
        "Nothing more of Slow Horses is downloaded here, and Bosh can’t be reached.",
      ),
    );
  });

  it("with nothing more kept, leaves for Downloads where the app was opened offline and Bosh answers", async () => {
    const { video, leave } = await player([one], { online: true });
    fireEvent(video, new Event("ended"));
    await waitFor(() => expect(leave).toHaveBeenCalled());
    expect(screen.getByRole("status").textContent).toBe("");
  });

  it("with Bosh answering, streams the next episode", async () => {
    const whatNext = vi.fn(async () => ({ stream: "e2" }));
    const { video, onStreamNext } = await player([one], { online: true, whatNext });
    fireEvent(video, new Event("ended"));
    await waitFor(() => expect(onStreamNext).toHaveBeenCalledWith("e2", { finished: true }));
    expect(whatNext).toHaveBeenCalledWith(one, null);
  });

  it("with Bosh answering, plays the next episode's download where it's kept", async () => {
    const two = kept("e2", { title: "Two", show: slowHorses(1, 2) });
    const { video } = await player([one, two], { online: true, whatNext: async () => ({ download: "e2" }) });
    fireEvent(video, new Event("ended"));
    await waitFor(() => expect(opened()).toContain("/next/e2"));
  });

  it("with Bosh answering and nothing after it, leaves", async () => {
    const { video, leave } = await player([one], { online: true, whatNext: async () => null });
    fireEvent(video, new Event("ended"));
    await waitFor(() => expect(leave).toHaveBeenCalled());
    expect(screen.queryByText(/can’t be reached/)).toBeNull();
  });

  it("when Bosh doesn't answer after all, stops as offline", async () => {
    const { video } = await player([one], { online: true, whatNext: async () => "unreached" });
    fireEvent(video, new Event("ended"));
    await waitFor(() =>
      expect(screen.getByRole("status").textContent).toBe(
        "Nothing more of Slow Horses is downloaded here, and Bosh can’t be reached.",
      ),
    );
  });

  it("left while the next is looked up, plays nothing", async () => {
    let answer: (plays: NextPlay) => void = () => undefined;
    const whatNext = () => new Promise<NextPlay>((done) => (answer = done));
    const { video, onStreamNext, leave } = await player([one], { online: true, whatNext });
    fireEvent(video, new Event("ended"));
    await userEvent.click(screen.getByRole("button", { name: "Leave the player" }));
    expect(leave).toHaveBeenCalled();
    // The answer, and all that waited on it.
    await act(async () => {
      answer({ stream: "e2" });
      await new Promise((later) => setTimeout(later, 0));
    });
    expect(onStreamNext).not.toHaveBeenCalled();
  });

  it("offers Stream instead while Bosh answers, from where it is", async () => {
    const { onStream } = await player([one], { online: true });
    await userEvent.click(screen.getByRole("button", { name: "Settings" }));
    expect(screen.getByText("720p, as downloaded")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Stream instead" }));
    expect(onStream).toHaveBeenCalledWith(0);
  });

  it("shows no more than 50 subtitles at once, of a file with more", async () => {
    const { cues, track } = textTracks();
    const line = (_: unknown, n: number) => `00:01.000 --> 00:05.000\nVoice ${n}\n\n`;
    const text = `WEBVTT\n\n${Array.from({ length: 60 }, line).join("")}`;
    stored.files.set("d-e1/subtitles-2.vtt", { text: async () => text } as Blob);
    await player([{ ...one, subtitles: [{ track: 2, language: "en" }] }], { online: false });
    await userEvent.keyboard("c");
    await waitFor(() => expect(cues).toHaveLength(50));
    expect(cues[0]?.text).toBe("Voice 0");
    expect(track.mode).toBe("showing");
  });

  it("keeps subtitles above the controls while those show", async () => {
    // A picture 900 px tall, the controls from 780 px down.
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      return new DOMRect(0, this.classList.contains("p-bottom") ? 780 : 0, 1600, 900);
    });
    const { video } = await player([one], { online: false });
    expect(within(screen.getByRole("main")).getByRole("heading", { level: 1 })).toBeTruthy();
    const lift = () => video.style.getPropertyValue("--p-cue-lift");
    expect(lift()).toBe("128px");
    // They go back down as the controls hide while it plays, and up again as they come back.
    vi.useFakeTimers();
    Object.defineProperty(video, "paused", { value: false });
    fireEvent(video, new Event("play"));
    act(() => vi.advanceTimersByTime(3_000));
    expect(lift()).toBe("0px");
    fireEvent.pointerMove(document.querySelector(".player")!);
    expect(lift()).toBe("128px");
  });

  it("offers no stream while Bosh can't be reached", async () => {
    await player([one], { online: false });
    await userEvent.click(screen.getByRole("button", { name: "Settings" }));
    expect(screen.queryByRole("button", { name: "Stream instead" })).toBeNull();
  });
});

describe("the episode after a download", () => {
  const season = (number: number, episodes: { id: string; number: number; state?: string }[]) => ({
    status: 200,
    body: {
      id: `s${number}`,
      number,
      episodes: episodes.map((e) => ({ copies: 1, state: "here", ...e })),
    },
  });

  it("is the next in its season that plays", async () => {
    serve({
      "GET /api/v1/shows/show/seasons/1": () =>
        season(1, [
          { id: "e1", number: 1 },
          { id: "e2", number: 2, state: "coming" },
          { id: "e3", number: 3 },
        ]),
    });
    expect(await episodeAfter(new QueryClient(), kept("e1", { show: slowHorses(1, 1) }))).toEqual({
      id: "e3",
      season: 1,
      number: 3,
    });
  });

  it("is the next season's first, after a season's last", async () => {
    serve({
      "GET /api/v1/shows/show/seasons/1": () => season(1, [{ id: "e1", number: 1 }]),
      "GET /api/v1/shows/show/seasons/2": () => season(2, [{ id: "f1", number: 1 }]),
    });
    expect(await episodeAfter(new QueryClient(), kept("e1", { show: slowHorses(1, 1) }))).toEqual({
      id: "f1",
      season: 2,
      number: 1,
    });
  });

  it("is none after the last", async () => {
    serve({ "GET /api/v1/shows/show/seasons/1": () => season(1, [{ id: "e1", number: 1 }]) });
    expect(await episodeAfter(new QueryClient(), kept("e1", { show: slowHorses(1, 1) }))).toBeNull();
  });
});

describe("what plays after an episode while Bosh answers", () => {
  const two = kept("e2", { show: slowHorses(1, 2) });
  it("is the next episode's download, kept here", () => {
    expect(nextToPlay(two, { id: "e2", season: 1, number: 2 })).toEqual({ download: "e2" });
  });
  it("is a download the server can't play now, before the server's next", () => {
    expect(nextToPlay(two, { id: "e3", season: 1, number: 3 })).toEqual({ download: "e2" });
  });
  it("is the next episode's stream, not a later download", () => {
    const five = kept("e5", { show: slowHorses(1, 5) });
    expect(nextToPlay(five, { id: "e2", season: 1, number: 2 })).toEqual({ stream: "e2" });
  });
  it("is nothing after the last", () => {
    expect(nextToPlay(null, null)).toBeNull();
  });
});
