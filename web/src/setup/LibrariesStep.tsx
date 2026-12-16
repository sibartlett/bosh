// Setup's "Libraries" (specs/web.md#first-run-setup;
// mockups/web/signin.html, setupScreens.libraries): a kind and its
// folders, browsed on the server's computer with the one folder picker,
// as Settings → Libraries adds one; those added listed with their
// folders; more now, or later in Settings. Where the server runs in
// Docker, a plain note that it sees only what's mounted.
import { useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { Trans, useTranslation } from "react-i18next";
import type { Library } from "../api";
import { useSay } from "../settings/common";
import { scanKinds } from "../scanKinds";
import { libraryQuery, NewLibrary } from "../settings/LibrariesArea";
import { librariesQuery } from "../shell";
import { Lede, Panel, Title } from "../signin/Door";
import { Button, Icon, kindIcon, Notice, Problem, Skeleton } from "../ui";
import { setupProgressQuery } from "./progress";
import { SkipOnly, StepActions, type StepProps } from "./SetupPage";

export function LibrariesStep(props: StepProps) {
  const client = useQueryClient();
  const { t } = useTranslation("setup");
  const say = useSay();
  const libraries = useQuery(librariesQuery);
  const items = libraries.data?.items ?? [];
  // Each library's folders, for the list of those added.
  const details = useQueries({ queries: items.map((library) => libraryQuery(library.id)) });
  const [another, setAnother] = useState(false);
  const [added, setAdded] = useState<string | null>(null);
  const some = items.length > 0;
  const adding = !some || another;
  const docker = useQuery(setupProgressQuery).data?.docker === true;
  return (
    <Panel width="wider">
      <Title>{some ? t("libraries.titleSome") : t("libraries.titleNone")}</Title>
      <Lede>{some ? t("libraries.ledeSome") : t("libraries.ledeNone")}</Lede>
      {props.notice}
      {added && <Notice tone="good" title={added} className="mt-6" live={false} />}
      {libraries.error && <Problem className="mt-6" error={libraries.error} retry={() => void libraries.refetch()} />}
      {libraries.error && !libraries.data && <SkipOnly skip={props.skip} />}
      {libraries.isPending && <Skeleton className="mt-8 h-40 w-full" />}
      {some && (
        <ul aria-label={t("libraries.added")} className="mt-8 grid gap-2">
          {items.map((library, i) => (
            <li key={library.id} className="flex items-center gap-3 rounded-md bg-sunken px-4 py-3">
              <span className="grid size-10 shrink-0 place-items-center rounded-sm bg-tint-soft text-primary-soft">
                <Icon name={kindIcon(library.kind)} className="size-5" />
              </span>
              <span className="grid min-w-0">
                <span className="text-md leading-snug font-semibold">{library.name}</span>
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
          <NewLibrary
            choices={scanKinds(libraries.data)}
            folderHelp={docker ? { label: t("libraries.docker.help"), content: <DockerNote /> } : undefined}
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
                className="cursor-pointer py-2 text-base font-medium text-ink-soft underline underline-offset-[.2em] hover:text-accent pointer-coarse:min-h-[44px]"
                onClick={props.skip}
              >
                {t("skipForNow")}
              </button>
              <span>{t("libraries.emptyHome")}</span>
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
          <StepActions main={t("libraries.continue")}>
            <Button
              kind="secondary"
              icon="plus"
              className="min-h-12 rounded-full px-6 text-base max-wide:w-full"
              onClick={() => setAnother(true)}
            >
              {t("libraries.another")}
            </Button>
          </StepActions>
        </form>
      )}
    </Panel>
  );
}

/** A volume to mount, as Docker takes it: the same in every language. */
const mountExample = "-v /path/to/media:/media:ro";
/** Where the volume is in the container, and Compose's key for volumes: the same in every language too. */
const mountedAt = "/media";
const composeKey = "volumes:";

/** Bosh in Docker sees only the folders mounted into its container. */
function DockerNote() {
  const { t } = useTranslation("setup");
  const code = "font-mono";
  return (
    <Notice tone="trouble" title={t("libraries.docker.title")} live={false}>
      <p>
        <Trans
          t={t}
          i18nKey="libraries.docker.mount"
          components={{ media: <code className={code}>{mountedAt}</code> }}
        />
      </p>
      <code className="self-start rounded-xs bg-raised px-2 py-1 font-mono text-sm break-all">{mountExample}</code>
      <p>
        <Trans
          t={t}
          i18nKey="libraries.docker.compose"
          components={{ volumes: <code className={code}>{composeKey}</code> }}
        />
      </p>
    </Notice>
  );
}
