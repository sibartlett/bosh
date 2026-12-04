import { cleanup, render } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import { PIcon } from "./icons";

afterEach(cleanup);

test("play and pause are filled icons, keeping the icon's own class", () => {
  for (const name of ["play", "pause"] as const) {
    const { container } = render(<PIcon name={name} className="extra" />);
    const svg = container.querySelector("svg")!;
    expect([...svg.classList]).toEqual(["p-icon", "p-filled", "extra"]);
    cleanup();
  }
});

test("other icons are drawn in lines", () => {
  const { container } = render(<PIcon name="back10" />);
  expect([...container.querySelector("svg")!.classList]).toEqual(["p-icon"]);
});
