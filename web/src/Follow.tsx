import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { api, call } from "./api";
import { useEpisodeAlerts } from "./notices";
import { BareButton, Icon, type Note } from "./ui";

export function Follow({
  id,
  following,
  notify,
  close,
}: {
  id: string;
  following: boolean;
  notify: (note: Note) => void;
  close?: () => void;
}) {
  const { t } = useTranslation(["shell", "work"]);
  const client = useQueryClient();
  const alerts = useEpisodeAlerts();
  const toggle = useMutation({
    // Undo sends back the choice there was. None (null) leaves the show to
    // My List and what's watched again.
    mutationFn: async ({ following }: { following: boolean | null; undoing?: boolean }) => {
      const state = await call(api.PUT("/api/v1/works/{id}/follow", { params: { path: { id } }, body: { following } }));
      // Coming soon depends on following, including in the demo without an event stream.
      void client.invalidateQueries({ queryKey: ["home"] });
      await Promise.all(["work", "show"].map((key) => client.invalidateQueries({ queryKey: [key, id] })));
      return state;
    },
    onSuccess: ({ was_following }, { following, undoing }) => {
      close?.();
      if (undoing) notify({ text: t("work:mark.undone") });
      else
        notify({
          text: t(following ? "nt.followed" : "nt.stopped"),
          undo: () => toggle.mutate({ following: was_following ?? null, undoing: true }),
        });
    },
    onError: (error) => notify({ text: error.message }),
  });
  return (
    <BareButton disabled={toggle.isPending} onClick={() => toggle.mutate({ following: !following })}>
      <Icon name="bell" />
      <span>
        {t(following ? "nt.stop" : "nt.follow")}
        <small className="block">
          {t(alerts === "on" ? "nt.alert" : alerts === "push" ? "nt.pushOnly" : "nt.off")}
        </small>
        {toggle.error && <small role="alert">{toggle.error.message}</small>}
      </span>
    </BareButton>
  );
}
