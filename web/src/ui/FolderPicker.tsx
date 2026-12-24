// The server's folders, one level at a time, to choose one from
// (DESIGN.md#folder-picker): for a new library's folders, one added to a
// library, and a Plex library's folder when moving in. The one picker in
// the client. Closed, it shows the choice and a button that opens it in
// place; choosing, Cancel or Esc closes it, and focus goes back to the button.
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useRef, useState, type KeyboardEvent } from "react";
import { Trans, useTranslation } from "react-i18next";
import { api, ASKS, call, Failure } from "../api";
import { Button } from "./Button";
import { cx } from "./cx";
import { Icon } from "./Icon";
import { Problem } from "./Notice";
import { Spinner } from "./Spinner";

// The ring is inside: the list scrolls, and would cut one drawn round the row.
const row =
  "ring-inside flex min-h-11 w-full cursor-pointer items-center gap-3 rounded-sm px-3 text-left hover:bg-well";

type Listing = Awaited<ReturnType<typeof listFolders>>;

/** Browsing is the person asking: a lapsed confirmation asks for the password, wherever the picker is. */
function listFolders(path: string | undefined) {
  return call(
    api.GET("/api/v1/folders", { params: { query: path === undefined ? {} : { path } }, headers: { [ASKS]: "1" } }),
  );
}

/** The folders above `path`, deepest first, short of the top. */
export function parentsOf(path: string): string[] {
  const parts = path.split("/").filter(Boolean);
  if (!path.startsWith("/")) return [];
  return parts.slice(0, -1).map((_, i, all) => `/${all.slice(0, all.length - i).join("/")}`);
}

export function FolderPicker(props: {
  onEmptyRoot?: (empty: boolean) => void;
  onChoose: (path: string) => void;
  /** What the button says while the choice is sent. */
  busy?: string | false;
  /** The folder chosen so far, when the picker holds the choice. */
  chosen?: string | null;
  /** Why the choice was refused. */
  error?: string;
  /** The id of what says why, where that's said elsewhere. */
  errorId?: string;
  /** What the opened picker is called; Choose a folder if not said. */
  label?: string;
  buttonLabel?: string;
  /** A folder to start near: its deepest parent that's there, else the top. */
  near?: string;
  /** Closed without a choice. */
  onCancel?: () => void;
}) {
  const { t } = useTranslation("ui");
  const id = useId();
  const [open, setOpen] = useState(false);
  const button = useRef<HTMLButtonElement>(null);
  const refocus = useRef(false);
  useEffect(() => {
    if (!open && refocus.current) {
      refocus.current = false;
      button.current?.focus();
    }
  }, [open]);
  const close = () => {
    refocus.current = true;
    setOpen(false);
  };
  const holds = props.chosen !== undefined;
  const described =
    [holds ? `${id}-c` : null, props.error ? `${id}-e` : props.errorId].filter(Boolean).join(" ") || undefined;
  return (
    <div className="flex flex-col gap-2">
      <div
        className={cx(
          "flex flex-wrap items-center gap-3",
          holds && "min-h-12 rounded-md border bg-paper py-1.5 pr-1.5 pl-3",
          holds && (props.error ? "border-danger" : "border-line-control"),
        )}
      >
        {holds && (
          <p id={`${id}-c`} className="flex min-w-0 flex-1 items-center gap-2 text-base">
            <Icon name="libraries" className="size-5 shrink-0 text-muted" />
            {props.chosen ? (
              <span className="font-mono text-sm break-all text-ink">{props.chosen}</span>
            ) : (
              <span className="text-muted">{t("folders.noneChosen")}</span>
            )}
          </p>
        )}
        <Button
          ref={button}
          kind="secondary"
          className={cx(!holds && "self-start")}
          aria-expanded={open}
          aria-controls={open ? `${id}-p` : undefined}
          aria-describedby={described}
          data-in-error={props.error || props.errorId ? "" : undefined}
          aria-disabled={props.busy ? true : undefined}
          onClick={() => {
            if (props.busy) return;
            if (!open) return setOpen(true);
            close();
            props.onCancel?.();
          }}
        >
          {props.chosen ? t("folders.change") : (props.buttonLabel ?? t("folders.choose"))}
        </Button>
        {/* Where a choice is sent, mounted while idle too, so what it says as it fills is heard. */}
        {props.busy !== undefined && (
          <span role="status" className={cx("flex items-center gap-2 text-sm text-ink-soft", !props.busy && "sr-only")}>
            {props.busy && (
              <>
                <Spinner />
                {props.busy}
              </>
            )}
          </span>
        )}
      </div>
      {props.error && (
        <span id={`${id}-e`} role="alert" className="flex items-start gap-1.5 text-sm text-danger">
          <Icon name="alert" className="mt-px size-4" />
          {props.error}
        </span>
      )}
      {open && (
        <Browser
          onEmptyRoot={props.onEmptyRoot}
          id={`${id}-p`}
          label={props.label ?? t("folders.title")}
          near={props.near}
          onChoose={(path) => {
            close();
            props.onChoose(path);
          }}
          onCancel={() => {
            close();
            props.onCancel?.();
          }}
        />
      )}
    </div>
  );
}

