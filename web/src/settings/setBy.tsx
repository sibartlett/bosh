// What sets a setting outside Settings. Apart from `common`, which loads first, before these words do.

import { Trans, useTranslation } from "react-i18next";
import { LockedLine } from "./common";

/** A name typed as it is: a variable, a file, a flag. */
export const mono = (text: string) => <code className="font-mono">{text}</code>;

/**
 * Says the server's environment sets what's above it, by a variable, by two, or by a `group` of them
 * (`BOSH_SMTP_…`).
 */
export function SetByEnvironment(props: { variables: [string] | [string, string] } | { group: string }) {
  const { t } = useTranslation("settings");
  return (
    <LockedLine>
      {"group" in props ? (
        <Trans t={t} i18nKey="environment.group" components={{ group: mono(props.group) }} />
      ) : props.variables.length === 1 ? (
        <Trans t={t} i18nKey="environment.one" components={{ name: mono(props.variables[0]) }} />
      ) : (
        <Trans
          t={t}
          i18nKey="environment.two"
          components={{ name: mono(props.variables[0]), other: mono(props.variables[1]) }}
        />
      )}
    </LockedLine>
  );
}
