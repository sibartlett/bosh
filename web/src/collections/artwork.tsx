// Choosing a collection's or a box set's artwork (DESIGN.md#choosing-a-collections-artwork):
// a grid of tiles for its poster or its backdrop, each a radio: Automatic
// (the cover the server makes, or its first film's backdrop), TMDB's for a
// box set, None for a backdrop, the picture chosen before, Plex's, its
// films' pictures, a picture added from this computer or from a link.
// Pictures added are kept by the server and chosen by their hash.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useRef, useState, type KeyboardEvent } from "react";
import { useTranslation } from "react-i18next";
import { api, call } from "../api";
import { handOn } from "../focusNearby";
import type { components } from "../schema";
import {
  BareButton,
  BareRadio,
  Button,
  Dialog,
  DialogCancel,
  DialogFoot,
  DialogSave,
  Icon,
  Problem,
  Spinner,
} from "../ui";
import { collectionQuery, refreshCollections, type Collection } from "./data";
import { useSay } from "./say";
import { lastOpened, onModals } from "../ui/modal";
import "../work.css";

export type ArtworkPick = components["schemas"]["ArtworkPick"];
type PictureInfo = components["schemas"]["PictureInfo"];
type AddedPicture = components["schemas"]["AddedPicture"];
export type ArtworkKind = "poster" | "backdrop";

/** One side's choices, a collection's or a box set's. */
export type ArtworkSide = {
  chosen: string;
  work?: string | null;
  automatic?: PictureInfo | null;
  own?: PictureInfo | null;
  plex?: PictureInfo | null;
  tmdb?: PictureInfo | null;
  works: components["schemas"]["ArtworkWork"][];
};

/** What's chosen now, as a pick. */
export function savedPick(side: ArtworkSide): ArtworkPick {
  switch (side.chosen) {
    case "none":
      return { kind: "none" };
    case "tmdb":
      return { kind: "tmdb" };
    case "plex":
      return { kind: "plex" };
    case "work":
      return side.work ? { kind: "work", work: side.work } : { kind: "automatic" };
    case "own":
      return side.own ? { kind: "picture", picture: side.own.hash } : { kind: "automatic" };
    default:
      return { kind: "automatic" };
  }
}

/** Whether two picks are the same choice. */
export function samePick(a: ArtworkPick, b: ArtworkPick): boolean {
  if (a.kind !== b.kind) return false;
  if (a.kind === "work" && b.kind === "work") return a.work === b.work;
  if (a.kind === "picture" && b.kind === "picture") return a.picture === b.picture;
  return true;
}

/** Adds a picture from this computer: a JPEG, PNG or WebP. */
export function addPicture(file: File): Promise<AddedPicture> {
  return call(
    api.POST("/api/v1/artwork/pictures", {
      body: file as unknown as string,
      bodySerializer: (body: unknown) => body as BodyInit,
      headers: { "Content-Type": file.type || "application/octet-stream" },
    }),
  );
}

/** Fetches a picture from a link; the server keeps its own copy. */
export function addPictureFromLink(url: string): Promise<AddedPicture> {
  return call(api.POST("/api/v1/artwork/pictures/link", { body: { url } }));
}

/** A picture added in this dialog: a tile of its own, checked. */
export type Added = AddedPicture & { link: boolean };

/** The choice an added picture is. */
const pickOf = ({ hash, link }: Added): ArtworkPick => ({
  kind: "picture",
  picture: hash,
  ...(link && { link }),
});

/** With one more: the same picture again keeps its one tile, which says how it came last. */
export const withAdded = (added: Added[], picture: Added): Added[] =>
  added.some((a) => a.hash === picture.hash)
    ? added.map((a) => (a.hash === picture.hash ? picture : a))
    : [...added, picture];

/**
 * One side's tiles. `chosen` is the draft's pick; `added` the pictures
 * added since the tiles opened, each a tile.
 */