/** Where to start: the deepest parent of `near` that can be listed, else the top. */
function useStart(near: string | undefined) {
  const client = useQueryClient();
  return useQuery({
    queryKey: ["folders-near", near ?? ""],
    enabled: near !== undefined,
    staleTime: 0,
    gcTime: 0,
    // Looked for as the picker opens, never again by itself: it may ask for the password.
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
    queryFn: async (): Promise<string | null> => {
      for (const path of parentsOf(near ?? "")) {
        try {
          const listed: Listing = await listFolders(path);
          client.setQueryData(["folders", path], listed);
          return path;
        } catch (error) {
          // Refused for confirming (and cancelled): the same answer one up, so it's the answer.
          if (error instanceof Failure && error.code === "confirmation_required") throw error;
          // Not here: one up.
        }
      }
      return null;
    },
  });
}

function Browser(props: {
  id: string;
  label: string;
  near?: string;
  onEmptyRoot?: (empty: boolean) => void;
  onChoose: (path: string) => void;
  onCancel: () => void;
}) {
  const { t } = useTranslation("ui");
  const start = useStart(props.near);
  const panel = useRef<HTMLElement>(null);
  const finding = props.near !== undefined && start.isPending;
  // The password asked for and cancelled: said, with Try again, rather than asked again for the top.
  const refused = start.error instanceof Failure && start.error.code === "confirmation_required" ? start.error : null;
  // On opening; and once the start is found, if focus went with the loading
  // row's Cancel, never taking it from somewhere else.
  const opened = useRef(false);
  useEffect(() => {
    const here = document.activeElement;
    if (!opened.current || here === document.body || panel.current?.contains(here)) panel.current?.focus();
    opened.current = true;
  }, [finding]);
  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key !== "Escape") return;
    // Only the picker closes, not a dialog it's in.
    event.preventDefault();
    event.stopPropagation();
    props.onCancel();
  };
  return (
    <section
      ref={panel}
      id={props.id}
      tabIndex={-1}
      data-nav-dismiss=""
      aria-label={props.label}
      onKeyDown={onKeyDown}
      className="flex flex-col gap-2 rounded-md border border-line-control bg-paper p-3"
    >
      {finding ? (
        <div className="flex items-center justify-between gap-3">
          <Spinner />
          <Button kind="quiet" onClick={props.onCancel}>
            {t("folders.cancel")}
          </Button>
        </div>
      ) : refused ? (
        <div className="flex items-center justify-between gap-3">
          <Problem error={refused} retry={() => void start.refetch()} />
          <Button kind="quiet" onClick={props.onCancel}>
            {t("folders.cancel")}
          </Button>
        </div>
      ) : (
        <Folders
          onEmptyRoot={props.onEmptyRoot}
          start={start.data ?? undefined}
          onChoose={props.onChoose}
          onCancel={props.onCancel}
          // The picker stays where it is on the page.
          onMove={() => panel.current?.focus({ preventScroll: true })}
        />
      )}
    </section>
  );
}

function Folders(props: {
  start?: string;
  onEmptyRoot?: (empty: boolean) => void;
  onChoose: (path: string) => void;
  onCancel: () => void;
  onMove: () => void;
}) {
  const { t } = useTranslation("ui");
  const [path, setPath] = useState<string | undefined>(props.start);
  // Where it was before: a folder that can't be read is left the way it came.
  const [before, setBefore] = useState<(string | undefined)[]>([]);
  // The next folder's list, and what's said under it, keep the last one's height until
  // it's read: a page that got shorter meanwhile would scroll up under the person.
  const list = useRef<HTMLDivElement>(null);
  const [height, setHeight] = useState<number>();
  // The row pressed goes with the list it was in: focus stays in the
  // picker, so Esc still closes it and the arrows start from there.
  const open = (next: string | undefined) => {
    setHeight(list.current?.offsetHeight);
    setBefore((was) => [...was, path]);
    setPath(next);
    props.onMove();
  };
  const goBack = () => {
    setPath(before.at(-1));
    setBefore((was) => was.slice(0, -1));
    props.onMove();
  };
  // Read as the person opens the picker or a folder (asking, where it must),
  // never again by itself: coming back to the window doesn't ask.
  const folders = useQuery({
    queryKey: ["folders", path ?? ""],
    queryFn: () => listFolders(path),
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
  });
  const here = folders.data?.path ?? null;
  const { onEmptyRoot } = props;
  const emptyRoot = path === undefined && folders.data?.items.length === 0;
  useEffect(() => {
    onEmptyRoot?.(emptyRoot);
  }, [emptyRoot, onEmptyRoot]);
  return (
    <>
      <div className="flex flex-wrap items-center justify-between gap-3">
        <p className="text-sm text-ink-soft">
          <Trans
            t={t}
            i18nKey="folders.here"
            components={{ folder: <span className="font-mono text-ink">{here ?? t("folders.top")}</span> }}
          />
        </p>
        <div className="flex flex-wrap gap-2">
          {here && (
            <Button kind="secondary" onClick={() => props.onChoose(here)}>
              {t("folders.use")}
            </Button>
          )}
          <Button kind="quiet" onClick={props.onCancel}>
            {t("folders.cancel")}
          </Button>
        </div>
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
      <div ref={list} className="flex flex-col gap-2" style={folders.isPending ? { minHeight: height } : undefined}>
        <ul key={path ?? ""} className="max-h-72 overflow-y-auto">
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
      </div>
    </>
  );
}
