// Account → Sessions, for the account's main profile: the browsers signed
// in, with where and when, most recently used first; signing one out, or
// everywhere but this browser.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { api, call } from "../api";
import { when } from "../format";
import { PlaceLine, PlacesCredit } from "../places";
import { asError, useSay } from "../settings/common";
import { Badge, Button, Dialog, Icon, Notice, Problem, Skeleton, Stale } from "../ui";
import { appsQuery, browserOf, sessionsQuery, type Session } from "./data";
import { AccountHead, useHeldOpen } from "./parts";

export function SessionsArea() {
  const { t } = useTranslation("account");
  const client = useQueryClient();
  const say = useSay();
  const sessions = useQuery(sessionsQuery);
  // Whether everywhere else was signed out: worded as it's drawn, so a new
  // language words it again (#206).
  const [done, setDone] = useState(false);
  const [asking, setAsking] = useState(false);
  const list = useRef<HTMLUListElement>(null);
  const end = useMutation({
    mutationFn: (session: Session) =>
      call(api.DELETE("/api/v1/account/sessions/{id}", { params: { path: { id: session.id } } })),
    onSuccess: (_answer, session) => {
      // Focus stays in the list: on the next row's button (else the one before), or the heading.
      const rows = [...(list.current?.querySelectorAll<HTMLElement>("li[data-session]") ?? [])];
      const at = rows.findIndex((row) => row.dataset.session === session.id);
      const near = [...rows.slice(at + 1), ...rows.slice(0, Math.max(at, 0)).reverse()].map(
        (row) => row.dataset.session,
      );
      client.setQueryData<Session[]>(sessionsQuery.queryKey, (was) => was?.filter((s) => s.id !== session.id));
      say(t("sessions.signedOutSaid", { name: browserOf(session.user_agent).name }));
      requestAnimationFrame(() => {
        const next = near
          .map((id) => list.current?.querySelector<HTMLButtonElement>(`li[data-session="${id}"] button:not(:disabled)`))
          .find(Boolean);
        (next ?? document.querySelector<HTMLElement>("main h1"))?.focus();
      });
    },
    // One that ended already, or anything else that changed: the list as it is now.
    onSettled: () => void client.invalidateQueries({ queryKey: sessionsQuery.queryKey }),
  });
  const everywhere = useMutation({
    mutationFn: () => call(api.POST("/api/v1/account/sign-out-everywhere")),
    onSuccess: () => {
      client.setQueryData<Session[]>(sessionsQuery.queryKey, (was) => was?.filter((s) => s.current));
      void client.invalidateQueries({ queryKey: sessionsQuery.queryKey });
      // Jellyfin apps and app passwords went too.
      void client.invalidateQueries({ queryKey: appsQuery.queryKey });
      setAsking(false);
      setDone(true);
    },
  });
  const all = sessions.data ?? [];
  const others = all.filter((s) => !s.current).length;
  const close = () => {
    everywhere.reset();
    setAsking(false);
  };
  const held = useHeldOpen(everywhere.isPending, close);
  return (
    <div className="flex flex-col gap-6" aria-busy={sessions.isPending || undefined}>
      <AccountHead title={t("areas.sessions.name")} line={t("sessions.line")} />
      {/* Always in the page, so what fills them is heard; out of the flow while empty. */}
      <div role="status" className="empty:absolute">
        {done && <Notice tone="good" live={false} title={t("sessions.everywhereSaid")} className="max-w-[44rem]" />}
      </div>
      <div className="has-[>div:empty]:absolute">
        <Stale
          error={sessions.data ? sessions.error : null}
          retry={() => void sessions.refetch()}
          className="max-w-[44rem]"
        />
      </div>
      {sessions.error && !sessions.data && <Problem error={sessions.error} retry={() => void sessions.refetch()} />}
      {sessions.isPending && <Skeleton className="h-48 w-full max-w-[52rem]" />}
      {sessions.data && (
        <div className="flex flex-col items-start gap-4">
          <ul ref={list} className="w-full max-w-[52rem] border-t border-line">
            {all.map((session) => (
              <Row
                key={session.id}
                session={session}
                busy={end.isPending && end.variables?.id === session.id}
                // One at a time, so each one's answer is seen.
                held={end.isPending}
                onEnd={() => end.mutate(session)}
              />
            ))}
          </ul>
          {end.error && <Problem error={asError(end.error)} />}
          {others === 0 && <p className="text-base text-muted">{t("sessions.onlyThis")}</p>}
          {/* It ends Jellyfin apps and app passwords too, so it's there with no other browser. */}
          <div className="flex flex-col items-start gap-1">
            <Button onClick={() => setAsking(true)}>{t("sessions.everywhere")}</Button>
            <p className="text-sm text-muted">{t("sessions.everywhereHint")}</p>
          </div>
          <PlacesCredit places={all.map((s) => s.place)} />
        </div>
      )}
      {asking && (
        <Dialog
          key={held.key}
          open
          onClose={held.onClose}
          title={t("sessions.everywhereTitle")}
          description={others > 0 ? t("sessions.everywhereBody", { count: others }) : t("sessions.everywhereApps")}
          actions={
            <>
              <Button kind="quiet" disabled={everywhere.isPending} onClick={close}>
                {t("cancel")}
              </Button>
              <Button
                kind="primary"
                busy={everywhere.isPending && t("sessions.signingOut")}
                onClick={() => everywhere.mutate()}
              >
                {t("sessions.everywhereConfirm")}
              </Button>
            </>
          }
        >
          {everywhere.error && <Problem error={asError(everywhere.error)} />}
        </Dialog>
      )}
    </div>
  );
}

function Row({ session, busy, held, onEnd }: { session: Session; busy: boolean; held: boolean; onEnd: () => void }) {
  const { t } = useTranslation("account");
  const browser = browserOf(session.user_agent);
  const first = when(session.created);
  const last = when(session.last_used);
  return (
    <li data-session={session.id} className="flex flex-wrap items-center gap-x-3.5 gap-y-2 border-b border-line py-4">
      <Icon name={browser.icon} className="size-6 shrink-0 text-ink-soft" />
      <span className="flex min-w-0 flex-1 basis-56 flex-col gap-0.5">
        <strong className="flex flex-wrap items-center gap-2 font-medium">
          {browser.name}
          {session.current && <Badge tone="ok">{t("sessions.thisBrowser")}</Badge>}
        </strong>
        <small className="text-sm text-muted">
          {session.address ? (
            <>
              <PlaceLine place={session.place} address={session.address} />
              {" · "}
            </>
          ) : null}
          {t("sessions.profile", { name: session.profile.name })}
        </small>
        <small className="text-sm text-muted">
          {session.current ? t("sessions.firstNow", { first }) : t("sessions.firstLast", { first, last })}
        </small>
      </span>
      {!session.current && (
        <Button
          data-session-end
          className="max-sm:ml-[2.375rem]"
          busy={busy && t("sessions.signingOut")}
          disabled={held}
          aria-label={t("sessions.signOutNamed", { name: browser.name, last })}
          onClick={onEnd}
        >
          {t("sessions.signOut")}
        </Button>
      )}
    </li>
  );
}
