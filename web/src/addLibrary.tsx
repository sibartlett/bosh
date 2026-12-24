// Adding a library (specs/web.md#first-run-setup): a name, a kind and a
// folder on the server's computer, chosen by browsing it. On Home for
// administrators for now; Settings → Libraries is its lasting place.
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { api, call, Failure } from "./api";
import { Button, Field, fieldsOf, FolderPicker, Problem, useErrorFocus } from "./ui";

/** The kinds of library, named by `common:libraryKinds`. */
const kinds = ["movies", "shows", "music", "audiobooks", "podcasts", "videos"] as const;

/** Add a library, opening to its form. `onForm` hears whether the form is open. */
export function AddLibrary({
  kind = "secondary",
  onForm,
}: {
  kind?: "primary" | "secondary";
  onForm?: (open: boolean) => void;
}) {
  const client = useQueryClient();
  const { t } = useTranslation(["shell", "common"]);
  const [open, setOpen] = useState(false);
  const [folder, setFolder] = useState<string | null>(null);
  useEffect(() => {
    onForm?.(open);
    return () => onForm?.(false);
  }, [open, onForm]);
  const add = useMutation({
    mutationFn: (fields: Record<string, string>) =>
      call(
        api.POST("/api/v1/libraries", {
          body: { name: fields.name ?? "", kind: fields.kind ?? "movies", locations: [{ root: folder ?? "" }] },
        }),
      ),
    onSuccess: () => {
      setOpen(false);
      setFolder(null);
      void client.invalidateQueries({ queryKey: ["libraries"] });
      void client.invalidateQueries({ queryKey: ["home"] });
    },
  });
  const [form] = useErrorFocus(add);
  if (!open) {
    return (
      <Button kind={kind} icon="plus" onClick={() => setOpen(true)}>
        {t("addLibrary.title")}
      </Button>
    );
  }
  const fields = add.error instanceof Failure ? add.error.fields : {};
  const submit = (event: FormEvent<HTMLFormElement>) => add.mutate(fieldsOf(event));
  return (
    <form
      ref={form}
      onSubmit={submit}
      aria-label={t("addLibrary.title")}
      className="flex w-full max-w-[34rem] flex-col gap-5 rounded-lg border border-line bg-raised p-6 text-left"
    >
      <h2 className="font-display text-heading">{t("addLibrary.title")}</h2>
      <fieldset disabled={add.isPending} className="flex flex-col gap-5">
        <Field label={t("addLibrary.name")} name="name" autoComplete="off" error={fields.name} />
        <Field label={t("addLibrary.kind")} name="kind">
          {(control) => (
            <select {...control} name="kind" defaultValue="movies">
              {kinds.map((kind) => (
                <option key={kind} value={kind}>
                  {t(`common:libraryKinds.${kind}`)}
                </option>
              ))}
            </select>
          )}
        </Field>
        <FolderPicker chosen={folder} onChoose={setFolder} error={fields.locations} />
        {add.error && !(add.error instanceof Failure && Object.keys(add.error.fields).length > 0) && (
          <Problem error={add.error} />
        )}
        <div className="flex flex-wrap gap-3">
          <Button type="submit" kind="primary" disabled={!folder} busy={add.isPending && t("addLibrary.adding")}>
            {t("addLibrary.add")}
          </Button>
          <Button
            onClick={() => {
              setOpen(false);
              setFolder(null);
              add.reset();
            }}
          >
            {t("addLibrary.cancel")}
          </Button>
        </div>
      </fieldset>
    </form>
  );
}
