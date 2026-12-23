// Where a page starts is what it marks (navigation/start.ts).
import { cleanup, render } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, expect, test } from "vitest";
import { markedStart, startRow } from "./start";

afterEach(cleanup);

const enabled = (el: HTMLElement) => !el.matches("[aria-disabled=true]");
const start = (page: ReactNode) => markedStart(render(<main>{page}</main>).container.querySelector("main")!, enabled);

test("the first marked control that can take focus is the start", () => {
  const found = start(
    <>
      <a href="/back">Back</a>
      <div data-start-row="">
        <button data-page-start="" aria-disabled="true">
          Play
        </button>
        <button data-page-start="">More ways to play</button>
      </div>
    </>,
  );
  expect(found?.textContent).toBe("More ways to play");
  expect(startRow(found!)?.contains(found!)).toBe(true);
});

test("a tab is the start only while it's the current one", () => {
  const tabs = (current?: "page") => (
    <nav>
      <a href="/recommended" data-page-start="">
        Recommended
      </a>
      <a href="/library" data-page-start="" aria-current={current}>
        Library
      </a>
    </nav>
  );
  expect(start(tabs("page"))?.textContent).toBe("Library");
  cleanup();
  expect(start(tabs())).toBeUndefined();
});

test("while something asks for it, the page starts on what it names", () => {
  const home = (scan: boolean, reachable = true) => (
    <>
      <button data-page-start="">Resume</button>
      <a href="/works/1" data-page-start="arrivals" aria-disabled={!reachable}>
        Details
      </a>
      {scan && <section data-start-at="arrivals" />}
    </>
  );
  expect(start(home(false))?.textContent).toBe("Resume");
  cleanup();
  expect(start(home(true))?.textContent).toBe("Details");
  cleanup();
  expect(start(home(true, false))?.textContent).toBe("Resume");
});
