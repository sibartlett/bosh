import { act, fireEvent } from "@testing-library/react";
import { expect } from "vitest";

/**
 * Leave an edit focused until a dialog or a server answer moves focus.
 * user-event would fire change on blur inside React's own update, starting
 * a second act while the first is still drawing.
 */
export function editFocused(field: HTMLElement, value: string) {
  act(() => field.focus());
  expect(document.activeElement).toBe(field);
  expect(field.matches(":read-write")).toBe(true);
  fireEvent.input(field, { target: { value } });
}
