import { useFolders } from "../folders";
import { needsMatchQuery } from "../waiting";
import { moveQuery } from "../movingIn/data";
import { connectionsQuery, FAILING, isService, problemsQuery } from "../settings/tasks";
import { skipToken, useQuery, useInfiniteQuery, useMutation, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate, useLocation } from "react-router";
import { api, call, Failure, isAdmin, usesServerTransport, workQuery, type Me } from "../api";
import { daysFrom, when, count } from "../format";
import { pathOf } from "../downloads/nudges";
import type { components } from "../schema";
import { sized } from "../pictures";
import { pagedQuery } from "../queries";
import {
  pagesItems,
  LoadMore,
  Icon,
  Menu,
  PHONE,
  useMediaQuery,
  Problem,
  Button,
  buttonClass,
  usePageTitle,
} from "../ui";
import { useTvMode } from "./tv";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { failedQuery, whoAndWhen } from "../requests/data";
import { proxiesInBarQuery } from "../settings/proxies";
import { isOwner } from "../users/data";
import { leaveThen } from "../collections/leaving";
import { BAR_BUTTON } from "./barButton";

/** What was last read, kept through a failed refresh; nothing once the server refuses it. */
function known<T>({ data, error }: { data: T | undefined; error: Error | null }): T | undefined {
  return error instanceof Failure && (error.status === 401 || error.status === 403) ? undefined : data;
}

function useTasks(me: Me) {
  const admin = isAdmin(me);
  const failed = useQuery({ ...failedQuery(me), enabled: admin });
  const owner = isOwner(me);
  const proxies = useQuery({ ...proxiesInBarQuery, enabled: owner });
  const suggested = owner && known(proxies)?.suggested;
  const { t } = useTranslation("shell");
  const folders = useFolders(admin);
  const connections = useQuery({ ...connectionsQuery, enabled: admin });
  const move = useQuery({ ...moveQuery, enabled: admin });
  const moving = known(move)?.state;
  // Not signed in, or not to an account that doesn't own the move's server.
  const theirs = !known(move)?.wrong_account;
  const matches = useQuery({ ...needsMatchQuery, enabled: admin });
  const waiting = known(matches)?.total;
  const files = useInfiniteQuery({ ...problemsQuery, enabled: admin });
  const problems = known(files)?.pages[0]?.total;
  if (!admin) return [];
  return [
    ...folders
      .filter((f) => f.reachable === false)
      .map((f) => ({ id: f.id, to: "/settings/libraries", title: t("nt.folder"), detail: f.root })),
    ...(known(connections)?.items ?? [])
      // With no reason it was the server's DNS, back now: it waits for its own next try.
      .filter((c) => c.health?.state === "offline" && c.health.reason && c.health.reason !== "dns_down")
      .map((c) => ({
        id: c.id,
        // Radarr and Sonarr are in Automation, which says what's wrong.
        to: isService(c.integration) ? "/settings/automation" : "/settings/connections",
        // Radarr or Sonarr, answering that it's busy or failing: said as Automation does.
        ...(c.health?.reason === FAILING && isService(c.integration)
          ? {
              title: t("nt.failing", { name: c.name }),
              detail: t(`nt.failingWait.${c.integration}`),
            }
          : { title: t("nt.connection"), detail: c.name }),
      })),
    ...(waiting ? [{ to: "/settings/libraries/match", title: t("nt.match"), detail: count(waiting) }] : []),
    ...(problems ? [{ to: "/settings/libraries/problems", title: t("nt.problems"), detail: count(problems) }] : []),
    ...(moving === "needs_sign_in" || moving === "waiting_for_plex"
      ? [
          {
            to: "/settings/moving-in",
            title: t("nt.move"),
            detail: t(moving === "waiting_for_plex" ? "nt.wait" : theirs ? "nt.signIn" : "nt.signInOwner"),
          },
        ]
      : []),
    ...(suggested
      ? [
          {
            to: "/settings/network#reverse-proxies",
            title: t("attention.proxy"),
            detail: t("attention.fromProxy", { address: suggested.address }),
          },
        ]
      : []),
    ...(known(failed) ?? []).map((r) => ({
      to: "/requests/all/everyone/" + r.id,
      title: t("attention.couldntGet", { title: r.title }),
      detail: whoAndWhen(r, me),
    })),
  ];
}

