// Where focus goes in a player when it was nowhere (navigation/player.ts), and once there's no player (player/over.tsx).
import { cleanup, render, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, expect, test } from "vitest";
import { focusPlayerIfLost } from "../player/over";
import { showPlayerControls } from "./player";

afterEach(cleanup);

const player = (inside: ReactNode, remote = false) =>
  render(<section className={remote ? "player is-remote" : "player"}>{inside}</section>);
// Hidden behind a card, it can't take focus.
const play = (blocked: boolean) => <button className="p-play" disabled={blocked} aria-label="Play" />;
const focused = () => document.activeElement?.textContent || document.activeElement?.getAttribute("aria-label");

test("focus from nowhere goes to Play, or the cast button on a device's remote", () => {
  player(play(false));
  showPlayerControls(true);
  expect(focused()).toBe("Play");
  cleanup();
  player(<button className="lv-castbtn">Playing on Den</button>, true);
  showPlayerControls(true);
  expect(focused()).toBe("Playing on Den");
  cleanup();
  // A phone's is in the middle.
  player(
    <>
      <button className="p-big">Pause</button>
      {play(true)}
    </>,
  );
  showPlayerControls(true);
  expect(focused()).toBe("Pause");
});

test("focus from nowhere goes to what a card over the player asks first", () => {
  player(
    <>
      {play(true)}
      <button className="lv-castbtn">Playing on Den</button>
      <div className="p-card">
        <div className="p-card-actions">
          <button className="p-action">Try again</button>
          <a href="/">Close</a>
        </div>
      </div>
    </>,
  );
  showPlayerControls(true);
  expect(focused()).toBe("Try again");
  cleanup();
  player(
    <div className="p-card">
      <input aria-label="PIN" />
      <button>Cancel</button>
    </div>,
  );
  showPlayerControls(true);
  expect(focused()).toBe("PIN");
});

test("with the player closed meanwhile, focus goes to the page's content", async () => {
  render(<main id="content" tabIndex={-1} />);
  focusPlayerIfLost();
  await waitFor(() => expect(document.activeElement?.id).toBe("content"));
});
