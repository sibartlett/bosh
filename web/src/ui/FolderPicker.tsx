// The server's folders, one level at a time, to choose one from
// (DESIGN.md#mapping-to-the-stack): for a new library's folders, and one
// added to a library. The one picker in the client.
import { useQuery } from "@tanstack/react-query";
import { useId, useState } from "react";
import { Trans, useTranslation } from "react-i18next";
import { api, call } from "../api";
import { Button } from "./Button";
import { cx } from "./cx";
import { Icon } from "./Icon";
import { Problem } from "./Notice";

const row = "flex min-h-11 w-full cursor-pointer items-center gap-3 rounded-sm px-3 text-left hover:bg-well";

export function FolderPicker(props: {
  onChoose: (path: string) => void;
  /** What Use this folder says while the choice is sent. */
  busy?: string | false;
  /** The folder chosen so far, when the picker holds the choice. */
  chosen?: string | null;
  /** Why the choice was refused. */
  error?: string;
}) {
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
  const { t } = useTranslation("ui");
  const folders = useQuery({
    queryKey: ["folders", path ?? ""],
    queryFn: () => call(api.GET("/api/v1/folders", { params: { query: path === undefined ? {} : { path } } })),
  });
  const here = folders.data?.path ?? null;
  return (
    <section
      aria-labelledby={`${id}-h`}
      aria-describedby={props.error ? `${id}-e` : undefined}
      className={cx("flex flex-col gap-2 rounded-md border bg-paper p-3", props.error ? "border-danger" : "border-line-control")}
    >
      {props.chosen !== undefined && (
        <p className="text-sm font-semibold text-ink-soft">
          <Trans
            t={t}
            i18nKey="folders.chosen"
            components={{ folder: <strong className="font-mono font-normal text-ink">{props.chosen ?? t("folders.noneChosen")}</strong> }}
          />
        </p>
      )}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <p id={`${id}-h`} className="text-sm text-ink-soft">
          <Trans t={t} i18nKey="folders.here" components={{ folder: <span className="font-mono text-ink">{here ?? t("folders.top")}</span> }} />
        </p>
        {here && (
          <Button kind="secondary" busy={props.busy} onClick={() => props.onChoose(here)}>
            {t("folders.use")}
          </Button>
        )}
      </div>
      {folders.error && (
        <>
          <Problem error={folders.error} retry={() => void folders.refetch()} />
          {before.length > 0 && (
            <Button kind="secondary" icon="left" className="self-start" onClick={goBack}>
              {t("folders.goBack")}
            </Button>
          )}
        </>
      )}
      <ul className="max-h-72 overflow-y-auto">
        {here !== null && (
          <li>
            <button type="button" className={row} onClick={() => open(folders.data?.parent ?? undefined)}>
              <Icon name="up" className="size-5 text-muted" />
              {t("folders.up")}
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
      {folders.data && folders.data.items.length === 0 && <p className="text-sm text-muted">{t("folders.none")}</p>}
      {folders.data?.more && <p className="text-sm text-muted">{t("folders.more")}</p>}
      {props.error && (
        <span id={`${id}-e`} role="alert" className="flex items-start gap-1.5 text-sm text-danger">
          <Icon name="alert" className="mt-px size-4" />
          {props.error}
        </span>
      )}
    </section>
  );
}
