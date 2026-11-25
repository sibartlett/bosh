// The server's folders, one level at a time, to choose one from: for a
// new library's folders and one added to a library.
import { useQuery } from "@tanstack/react-query";
import { useId, useState } from "react";
import { api, call } from "../api";
import { Button, Icon, Problem } from "../ui";

const row = "flex min-h-11 w-full cursor-pointer items-center gap-3 rounded-sm px-3 text-left hover:bg-well";

export function FolderPicker({ onChoose, busy }: { onChoose: (path: string) => void; busy?: string | false }) {
  const [path, setPath] = useState<string | undefined>(undefined);
  // Where it was before: a folder that can't be read is left the way it came.
  const [before, setBefore] = useState<(string | undefined)[]>([]);
  const open = (next: string | undefined) => {
    setBefore((was) => [...was, path]);
    setPath(next);
  };
  const goBack = () => {
    setPath(before.at(-1));
    setBefore((was) => was.slice(0, -1));
  };
  const id = useId();
  const folders = useQuery({
    queryKey: ["folders", path ?? ""],
    queryFn: () => call(api.GET("/api/v1/folders", { params: { query: path === undefined ? {} : { path } } })),
  });
  const here = folders.data?.path ?? null;
  return (
    <section aria-labelledby={`${id}-h`} className="flex flex-col gap-2 rounded-md border border-line-control bg-paper p-3">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <p id={`${id}-h`} className="text-sm text-ink-soft">
          Folders on the server: <span className="font-mono text-ink">{here ?? "the top"}</span>
        </p>
        {here && (
          <Button kind="secondary" busy={busy} onClick={() => onChoose(here)}>
            Use this folder
          </Button>
        )}
      </div>
      {folders.error && (
        <>
          <Problem error={folders.error} retry={() => void folders.refetch()} />
          {path !== undefined && (
            <Button kind="secondary" icon="left" className="self-start" onClick={goBack}>
              Go back
            </Button>
          )}
        </>
      )}
      <ul className="max-h-72 overflow-y-auto">
        {here !== null && (
          <li>
            <button type="button" className={row} onClick={() => open(folders.data?.parent ?? undefined)}>
              <Icon name="up" className="size-5 text-muted" />
              Up
            </button>
          </li>
        )}
        {folders.data?.items.map((folder) => (
          <li key={folder.path}>
            <button type="button" className={row} onClick={() => open(folder.path)}>
              <Icon name="libraries" className="size-5 text-muted" />
              {folder.name}
            </button>
          </li>
        ))}
      </ul>
      {folders.data && folders.data.items.length === 0 && <p className="text-sm text-muted">No folders in here.</p>}
      {folders.data?.more && <p className="text-sm text-muted">There are more folders than are shown here.</p>}
    </section>
  );
}
