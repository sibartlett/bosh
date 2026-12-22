import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { api, call, type WorkDetail, workQuery } from "./api";
import { hasLabel, LABELS_AT_MOST, labelsQuery, sameLabel } from "./limits/labelData";
import { announce, Button, Dialog, DialogCancel, DialogFoot, Field, Problem } from "./ui";

type Props = { work: WorkDetail; labels: string[] };

export function EditLabels(props: Props) {
  const { t } = useTranslation("work");
  const [open, setOpen] = useState(false);
  return (
    <>
      <button type="button" onClick={() => setOpen(true)}>
        {props.labels.length ? t("labels.edit") : t("labels.add")}
      </button>
      {open && <LabelDialog {...props} close={() => setOpen(false)} />}
    </>
  );
}

function LabelDialog({ work, labels, close }: Props & { close: () => void }) {
  const { t } = useTranslation("work");
  const client = useQueryClient();
  const available = useQuery(labelsQuery);
  const [original] = useState(labels);
  const [selected, setSelected] = useState(original);
  const [name, setName] = useState("");
  const choices = useMemo(
    () => [...original, ...(available.data?.items ?? []).filter((label) => !hasLabel(original, label))],
    [original, available.data],
  );
  const save = useMutation({
    mutationFn: (labels: string[]) =>
      call(api.PUT("/api/v1/works/{id}/labels", { params: { path: { id: work.id } }, body: { labels } })),
    onSuccess: ({ items }) => {
      client.setQueryData<WorkDetail>(workQuery(work.id).queryKey, (old) => old && { ...old, labels: items });
      void client.invalidateQueries({ queryKey: labelsQuery.queryKey, refetchType: "none" });
      void client.invalidateQueries({ queryKey: ["limits"] });
      close();
      announce(t("labels.saved", { title: work.title }));
    },
  });
  const trimmed = name.trim();
  const next = choices.filter((label) => selected.includes(label));
  if (trimmed && !hasLabel(next, trimmed)) next.push(choices.find((label) => sameLabel(label, trimmed)) ?? trimmed);
  const changed = next.length !== original.length || next.some((label, i) => label !== original[i]);
  // A merge can leave more than 50. Removing labels must still be possible.
  const error = /\p{Cc}/u.test(trimmed)
    ? t("labels.control")
    : [...trimmed].length > 50
      ? t("labels.long")
      : next.length > LABELS_AT_MOST && next.some((label) => !original.includes(label))
        ? t("labels.limit")
        : undefined;
  const canSave = changed && !error && !save.isPending;
  return (
    <Dialog
      open
      narrow
      title={t("labels.title", { title: work.title })}
      description={t("labels.warning")}
      onClose={close}
      editor={{ dirty: false, saving: save.isPending }}
    >
      <form
        className="flex flex-col gap-4"
        onSubmit={(event) => {
          event.preventDefault();
          if (canSave) save.mutate(next);
        }}
      >
        {available.error && <Problem error={available.error} retry={() => void available.refetch()} />}
        <fieldset disabled={save.isPending}>
          {choices.map((label) => (
            <label key={label} className="flex min-h-11 items-center gap-3 [overflow-wrap:anywhere]">
              <input
                className="size-5 shrink-0 accent-primary"
                type="checkbox"
                checked={selected.includes(label)}
                onChange={(event) =>
                  setSelected(event.target.checked ? [...selected, label] : selected.filter((item) => item !== label))
                }
              />
              {label}
            </label>
          ))}
          <Field
            label={t("labels.new")}
            autoComplete="off"
            required={false}
            value={name}
            onChange={(event) => setName(event.target.value)}
            error={error}
          />
        </fieldset>
        {save.error && <Problem error={save.error} />}
        <DialogFoot sticky>
          <DialogCancel>{t("cancel")}</DialogCancel>
          <Button kind="primary" type="submit" aria-disabled={!canSave} busy={save.isPending && t("saving")}>
            {t("save")}
          </Button>
        </DialogFoot>
      </form>
    </Dialog>
  );
}
