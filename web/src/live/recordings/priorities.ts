import type { components } from "../../schema";

type Priority = components["schemas"]["Priority"];

/** Rules' priorities, lowest first. */
export const priorities: readonly Priority[] = ["lowest", "low", "normal", "high", "highest"];

/** The next priority up, for a conflict's fix; none past the highest. */
export function raised(priority: Priority): Priority | null {
  const i = priorities.indexOf(priority);
  return (i >= 0 && priorities[i + 1]) || null;
}
