// American English, the client's only language until version 1
// (specs/web.md#languages): one file of words for each area, an i18next
// namespace each. `common` holds what every area says alike (times,
// counts, the server's reach).
import account from "./account.json";
import backups from "./backups.json";
import browse from "./browse.json";
import common from "./common.json";
import confirm from "./confirm.json";
import home from "./home.json";
import library from "./library.json";
import limits from "./limits.json";
import person from "./person.json";
import player from "./player.json";
import profiles from "./profiles.json";
import remote from "./remote.json";
import search from "./search.json";
import settings from "./settings.json";
import setup from "./setup.json";
import shell from "./shell.json";
import signin from "./signin.json";
import ui from "./ui.json";
import users from "./users.json";
import work from "./work.json";

export const en = { common, ui, shell, browse, home, library, search, person, work, player, remote, settings, backups, setup, signin, profiles, confirm, account, users, limits };
