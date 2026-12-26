import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Follow } from "../Follow";
import { CardFoot, CardMenu, Floating, LevelItem, type CardMenuProps, type CardNote } from "./CardMenu";
import { api, call, isAdmin, type Me, type WorkDetail, workQuery, type WorkSummary } from "../api";
import { readPressed } from "../queries";
import { followedByList, patchWork, refreshList, setListed, starShort, starWords } from "../myList/myList";
import { RatingStars, useRatingWriter } from "../myList/actions";
import { usePlayWhere } from "../play";
import { QueueMenuItems, useQueueTarget } from "../queue/QueueMenuItems";
import { markEpisodes, showQuery } from "../shows/progress";
import { announce, Icon } from "../ui";
import { markWatched, noteMark } from "../watchState";
import { WorkManageDialog, WorkManageItems, type WorkDialog } from "../workManage";
import { mayBeLimited } from "./data";
import { useWorkListItems } from "./WorkItems";

/**
 * A film's or a show's menu, as its page's More: Play next and Add to
 * queue while something plays, Play or Resume, My List, Rate, Add to a
 * playlist (and Add to a collection for administrators), Mark as watched
 * (Mark all as watched for a show; left to the page on a limited
 * profile's cards), then Manage: Fix the match, Edit details, Choose
 * artwork and Scan its folder. A placeholder's (titled as its files'
 * names say) has Play and My List; its Manage, Choose the match while it
 * waits, and Scan its folder.
 */
