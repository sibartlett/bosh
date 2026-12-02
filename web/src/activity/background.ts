// Seek previews and quiet hours as the server has them, for Activity →
// Tasks and for Settings, which keeps the settings (DESIGN.md#background-work).
// Without words of its own, so Settings can load it without Activity's.
import { api, call, Failure } from "../api";
import { date } from "../format";

/** Seek previews and quiet hours as the server has them (Settings shows them too). */
export const backgroundQuery = {
  queryKey: ["settings", "background"],
  queryFn: () => call(api.GET("/api/v1/libraries/background")),
};

/** An hour on the server's clock as the language shown writes it: "2:00 AM". */
export function hourOf(hour: number): string {
  return date(new Date(2000, 0, 1, hour), { hour: "numeric", minute: "2-digit" });
}

/**
 * Whether the server answered that it makes no background work (no
 * transcoder for it), as against failing to answer.
 */
export function noneMade(error: unknown): boolean {
  return error instanceof Failure && error.status === 503 && error.code !== undefined;
}
