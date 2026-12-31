import { useTranslation } from "react-i18next";
import { Button, Icon } from "../ui";
import {
  complete,
  deviceCount,
  eligible,
  selected,
  selectionName,
  total,
  type Group,
  type Listing,
  type Session,
} from "./groups";
import type { Panel } from "./GroupPanel";
import { chooseGroup, useRemote } from "./socket";

export const groupLabel = "px-2.5 pt-1 pb-1.5 text-xs font-medium text-muted";
export function GroupRows({
  listing,
  open,
  finish,
  row,
  icon,
}: {
  listing: Listing;
  open: (panel: Panel, key: string) => void;
  finish: (focus: string, message?: string) => void;
  row: string;
  icon: string;
}) {
  const { t } = useTranslation("shell");
  const { group: choice } = useRemote();
  if (!listing.groups.length && !choice) return null;
  function render(group?: Group) {
    const id = group?.id ?? "once";
    const active = !!choice && choice.saved?.id === group?.id && choice.saved?.version === group?.version;
    const once = active && choice.once;
    const ready = group?.members.filter(eligible).length ?? 0;
    const name = group?.name ?? selectionName(choice!);
    const details = once
      ? group
        ? t("groups.onceCount", { devices: deviceCount(choice.members.length) })
        : t("groups.once")
      : group && ready !== total(group)
        ? t("groups.available", { ready, total: total(group) })
        : deviceCount(ready);
    const choose = () => {
      if (active) {
        chooseGroup();
        finish("here", t("groups.selected", { name: t("devices.thisBrowser") }));
      } else if (group && !complete(group)) open({ page: "choose", group }, id);
      else if (group) {
        chooseGroup(selected(group));
        finish(id, t("groups.selected", { name }));
      }
    };
    return (
      <div key={id} className="flex items-center gap-1.5">
        <button type="button" data-group={id} aria-pressed={active} className={row} onClick={choose}>
          <Icon name="screens" className={icon} />
          <span className="min-w-0 flex-1 wrap-anywhere">
            {name}
            <small className="block text-xs text-muted">{details}</small>
          </span>
          {active && <Icon name="check" className="size-5 text-accent" />}
        </button>
        {(!group || listing.can_edit) && (
          <Button
            data-group={"edit-" + id}
            kind="quiet"
            aria-label={t("groups.editNamed", { name })}
            className="shrink-0 text-accent"
            onClick={() =>
              open(group ? { page: "edit", group } : { page: "new", initial: choice?.members }, "edit-" + id)
            }
          >
            {t("groups.edit")}
          </Button>
        )}
      </div>
    );
  }
  return (
    <>
      <div role="group" aria-label={t("groups.groups")}>
        <p className={groupLabel}>{t("groups.groups")}</p>
        {listing.groups.map(render)}
        {choice && !choice.saved && render()}
      </div>
      <p className={groupLabel}>{t("groups.others")}</p>
    </>
  );
}

export function SessionLine({ session, name, onOpen }: { session: Session; name: string; onOpen: () => void }) {
  const { t } = useTranslation("shell");
  const status = useSessionStatus(session);
  return (
    <button
      type="button"
      data-group={session.id}
      aria-label={t("groups.devicesFor", { name, devices: deviceCount(session.members.length), status })}
      onClick={onOpen}
      className="flex min-h-11 w-full cursor-pointer items-center gap-2 rounded-sm px-2.5 py-2 text-left text-sm text-ink-soft hover:bg-well"
    >
      <Icon name="screens" className="size-4 shrink-0" />
      <span className="flex-1">{t("groups.timing", { devices: deviceCount(session.members.length), status })}</span>
      <strong className="font-medium text-accent">{t("groups.devices")}</strong>
    </button>
  );
}

export function useSessionStatus(session?: Session) {
  const { t } = useTranslation("shell");
  return !session
    ? t("groups.waiting")
    : session.mode === "pause"
      ? t("devices.paused")
      : session.members.some((m) => m.status === "waiting")
        ? t("groups.waiting")
        : session.members.some((m) => m.status === "catching_up")
          ? t("groups.catching_up")
          : session.members.length === 1
            ? t("devices.playing")
            : t("groups.in_sync");
}
