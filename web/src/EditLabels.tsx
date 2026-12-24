import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { api, call, type WorkDetail, workQuery } from "./api";
import { inTurn } from "./askedAs";
import { labelsQuery } from "./limits/labelData";
import { hasLabel, LABEL_AT_MOST, LABELS_AT_MOST, sameLabel } from "./limits/labelNames";
import { announce, Dialog, DialogCancel, DialogFoot, DialogSave, Field, Problem } from "./ui";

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
  // The page may have been open a while: its labels are read again. Only
  // what's ticked and unticked here is kept, over the labels the title has
  // now, so saving doesn't undo another administrator's change.
  useEffect(
    () => void client.invalidateQueries({ queryKey: workQuery(work.id).queryKey, exact: true }),
    [client, work.id],
  );
  const [ticks, setTicks] = useState<ReadonlyMap<string, boolean>>(new Map());
  const [name, setName] = useState("");
  // Those on the title as it opened stay first, and one ticked stays though the server's list drops it.
  const [original] = useState(labels);
  const choices = useMemo(
    () =>
      [...(available.data?.items ?? []), ...labels, ...ticks.keys()].reduce(
        (all, label) => (hasLabel(all, label) ? all : [...all, label]),
        original,
      ),
    [original, available.data, labels, ticks],
  );
  const trimmed = name.trim();
  /** What's ticked and typed here, over the labels the title has, `had`. */
  const asked = (had: string[]) => {
    const all = [...choices, ...had.filter((label) => !hasLabel(choices, label))];
    const next = all.filter((label) => ticks.get(label) ?? hasLabel(had, label));
    if (trimmed && !hasLabel(next, trimmed)) next.push(all.find((label) => sameLabel(label, trimmed)) ?? trimmed);
    return next;
  };
  const save = useMutation({
    mutationFn: () =>
      inTurn([
        async () => {
          const [now, known] = await Promise.all([
            client.fetchQuery({ ...workQuery(work.id), staleTime: 0 }),
            client.ensureQueryData(labelsQuery).catch(() => ({ items: [] as string[] })),
          ]);
          // A label typed before the server's list came takes its spelling there too.
          return asked(now.labels ?? []).map((label) =>
            known.items.includes(label) ? label : (known.items.find((other) => sameLabel(other, label)) ?? label),
          );
        },
        (labels) => call(api.PUT("/api/v1/works/{id}/labels", { params: { path: { id: work.id } }, body: { labels } })),
      ]),
    onSuccess: async ({ items }) => {
      // A read already on its way may have the labels as they were.
      await client.cancelQueries({ queryKey: workQuery(work.id).queryKey, exact: true });
      client.setQueryData<WorkDetail>(workQuery(work.id).queryKey, (old) => old && { ...old, labels: items });
      void client.invalidateQueries({ queryKey: labelsQuery.queryKey, refetchType: "none" });
      void client.invalidateQueries({ queryKey: ["limits"] });
      close();
      announce(t("labels.saved", { title: work.title }));
    },
  });
  const next = asked(labels);
  const changed = next.length !== labels.length || next.some((label) => !hasLabel(labels, label));
  // A merge can leave more than 50. Removing labels must still be possible.
  const error = /\p{Cc}/u.test(trimmed)
    ? t("labels.control")
    : [...trimmed].length > LABEL_AT_MOST
      ? t("labels.long", { most: LABEL_AT_MOST })
      : next.length > LABELS_AT_MOST && next.some((label) => !hasLabel(labels, label))
        ? t("labels.limit")
        : undefined;
  const canSave = changed && !error && !save.isPending;
  // The fields can't have focus while it saves: refused, it goes back to the one it was sent from.
  const from = useRef<Element | null>(null);
  useEffect(() => {
    if (save.isError && from.current instanceof HTMLElement && document.activeElement !== from.current)
      from.current.focus();
  }, [save.isError]);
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
          if (!canSave) return;
          from.current = document.activeElement;
          save.mutate();
        }}
      >
        {available.error && <Problem error={available.error} retry={() => void available.refetch()} />}
        <fieldset disabled={save.isPending}>
          {choices.map((label) => (
            <label key={label} className="flex min-h-11 items-center gap-3 [overflow-wrap:anywhere]">
              <input
                className="size-5 shrink-0 accent-primary"
                type="checkbox"
                checked={ticks.get(label) ?? hasLabel(labels, label)}
                onChange={(event) => setTicks(new Map(ticks).set(label, event.target.checked))}
              />
              <bdi>{label}</bdi>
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
          <DialogSave ready={changed && !error} busy={save.isPending && t("saving")}>
            {t("save")}
          </DialogSave>
        </DialogFoot>
      </form>
    </Dialog>
  );
}
