// The administrator's indicator (DESIGN.md#the-administrators-indicator):
// in the top bar, for administrators, a drawn alert with a count while
// something needs them, opening a list linking to each. Nothing shows when
// there's nothing to do. It holds other people's requests that couldn't be
// got, each opening its line on All requests' Everyone's; the rest the
// design lists join it as they're built.
import { useQuery } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { isAdmin, type Me } from "../api";
import { failedQuery, whoAndWhen } from "../requests/data";
import { proxiesQuery } from "../settings/proxies";
import { Icon, Menu } from "../ui";
import { isOwner } from "../users/data";
import { BAR_BUTTON } from "./barButton";

export function Attention({ me }: { me: Me }) {
  const admin = isAdmin(me);
  const failed = useQuery({ ...failedQuery(me), enabled: admin });
  const owner = isOwner(me);
  const proxies = useQuery({ ...proxiesQuery, enabled: owner, refetchInterval: 60_000 });
  const suggested = owner && proxies.isSuccess && proxies.data.suggested;
  const { t } = useTranslation("shell");
  const [open, setOpen] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const items = failed.data ?? [];
  const count = items.length + (suggested ? 1 : 0);
  // Gone with nothing left to list, it comes back shut; focus left in its menu goes to the page.
  const emptied = open && count === 0;
  useEffect(() => {
    if (!emptied) return;
    setOpen(false);
    if (document.activeElement === document.body) document.getElementById("content")?.focus({ preventScroll: true });
  }, [emptied]);
  if (!admin || count === 0) return null;
  return (
    <div className="relative">
      <button
        ref={trigger}
        type="button"
        aria-label={t("attention.label", { count })}
        title={t("attention.title")}
        aria-expanded={open}
        onClick={() => setOpen(!open)}
        className={BAR_BUTTON}
      >
        <Icon name="alert" className="size-6 translate-y-px stroke-[1.7]" />
        <span
          aria-hidden="true"
          className="absolute top-[3px] right-[2px] h-[18px] min-w-[18px] rounded-full bg-caution px-[5px] text-center text-2xs leading-[18px] font-semibold text-paper shadow-[0_0_0_2px_var(--color-paper)]"
        >
          {count}
        </span>
      </button>
      <Menu
        label={t("attention.title")}
        title={t("attention.title")}
        open={open}
        onClose={() => setOpen(false)}
        trigger={trigger}
        className="wide:top-full wide:right-0 wide:mt-2 wide:w-[22rem]"
      >
        <h2 className="hidden px-2 pt-1 pb-1 font-display text-subheading wide:block">{t("attention.title")}</h2>
        {suggested && (
          <AttentionLink
            to="/settings/network#reverse-proxies"
            close={() => setOpen(false)}
            title={t("attention.proxy")}
            detail={t("attention.fromProxy", { address: suggested.address })}
          />
        )}
        {items.map((r) => (
          <AttentionLink
            key={r.id}
            to={`/requests/all/everyone/${r.id}`}
            close={() => setOpen(false)}
            title={t("attention.couldntGet", { title: r.title })}
            detail={whoAndWhen(r, me)}
          />
        ))}
      </Menu>
    </div>
  );
}

function AttentionLink({ to, close, title, detail }: { to: string; close: () => void; title: string; detail: string }) {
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
