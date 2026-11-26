// Play, one button everywhere a title has one (DESIGN.md#hero-and-banner):
// the verb alone ("Play", "Resume"), split with its ▾ holding the other ways
// to play it just this time (From the start), and the place hanging from
// it: a bar and the time left. Play and Resume go where the casting and
// remote control menu says (specs/web.md#casting-and-remote-control): this
// browser, or another player of the account, named on the button. A work
// none of whose copies can be reached says so beneath, and that nothing has
// been removed, with Try again (mockups/web/states.js, the unavailable
// notice).
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Fragment, useRef, useState } from "react";
import { Link, useNavigate } from "react-router";
import { workQuery, type CopyInfo, type Me } from "./api";
import { folderOf, useFolders, type Folder } from "./folders";
import { timeLeft, when } from "./format";
import { PlayMark, share } from "./browse";
import { CastPin } from "./remote/CastPin";
import { away, awayName, playsOn, Refused, sendCommand, useRemote } from "./remote/socket";
import { Button, Icon, Menu, Notice } from "./ui";

/** What the player is asked to play: from where, which copy, which audio and subtitles (null: none). */
export interface PlayChoice {
  title: string;
  /** Left out, the resume point. */
  start_ms?: number;
  /** Resume was chosen: the player plays from the place without asking. */
  resume?: boolean;
  copy?: string;
  audio?: number;
  subtitles?: number | null;
}

/** The address and state that open the player on `work`. */
export function usePlay(work: string) {
  const navigate = useNavigate();
  return (choice: PlayChoice) => navigate(`/play/${work}`, { state: choice });
}

export function PlayButton(props: {
  work: string;
  title: string;
  resume?: { position_ms: number; duration_ms?: number | null } | null;
  /** Whether a copy plays now; else Play says why and stays focusable. */
  available: boolean;
  /** On art (the hero, a banner) or on paper. */
  onArt?: boolean;
  /** What the page chose to play: copy, audio, subtitles. */
  choice?: Omit<PlayChoice, "title" | "start_ms">;
}) {
  const play = usePlay(props.work);
  const [open, setOpen] = useState(false);
  const more = useRef<HTMLButtonElement>(null);
  const remote = useRemote();
  const on = playsOn(remote);
  // The player chosen, while it isn't open: Play waits for it, not here.
  const missing = awayName(remote);
  const why = away(remote);
  const where = on?.name ?? missing;
  // What became of Play sent to another player, said while it's still
  // where Play goes.
  const [said, say] = useState({ to: "", text: "" });
  const to = on?.id ?? missing ?? "";
  const setSaid = (text: string) => say({ to, text });
  // An AirPlay device that wants a PIN first: Play is sent again once
  // paired.
  const [pairing, setPairing] = useState<{ id: string; name: string; again: () => void } | null>(null);
  const resume = props.resume;
  const place = share(resume);
  const verb = resume ? "Resume" : "Play";
  /** Plays from `start_ms` (left out: the place) where Play goes, or `here`. */
  const start = (start_ms?: number, here = false) => {
    if (!props.available) return;
    const choice = props.choice ?? {};
    if (why && !here) {
      setSaid(why);
      return;
    }
    if (on && !here) {
      const target = on;
      setSaid(`Starting ${props.title} on ${target.name}…`);
      sendCommand(target.id, {
        type: "play",
        work: props.work,
        title: props.title,
        ...(start_ms === undefined ? {} : { start_ms }),
        ...(choice.copy ? { copy: choice.copy } : {}),
        ...(typeof choice.audio === "number" ? { audio: choice.audio } : {}),
        ...(choice.subtitles === undefined ? {} : { subtitles: choice.subtitles }),
      }).then(
        () => setSaid(`Playing ${props.title} on ${target.name}.`),
        (failed: Error) => {
          if (failed instanceof Refused && failed.code === "pairing_needed") {
            setSaid("");
            setPairing({ id: target.id, name: target.name, again: () => start(start_ms) });
            return;
          }
          setSaid(`Can't play on ${target.name}: ${failed.message}`);
        },
      );
      return;
    }
    setSaid("");
    play({ title: props.title, ...choice, ...(start_ms === undefined ? { resume: true } : { start_ms }) });
  };
  return (
    <div className={props.onArt ? "play-group on-art" : "play-group"}>
      <span className="split-play">
        <button
          type="button"
          className="action"
          aria-disabled={!props.available || undefined}
          aria-describedby={props.available ? undefined : `${props.work}-unavailable`}
          // Resume plays from the place; Play from the start.
          onClick={() => start(resume ? undefined : 0)}
        >
          <PlayMark />
          {verb}
          {where ? ` on ${where}` : ""}
        </button>
        <button
          ref={more}
          type="button"
          className="action play-where"
          aria-label="More ways to play"
          title="More ways to play"
          aria-expanded={open}
          aria-disabled={!props.available || undefined}
          onClick={() => props.available && setOpen(!open)}
        >
          <Icon name="down" />
        </button>
      </span>
      <Menu label="More ways to play" title="More ways to play" open={open} onClose={() => setOpen(false)} trigger={more} className="more-menu">
        <p className="menu-head">Just this time</p>
        <button
          type="button"
          onClick={() => {
            setOpen(false);
            start(0);
          }}
        >
          <Icon name="restart" />
          <span>
            From the start
            <small>{where ? `On ${where}` : "Here, in this browser"}</small>
          </span>
        </button>
        {(resume || where) && (
          <button
            type="button"
            onClick={() => {
              setOpen(false);
              start(resume ? undefined : 0, true);
            }}
          >
            <Icon name="right" />
            <span>
              {verb} here
              <small>In this browser</small>
            </span>
          </button>
        )}
      </Menu>
      {resume && place !== null && resume.duration_ms ? (
        <p className="play-place">
          <progress max={1} value={place} aria-label="Playback progress" />
          <span>{timeLeft(resume.position_ms, resume.duration_ms)}</span>
        </p>
      ) : null}
      <p role="status" className="mt-2 text-sm text-muted empty:hidden">
        {said.to === to ? said.text : ""}
      </p>
      {pairing && pairing.id === to && (
        <CastPin
          target={pairing}
          onPaired={() => {
            setPairing(null);
            pairing.again();
          }}
          onCancel={() => setPairing(null)}
        />
      )}
      {!props.available && <Unavailable work={props.work} />}
    </div>
  );
}