export function ArtTiles({
  kind,
  side,
  chosen,
  added,
  busy,
  adding,
  plex,
  onChoose,
  onAdd,
  onAdding,
}: {
  kind: ArtworkKind;
  side: ArtworkSide;
  chosen: ArtworkPick;
  added: Added[];
  /** While a choice saves. */
  busy: boolean;
  /** The side a picture is on its way to, if any: one at a time for both, as the last to finish would win. */
  adding: ArtworkKind | null;
  /** Collections only: the Plex tile when a move brought one. */
  plex?: boolean;
  onChoose: (pick: ArtworkPick) => void;
  onAdd: (picture: Added) => void;
  /** Says when one sets off for this side, from this computer or a link, and when none is left: it's chosen once it's here. */
  onAdding: (side: ArtworkKind | null) => void;
}) {
  const { t } = useTranslation("collections");
  const name = useId();
  const file = useRef<HTMLInputElement>(null);
  const linkTile = useRef<HTMLButtonElement>(null);
  const linkField = useRef<HTMLDivElement>(null);
  const linkInput = useRef<HTMLInputElement>(null);
  const [linking, setLinking] = useState(false);
  const [link, setLink] = useState("");
  const poster = kind === "poster";
  // From this computer or from a link: one at a time, so what was wrong with the last goes as the next starts.
  const add = useMutation({
    mutationFn: (from: File | string) => (typeof from === "string" ? addPictureFromLink(from) : addPicture(from)),
    onMutate: () => onAdding(kind),
    onSettled: () => onAdding(null),
    onSuccess: (answer, from) => {
      const picture = { ...answer, link: typeof from === "string" };
      if (picture.link && linkField.current && linkTile.current) handOn(linkField.current, linkTile.current);
      onAdd(picture);
      onChoose(pickOf(picture));
      if (!picture.link) return;
      setLinking(false);
      setLink("");
    },
  });
  const byLink = typeof add.variables === "string";
  const uploading = add.isPending && !byLink;
  const fetching = add.isPending && byLink;
  const linkError = byLink ? add.error : null;
  // A link refused: to its field, once it says what's wrong.
  useEffect(() => {
    if (linkError && linkField.current && linkInput.current) handOn(linkField.current, linkInput.current);
  }, [linkError]);
  // Each goes off by itself, not with their fieldset, which would take focus from the one that has it.
  const off = busy || adding !== null || add.isPending;
  const fetchNow = () => {
    if (link.trim() && !off) add.mutate(link.trim());
  };
  const size = (p: { width?: number | null; height?: number | null }) =>
    p.width && p.height ? `${p.width} × ${p.height}` : null;
  const tile = (
    key: string,
    pick: ArtworkPick,
    picture: PictureInfo | AddedPicture | null | undefined,
    title: string,
    hint: string | null,
    icon: "refresh" | "close" = "refresh",
  ) => (
    <label key={key} className="art-opt">
      <BareRadio
        name={name}
        checked={samePick(chosen, pick)}
        disabled={off}
        onChange={() => onChoose(pick)}
        aria-label={[title, hint].filter(Boolean).join(", ")}
      />
      {picture ? (
        <img src={picture.address} alt="" loading="lazy" />
      ) : (
        <span className="art-auto">
          <Icon name={icon} />
        </span>
      )}
      <span>
        <strong>{title}</strong>
        {hint && <small>{hint}</small>}
      </span>
    </label>
  );
  const own = side.own && !added.some((a) => a.hash === side.own?.hash) ? side.own : null;
  return (
    <>
      <fieldset className={`art-grid art-${kind}`}>
        <legend className="sr-only">{poster ? t("art.poster") : t("art.backdrop")}</legend>
        {side.tmdb &&
          tile(
            "tmdb",
            { kind: "tmdb" },
            side.tmdb,
            t("art.fromTmdb"),
            poster ? t("art.tmdbPoster") : t("art.tmdbBackdrop"),
          )}
        {tile(
          "automatic",
          { kind: "automatic" },
          side.automatic,
          t("art.automatic"),
          poster ? t("art.automaticPoster") : t("art.automaticBackdrop"),
        )}
        {!poster && tile("none", { kind: "none" }, null, t("art.none"), t("art.noneHint"), "close")}
        {own &&
          tile(
            "own",
            { kind: "picture", picture: own.hash },
            own,
            t("art.yourChoice"),
            side.chosen === "own" ? t("art.shownNow") : size(own),
          )}
        {plex &&
          side.plex &&
          tile("plex", { kind: "plex" }, side.plex, t("art.fromPlex"), size(side.plex) ?? t("art.fromPlexHint"))}
        {side.works.map((w) =>
          tile(
            `work-${w.work}`,
            { kind: "work", work: w.work },
            w.picture,
            w.title,
            poster ? t("art.filmPoster") : t("art.filmBackdrop"),
          ),
        )}
        {added.map((a) =>
          tile(`added-${a.hash}`, pickOf(a), a, a.link ? t("art.fromALink") : t("art.uploaded"), size(a)),
        )}
        <BareButton className="art-opt art-add" busy={uploading} disabled={off} onClick={() => file.current?.click()}>
          <span className="art-auto">{uploading ? <Spinner /> : <Icon name="upload" />}</span>
          <span>
            <strong>{t("art.addPicture")}</strong>
            <small>
              {adding === null || adding === kind
                ? t("art.addPictureHint")
                : adding === "poster"
                  ? t("art.waitsForPoster")
                  : t("art.waitsForBackdrop")}
            </small>
          </span>
        </BareButton>
        <BareButton
          ref={linkTile}
          className="art-opt art-add"
          // Focus can reach it for when the field goes, and it keeps it while the picture's saved: in a window
          // that's behind another, it isn't told it has it.
          reachable={fetching || (byLink && add.isSuccess)}
          disabled={off}
          aria-expanded={linking}
          onClick={() => setLinking((on) => !on)}
        >
          <span className="art-auto">
            <Icon name="link" />
          </span>
          <span>
            <strong>{t("art.fromLink")}</strong>
            <small>{t("art.fromLinkHint")}</small>
          </span>
        </BareButton>
      </fieldset>
      <input
        ref={file}
        type="file"
        accept="image/jpeg,image/png,image/webp"
        className="sr-only"
        tabIndex={-1}
        aria-hidden="true"
        onChange={(event) => {
          const chosenFile = event.target.files?.[0];
          event.target.value = "";
          if (chosenFile && !off) add.mutate(chosenFile);
        }}
      />
      {!byLink && add.error && <Problem error={add.error} />}
      {linking && (
        // Not a form: the editor around a dialog is one.
        <div ref={linkField} className="art-link">
          <label htmlFor={`${name}-link`}>{t("art.linkLabel")}</label>
          <div className="art-link-row">
            <input
              ref={linkInput}
              id={`${name}-link`}
              type="url"
              inputMode="url"
              value={link}
              autoFocus
              readOnly={fetching}
              aria-invalid={linkError ? true : undefined}
              aria-describedby={`${name}-link-note`}
              onChange={(event) => setLink(event.target.value)}
              onKeyDown={(event) => {
                if (event.key !== "Enter") return;
                event.preventDefault();
                fetchNow();
              }}
            />
            <Button kind="secondary" busy={fetching && t("art.fetching")} disabled={off} onClick={fetchNow}>
              {t("art.fetch")}
            </Button>
          </div>
          <p id={`${name}-link-note`} className={linkError ? "art-link-error" : "art-link-note"}>
            {linkError ? linkError.message : t("art.keepsCopy")}
          </p>
        </div>
      )}
    </>
  );
}