type Story = components["schemas"]["Notice"];
function useHistory(me: Me, unread: boolean, enabled = true) {
  return useInfiniteQuery({
    enabled,
    ...pagedQuery(["notifications", me.profile.id, unread], (after) =>
      call(
        api.GET("/api/v1/notifications", {
          params: { query: { limit: 40, unread, ...(after ? { after } : {}) } },
        }),
      ),
    ),
  });
}

function useRead() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (body: components["schemas"]["ReadChange"]) => call(api.POST("/api/v1/notifications/read", { body })),
    onSuccess: () => client.invalidateQueries({ queryKey: ["notifications"] }),
  });
}

/** The demo's posters are static files at their own addresses, which its service worker doesn't map from the server's. */
function DemoPoster({ id }: { id: string }) {
  const poster = useQuery(workQuery(id)).data?.poster;
  return poster ? (
    <img
      src={poster.address}
      {...sized(poster, "40px")}
      loading="lazy"
      alt=""
      className="w-10 shrink-0 rounded-sm object-cover"
    />
  ) : null;
}

function Poster({ id }: { id: string }) {
  if (!usesServerTransport()) return <DemoPoster id={id} />;
  const width = Math.ceil(40 * (globalThis.devicePixelRatio || 1));
  return (
    <img
      key={id}
      src={`/api/v1/works/${id}/artwork/poster?width=${width}`}
      alt=""
      loading="lazy"
      onError={(e) => {
        e.currentTarget.hidden = true;
      }}
      className="w-10 shrink-0 rounded-sm object-cover"
    />
  );
}

function StoryLink({ item, open }: { item: Story; open: () => void }) {
  const { t } = useTranslation("shell");
  return (
    <Link
      data-story
      to={pathOf(item.link)}
      onClick={open}
      className="flex min-w-0 flex-1 items-center gap-3 rounded-sm px-2 py-3 text-ink no-underline hover:bg-well"
    >
      <span className="w-2 shrink-0">
        {!item.read && (
          <span className="block size-2 rounded-full bg-primary">
            <span className="sr-only">{t("nt.unread")}</span>
          </span>
        )}
      </span>
      {item.subject?.type === "work" && <Poster id={item.subject.id} />}
      <span className="min-w-0 break-words">
        <span className={item.read ? "text-base" : "text-base font-semibold"}>{item.title}</span>
        <span className="block text-sm text-ink-soft">
          {item.body}
          {/* New episodes are counted in the title. */}
          {item.subject?.type === "work" && item.count > 1 && item.kind !== "new_episodes" && (
            <> · {t("nt.group", { count: item.count })}</>
          )}
        </span>
        {item.delivery_failures?.map((service) => (
          <span key={service} className="block text-sm text-danger">
            {t(`nt.failure.${service}`, { defaultValue: service })}
          </span>
        ))}
        {item.push_failed && <span className="block text-sm text-danger">{t("nt.failed")}</span>}
        <time className="block text-xs text-muted" dateTime={item.created_at}>
          {when(item.created_at)}
        </time>
      </span>
    </Link>
  );
}

function SettingsLink({ close }: { close?: () => void }) {
  const { t } = useTranslation("shell");
  if (!usesServerTransport()) return null;
  return (
    <Link
      aria-label={t("nt.settings")}
      title={t("nt.settings")}
      className={BAR_BUTTON}
      to="/account/notifications"
      onClick={close}
    >
      <Icon name="settings" className="size-5" />
    </Link>
  );
}

