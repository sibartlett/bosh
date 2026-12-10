// Renaming a device (DESIGN.md#downloads, Renaming a device): from the
// Downloads page and from a Download menu where two devices share a name.
import { useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { api, call } from "../api";
import { announce, Button, Dialog, DialogCancel, Field, Problem } from "../ui";
import { longName, type DownloadDevice } from "./data";

/**
 * Renaming a device: the name chosen is kept by the server, so the
 * device's own, sent at each check-in, doesn't replace it. Empty, it goes
 * back to the device's own.
 */
export function RenameDevice(props: {
  device: DownloadDevice;
  devices: DownloadDevice[] | undefined;
  self?: boolean;
  onDone: () => void;
}) {
  const { t } = useTranslation("downloads");
  const client = useQueryClient();
  const d = props.device;
  const before = longName(d.id, props.devices);
  const [name, setName] = useState(d.name);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<Error | null>(null);
  const save = async (to: string) => {
    const next = to.trim().replace(/\s+/g, " ");
    if (next === d.name || (!next && d.name === d.own_name)) return props.onDone();
    setBusy(true);
    setProblem(null);
    try {
      const saved = await call(
        api.PATCH("/api/v1/devices/{id}", { params: { path: { id: d.id } }, body: { name: next || null } }),
      );
      await client.invalidateQueries({ queryKey: ["downloads"] });
      props.onDone();
      announce(
        saved.name === saved.own_name
          ? t("device.ownAgain", { before })
          : t("device.renamed", { before, name: saved.name }),
      );
    } catch (error) {
      setProblem(error as Error);
      setBusy(false);
    }
  };
  return (
    <Dialog
      open
      narrow
      onClose={props.onDone}
      title={props.self ? t("device.renameThis") : t("device.renameTitle", { name: before })}
      editor={{ dirty: name !== d.name, saving: busy }}
    >
      <form
        className="flex flex-col gap-4"
        noValidate
        onSubmit={(event) => {
          event.preventDefault();
          void save(name);
        }}
      >
        <Field
          label={t("device.name")}
          value={name}
          maxLength={40}
          autoComplete="off"
          placeholder={d.own_name}
          required={false}
          onChange={(event) => setName(event.target.value)}
          autoFocus
          onFocus={(event) => event.target.select()}
        />
        {d.name !== d.own_name && (
          <p>
            <button type="button" className="dl-small-button" disabled={busy} onClick={() => void save("")}>
              {t("device.useOwn", { own: d.own_name })}
            </button>
          </p>
        )}
        {problem && <Problem error={problem} />}
        <div className="flex flex-wrap items-center justify-end gap-3">
          <DialogCancel>{t("cancel")}</DialogCancel>
          <Button kind="primary" type="submit" busy={busy ? t("device.saving") : false}>
            {t("device.save")}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}
