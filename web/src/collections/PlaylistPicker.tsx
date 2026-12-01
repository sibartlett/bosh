// Add to a playlist (DESIGN.md#adding-to-a-playlist): a menu (a sheet on
// phones) headed with the title, then the profile's playlists, each a
// checkbox row with its cover and count, ticked where the title is in it
// already. A tick adds it at the end and an untick takes it out, at once,
// said in the picker's foot ("Added to Family Night, as number 6.").
// Smart playlists aren't offered. Under them, A new playlist: a name and
// Make it, which makes one with the title in it. From the player it's
// drawn on night, as the player's menus are.
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useId, useRef, useState, type FormEvent, type RefObject } from "react";
import { useTranslation } from "react-i18next";
import { Failure } from "../api";
import { count } from "../format";
import { Menu } from "../ui";
import { allEntries, change, playlistsQuery, refreshPlaylists, workPlaylistsQuery, type Playlist } from "./data";
import { PlaylistCover, titlesCount } from "./covers";

export function PlaylistPicker(props: {
  work: string;
  title: string;
  open: boolean;
  onClose: () => void;
  trigger: RefObject<HTMLElement | null>;
  /** Where it sits by its trigger. */
  className?: string;
  /** Opened from the player: drawn on night. */
  onNight?: boolean;
}) {
  const { t } = useTranslation("collections");
  const client = useQueryClient();
  const playlists = useQuery({ ...playlistsQuery, enabled: props.open });
  const holding = useQuery({ ...workPlaylistsQuery(props.work), enabled: props.open });
  // What was ticked or unticked here, while the server catches up.
  const [ticked, setTicked] = useState<Record<string, boolean>>({});
  const [said, setSaid] = useState("");
  const [name, setName] = useState("");
  const [nameError, setNameError] = useState("");
  const [making, setMaking] = useState(false);
  const busy = useRef(new Set<string>());
  const nameId = useId();
  const lists = (playlists.data?.items ?? []).filter((p) => !p.smart);
  const isIn = (p: Playlist) => ticked[p.id] ?? holding.data?.playlists.includes(p.id) ?? false;

  const toggle = async (playlist: Playlist) => {
    if (busy.current.has(playlist.id)) return;
    busy.current.add(playlist.id);
    const to = !isIn(playlist);
    setTicked((was) => ({ ...was, [playlist.id]: to }));
    try {
      if (to) {
        const answer = await change.addEntries(playlist.id, [props.work]);
        setSaid(t("picker.added", { name: playlist.title, number: count(playlist.count + answer.items.length) }));
      } else {
        // Its last entry in the whole playlist, read anew: every page, not what a page has loaded.
        const entries = await allEntries(playlist.id);
        const entry = [...entries].reverse().find((e) => e.work.id === props.work);
        if (entry) await change.removeEntry(playlist.id, entry.id);
        setSaid(t("picker.removed", { name: playlist.title }));
      }
    } catch (error) {
      setTicked((was) => ({ ...was, [playlist.id]: !to }));
      setSaid((error as Error).message);
    } finally {
      busy.current.delete(playlist.id);
      await refreshPlaylists(client);
      setTicked((was) => {
        const { [playlist.id]: _gone, ...rest } = was;
        return rest;
      });
    }
  };

  const make = async (event: FormEvent) => {
    event.preventDefault();
    const title = name.trim();
    if (!title) {
      setNameError(t("picker.nameNeeded"));
      return;
    }
    if ((playlists.data?.items ?? []).some((p) => p.title.toLocaleLowerCase() === title.toLocaleLowerCase())) {
      setNameError(t("picker.nameUsed", { name: title }));
      return;
    }
    setMaking(true);
    try {
      await change.newPlaylist({ title, works: [props.work] });
      setName("");
      setNameError("");
      setSaid(t("picker.made", { name: title }));
      await refreshPlaylists(client);
    } catch (error) {
      setNameError(error instanceof Failure ? (error.fields.title ?? error.message) : (error as Error).message);
    } finally {
      setMaking(false);
    }
  };

  return (
    <Menu
      label={t("picker.for", { title: props.title })}
      title={t("picker.title")}
      open={props.open}
      onClose={props.onClose}
      trigger={props.trigger}
      className={["pl-pick", props.onNight ? "on-night" : null, props.className].filter(Boolean).join(" ")}
    >
      <p className="menu-head pick-head">{t("picker.title")}</p>
      <p className="pick-what">
        <bdi>{props.title}</bdi>
      </p>
      {playlists.isPending && <p className="pick-wait">{t("picker.loading")}</p>}
      {playlists.error && <p className="pick-err">{playlists.error.message}</p>}
      {lists.length > 0 && (
        <div className="pick-list" role="group" aria-label={t("picker.yours")}>
          {lists.map((playlist) => (
            <label key={playlist.id} className="pick-row">
              <input type="checkbox" checked={isIn(playlist)} onChange={() => void toggle(playlist)} />
              <PlaylistCover playlist={playlist} className="pick-art" />
              <span>
                <strong>
                  <bdi>{playlist.title}</bdi>
                </strong>
                <small>{titlesCount(playlist.count)}</small>
              </span>
              <svg className="pick-tick" viewBox="0 0 24 24" aria-hidden="true" focusable="false">
                <path d="M5 12.5l4.5 4.5L19 7.5" />
              </svg>
            </label>
          ))}
        </div>
      )}
      <form className="pick-new" onSubmit={(event) => void make(event)} noValidate>
        <label htmlFor={nameId}>{t("picker.newPlaylist")}</label>
        <div className="pick-new-row">
          <input
            id={nameId}
            value={name}
            maxLength={200}
            autoComplete="off"
            placeholder={t("picker.namePlaceholder")}
            aria-invalid={nameError ? true : undefined}
            aria-describedby={nameError ? `${nameId}-error` : undefined}
            onChange={(event) => {
              setName(event.target.value);
              setNameError("");
            }}
          />
          <button type="submit" className="pick-new-go" disabled={making}>
            {t("picker.make")}
          </button>
        </div>
        {nameError && (
          <p id={`${nameId}-error`} className="pick-err">
            {nameError}
          </p>
        )}
      </form>
      <p className="pick-said" role="status">
        {said}
      </p>
    </Menu>
  );
}
