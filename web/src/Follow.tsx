import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { api, call } from "./api";
import { choices } from "./notices";
import { Icon, type Note } from "./ui";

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
  const { t } = useTranslation("shell");
  const client = useQueryClient();
  const episodes = useQuery(choices).data?.kinds.new_episodes;
  const toggle = useMutation({
    mutationFn: async (on: boolean) => {
      const params = { path: { id } };
      if (on) await call(api.PUT("/api/v1/works/{id}/follow", { params }));
      else await call(api.DELETE("/api/v1/works/{id}/follow", { params }));
      await Promise.all(["work", "show"].map((key) => client.invalidateQueries({ queryKey: [key, id] })));
    },
    onSuccess: (_, on) => {
      close?.();
      notify({ text: t(on ? "nt.followed" : "nt.stopped"), undo: () => toggle.mutate(!on) });
    },
    onError: (error) => notify({ text: error.message }),
  });
  return (
    <button type="button" disabled={toggle.isPending} onClick={() => toggle.mutate(!following)}>
      <Icon name="bell" />
      <span>
        {t(following ? "nt.stop" : "nt.follow")}
        <small className="block">{t(episodes && !Object.values(episodes).some(Boolean) ? "nt.off" : "nt.alert")}</small>
        {toggle.error && <small role="alert">{toggle.error.message}</small>}
      </span>
    </button>
  );
}
