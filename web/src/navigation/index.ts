import { guide } from "./guide";
import { grid } from "./grid";
import { search } from "./fields";
import { library } from "./library";
import { localDirection } from "./direction";
import { shelf } from "./shelf";
import type { Handler, Navigation } from "./direction";
import { segments } from "./segments";
import { rows } from "./rows";

const handlers: Handler[] = [guide, grid, search, library, localDirection, shelf, rows, segments];

export function navigate(input: Navigation) {
  for (const handler of handlers) {
    const result = handler(input);
    if (result !== undefined) return result;
  }
  return "exit";
}
