// Required, with a passkey in place of the app (DESIGN.md#signing-in-safely,
// `#two-step/setup-passkey`): its name, this browser and system to start
// with, then Add the passkey, which asks the browser to make it; then the
// recovery codes. Loaded once chosen, with Account's words for naming it.
import { useMutation } from "@tanstack/react-query";
import { useRef, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { api, call, mayBeDone } from "../api";
import { fieldError } from "../settings/common";
import { asError, Button, cx, Field, Notice, Problem, useErrorFocus, useSent } from "../ui";
import { guessName } from "./AccountSection";
import { addedAllTheSame, turnedDown } from "./data";
import { canceled, forgetPasskey, makePasskey } from "./webauthn";
import { usePasskeyWindow } from "./window";

/**
 * Required, with a passkey in place of the app: its name (this browser and
 * system to start with), then Add the passkey, which asks the browser to
 * make it; then the recovery codes: none where the answer with them was
 * lost, though the passkey was added.
 */
export default function SetUpPasskey(props: { className?: string; onSet: (codes: string[]) => void }) {
  const { t } = useTranslation(["signin", "account"]);
  const [name, setName] = useState(guessName);
  const [problem, setProblem] = useState<string | undefined>();
  const sent = useSent({ name });
  // Closed as they go another way (the app instead, Sign out): a passkey made all the same isn't sent.
  const browser = usePasskeyWindow();
  /** The names those made were sent with, for want of an answer: one of them may have been added all the same. */
  const unanswered = useRef<string[]>([]);
  const added = async () =>
    unanswered.current.length > 0 && (await addedAllTheSame(unanswered.current, [])) ? { recovery_codes: null } : null;
  const add = useMutation({
    networkMode: "always",
    mutationFn: async (named: string) => {
      const already = await added();
      if (already) return already;
      const signal = browser.open();
      const options = await call(api.POST("/api/v1/account/passkeys/options", { body: {} }));
      const credential = await makePasskey(options, signal);
      try {
        return await call(api.POST("/api/v1/account/passkeys", { body: { credential, name: named } }));
      } catch (error) {
        // Another try makes another.
        if (turnedDown(error)) forgetPasskey(options, credential);
        if (mayBeDone(error)) {
          unanswered.current.push(named);
          // Not read either, why it wasn't answered is what's said.
          const there = await added().catch(() => null);
          if (there) return there;
        }
        throw error;
      }
    },
    onSuccess: (answer) => props.onSet(answer.recovery_codes ?? []),
  });
  const refused = fieldError(add.error, "name");
  // A name changed since it was sent isn't the one refused: why is said, and the field isn't marked.
  const marked = sent.changed("name") ? undefined : refused;
  const failed = marked ? null : add.error;
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (add.isPending) return;
    if (!name.trim()) {
      setProblem(t("account:passkeys.giveName"));
      return toError();
    }
    setProblem(undefined);
    sent.send();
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
        error={problem ?? marked}
        onChange={(event) => {
          setName(event.target.value);
          setProblem(undefined);
          if (refused) add.reset();
        }}
      />
      {failed &&
        (canceled(failed) ? (
          <Notice tone="trouble" title={t("account:passkeys.noneTitle")} live>
            {t("account:passkeys.noneLine")}
          </Notice>
        ) : (
          <>
            <Problem error={asError(failed)} />
            {unanswered.current.length > 0 && (
              <p className="text-base text-ink-soft">{t("account:passkeys.maybeAdded")}</p>
            )}
          </>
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
