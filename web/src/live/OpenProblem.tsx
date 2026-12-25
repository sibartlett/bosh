// Why a provider or a guide didn't open as it was added, changed or tested
// (DESIGN.md#settings--live-tv).
import { asError } from "../settings/common";
import { Notice, Problem } from "../ui";
import { whyNotOpen } from "./data";

/** The reason the server gives, in words, over what it said; only what it said where the reason has no words. */
export function OpenProblem({ error, alert = true }: { error: unknown; alert?: boolean }) {
  const why = whyNotOpen(error);
  const { message } = asError(error);
  if (!why && alert) return <Problem error={asError(error)} />;
  return (
    <Notice tone="problem" alert={alert} live={alert ? undefined : false} title={why ?? message}>
      {why && message}
    </Notice>
  );
}
