/**
 * Sends a form as Enter in one of its fields does: by pressing its own
 * button, so one that's off (`DialogSave`) sends nothing. A bare
 * `requestSubmit` goes around the button.
 */
export function pressSubmit(form: HTMLFormElement) {
  const button = [...form.elements].find((c) => c instanceof HTMLButtonElement && c.type === "submit");
  if (button instanceof HTMLButtonElement) button.click();
  else form.requestSubmit();
}