/** A collection's choices, for administrators. */
export function collectionArtworkQuery(id: string) {
  return {
    queryKey: ["collections", "artwork", id],
    queryFn: () => call(api.GET("/api/v1/collections/{id}/artwork", { params: { path: { id } } })),
    staleTime: 0,
  };
}

/** A draft of a collection's artwork: each side changed, by its pick. */
export type ArtworkDraft = { poster?: ArtworkPick; backdrop?: ArtworkPick };

/** What the page says once a change is saved. */
export function savedWords(t: (key: string) => string, draft: ArtworkDraft, noBackdropLeft: boolean): string {
  const words = [t("art.saved")];
  if (draft.poster) words.push(draft.poster.kind === "automatic" ? t("art.posterAutomatic") : t("art.posterShows"));
  if (draft.backdrop)
    words.push(
      draft.backdrop.kind === "none" || (draft.backdrop.kind === "automatic" && noBackdropLeft)
        ? t("art.noBackdrop")
        : draft.backdrop.kind === "automatic"
          ? t("art.backdropAutomatic")
          : t("art.backdropShows"),
    );
  return words.join(" ");
}

/** What a screen reader hears once a picture added is here: `next` is what's left to do, unless it's what was chosen `before`. */
export function cameWords(
  t: (key: string) => string,
  picture: Added,
  { before, next }: { before: ArtworkPick; next: string },
): string {
  return [
    picture.link ? t("art.fetched") : t("art.added"),
    samePick(before, pickOf(picture)) ? t("art.chosenAsBefore") : next,
  ].join(" ");
}

/**
 * Choose artwork for a collection: Poster and Backdrop tabs, a draft of
 * both, saved together. With `onUse`, its primary is Use these and the
 * draft goes back to the editor, written by the editor's Save.
 */
