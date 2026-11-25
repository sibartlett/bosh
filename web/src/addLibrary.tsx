// Adding a library (specs/web.md#first-run-setup): a name, a kind and a
// folder on the server's computer, chosen by browsing it. On Home for
// administrators for now; Settings → Libraries is its lasting place.
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { api, call, Failure } from "./api";
import { Button, Field, fieldsOf, FolderPicker, Problem } from "./ui";

const kinds = [
  ["movies", "Movies"],
  ["shows", "TV shows"],
  ["music", "Music"],
  ["audiobooks", "Audiobooks"],
  ["podcasts", "Podcasts"],
  ["videos", "Home videos"],
] as const;

/** Add a library, opening to its form. */
export function AddLibrary({ kind = "secondary" }: { kind?: "primary" | "secondary" }) {
  const client = useQueryClient();
  const [open, setOpen] = useState(false);
  const [folder, setFolder] = useState<string | null>(null);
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
  if (!open) {
    return (
      <Button kind={kind} icon="plus" onClick={() => setOpen(true)}>
        Add a library
      </Button>
    );
  }
  const fields = add.error instanceof Failure ? add.error.fields : {};
  const submit = (event: FormEvent<HTMLFormElement>) => add.mutate(fieldsOf(event));
  return (
    <form
      onSubmit={submit}
      aria-label="Add a library"
      className="flex w-full max-w-[34rem] flex-col gap-5 rounded-lg border border-line bg-raised p-6 text-left"
    >
      <h2 className="font-display text-heading">Add a library</h2>
      <fieldset disabled={add.isPending} className="flex flex-col gap-5">
        <Field label="Name" name="name" autoComplete="off" error={fields.name} />
        <Field label="Kind" name="kind">
          {(control) => (
            <select {...control} name="kind" defaultValue="movies">
              {kinds.map(([kind, label]) => (
                <option key={kind} value={kind}>
                  {label}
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
          <Button type="submit" kind="primary" disabled={!folder} busy={add.isPending && "Adding…"}>
            Add
          </Button>
          <Button
            onClick={() => {
              setOpen(false);
              setFolder(null);
              add.reset();
            }}
          >
            Cancel
          </Button>
        </div>
      </fieldset>
    </form>
  );
}