export default function WorkCardMenu({ work, more, onDone }: CardMenuProps & { work: WorkSummary }) {
  const { t } = useTranslation(["collections", "work", "myList", "player", "shows"]);
  const client = useQueryClient();
  const me = client.getQueryData<Me>(["me"]);
  const admin = isAdmin(me);
  const unidentified = work.origin === "unidentified";
  // Its page's details: its rating, its match and its library.
  const detail = useQuery(workQuery(work.id));
  const [view, setView] = useState<"menu" | WorkDialog>("menu");
  const [note, setNote] = useState<CardNote | null>(null);
  // The latest Manage item or Rate waiting for its details; none once the menu has gone.
  const asked = useRef(0);
  useEffect(() => () => void (asked.current = -1), []);
  const target = useQueueTarget();
  const show = work.kind === "show";
  const playable = work.kind === "movie" || work.kind === "episode";
  const queueable = !unidentified && target && playable && work.available;
  const { start, status } = usePlayWhere({
    work: work.id,
    title: work.title,
    show: show ? work.id : undefined,
    available: show || work.available,
    sayWhy: true,
  });
  const lists = useWorkListItems({
    work: { id: work.id, title: work.title, library: detail.data?.library ?? null },
    admin,
    trigger: more,
    menuOpen: view === "menu",
    className: "card-menu",
    onPickerClosed: onDone,
  });
  const writer = useRatingWriter(work.id, (message) => setNote({ text: message }));
  const pending = writer.pending();
  const rating = (pending === undefined ? detail.data?.rating : pending) ?? 0;
  const listed = (detail.data?.in_my_list ?? work.in_my_list) === true;
  const close = () => {
    onDone();
    // Once the dialog has gone: while it's open, the page under it can't take focus.
    setTimeout(() => more.current?.focus(), 0);
  };
  const said = (text: string, undo?: () => void) => setNote({ text, ...(undo ? { undo } : {}) });
  const play = async () => {
    if (playable) {
      start(work.resume ? undefined : 0);
      return;
    }
    // A show plays its next episode, as its page does.
    try {
      const { next } = await readPressed(client, showQuery(work.id));
      if (!next) return said(t("collections:card.nothingNext"));
      start(next.resume ? undefined : 0, false, undefined, next.id);
    } catch (error) {
      said((error as Error).message);
    }
  };
  // One change at a time: a press while one is on its way would send it again.
  const listing = useRef(false);
  const toggleList = async () => {
    if (listing.current) return;
    listing.current = true;
    try {
      // Whether the show was followed before, which its details say.
      const was = show
        ? (
            client.getQueryData<WorkDetail>(workQuery(work.id).queryKey) ??
            (await workQuery(work.id)
              .queryFn()
              .catch(() => undefined))
          )?.following
        : undefined;
      const state = await setListed(work.id, !listed);
      patchWork(client, work.id, { in_my_list: state.listed });
      void refreshList(client, work.id, state.listed);
      listing.current = false;
      const changed = {
        text: state.listed
          ? t("collections:card.listed", { title: work.title })
          : t("collections:card.unlisted", { title: work.title }),
      };
      setNote(changed);
      if (was == null) return;
      // Read after the change: a message shown since stands.
      const text = await followedByList(client, work.id, was);
      if (text) setNote((now) => (now === changed ? { text } : now));
    } catch (error) {
      said((error as Error).message);
    } finally {
      listing.current = false;
    }
  };
  const mark = async () => {
    try {
      if (show) {
        const watched = !work.watched;
        const undo = await markEpisodes(client, work.id, "show", watched);
        said(watched ? t("shows:mark.allWatched") : t("shows:mark.allUnwatched"), () => {
          void undo().then(
            () => said(t("work:mark.undone")),
            (error: Error) => said(error.message),
          );
        });
        return;
      }
      const state = await markWatched(work.id, { watched: !work.watched });
      noteMark(client, work.id, state);
      said(state.watched ? t("work:mark.watched") : t("work:mark.unwatched"), () => {
        void markWatched(work.id, { watched: state.was_watched, restore: state.undo }).then(
          (undone) => {
            noteMark(client, work.id, undone);
            said(t("work:mark.undone"));
          },
          (error: Error) => said(error.message),
        );
      });
    } catch (error) {
      said((error as Error).message);
    }
  };
  const scan = async () => {
    try {
      await call(api.POST("/api/v1/works/{id}/scan", { params: { path: { id: work.id } } }));
      said(t("work:more.scanning"));
    } catch (error) {
      said((error as Error).message);
    }
  };
  if (lists.picking)
    return (
      <Floating anchor={more} width={360}>
        {lists.pickers}
      </Floating>
    );
  if (view !== "menu")
    return detail.data ? (
      <WorkManageDialog work={detail.data} which={view} onClose={close} onDone={(flash) => announce(flash.title)} />
    ) : null;
  // Its details are asked for as the menu opens; what's chosen before they're in waits for
  // them, the latest choice only, and none once the menu has gone.
  const once = (then: () => void) => {
    if (detail.data) return then();
    const mine = ++asked.current;
    said(t("collections:card.loading"));
    void readPressed(client, workQuery(work.id)).then(
      () => {
        if (asked.current !== mine) return;
        setNote(null);
        then();
      },
      (error: Error) => asked.current === mine && said(error.message),
    );
  };
  const manage = admin ? (
    <WorkManageItems
      work={work}
      ids={detail.data?.ids}
      onOpen={(which) => once(() => setView(which))}
      onScan={() => void scan()}
    />
  ) : undefined;
  return (
    <CardMenu
      title={work.title}
      more={more}
      onClose={onDone}
      manage={manage}
      rate={(back) => (
        <RatingStars rating={rating} rate={(to) => writer.write(to > 0 ? to : null)} onChosen={back} autoFocus />
      )}
      foot={
        <>
          <CardFoot note={note} />
          {status}
        </>
      }
      items={(go) => (
        <>
          {queueable && (
            <QueueMenuItems
              target={target}
              work={work.id}
              title={work.title}
              onPick={() => undefined}
              onAdded={(added) =>
                said(
                  added.message,
                  () =>
                    void added.undo().then(
                      (words) => said(words),
                      (error: Error) => said(error.message),
                    ),
                )
              }
              onProblem={(message) => said(message)}
            />
          )}
          <button type="button" onClick={() => void play()}>
            <Icon name="play" />
            <span>{work.resume ? t("player:play.resume") : t("player:play.play")}</span>
          </button>
          {work.listable && (
            <button type="button" aria-pressed={listed} onClick={() => void toggleList()}>
              <Icon name={listed ? "check" : "myList"} />
              <span>{listed ? t("myList:inList") : t("myList:addToList")}</span>
            </button>
          )}
          {show && detail.data?.following != null && (
            <Follow id={work.id} following={detail.data.following} notify={setNote} />
          )}
          {!unidentified && (
            <>
              <LevelItem level="rate" go={(to) => once(() => go(to))} icon="star">
                {rating ? (
                  <>
                    {t("collections:card.rated", { value: starShort(rating) })}
                    <small>{starWords(rating)}</small>
                  </>
                ) : (
                  t("myList:rating.rate")
                )}
              </LevelItem>
              {lists.items(() => undefined)}
              {!mayBeLimited(me) && (!show || (work.seasons ?? 1) > 0) && (
                <button type="button" onClick={() => void mark()}>
                  <Icon name={work.watched ? "minus" : "check"} />
                  <span>
                    {show
                      ? work.watched
                        ? t("shows:mark.allAsUnwatched")
                        : t("shows:mark.allAsWatched")
                      : work.watched
                        ? t("work:more.markUnwatched")
                        : t("work:more.markWatched")}
                  </span>
                </button>
              )}
            </>
          )}
        </>
      )}
    />
  );
}
