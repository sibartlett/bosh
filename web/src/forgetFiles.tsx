// Forgetting a title's files that can't play, from its page, for
// administrators (scanning.md#finding-changes): those a scan found missing
// and those in a folder that's offline, a show's episodes' too. Asked
// first, saying how many files, that nothing on disk is touched, and what
// becomes of the title. The same verbs as Settings → Libraries' Forget.
import { useMutation, useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { api, call } from "./api";
import { count } from "./format";
import { awaitedKey } from "./queries";
import { AskFirst } from "./ui";

/** A title's files that can't play, for an administrator; nothing is asked for anyone else. */
export function unplayableQuery(work: string) {
  return {
    queryKey: ["work", work, "unplayable"],
    queryFn: () => call(api.GET("/api/v1/works/{id}/unplayable", { params: { path: { id: work } } })),
  };
}

/** How many of a title's files can't play: none until known, and always none for anyone but an administrator. */
export function useUnplayable(work: string, admin: boolean) {
  const found = useQuery({ ...unplayableQuery(work), enabled: admin, staleTime: 30_000 });
  const data = admin ? found.data : undefined;
  return { missing: data?.missing ?? 0, offline: data?.offline ?? 0, playable: data?.playable ?? 0 };
}

/** Files were forgotten, here or in Settings: the titles that had them, Home and the libraries' folders are read again. */
export function refreshForgotten(client: QueryClient) {
  for (const key of [["work"], ["show"], ["season"], ["home"], ["settings", "library"]])
    void client.invalidateQueries({ queryKey: key });
}

/** Asks before forgetting `work`'s files that can't play; `onDone` says what happened. */
export function ForgetFiles(props: {
  work: string;
  title: string;
  onClose: () => void;
  onDone: (said: string) => void;
}) {
  const { t } = useTranslation("work");
  const client = useQueryClient();
  const { missing, offline, playable } = useUnplayable(props.work, true);
  const total = missing + offline;
  const files = t("forget.files", { count: total, shown: count(total) });
  const forget = useMutation({
    mutationKey: awaitedKey(),
    mutationFn: () => call(api.POST("/api/v1/works/{id}/forget", { params: { path: { id: props.work } } })),
    onSuccess: (answer) => {
      refreshForgotten(client);
      props.onDone(t("forget.said", { files: t("forget.files", { count: answer.files, shown: count(answer.files) }) }));
    },
  });
  return (
    <AskFirst
      title={
        total === 0
          ? t("forget.none")
          : t(missing === 0 ? "forget.titleOffline" : offline === 0 ? "forget.titleMissing" : "forget.titleMixed", {
              count: total,
              shown: count(total),
            })
      }
      confirm={t("forget.confirm", { files })}
      busy={forget.isPending && t("forget.forgetting")}
      error={forget.error}
      over={total === 0}
      onConfirm={() => forget.mutate()}
      onCancel={() => {
        forget.reset();
        props.onClose();
      }}
    >
      {total === 0 ? (
        <p>{t("forget.unchanged", { title: props.title })}</p>
      ) : (
        <>
          <p>{t("forget.onlyReads")}</p>
          {offline > 0 && (
            <p>
              {t("forget.offline", {
                count: offline,
                files: t("forget.files", { count: offline, shown: count(offline) }),
              })}
            </p>
          )}
          {/* The heading doesn't name the title: this does, in every case. */}
          <p>{playable > 0 ? t("forget.stays", { title: props.title }) : t("forget.leaves", { title: props.title })}</p>
        </>
      )}
    </AskFirst>
  );
}