/** The folders out of reach that a work's copies are in, each once. */
export function offlineFolders(copies: readonly CopyInfo[], folders: readonly Folder[]): Folder[] {
  const found = new Map<string, Folder>();
  for (const copy of copies) {
    if (copy.available) continue;
    for (const file of copy.files ?? []) {
      if (file.available) continue;
      const folder = folderOf(file.path, folders);
      if (folder && !folder.reachable) found.set(folder.id, folder);
    }
  }
  return [...found.values()];
}

/** "/volume1/media/Movies, which the server hasn't been able to reach since today at 9:41 PM" */
function outOfReach(folder: Folder) {
  return (
    <>
      <span className="font-mono break-all">{folder.root}</span>
      {folder.offline_since ? `, which the server hasn't been able to reach since ${when(folder.offline_since)}` : ", which the server can't reach right now"}
    </>
  );
}

/**
 * Why Play does nothing: no copy can be reached. Nothing has been removed,
 * and Try again asks the server again. An administrator is also told which
 * folder can't be reached and since when, matching the copies' files to
 * the library's folders, with the way to them in Settings.
 */
function Unavailable({ work }: { work: string }) {
  const client = useQueryClient();
  const me = client.getQueryData<Me>(["me"]);
  const admin = !!me && me.profile.role !== "member";
  // The work's page has its copies already, and isn't asked again for
  // them; elsewhere they're asked for.
  const detail = useQuery({ ...workQuery(work), enabled: admin, staleTime: 30_000 });
  // Which folder is offline now, not a minute ago.
  const folders = useFolders(admin, true);
  const offline = admin ? offlineFolders(detail.data?.copies ?? [], folders) : [];
  const [trying, setTrying] = useState(false);
  // Asked again and still unavailable (else this is gone): it's said.
  const [still, setStill] = useState(false);
  const retry = async () => {
    setTrying(true);
    setStill(false);
    await Promise.all([
      client.refetchQueries({ queryKey: ["work", work] }),
      client.refetchQueries({ queryKey: ["home"] }),
      // Whether its folders are back.
      ...(admin ? [client.refetchQueries({ queryKey: ["settings", "library"] })] : []),
    ]);
    setTrying(false);
    setStill(true);
  };
  return (
    <Notice
      tone="problem"
      live={false}
      className="mt-3 max-w-[40rem]"
      title="Can't play right now."
      action={
        <span className="flex flex-wrap items-center gap-3">
          <Button kind="secondary" icon="refresh" busy={trying && "Trying…"} onClick={() => void retry()}>
            Try again
          </Button>
          {admin && <Link to="/settings/libraries">{offline.length === 1 ? "See the location in Settings" : "See the locations in Settings"}</Link>}
        </span>
      }
    >
      <p id={`${work}-unavailable`}>
        {offline.length === 0 ? (
          "Its files are in a folder the server can't reach right now."
        ) : offline.length === 1 ? (
          <>Its files are in {outOfReach(offline[0]!)}.</>
        ) : (
          <>
            Its files are in folders the server can't reach:{" "}
            {offline.map((folder, i) => (
              <Fragment key={folder.id}>
                {i > 0 && (i === offline.length - 1 ? " and " : ", ")}
                <span className="font-mono break-all">{folder.root}</span>
                {folder.offline_since && ` since ${when(folder.offline_since)}`}
              </Fragment>
            ))}
            .
          </>
        )}{" "}
        Nothing has been removed: it plays again when {offline.length > 1 ? "the folders are" : "the folder is"} back.
      </p>
      <p role="status" className="text-sm">
        {still && !trying ? `Still can't play: ${offline.length > 1 ? "the folders are" : "the folder is"} still out of reach.` : ""}
      </p>
    </Notice>
  );
}