export function Attention({ me }: { me: Me }) {
  const { t } = useTranslation("shell");
  const tasks = useTasks(me);
  const [open, setOpen] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const preview = useRef<HTMLDivElement>(null);
  const phone = useMediaQuery(PHONE);
  const tv = useTvMode();
  const navigate = useNavigate();
  const history = useHistory(me, false);
  const page = history.data?.pages[0];
  const unread = page?.unread ?? 0;
  const first = page?.items.filter((i) => !i.read) ?? [];
  const needsUnread = first.length < Math.min(5, unread);
  const more = useHistory(me, true, open && needsUnread);
  const seen = page?.items.filter((i) => i.read) ?? [];
  // The unread list isn't read again while the bell is closed: what was read since is among those seen.
  const older = needsUnread ? more.data?.pages[0]?.items.filter((i) => !seen.some((s) => s.id === i.id)) : undefined;
  const stories = [...(older ?? first), ...seen].slice(0, 5);
  const read = useRead();
  const label = [
    t("nt.title"),
    unread ? t("nt.count", { count: unread }) : "",
    tasks.length ? t("attention.label", { count: tasks.length }) : "",
  ]
    .filter(Boolean)
    .join(", ");
  const close = () => setOpen(false);
  useEffect(() => {
    if (open && document.activeElement === document.body)
      preview.current?.parentElement?.querySelector<HTMLElement>("a")?.focus();
  }, [open, tasks.length]);
  useEffect(() => {
    if (phone || tv) setOpen(false);
  }, [phone, tv]);
  return (
    <div className="relative">
      <button
        type="button"
        ref={trigger}
        aria-label={label}
        title={label}
        aria-expanded={phone || tv ? undefined : open}
        onClick={() => (phone || tv ? leaveThen(() => void navigate("/notifications")) : setOpen(!open))}
        className={BAR_BUTTON}
      >
        <Icon name="bell" className={tasks.length ? "size-6 fill-caution! text-caution" : "size-6"} />
        {unread > 0 && (
          <span
            aria-hidden
            className="absolute top-0 right-0 min-w-4 rounded-full bg-primary px-1 text-2xs font-semibold text-on-night"
          >
            {count(unread)}
          </span>
        )}
      </button>
      <Menu
        open={open}
        onClose={close}
        trigger={trigger}
        label={t("nt.title")}
        className="wide:top-full wide:right-0 wide:mt-2 wide:w-[24rem]"
      >
        <div ref={preview}>
          {tasks.length > 0 && <h2 className="px-2 font-display text-subheading">{t("attention.title")}</h2>}
          {tasks.slice(0, 3).map((task) => (
            <AttentionLink key={task.to + ("id" in task ? task.id : "")} {...task} close={close} />
          ))}
          {tasks.length > 3 && (
            <Link to="/notifications?tasks=all" onClick={close}>
              {t("nt.tasks", { count: tasks.length })}
            </Link>
          )}
          <h2 className="px-2 pt-2 font-display text-subheading">{t("nt.title")}</h2>
          {stories.map((item) => (
            <StoryLink
              key={item.id}
              item={item}
              open={() => {
                if (!item.read) read.mutate({ ids: [item.id], read: true });
                close();
              }}
            />
          ))}
          {history.error ? (
            <Problem error={history.error} retry={() => void history.refetch()} />
          ) : (
            page && !stories.length && <p className="p-2 text-muted">{t("nt.empty")}</p>
          )}
          {read.error && <p role="alert">{read.error.message}</p>}
          {page && unread > 0 && (
            <Button
              kind="quiet"
              disabled={read.isPending}
              onClick={() =>
                read.mutate(
                  { through: page.cutoff, read: true },
                  {
                    onSuccess: () =>
                      requestAnimationFrame(() => preview.current?.querySelector<HTMLElement>("[data-story]")?.focus()),
                  },
                )
              }
            >
              {unread > 5 ? t("nt.markCount", { count: unread }) : t("nt.mark")}
            </Button>
          )}
        </div>
        <div className="sticky bottom-0 flex items-center justify-between border-t border-line bg-raised px-2 py-1">
          <Link to="/notifications" onClick={close}>
            {t("nt.view")}
          </Link>
          <SettingsLink close={close} />
        </div>
      </Menu>
    </div>
  );
}

