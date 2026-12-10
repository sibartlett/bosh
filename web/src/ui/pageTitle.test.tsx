import { act, cleanup, render } from "@testing-library/react";
import { StrictMode, useState } from "react";
import { afterEach, beforeEach, expect, test } from "vitest";
import { usePageTitle, windowTitle, WindowTitle } from "./pageTitle";

function Page({ name, active, children }: { name?: string; active?: boolean; children?: React.ReactNode }) {
  usePageTitle(name, active);
  return <>{children}</>;
}

beforeEach(() => {
  document.title = "Bosh";
});

afterEach(cleanup);

test("a page's name, then Bosh; Bosh alone with none", () => {
  expect(windowTitle("Zoolander")).toBe("Zoolander · Bosh");
  expect(windowTitle("  ")).toBe("Bosh");
  expect(windowTitle()).toBe("Bosh");
  expect(windowTitle(["Slow Horses", null, " S5 E4 · Missiles "])).toBe("Slow Horses · S5 E4 · Missiles · Bosh");
});

test("a page titles the window while shown, and gives it back on leaving", () => {
  const { rerender, unmount } = render(<Page name="Downloads" />);
  expect(document.title).toBe("Downloads · Bosh");
  rerender(<Page name="Zoolander" />);
  expect(document.title).toBe("Zoolander · Bosh");
  unmount();
  expect(document.title).toBe("Bosh");
});

test("a name still loading is Bosh, never the last page's", () => {
  const { rerender } = render(<Page key="a" name="Downloads" />);
  rerender(<Page key="b" name={undefined} />);
  expect(document.title).toBe("Bosh");
  rerender(<Page key="b" name="Heat" />);
  expect(document.title).toBe("Heat · Bosh");
});

test("what a page draws inside it titles the window over it, mounted together or after", () => {
  const { rerender } = render(
    <Page name="Settings">
      <Page name="Users · Settings" />
    </Page>,
  );
  expect(document.title).toBe("Users · Settings · Bosh");
  rerender(
    <Page name="Settings">
      <Page key="other" name="Network · Settings" />
    </Page>,
  );
  expect(document.title).toBe("Network · Settings · Bosh");
  // The inner page gone: the outer one's again.
  rerender(<Page name="Settings" />);
  expect(document.title).toBe("Settings · Bosh");
});

test("a page that isn't active (the player in its corner) leaves the title to the page beneath", () => {
  function Both() {
    const [small, setSmall] = useState(false);
    return (
      <>
        <Page name="Heat" />
        <Page name="Ronin" active={!small} />
        <button onClick={() => setSmall((s) => !s)}>toggle</button>
      </>
    );
  }
  const { getByRole } = render(<Both />);
  expect(document.title).toBe("Ronin · Bosh");
  act(() => getByRole("button").click());
  expect(document.title).toBe("Heat · Bosh");
  act(() => getByRole("button").click());
  expect(document.title).toBe("Ronin · Bosh");
});

test("a title given word for word, and in StrictMode's double effects alike", () => {
  const { unmount } = render(
    <StrictMode>
      <Page name="Home">
        <WindowTitle title="Sign in · Den" />
      </Page>
    </StrictMode>,
  );
  expect(document.title).toBe("Sign in · Den");
  unmount();
  expect(document.title).toBe("Bosh");
});
