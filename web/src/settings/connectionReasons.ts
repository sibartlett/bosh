// Why a connection of any kind isn't working, in words
// (specs/integrations.md#health): the reasons every connection can give,
// whatever it connects to. An integration's own are worded with it.
import { i18n, t } from "../i18n";

/** Why `name` isn't working; undefined for a reason with no words here, which is never shown as it is. */
export function connectionReason(reason: string | null | undefined, name: string): string | undefined {
  const key = `settings:connections.reasons.${reason}`;
  return reason && i18n.exists(key) ? t(key as "settings:connections.reasons.cant_connect", { name }) : undefined;
}

/** The reasons that pass by themselves, which Bosh asks again about. */
const PASSES = ["cant_connect", "not_answering", "rate_limited"];

/** Why `name`'s connection is offline, with what Bosh does of it; for a reason not known here, that alone. */
export function whyOffline(reason: string | null | undefined, name: string): string {
  const again = t("settings:connections.triesAgain");
  const words = connectionReason(reason, name);
  if (!words) return again;
  return PASSES.includes(reason ?? "") ? `${words} ${again}` : words;
}
