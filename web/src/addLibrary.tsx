// Adding a library (specs/web.md#first-run-setup): a name, a kind and a
// folder on the server's computer, chosen by browsing it. On Home for
// administrators for now; Settings → Libraries is its lasting place.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { api, call, Failure } from "./api";
import { Button, cx, Field, fieldsOf, Icon, Problem } from "./ui";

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
        <Folders chosen={folder} onChoose={setFolder} error={fields.locations} />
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

const folderRow = "flex min-h-11 w-full cursor-pointer items-center gap-3 rounded-sm px-3 text-left hover:bg-well";

/** The server's folders, one level at a time, to choose one from. */
function Folders({ chosen, onChoose, error }: { chosen: string | null; onChoose: (path: string) => void; error?: string }) {
  const [path, setPath] = useState<string | undefined>(undefined);
  const folders = useQuery({
    queryKey: ["folders", path ?? ""],
    queryFn: () => call(api.GET("/api/v1/folders", { params: { query: path === undefined ? {} : { path } } })),
  });
  return (
    <section aria-label="Folder" className="flex flex-col gap-2">
      <p className="text-sm font-semibold text-ink-soft">
        Folder: <strong className="font-mono font-normal text-ink">{chosen ?? "none chosen yet"}</strong>
      </p>
      <p className="flex flex-wrap items-center gap-3 text-sm text-muted">
        <span>
          Looking in <span className="font-mono">{folders.data?.path ?? "the top"}</span>
        </span>
        {folders.data?.path && (
          <Button onClick={() => onChoose(folders.data?.path ?? "")}>Use this folder</Button>
        )}
      </p>
      {folders.error && <Problem error={folders.error} />}
      <ul className={cx("max-h-72 overflow-y-auto rounded-sm border bg-paper p-1", error ? "border-danger" : "border-line-control")}>
        {folders.data && folders.data.path !== null && (
          <li>
            <button type="button" className={folderRow} onClick={() => setPath(folders.data?.parent ?? undefined)}>
              <Icon name="up" className="size-5 text-muted" />
              Up
            </button>
          </li>
        )}
        {folders.data?.items.map((folder) => (
          <li key={folder.path}>
            <button type="button" className={folderRow} onClick={() => setPath(folder.path)}>
              <Icon name="libraries" className="size-5 text-muted" />
              {folder.name}
            </button>
          </li>
        ))}
      </ul>
      {folders.data?.more && <p className="text-sm text-muted">There are more folders than are shown here.</p>}
      {error && (
        <span role="alert" className="flex items-start gap-1.5 text-sm text-danger">
          <Icon name="alert" className="mt-px size-4" />
          {error}
        </span>
      )}
    </section>
  );
}
