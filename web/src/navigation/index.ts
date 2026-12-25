import { disclosure } from "./disclosure";
import { guide } from "./guide";
import { grid } from "./grid";
import { search } from "./fields";
import { library } from "./library";
import { localDirection } from "./direction";
import { shelf } from "./shelf";
import type { Handler, Navigation } from "./direction";
import { segments } from "./segments";
import { rows } from "./rows";
import { reading } from "./scroll";
import { toolbar } from "./toolbar";

const handlers: Handler[] = [
  // First: a grid or a shelf would move on from the control reading began at.
  reading,
  guide,
  grid,
  search,
  disclosure,
  library,
  localDirection,
  shelf,
  toolbar,
  rows,
  segments,
];
// A dialog's form moves by rows, as a page's does. Nothing else of the page's applies in it.
const inOverlay: Handler[] = [reading, disclosure, rows, segments];

export function navigate(input: Navigation, overlay = false) {
  for (const handler of overlay ? inOverlay : handlers) {
    const result = handler(input);
    if (result !== undefined) return result;
  }
  return "exit";
}
