import { shelf } from "./shelf";
import type { Handler, Navigation } from "./direction";
import { segments } from "./segments";

const handlers: Handler[] = [shelf, segments];

export function navigate(input: Navigation) {
  for (const handler of handlers) {
    const result = handler(input);
    if (result !== undefined) return result;
  }
  return "exit";
}
