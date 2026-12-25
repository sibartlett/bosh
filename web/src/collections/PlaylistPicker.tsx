// Add to a playlist (DESIGN.md#adding-to-a-playlist): a menu (a sheet on
// phones) headed with the title, then the profile's playlists, each a
// checkbox row with its cover and count, ticked where the title is in it
// already. A tick adds it at the end and an untick takes it out, at once,
// said in the picker's foot ("Added to Family Night, as number 6.").
// Smart playlists aren't offered. Under them, A new playlist: a name and
// Make it, which makes one with the title in it. From the player it's
// drawn on night, as the player's menus are.
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useId, useState, type FormEvent, type RefObject } from "react";
import { useTranslation } from "react-i18next";
import { Failure } from "../api";
import { inTurn } from "../askedAs";
import { count } from "../format";
import { BareButton, cx } from "../ui";
import { allEntries, change, playlistsQuery, refreshPlaylists, workPlaylistsQuery, type Playlist } from "./data";
import { PlaylistCover, titlesCount } from "./covers";
import { PickerMenu, PickRow, useTicks } from "./Picker";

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
  const [name, setName] = useState("");
  const [nameError, setNameError] = useState("");
  const [making, setMaking] = useState(false);
  const nameId = useId();
  const lists = (playlists.data?.items ?? []).filter((p) => !p.smart);
  const { isIn, toggle, said, setSaid } = useTicks<Playlist>({
    work: props.work,
    held: (p) => holding.data?.playlists.includes(p.id) ?? false,
    readAt: holding.dataUpdatedAt,
    change: async (playlist, to) => {
      if (to) {
        const answer = await change.addEntries(playlist.id, [props.work]);
        return t("picker.added", { name: playlist.title, number: count(playlist.count + answer.items.length) });
      }
      // Its last entry in the whole playlist, read anew: every page, not what a page has loaded.
      await inTurn([
        async () => (await allEntries(playlist.id)).reverse().find((e) => e.work.id === props.work),
        async (entry) => entry && change.removeEntry(playlist.id, entry.id),
      ]);
      return t("picker.removed", { name: playlist.title });
    },
    settle: () => refreshPlaylists(client),
  });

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
    <PickerMenu
      label={t("picker.for", { title: props.title })}
      title={t("picker.title")}
      what={props.title}
      open={props.open}
      onClose={props.onClose}
      trigger={props.trigger}
      className={cx(props.onNight && "on-night", props.className)}
      said={said}
    >
      {playlists.isPending && <p className="pick-wait">{t("picker.loading")}</p>}
      {playlists.error && <p className="pick-err">{playlists.error.message}</p>}
      {lists.length > 0 && (
        <div className="pick-list" role="group" aria-label={t("picker.yours")}>
          {lists.map((playlist) => (
            <PickRow
              key={playlist.id}
              checked={isIn(playlist)}
              onToggle={() => void toggle(playlist)}
              art={<PlaylistCover playlist={playlist} className="pick-art" />}
              name={playlist.title}
              line={titlesCount(playlist.count)}
            />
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
          <BareButton type="submit" className="pick-new-go" disabled={making}>
            {t("picker.make")}
          </BareButton>
        </div>
        {nameError && (
          <p id={`${nameId}-error`} className="pick-err">
            {nameError}
          </p>
        )}
      </form>
    </PickerMenu>
  );
}
