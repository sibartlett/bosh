// Code the player fetches as it's needed (hls.js, mpegts.js) that didn't
// come: the connection dropped, or a newer server no longer has the old
// page's pieces. Asked for again, a browser fetches it again.
import { t } from "../i18n";
import { reachable } from "../offline/reach";

/** The player stopped at `at` ms of `copy` for want of its code: Try again plays on from there. */
export class NotLoaded extends Error {
  constructor(
    message: string,
    readonly at: number,
    readonly copy: string,
  ) {
    super(message);
  }
}

/** Why it didn't come, in words: the server can't be reached, or it answers and this isn't there. */
export async function whyNotLoaded(): Promise<string> {
  return (await reachable()) ? t("player:cards.notLoaded") : t("server.unreachable");
}
