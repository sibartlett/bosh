// Autoplay (specs/playback.md#the-queue): the profile's, on by default,
// set in the player's queue and in Account → Profile → Playing. The next
// title plays after a 10-second count at the credits.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useId } from "react";
import { useTranslation } from "react-i18next";
import { api, call, type Me } from "../api";
import { t } from "../i18n";
import { meQuery } from "../signin/session";

/** What Autoplay does, beneath its switch. */
export function autoplayHint(on: boolean): string {
  return on ? t("queue:autoplayOn") : t("queue:autoplayOff");
}

/**
 * The signed-in profile's Autoplay, and how to change it: saved as it
 * changes, kept for who's signed in and their profile's page, and the
 * queues asked again, which carry it.
 */
export function useAutoplay(): { on: boolean; set: (on: boolean) => Promise<void>; saving: boolean } {
  const client = useQueryClient();
  // As kept for who's signed in: not asked for here, only read as it changes.
  const me = useQuery({ ...meQuery, enabled: false }).data as Me | undefined;
  const profile = me?.profile.id;
  const save = useMutation({
    scope: { id: `profile-${profile}` },
    mutationFn: (on: boolean) =>
      call(
        api.PATCH("/api/v1/profiles/{id}", { params: { path: { id: profile! } }, body: { playing: { autoplay: on } } }),
      ),
    onMutate: (on) => {
      client.setQueryData<Me>(["me"], (was) =>
        was ? { ...was, profile: { ...was.profile, playing: { ...was.profile.playing, autoplay: on } } } : was,
      );
      return profile;
    },
    onSuccess: (answer) => {
      client.setQueryData(["profile", answer.id], answer);
    },
    onError: (_error, on, whose) => {
      // Put back for whoever changed it, not a profile switched to since.
      client.setQueryData<Me>(["me"], (was) =>
        was && was.profile.id === whose
          ? { ...was, profile: { ...was.profile, playing: { ...was.profile.playing, autoplay: !on } } }
          : was,
      );
    },
    onSettled: () => {
      void client.invalidateQueries({ queryKey: ["me"] });
      void client.invalidateQueries({ queryKey: ["queue"] });
    },
  });
  const on = (save.isPending ? save.variables : undefined) ?? me?.profile.playing?.autoplay ?? true;
  return {
    on,
    saving: save.isPending,
    set: async (to: boolean) => {
      if (!profile) return;
      await save.mutateAsync(to);
    },
  };
}

/** The player's Autoplay switch, at the queue's foot, on night. */
export function AutoplaySwitch(props: { say: (text: string) => void; onProblem: (message: string) => void }) {
  const { t } = useTranslation("queue");
  const id = useId();
  const autoplay = useAutoplay();
  return (
    <div className="q-foot">
      <button
        type="button"
        role="switch"
        className="q-switch"
        aria-checked={autoplay.on}
        aria-describedby={`${id}-hint`}
        onClick={() => {
          const to = !autoplay.on;
          autoplay.set(to).then(
            () => props.say(to ? t("autoplaySaidOn") : t("autoplaySaidOff")),
            (error: Error) => props.onProblem(error.message),
          );
        }}
      >
        <span className="q-track" aria-hidden="true" />
        <span>{t("autoplay")}</span>
      </button>
      <p className="q-hint" id={`${id}-hint`}>
        {autoplayHint(autoplay.on)}
      </p>
    </div>
  );
}