export function Notifications({ me }: { me: Me }) {
  const { t } = useTranslation("shell");
  usePageTitle(t("nt.title"));
  const location = useLocation();
  const unread = location.pathname.endsWith("/unread");
  const history = useHistory(me, unread);
  const page = history.data?.pages[0];
  const stories = pagesItems(history.data, (item) => String(item.id));
  const tasks = useTasks(me);
  const client = useQueryClient();
  const key = ["tasks-expanded", me.profile.id];
  const { data: choice } = useQuery<boolean>({ queryKey: key, queryFn: skipToken, gcTime: Infinity });
  useEffect(() => {
    if (location.search === "?tasks=all") {
      client.setQueryData(key, true);
    }
  }, [location.key]);
  // Open by itself where there's no history below: known only once it's read, and whatever the filter.
  const all = useHistory(me, false).data?.pages[0];
  const expanded = choice ?? (tasks.length <= 3 || all?.items.length === 0);
  const read = useRead();
  const list = useRef<HTMLDivElement>(null);
  function focus(index?: number) {
    requestAnimationFrame(() => {
      const root = list.current;
      const rows = root?.querySelectorAll<HTMLElement>("[data-toggle]");
      const target =
        index === undefined
          ? root?.querySelector<HTMLElement>("[data-story]")
          : rows?.[Math.min(index, rows.length - 1)];
      (target ?? root?.querySelector<HTMLElement>("[aria-current=page]"))?.focus();
    });
  }
  const group = (item: Story) => {
    const days = daysFrom(Date.parse(item.created_at), Date.now());
    return days <= 0 ? "today" : days === 1 ? "yesterday" : "earlier";
  };
  return (
    <div ref={list} className="mx-auto flex w-full max-w-[48rem] flex-col gap-5 px-4 py-6">
      <div className="flex items-center justify-between">
        <h1 className="font-display text-heading">{t("nt.title")}</h1>
        <SettingsLink />
      </div>
      {!!tasks.length && (
        <section className="rounded-lg bg-caution-soft p-3">
          <button
            className="flex w-full items-center gap-3 font-semibold"
            aria-expanded={expanded}
            onClick={() => {
              client.setQueryData(key, !expanded);
            }}
          >
            <Icon name="alert" className="size-5 text-caution" />
            {t("attention.title")} ({count(tasks.length)}) <span aria-hidden>{expanded ? "−" : "+"}</span>
          </button>
          {expanded && tasks.map((task) => <AttentionLink key={task.to + ("id" in task ? task.id : "")} {...task} />)}
        </section>
      )}
      <div className="flex flex-wrap items-center gap-2">
        {[false, true].map((filter) => (
          <Link
            key={String(filter)}
            className={buttonClass(filter === unread ? "secondary" : "quiet")}
            aria-current={filter === unread ? "page" : undefined}
            to={filter ? "/notifications/unread" : "/notifications"}
          >
            {t(filter ? "nt.unread" : "nt.all")}
          </Link>
        ))}
        {!!page?.unread && (
          <Button
            kind="quiet"
            className="ml-auto"
            disabled={read.isPending}
            onClick={() => read.mutate({ through: page.cutoff, read: true }, { onSuccess: () => focus() })}
          >
            {t("nt.mark")}
          </Button>
        )}
      </div>
      {history.error && !history.isFetchNextPageError && (
        <Problem error={history.error} retry={() => void history.refetch()} />
      )}
      {read.error && <p role="alert">{read.error.message}</p>}
      {page && !stories.length && <p className="text-muted">{t(unread ? "nt.none" : "nt.empty")}</p>}
      <div>
        {stories.map((item, i) => {
          const action = t(item.read ? "nt.undo" : "nt.read");
          return (
            <div key={item.id}>
              {(!i || group(stories[i - 1]!) !== group(item)) && (
                <h2 className="pt-4 font-display text-subheading">{t(`nt.${group(item)}`)}</h2>
              )}
              <div className="flex flex-wrap items-center gap-1 border-b border-line">
                <StoryLink
                  item={item}
                  open={() => {
                    if (!item.read) read.mutate({ ids: [item.id], read: true });
                  }}
                />
                <button
                  data-toggle
                  className="ml-auto min-h-11 px-2 text-sm font-semibold text-primary-strong"
                  title={action}
                  aria-label={action + ", " + item.title}
                  aria-disabled={read.isPending}
                  onClick={() => {
                    if (!read.isPending)
                      read.mutate({ ids: [item.id], read: !item.read }, { onSuccess: () => focus(i) });
                  }}
                >
                  {action}
                </button>
              </div>
            </div>
          );
        })}
      </div>
      <LoadMore list={history} label={t("nt.more")} />
    </div>
  );
}
function AttentionLink({
  to,
  close,
  title,
  detail,
}: {
  to: string;
  close?: () => void;
  title: string;
  detail: string;
}) {
  return (
    <Link
      to={to}
      onClick={close}
      className="flex w-full items-start gap-3 rounded-sm px-2 py-2.5 text-left text-base text-ink no-underline hover:bg-well"
    >
      <Icon name="alert" className="mt-0.5 size-5 flex-none text-caution" />
      <span className="min-w-0">
        <bdi>{title}</bdi>
        <small className="mt-0.5 block text-xs break-words text-muted">{detail}</small>
      </span>
    </Link>
  );
}