export function CollectionArtworkDialog({
  collection,
  initial,
  onClose,
  onUse,
}: {
  collection: Pick<Collection, "id" | "title">;
  /** The editor's draft so far. */
  initial?: ArtworkDraft;
  onClose: (saved?: string) => void;
  onUse?: (draft: ArtworkDraft) => void;
}) {
  const { t } = useTranslation("collections");
  const client = useQueryClient();
  const art = useQuery(collectionArtworkQuery(collection.id));
  const [tab, setTab] = useState<ArtworkKind>("poster");
  const [draft, setDraft] = useState<ArtworkDraft>(initial ?? {});
  const [added, setAdded] = useState<Record<ArtworkKind, Added[]>>({ poster: [], backdrop: [] });
  const [adding, setAdding] = useState<ArtworkKind | null>(null);
  const { say, live } = useSay();
  const tabs = useRef<HTMLDivElement>(null);
  /** Says it from this dialog, once "Discard changes?" isn't over it: nothing under that is heard. */
  const sayHere = (words: string) => {
    if (lastOpened("dialog[open]")?.contains(tabs.current)) return say(words);
    const stop = onModals((opened) => {
      if (opened) return;
      stop();
      say(words);
    });
  };
  const ids = useId();
  const kinds: ArtworkKind[] = ["poster", "backdrop"];
  const changed = art.data
    ? kinds.filter((k) => {
        const pick = draft[k];
        return pick && !samePick(pick, savedPick(art.data[k]));
      })
    : [];
  const body: ArtworkDraft = Object.fromEntries(changed.map((k) => [k, draft[k]]));
  // For the editor, what counts is a change from the draft it gave: Use
  // these may hand back the saved choice, clearing the editor's.
  const dirty =
    onUse && art.data
      ? kinds.some((k) => {
          const saved = savedPick(art.data[k]);
          return !samePick(draft[k] ?? saved, initial?.[k] ?? saved);
        })
      : changed.length > 0;
  const save = useMutation({
    mutationFn: () =>
      call(api.PATCH("/api/v1/collections/{id}/artwork", { params: { path: { id: collection.id } }, body })),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: collectionArtworkQuery(collection.id).queryKey });
      void client.invalidateQueries({ queryKey: collectionQuery(collection.id).queryKey });
      void refreshCollections(client);
      const noBackdropLeft = !art.data?.backdrop.automatic;
      onClose(savedWords(t as (key: string) => string, body, noBackdropLeft));
    },
  });
  const move = (event: KeyboardEvent<HTMLDivElement>) => {
    const by = event.key === "ArrowRight" || event.key === "ArrowLeft" ? 1 : 0;
    if (!by) return;
    event.preventDefault();
    const next = tab === "poster" ? "backdrop" : "poster";
    setTab(next);
    document.getElementById(`${ids}-tab-${next}`)?.focus();
  };
  const use = () => {
    onUse?.(body);
    onClose();
  };
  return (
    <Dialog
      open
      onClose={() => onClose()}
      title={t("art.title")}
      className="adm-dialog wide"
      description={t("art.description", { name: collection.title })}
      closeButton
      editor={{
        // One on its way would be chosen.
        dirty: dirty || adding !== null,
        saving: save.isPending,
        discard: t("art.discard", { name: collection.title }),
      }}
    >
      {live}
      {art.error && !art.data ? (
        <Problem error={art.error} retry={() => void art.refetch()} />
      ) : !art.data ? (
        <Spinner />
      ) : (
        <>
          <div ref={tabs} className="art-tabs" role="tablist" aria-label={t("art.kind")} onKeyDown={move}>
            {kinds.map((k) => (
              <button
                key={k}
                type="button"
                role="tab"
                id={`${ids}-tab-${k}`}
                aria-selected={tab === k}
                aria-controls={`${ids}-panel-${k}`}
                tabIndex={tab === k ? 0 : -1}
                onClick={() => setTab(k)}
              >
                {k === "poster" ? t("art.poster") : t("art.backdrop")}
              </button>
            ))}
          </div>
          {kinds.map((k) => (
            <div
              key={k}
              role="tabpanel"
              id={`${ids}-panel-${k}`}
              aria-labelledby={`${ids}-tab-${k}`}
              hidden={tab !== k}
            >
              <ArtTiles
                kind={k}
                side={art.data[k]}
                plex
                chosen={draft[k] ?? savedPick(art.data[k])}
                added={added[k]}
                busy={save.isPending}
                adding={adding}
                onChoose={(pick) => setDraft((now) => ({ ...now, [k]: pick }))}
                onAdd={(picture) => {
                  setAdded((now) => ({ ...now, [k]: withAdded(now[k], picture) }));
                  sayHere(
                    cameWords(t as (key: string) => string, picture, {
                      before: initial?.[k] ?? savedPick(art.data[k]),
                      next: onUse ? t("art.chosenUse") : t("art.chosenSave"),
                    }),
                  );
                }}
                onAdding={setAdding}
              />
            </div>
          ))}
        </>
      )}
      {save.error && <Problem error={save.error} />}
      <DialogFoot sticky>
        <DialogCancel>{t("art.cancel")}</DialogCancel>
        <DialogSave
          type="button"
          ready={dirty && adding === null}
          busy={save.isPending && t("art.saving")}
          onClick={() => (onUse ? use() : save.mutate())}
        >
          {onUse ? t("art.use") : t("art.save")}
        </DialogSave>
      </DialogFoot>
    </Dialog>
  );
}
