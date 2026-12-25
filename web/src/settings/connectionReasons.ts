// Why a connection of any kind isn't working, in words
// (specs/integrations.md#health): the reasons every connection can give,
// whatever it connects to. An integration's own are worded with it.
import { t } from "../i18n";

/** The reasons worded for any connection, as `settings:connections.reasons` has them. */
const KNOWN = [
  "dns_down",
  "name_not_found",
  "cant_connect",
  "not_answering",
  "rate_limited",
  "address_not_found",
  "settings_invalid",
  "secrets_unreadable",
  "not_readable",
  "integration_missing",
] as const;

/** Why `name` isn't working; undefined for a reason not known here, which is never shown as it is. */
export function connectionReason(reason: string | null | undefined, name: string): string | undefined {
  const known = KNOWN.find((key) => key === reason);
  return known && t(`settings:connections.reasons.${known}`, { name });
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
