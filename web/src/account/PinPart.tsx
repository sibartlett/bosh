// A profile's PIN (DESIGN.md#settled-with-the-owner): set, changed or
// removed by the profile itself or by its account's main profile, who is
// never asked for it, so a child's PIN can't lock a parent out.
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { api, call } from "../api";
import { asError, fieldError, Section, useSay } from "../settings/common";
import { useAccess } from "../downloads/access";
import { Button, Dialog, DialogCancel, Field, Icon, Problem } from "../ui";
import { profileQuery, type Profile } from "./data";
import { useHeldOpen } from "./parts";

export function PinPart(props: { profile: Profile; own: boolean; line: string }) {
  const { t } = useTranslation("account");
  const client = useQueryClient();
  const say = useSay();
  const [asking, setAsking] = useState(false);
  const [saved, setSaved] = useState(false);
  const { profile } = props;
  // Offline, downloads play with no PIN asked (DESIGN.md#downloads): said where they're kept.
  const downloads = useAccess().shows && props.own && profile.has_pin;
  const changed = (has: boolean) => {
    client.setQueryData<Profile>(profileQuery(profile.id).queryKey, (was) => (was ? { ...was, has_pin: has } : was));
    void client.invalidateQueries({ queryKey: ["account"] });
    void client.invalidateQueries({ queryKey: profileQuery(profile.id).queryKey });
    setSaved(true);
  };
  const remove = useMutation({
    mutationFn: () => call(api.DELETE("/api/v1/profiles/{id}/pin", { params: { path: { id: profile.id } } })),
    onMutate: () => setSaved(false),
    onSuccess: () => {
      changed(false);
      say(t("pin.removedSaid"));
    },
  });
  return (
    <Section id={`pin-${profile.id}`} title={t("profile.pin")} saved={saved && !remove.isPending}>
      <p className="text-base text-ink-soft">{props.line}</p>
      {downloads && (
        <p className="flex items-start gap-2 text-sm text-muted">
          <Icon name="download" className="mt-0.5 size-[18px]" />
          {t("pin.offline")}
        </p>
      )}
      <div className="flex flex-wrap gap-3">
        <Button onClick={() => setAsking(true)}>{profile.has_pin ? t("pin.change") : t("pin.set")}</Button>
        {profile.has_pin && (
          <Button kind="quiet" busy={remove.isPending && t("pin.removing")} onClick={() => remove.mutate()}>
            {t("pin.remove")}
          </Button>
        )}
      </div>
      {remove.error && <Problem error={asError(remove.error)} />}
      {asking && (
        <PinDialog
          profile={profile}
          own={props.own}
          onClose={() => setAsking(false)}
          onSaved={() => {
            setAsking(false);
            changed(true);
            say(t("pin.savedSaid"));
          }}
        />
      )}
    </Section>
  );
}

function PinDialog(props: { profile: Profile; own: boolean; onClose: () => void; onSaved: () => void }) {
  const { t } = useTranslation("account");
  const [pin, setPin] = useState("");
  const [again, setAgain] = useState("");
  const [problems, setProblems] = useState<{ pin?: string; again?: string }>({});
  const save = useMutation({
    mutationFn: (value: string) =>
      call(api.PUT("/api/v1/profiles/{id}/pin", { params: { path: { id: props.profile.id } }, body: { pin: value } })),
    onSuccess: props.onSaved,
  });
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const form = event.currentTarget;
    const now = !/^\d{4,6}$/.test(pin) ? { pin: t("pin.digits") } : pin !== again ? { again: t("pin.noMatch") } : {};
    setProblems(now);
    if (now.pin || now.again) {
      requestAnimationFrame(() => form.querySelector<HTMLInputElement>("[aria-invalid=true]")?.focus());
      return;
    }
    save.mutate(pin);
  };
  const held = useHeldOpen(save.isPending, props.onClose);
  const digits = (text: string) => text.replace(/\D/g, "").slice(0, 6);
  const { name } = props.profile;
  return (
    <Dialog
      key={held.key}
      open
      onClose={held.onClose}
      editor={{ saving: save.isPending }}
      title={props.profile.has_pin ? t("pin.titleChange", { name }) : t("pin.titleSet", { name })}
      description={props.own ? t("pin.ownLine") : t("pin.otherLine", { name })}
    >
      <form noValidate onSubmit={submit} className="flex flex-col gap-4">
        <div className="grid gap-4 sm:grid-cols-2">
          <Field
            label={t("pin.new")}
            type="password"
            inputMode="numeric"
            autoComplete="off"
            className="font-mono"
            value={pin}
            autoFocus
            error={problems.pin ?? fieldError(save.error, "pin")}
            onChange={(event) => setPin(digits(event.target.value))}
          />
          <Field
            label={t("pin.again")}
            type="password"
            inputMode="numeric"
            autoComplete="off"
            className="font-mono"
            value={again}
            error={problems.again}
            onChange={(event) => setAgain(digits(event.target.value))}
          />
        </div>
        {save.error && !fieldError(save.error, "pin") && <Problem error={asError(save.error)} />}
        <div className="flex flex-wrap justify-end gap-3">
          <DialogCancel kind="quiet">{t("cancel")}</DialogCancel>
          <Button type="submit" kind="primary" busy={save.isPending && t("pin.saving")}>
            {t("pin.save")}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}
