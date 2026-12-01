// The transcoder's limits (DESIGN.md#form-fields-and-errors): a number
// with − and +, the same in setup's Playback step and Settings → Playback,
// with the same labels (Video conversions, All streams).
import { useTranslation } from "react-i18next";
import { count } from "../format";
import type { components } from "../schema";
import { NumberStepper } from "../ui";

type Limit = components["schemas"]["LimitView"];

/** What a limit shows: what's set, else what's in force, else the default. */
export function limitShown(limit: Limit): number {
  return limit.set ?? limit.value ?? limit.default ?? 1;
}

/** A limit, with − and +, kept within 1 and the most it can be. */
export function LimitStepper(props: {
  label: string;
  limit: Limit;
  hint: (byDefault: string) => string;
  error?: string;
  revision?: number;
  /** What it shows, where the page holds it (setup, until Finish setup); else what's set or in force. */
  value?: number;
  onChange: (n: number) => void;
}) {
  const { t } = useTranslation(["common", "settings"]);
  const shown = props.value ?? limitShown(props.limit);
  return (
    <div className="flex flex-col gap-1.5">
      <NumberStepper
        label={props.label}
        value={shown}
        min={1}
        max={props.limit.at_most}
        hint={props.hint(
          props.limit.default != null ? count(props.limit.default) : t("settings:playback.unknownDefault"),
        )}
        revision={props.revision}
        onChange={props.onChange}
      />
      {props.error && (
        <p role="alert" className="text-sm text-danger">
          {props.error}
        </p>
      )}
    </div>
  );
}
