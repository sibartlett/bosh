// What a trip through the provider came back with, when it didn't do what
// it was for: said where the trip started (Account → Sign-in, the prompt
// that confirms administration). Never a code: what happened, and that
// nothing was done.
import { t } from "../i18n";
import type { Arrival } from "./data";

/** A notice's tone and words. */
export type Said = { tone: "good" | "problem"; title: string; more?: string };

/** What confirming through the provider came back with, when it didn't confirm. */
export function confirmAnswer(arrival: Arrival, provider = t("signin:sso.yourProvider"), name = ""): Said | null {
  switch (arrival.code) {
    case "confirmed":
      return null;
    case "not_this_account":
      return {
        tone: "problem",
        title: t("confirm:sso.notThisAccount", { provider, name }),
        more: t("confirm:sso.notThisAccountMore", { provider, name }),
      };
    case "not_fresh":
      return { tone: "problem", title: t("confirm:sso.notFresh", { provider }), more: t("confirm:sso.tryAgain") };
    default:
      return failedTrip(arrival.code, provider, t("confirm:sso.notConfirmed"));
  }
}

/** A trip that failed at the provider, or took too long: what happened, so nothing was done. */
export function failedTrip(code: string, provider: string, nothing: string): Said {
  const what =
    code === "unreachable"
      ? t("confirm:sso.down", { provider })
      : code === "denied"
        ? t("confirm:sso.denied", { provider })
        : code === "expired"
          ? t("confirm:sso.expired")
          : code === "off"
            ? t("confirm:sso.off", { provider })
            : t("confirm:sso.refused", { provider });
  return { tone: "problem", title: `${what} ${nothing}`, more: t("confirm:sso.tryAgain") };
}
