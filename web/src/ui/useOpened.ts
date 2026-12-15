import { useState, type SyntheticEvent } from "react";

/**
 * A `<details>` that a problem opens and only the person closes: spread
 * what it gives on the element. Driving `open` from the problem alone
 * would shut the section as soon as the first correction cleared it.
 * `atFirst` opens it from the start for another reason.
 */
export function useOpened(problem: boolean, atFirst = problem) {
  const [open, setOpen] = useState(atFirst || problem);
  const [was, setWas] = useState(problem);
  if (problem !== was) {
    setWas(problem);
    if (problem) setOpen(true);
  }
  return {
    open,
    onToggle: (event: SyntheticEvent<HTMLDetailsElement>) => setOpen(event.currentTarget.open),
  };
}
