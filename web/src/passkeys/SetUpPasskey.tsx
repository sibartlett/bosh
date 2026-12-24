// Required, with a passkey in place of the app (DESIGN.md#signing-in-safely,
// `#two-step/setup-passkey`): its name, this browser and system to start
// with, then Add the passkey, which asks the browser to make it; then the
// recovery codes. Loaded once chosen, with Account's words for naming it.
import { useMutation } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { api, call, Failure } from "../api";
import { asError, Button, cx, Field, Notice, Problem, useErrorFocus } from "../ui";
import { guessName } from "./AccountSection";
import { canceled, makePasskey } from "./webauthn";

/**
 * Required, with a passkey in place of the app: its name (this browser and
 * system to start with), then Add the passkey, which asks the browser to
 * make it; then the recovery codes.
 */
export default function SetUpPasskey(props: { className?: string; onSet: (codes: string[]) => void }) {
  const { t } = useTranslation(["signin", "account"]);
  const [name, setName] = useState(guessName);
  const [problem, setProblem] = useState<string | undefined>();
  const add = useMutation({
    mutationFn: async (named: string) => {
      const options = await call(api.POST("/api/v1/account/passkeys/options", { body: {} }));
      const credential = await makePasskey(options);
      return call(api.POST("/api/v1/account/passkeys", { body: { credential, name: named } }));
    },
    onSuccess: (answer) => props.onSet(answer.recovery_codes ?? []),
    onError: (error) => {
      if (error instanceof Failure && error.fields.name) setProblem(error.fields.name);
    },
  });
  const failed = add.error && !(add.error instanceof Failure && add.error.fields.name) ? add.error : null;
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (add.isPending) return;
    if (!name.trim()) {
      setProblem(t("account:passkeys.giveName"));
      return toError();
    }
    setProblem(undefined);
    add.mutate(name.trim());
  };
  const [form, toError] = useErrorFocus(add);
  return (
    <form ref={form} noValidate onSubmit={submit} className={cx("flex flex-col gap-6", props.className)}>
      <Field
        label={t("account:passkeys.name")}
        name="passkey-name"
        autoComplete="off"
        maxLength={50}
        hint={t("account:passkeys.nameHint")}
        value={name}
        error={problem}
        onChange={(event) => {
          setName(event.target.value);
          setProblem(undefined);
        }}
      />
      {failed &&
        (canceled(failed) ? (
          <Notice tone="trouble" title={t("account:passkeys.noneTitle")} live>
            {t("account:passkeys.noneLine")}
          </Notice>
        ) : (
          <Problem error={asError(failed)} />
        ))}
      <div>
        <Button
          type="submit"
          kind="primary"
          icon="passkey"
          busy={add.isPending && t("account:passkeys.waitingBrowser")}
          className="min-h-12 px-6 text-base max-wide:w-full"
        >
          {t("twoStep.addPasskey")}
        </Button>
      </div>
    </form>
  );
}
