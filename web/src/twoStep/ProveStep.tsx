// Asking it's you before a change (DESIGN.md#signing-in-safely, "Asking
// it's you"): after the password, the second step where two-step is on.
// The app's code ("A recovery code works too.") with a quiet Use a passkey
// instead; or, with passkeys only or the app stopped, Use a passkey over a
// recovery code field. A passkey is offered only where passkeys work and
// the account has one.
import { useState, type Ref } from "react";
import { useTranslation } from "react-i18next";
import { Failure } from "../api";
import { usePasskeysWhere, provePasskey } from "../passkeys/data";
import { canceled } from "../passkeys/webauthn";
import { usePasskeyWindow } from "../passkeys/window";
import { OrRule } from "../sso/parts";
import { Button } from "../ui";
import { CodeField } from "./CodeField";

/** The browser's answer for one of the account's passkeys, as sent with a change. */
export type PasskeyAnswer = Record<string, unknown>;

/** What a passkey refused says, for the form it was used in; none when it's another refusal. */
export function passkeyProblem(error: unknown): string | undefined {
  return error instanceof Failure && error.code === "passkey_refused" ? error.message : undefined;
}

/**
 * Using one of the account's passkeys to confirm it's the person: whether
 * it's offered here (`hasPasskeys`, and passkeys work at this page), and
 * asking for it, which gives the answer to `use`; when none was used, `said`
 * says so. `clear` forgets that, as another way is tried or the form is
 * closed, and closes the browser's window if it's open: nothing is sent then.
 */
export function usePasskeyStep(hasPasskeys: boolean) {
  const { t } = useTranslation("signin");
  const where = usePasskeysWhere();
  const browser = usePasskeyWindow();
  const [said, setSaid] = useState<string | null>(null);
  const ask = (use: (passkey: PasskeyAnswer) => void) => {
    setSaid(null);
    browser.run(
      async (signal) => use(await provePasskey(signal)),
      (error) =>
        setSaid(canceled(error) ? t("passkeys.noneUsedHere") : error instanceof Error ? error.message : String(error)),
    );
  };
  const clear = () => {
    browser.close();
    setSaid(null);
  };
  return {
    offered: hasPasskeys && !!where?.usable,
    busy: browser.waiting,
    said,
    ask,
    clear,
  };
}

/**
 * The second step's field and passkey button: `appWorks` asks the app's code, else a recovery code.
 * While what was sent is `busy`, both are off, as the rest of its form is (DESIGN.md#signing-in-safely).
 */
export function SecondStepPart(props: {
  appWorks: boolean;
  passkey: { offered: boolean; busy: boolean; said: string | null; onUse: () => void };
  value: string;
  onChange: (value: string) => void;
  error?: string;
  locked?: boolean;
  busy?: boolean;
  fieldRef?: Ref<HTMLInputElement>;
}) {
  const { t } = useTranslation(["signin", "confirm"]);
  const { passkey } = props;
  const said = passkey.said && (
    <p role="alert" className="text-sm font-medium text-danger">
      {passkey.said}
    </p>
  );
  const field = (
    <CodeField
      // The same field, with its focus, once whether the app works is known.
      key="code"
      ref={props.fieldRef}
      label={props.appWorks ? t("twoStep.appLabel") : t("twoStep.recoveryLabel")}
      hint={props.appWorks ? t("confirm:recoveryWorks") : undefined}
      value={props.value}
      error={props.error}
      locked={props.locked}
      busy={props.busy || passkey.busy}
      onChange={props.onChange}
    />
  );
  if (props.appWorks)
    return (
      <div className="flex flex-col gap-2">
        {field}
        {passkey.offered && (
          <div>
            <Button
              kind="quiet"
              icon="passkey"
              className="-ml-2"
              busy={passkey.busy && t("passkeys.waiting")}
              disabled={props.busy}
              onClick={passkey.onUse}
            >
              {t("passkeys.useInstead")}
            </Button>
          </div>
        )}
        {said}
      </div>
    );
  return (
    <div className="flex flex-col gap-3">
      {passkey.offered && (
        <>
          <div>
            <Button
              kind="secondary"
              icon="passkey"
              busy={passkey.busy && t("passkeys.waiting")}
              disabled={props.busy}
              onClick={passkey.onUse}
            >
              {t("passkeys.use")}
            </Button>
          </div>
          {said}
          <OrRule />
        </>
      )}
      {field}
      {!passkey.offered && said}
    </div>
  );
}
