// Setup's "Libraries" (specs/web.md#first-run-setup;
// mockups/web/signin.html, setupScreens.libraries): a kind and its
// folders, browsed on the server's computer with the one folder picker,
// as Settings → Libraries adds one; those added listed with their
// folders; more now, or later in Settings. Where the owner said Bosh runs
// in Docker, a plain note that it sees only what's mounted.
import { useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import type { Library } from "../api";
import { useSay } from "../settings/common";
import { libraryQuery, NewLibrary } from "../settings/LibrariesArea";
import { librariesQuery } from "../shell";
import { Lede, Panel, Title } from "../signin/Door";
import { Button, Icon, kindIcon, Notice, Problem, Skeleton } from "../ui";
import { keptWay } from "./FirstAccount";
import { SkipOnly, StepActions, type StepProps } from "./SetupPage";

export function LibrariesStep(props: StepProps) {
  const client = useQueryClient();
  const say = useSay();
  const libraries = useQuery(librariesQuery);
  const items = libraries.data?.items ?? [];
  // Each library's folders, for the list of those added.
  const details = useQueries({ queries: items.map((library) => libraryQuery(library.id)) });
  const [another, setAnother] = useState(false);
  const [added, setAdded] = useState<string | null>(null);
  const some = items.length > 0;
  const adding = !some || another;
  const docker = keptWay() === "docker";
  return (
    <Panel width="wider">
      <Title>{some ? "Your libraries" : "Add a library"}</Title>
      <Lede>
        {some
          ? "Bosh starts reading these as soon as they're added. You can add more now, or later in Settings."
          : "A library is a kind of media and the folders it's in. Start with one: you can add more now, or later in Settings."}
      </Lede>
      {props.notice}
      {added && (
        <Notice tone="good" title={added} className="mt-6" live={false} />
      )}
      {libraries.error && <Problem className="mt-6" error={libraries.error} retry={() => void libraries.refetch()} />}
      {libraries.error && !libraries.data && <SkipOnly skip={props.skip} />}
      {libraries.isPending && <Skeleton className="mt-8 h-40 w-full" />}
      {some && (
        <ul aria-label="Libraries added" className="mt-8 grid gap-2">
          {items.map((library, i) => (
            <li key={library.id} className="flex items-center gap-3 rounded-md bg-sunken px-4 py-3">
              <span className="grid size-10 shrink-0 place-items-center rounded-sm bg-tint-soft text-primary-soft">
                <Icon name={kindIcon(library.kind)} className="size-5" />
              </span>
              <span className="grid min-w-0">
                <span className="text-md font-semibold leading-snug">{library.name}</span>
                {details[i]?.data?.locations?.map((location) => (
                  <span key={location.id} className="font-mono text-sm break-all text-muted">
                    {location.root}
                  </span>
                ))}
              </span>
            </li>
          ))}
        </ul>
      )}
      {libraries.data && adding && (
        <div className="mt-8 flex flex-col gap-5">
          {docker && <DockerNote />}
          <NewLibrary
            onAdded={(library, said) => {
              // In the list at once, so the form that added it closes
              // rather than waiting, filled in, to be sent again.
              client.setQueryData(librariesQuery.queryKey, (list: { items: Library[] } | undefined) =>
                list && !list.items.some((l) => l.id === library.id)
                  ? { ...list, items: [...list.items, { id: library.id, name: library.name, kind: library.kind }] }
                  : list,
              );
              void client.invalidateQueries({ queryKey: librariesQuery.queryKey });
              setAnother(false);
              setAdded(said);
              say(said);
            }}
            onCancel={some ? () => setAnother(false) : undefined}
          />
          {!some && (
            <p className="flex flex-wrap items-baseline gap-x-3 gap-y-1 border-t border-line pt-4 text-sm text-muted">
              <button
                type="button"
                className="cursor-pointer py-2 text-base font-medium text-ink-soft underline underline-offset-[.2em] hover:text-accent"
                onClick={props.skip}
              >
                Skip for now
              </button>
              <span>Home stays empty until you add a library in Settings.</span>
            </p>
          )}
        </div>
      )}
      {some && !adding && (
        <form
          onSubmit={(event: FormEvent) => {
            event.preventDefault();
            props.next();
          }}
        >
          <StepActions main="Continue">
            <Button kind="secondary" icon="plus" className="min-h-12 rounded-full px-6 text-base max-wide:w-full" onClick={() => setAnother(true)}>
              Add another library
            </Button>
          </StepActions>
        </form>
      )}
    </Panel>
  );
}

/** Bosh in Docker sees only the folders mounted into its container. */
function DockerNote() {
  return (
    <Notice tone="trouble" title="Bosh runs in Docker, so it sees only the folders you mount into its container." live={false}>
      <p>
        If your media isn't listed, stop the container, add your media folder as a volume, then start it again and
        choose <code className="font-mono">/media</code> here. For example:
      </p>
      <code className="self-start rounded-xs bg-raised px-2 py-1 font-mono text-sm break-all">-v /path/to/media:/media:ro</code>
      <p>
        In Docker Compose, the same goes under <code className="font-mono">volumes:</code>.
      </p>
    </Notice>
  );
}
