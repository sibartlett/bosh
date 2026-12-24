// A tab that began at a page with changes, loaded again there (in a file of its own: the history is read once, as the page loads).
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { BrowserRouter, useLocation } from "react-router";
import { expect, test } from "vitest";
import { useLeaving } from "../collections/leaving";
import { routerWindow } from "./dialogHistory";

function Page() {
  const { pathname } = useLocation();
  const [name, setName] = useState("");
  const question = useLeaving(pathname === "/editor" && name !== "", "It isn't saved.", "/page");
  return (
    <>
      <p data-testid="at">{pathname}</p>
      <input aria-label="Title" value={name} onChange={(event) => setName(event.target.value)} />
      {question}
    </>
  );
}

test("in a tab that began at the page and was loaded again, leaving by Back takes the page's own way back", async () => {
  // As the load before left it: the page, and the entry over it for the question.
  history.replaceState({ idx: 0, first: true }, "", "/editor");
  history.pushState({ idx: 0, first: true, dialog: true }, "", "/editor");
  render(
    <BrowserRouter window={routerWindow()}>
      <Page />
    </BrowserRouter>,
  );
  const onTop = () => Boolean((history.state as { dialog?: boolean } | null)?.dialog);
  await waitFor(() => expect(onTop()).toBe(false));
  await userEvent.type(screen.getByLabelText("Title"), "Late Night");
  await waitFor(() => expect(onTop()).toBe(true));
  await act(async () => {
    const landed = new Promise((resolve) => addEventListener("popstate", resolve, { once: true }));
    history.back();
    await landed;
  });
  await userEvent.click(await screen.findByRole("button", { name: "Leave without saving" }));
  await waitFor(() => expect(screen.getByTestId("at").textContent).toBe("/page"));
});
