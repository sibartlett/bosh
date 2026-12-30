import { useQueryClient, type QueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { api, call, Failure } from "../api";
import { takingUp } from "../askedAs";
import { t } from "../i18n";
import { QIcon } from "../queue/icons";
import { BareButton, Button, Field, useStepBack } from "../ui";
import {
  MAX_DEVICES,
  complete,
  deviceCount,
  deviceName,
  eligible,
  groupQuery,
  memberTarget,
  selected,
  selectionName,
  sessionQuery,
  type Listing,
  type Session,
  type Device,
  type Group,
} from "./groups";
import { refreshChoice, chooseGroup, currentRemote, sendCommand, useRemote } from "./socket";
import { control, hasJoined } from "./startGroup";

export type Panel =
  | { page: "new"; initial?: string[] }
  | { page: "choose" | "edit"; group: Group }
  | { page: "session"; session: Session };

const sameMembers = (a: string[], b: string[]) => a.length === b.length && a.every((id) => b.includes(id));
const memberIds = (session: Session) => session.members.map((m) => m.target);
const deviceIds = (devices: Device[]) => devices.map((d) => d.id);

// Don't remove the last playing device until the replacement is there.
// A join may be accepted while it still has another play to hand off.
async function applySession(client: QueryClient, session: Session, ids: string[], sound: Map<string, boolean>) {
  const round = takingUp();
  const check = () => {
    if (round !== takingUp()) throw new Error(t("shell:groups.sessionChanged"));
  };
  const see = async () => {
    check();
    const sessions = await client.fetchQuery({ ...sessionQuery(), staleTime: 0 });
    check();
    const live = sessions.find((s) => s.id === session.id);
    if (!live) throw new Error(t("shell:groups.sessionChanged"));
    return live;
  };
  const before = memberIds(session);
  const initial = await see();
  if (!sameMembers(before, memberIds(initial))) throw new Error(t("shell:groups.sessionChanged"));
  const remove = before.filter((id) => !ids.includes(id));
  let size = before.length;
  async function leave(target: string) {
    check();
    await control(client, session.id, { action: "leave", target });
    size--;
  }
  for (const target of ids.filter((id) => !before.includes(id))) {
    if (size === MAX_DEVICES) await leave(remove.shift()!);
    check();
    await control(client, session.id, { action: "join", target });
    const until = Date.now() + 20000;
    for (;;) {
      const live = await see();
      if (hasJoined(live, target)) break;
      if (Date.now() >= until) throw new Error(t("shell:groups.failed"));
      await new Promise((resolve) => setTimeout(resolve, 500));
    }
    size++;
  }
  for (const target of remove) await leave(target);
  const live = sameMembers(before, ids) ? initial : await see();
  if (!sameMembers(ids, memberIds(live))) throw new Error(t("shell:groups.sessionChanged"));
  for (const [id, muted] of sound) {
    if (!ids.includes(id)) continue;
    check();
    const target = memberTarget(currentRemote(), id);
    if (
      !target?.reachable ||
      target.kind === "airplay" ||
      !target.can.includes("volume") ||
      target.state.work !== live.work
    )
      throw new Error(t("shell:groups.sessionChanged"));
    await sendCommand(id, { type: "volume", muted });
  }
}

export function GroupPanel({
  panel,
  listing,
  sessions,
  finish,
  done,
  edit,
}: {
  panel: Panel;
  listing: Listing;
  sessions: Session[];
  finish: (focus?: string, message?: string) => void;
  done: () => void;
  edit: (group: Group) => void;
}) {
  const { t } = useTranslation(["shell", "queue", "ui", "common"]);
  const client = useQueryClient();
  const remote = useRemote();
  const group = "group" in panel ? listing.groups.find((g) => g.id === panel.group.id) : undefined;
  const session = panel.page === "session" ? sessions.find((s) => s.id === panel.session.id) : undefined;
  const [page, setPage] = useState<Panel["page"] | "name" | "delete">(panel.page);
  const [name, setName] = useState(group?.name ?? "");
  const [ids, setIds] = useState<string[]>(() =>
    panel.page === "new"
      ? (panel.initial ?? [])
      : panel.page === "session"
        ? memberIds(panel.session)
        : deviceIds(panel.group.members.filter((d) => panel.page === "edit" || eligible(d))),
  );
  const [sound, setSound] = useState(new Map<string, boolean>());
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<Error>();
  const backButton = useRef<HTMLButtonElement>(null);
  const field = useRef<HTMLInputElement>(null);
  const secondary = useRef<HTMLButtonElement>(null);
  const remove = useRef<HTMLButtonElement>(null);
  const returning = useRef(false);
  const back = () => {
    if (busy) return;
    if (page === panel.page) return finish();
    setFailure(undefined);
    returning.current = true;
    setPage(panel.page);
  };
  useStepBack(back);
  useEffect(() => {
    const target = returning.current ? (page === "edit" ? remove : secondary).current : field.current;
    (target ?? backButton.current)?.focus();
    returning.current = false;
  }, [page]);

  const editing = page === "edit";
  const naming = editing || page === "name";
  const deleting = page === "delete";
  const choosing = page === "choose";
  const changed =
    ("group" in panel && (group?.version !== panel.group.version || group.hidden !== panel.group.hidden)) ||
    ((naming || deleting) && !listing.can_edit);
  const changedSession =
    panel.page === "session" && (!session || !sameMembers(memberIds(session), memberIds(panel.session)));
  const current = group?.members ?? [];
  const others = listing.devices.filter((d) => eligible(d) && !current.some((m) => m.id === d.id));
  const devices = choosing
    ? current
    : [...current, ...others].sort((a, b) => Number(b.id === remote.self) - Number(a.id === remote.self));
  // A device can disappear between checks. Never retain its name after
  // access changes, or silently submit a different selection.
  const lost = ids.filter((id) => !devices.some((d) => d.id === id));
  const none = choosing && !current.some(eligible);
  const count = ids.length + (editing ? (group?.hidden ?? 0) : 0);
  const minimum = choosing || session ? 1 : 2;
  const few = count < minimum;
  const selectable = (d: Device) => eligible(d) || (editing && current.includes(d));
  const missing = ids.some((id) => !devices.some((d) => d.id === id && selectable(d)));
  const unchanged = editing && name.trim() === group?.name && sameMembers(ids, deviceIds(current));
  const duplicate = listing.groups.some(
    (g) => g.id !== group?.id && g.name.toLowerCase() === name.trim().toLowerCase(),
  );
  const nameError = duplicate
    ? t("groups.taken")
    : [...name.trim()].length > 40
      ? t("groups.long")
      : failure instanceof Failure
        ? failure.fields.name
        : undefined;
  const disabled = !deleting && (few || missing || unchanged || (naming && (!name.trim() || !!nameError)));
  const label = (d: Device) => deviceName(d, remote.self);
  const useSelection = ids.length ? t("groups.use", { devices: deviceCount(ids.length) }) : t("groups.useNone");
  function pageWords() {
    switch (page) {
      case "delete":
        return {
          heading: t("groups.deleteTitle"),
          hint: t("groups.deleteHint", { name: group?.name }),
          action: t("groups.delete"),
        };
      case "edit":
        return { heading: t("groups.editGroup"), hint: t("groups.editHint"), action: t("groups.saveChanges") };
      case "choose":
        return {
          heading: group?.name ?? t("groups.groups"),
          hint: none ? t(listing.can_edit ? "groups.editInstead" : "groups.none") : t("groups.partialHint"),
          action: useSelection,
        };
      case "session":
        return { heading: t("groups.playing"), hint: t("groups.sessionHint"), action: t("groups.apply") };
      case "name":
        return {
          heading: t("groups.save"),
          hint: ids
            .map((id) => devices.find((d) => d.id === id))
            .filter((d) => d !== undefined)
            .map(label)
            .join(t("common:list.separator")),
          action: t("groups.save"),
        };
      case "new":
        return { heading: t("groups.selectDevices"), hint: t("groups.newHint"), action: useSelection };
    }
  }
  const { heading, hint, action } = pageWords();
  const save = async () => {
    if (busy || disabled || changed || changedSession) return;
    const round = takingUp();
    setFailure(undefined);
    setBusy(true);
    try {
      if (session) {
        await applySession(client, session, ids, sound);
        return finish(undefined, t("groups.applied", { devices: deviceCount(ids.length) }));
      }
      if (!naming && !deleting) {
        const choice = group ? selected(group, ids) : { members: ids, once: true };
        chooseGroup(choice);
        return finish(group?.id ?? "once", t("groups.selected", { name: selectionName(choice) }));
      }
      const before = deviceIds(current);
      let saved: Group | undefined;
      if (deleting && group) {
        await call(
          api.DELETE("/api/v1/playback/groups/{id}", {
            params: { path: { id: group.id }, query: { version: group.version } },
          }),
        );
      } else if (group) {
        saved = await call(
          api.PATCH("/api/v1/playback/groups/{id}", {
            params: { path: { id: group.id } },
            body: {
              name: name.trim(),
              version: group.version,
              add: ids.filter((id) => !before.includes(id)),
              remove: before.filter((id) => !ids.includes(id)),
            },
          }),
        );
      } else {
        saved = await call(api.POST("/api/v1/playback/groups", { body: { name: name.trim(), members: ids } }));
      }
      if (round !== takingUp()) return;
      const choice = currentRemote().group;
      const affected = group && choice?.saved?.id === group.id;
      const needsReview = affected && saved && (!complete(saved) || choice.once);
      if (affected) {
        if (saved && !needsReview) refreshChoice({ ...selected(saved), session: choice.session });
        else chooseGroup();
      }
      await client.invalidateQueries({ queryKey: groupQuery().queryKey });
      finish(
        saved?.id ?? "new",
        needsReview ? t("groups.changed") : saved ? t("groups.saved", { name: saved.name }) : t("groups.deleted"),
      );
    } catch (error) {
      if (round !== takingUp()) return;
      setFailure(error as Error);
      if (error instanceof Failure && error.fields.name) field.current?.focus();
      void client.invalidateQueries({ queryKey: groupQuery().queryKey });
    } finally {
      setBusy(false);
    }
  };
  const stale = changed || (changedSession && !busy);
  useEffect(() => {
    if (stale) backButton.current?.focus();
  }, [stale]);
  return (
    <div role="group" aria-labelledby="group-heading" className="flex min-h-0 flex-col wrap-anywhere">
      <div className="mb-1.5 flex items-center gap-2">
        <BareButton
          ref={backButton}
          disabled={busy}
          aria-label={t(page === panel.page ? "queue:back" : "groups.back")}
          className="grid size-11 shrink-0 cursor-pointer place-items-center rounded-full hover:bg-well"
          onClick={back}
        >
          <QIcon name="back" className="q-menu-icon size-5" />
        </BareButton>
        <h2 id="group-heading" className="min-w-0 flex-1 font-display text-subheading">
          {heading}
        </h2>
        <Button kind="quiet" className="wide:hidden" onClick={done}>
          {t("ui:menu.done")}
        </Button>
      </div>
      {stale ? (
        <p role="alert" className="p-2 text-sm text-danger">
          {t(changed ? "groups.changed" : "groups.sessionChanged")}
        </p>
      ) : (
        <>
          <div className="min-h-0 overflow-y-auto overscroll-contain px-2.5 py-1">
            <p className="mb-3 text-sm text-muted">{hint}</p>
            {!!group?.hidden && !deleting && (
              <p className="mb-3 text-sm text-muted">
                {t(editing ? "groups.hiddenKept" : "groups.hidden", { count: group.hidden })}
              </p>
            )}
            {naming && (
              <Field
                ref={field}
                label={t("groups.name")}
                value={name}
                autoComplete="off"
                readOnly={busy}
                error={nameError}
                className="mb-2"
                onChange={(e) => {
                  setName(e.target.value);
                  setFailure(undefined);
                }}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && !e.nativeEvent.isComposing) {
                    e.preventDefault();
                    void save();
                  }
                }}
              />
            )}
            {!deleting && page !== "name" && (
              <div role="group" aria-label={t("groups.devices")}>
                {lost.length > 0 && !session && (
                  <Button kind="quiet" disabled={busy} onClick={() => setIds(ids.filter((id) => !lost.includes(id)))}>
                    {t("groups.removeMissing", { count: lost.length })}
                  </Button>
                )}
                {devices.map((d) => {
                  const checked = ids.includes(d.id);
                  const target = memberTarget(remote, d.id);
                  const member = session?.members.find((m) => m.target === d.id);
                  const volume =
                    member &&
                    !d.apple_tv &&
                    target?.reachable &&
                    target.can.includes("volume") &&
                    target.state.work === session?.work &&
                    target.state.volume;
                  const muted = sound.get(d.id) ?? (volume && volume.muted);
                  const status = !d.available
                    ? t("groups.offline")
                    : !d.synchronized
                      ? t("groups.unsupported")
                      : member && session?.mode !== "pause"
                        ? t(`groups.${member.status}`)
                        : d.apple_tv
                          ? t("devices.kinds.airplay")
                          : t("devices.kinds.player");
                  return (
                    <div key={d.id} className="flex items-center gap-1.5">
                      <BareButton
                        role="checkbox"
                        aria-checked={checked}
                        disabled={busy || (!checked && (count >= MAX_DEVICES || !selectable(d)))}
                        className="flex min-h-12 min-w-0 flex-1 cursor-pointer items-center gap-3 rounded-sm px-1 py-2 text-left enabled:not-aria-disabled:hover:bg-well disabled:cursor-default disabled:text-muted"
                        onClick={() => setIds(checked ? ids.filter((id) => id !== d.id) : [...ids, d.id])}
                      >
                        <svg
                          viewBox="0 0 24 24"
                          className="size-5 shrink-0 fill-none stroke-muted stroke-2"
                          aria-hidden="true"
                        >
                          <rect
                            x="3"
                            y="3"
                            width="18"
                            height="18"
                            rx="4"
                            className={checked ? "fill-primary stroke-primary" : undefined}
                          />
                          {checked && <path d="m7 12 3.5 3.5 6.5-7" className="stroke-on-night" />}
                        </svg>
                        <span className="min-w-0">
                          {label(d)}
                          <small className="block text-xs text-muted">
                            {member && d.apple_tv
                              ? t("devices.kindAndLine", { kind: status, line: t("groups.tv") })
                              : status}
                          </small>
                        </span>
                      </BareButton>
                      {volume && checked && (
                        <Button
                          kind="quiet"
                          disabled={busy}
                          aria-label={t(muted ? "groups.unmuteNamed" : "groups.muteNamed", { name: label(d) })}
                          onClick={() => setSound(new Map(sound).set(d.id, !muted))}
                        >
                          {t(muted ? "groups.unmute" : "groups.mute")}
                        </Button>
                      )}
                    </div>
                  );
                })}
              </div>
            )}
            {editing && (
              <Button
                ref={remove}
                kind="quiet-danger"
                disabled={busy}
                onClick={() => {
                  setFailure(undefined);
                  setPage("delete");
                }}
              >
                {t("groups.delete")}
              </Button>
            )}
          </div>
          <p role="status" className="mx-2.5 my-1 text-sm text-muted empty:sr-only">
            {!deleting &&
              !none &&
              (missing
                ? t("groups.review")
                : few && page !== "new"
                  ? t(session ? "groups.keep" : choosing ? "groups.pick" : "groups.few")
                  : editing &&
                      remote.group?.saved?.id === group?.id &&
                      (group?.hidden || ids.some((id) => current.some((d) => d.id === id && !eligible(d))))
                    ? t("groups.reselect")
                    : count >= MAX_DEVICES
                      ? t("groups.limit")
                      : "")}
          </p>
          {failure && !nameError && (
            <p role="alert" className="px-2.5 text-sm text-danger">
              {failure.message}
            </p>
          )}
          <div className="mt-1.5 flex flex-wrap items-center justify-between gap-1.5 border-t border-line px-1 pt-2.5 pb-1">
            {page === "new" && listing.can_edit ? (
              <Button ref={secondary} kind="quiet" disabled={disabled} onClick={() => setPage("name")}>
                {t("groups.save")}
              </Button>
            ) : (
              <Button kind="quiet" disabled={busy} onClick={back}>
                {t("groups.cancel")}
              </Button>
            )}
            {none ? (
              group &&
              listing.can_edit && (
                <Button kind="primary" onClick={() => edit(group)}>
                  {t("groups.editGroup")}
                </Button>
              )
            ) : (
              <Button
                kind={deleting ? "danger-fill" : "primary"}
                disabled={disabled}
                busy={busy && t("groups.updating")}
                onClick={() => void save()}
              >
                {action}
              </Button>
            )}
          </div>
        </>
      )}
    </div>
  );
}
