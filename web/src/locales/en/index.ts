// American English, the client's only language until version 1
// (specs/web.md#languages): one file of words for each area, an i18next
// namespace each. `common` holds what every area says alike (times,
// counts, the server's reach).
//
// Words shown at startup are built in. Those seen only on pages loaded on
// demand (the player, Settings, setup, Account) come with those pages
// instead (`LATER`, i18n.ts): their files load then. What of them shows
// before, such as the play buttons, the Settings menu or the first
// account's form, is in `early/<area>.json`, built in, and the same area
// still (i18n.test.tsx checks that the code shown first uses only those).
import backups from "./early/backups.json";
import player from "./early/player.json";
import settings from "./early/settings.json";
import setup from "./early/setup.json";
import browse from "./browse.json";
import collections from "./early/collections.json";
import common from "./common.json";
import confirm from "./confirm.json";
import downloads from "./early/downloads.json";
import home from "./home.json";
import library from "./library.json";
import myList from "./myList.json";
import person from "./person.json";
import profiles from "./profiles.json";
import queue from "./queue.json";
import remote from "./remote.json";
import requests from "./requests.json";
import search from "./search.json";
import shell from "./shell.json";
import shows from "./shows.json";
import signin from "./early/signin.json";
import ui from "./ui.json";
import work from "./early/work.json";

/** The words built in: each area's, and the early part of those that come later. */
export const en = {
  common,
  ui,
  shell,
  browse,
  home,
  library,
  search,
  person,
  work,
  shows,
  myList,
  collections,
  player,
  remote,
  settings,
  backups,
  setup,
  signin,
  profiles,
  confirm,
  queue,
  downloads,
  requests,
};

/** The words that come with the pages loaded on demand (only their types are read here). */
type Later = {
  work: typeof import("./work.json");
  signin: typeof import("./signin.json");
  downloads: typeof import("./downloads.json");
  collections: typeof import("./collections.json");
  player: typeof import("./player.json");
  settings: typeof import("./settings.json");
  setup: typeof import("./setup.json");
  backups: typeof import("./backups.json");
  account: typeof import("./account.json");
  users: typeof import("./users.json");
  limits: typeof import("./limits.json");
  activity: typeof import("./activity.json");
  live: typeof import("./live.json");
  movingIn: typeof import("./movingIn.json");
};

/** Every area's words, built in and later together: what the keys are typed by (i18next.d.ts). */
export type Words = {
  [N in keyof typeof en | keyof Later]: (N extends keyof typeof en ? (typeof en)[N] : unknown) &
    (N extends keyof Later ? Later[N] : unknown);
};
