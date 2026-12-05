// Groups, the picker (DESIGN.md#live-tv, "Many groups"; a sheet on
// phones): a search across groups and regions; then Your channels,
// Favorites and Every channel; the profile's pinned groups; the groups
// with no region; and each region, closed, its groups drawn when it opens.
// Choosing a group shows it; a pin keeps it in the row of pills, up to 8.
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { count } from "../../format";
import { Icon } from "../../ui";
import { byRegion, finds, regionName } from "../data";
import { RegionTag } from "../parts";
import { pinsOf, PINS_AT_MOST, sameView, type Group, type Groups, type Start, type View } from "./views";

/** A search shows this many groups at most. */
const FOUND_AT_MOST = 100;

export function Picker(props: {
  groups: Groups;
  start: Start | undefined;
  view: View;
  onChoose: (view: View) => void;
  onPin: (group: string, on: boolean) => void;
  onClose: () => void;
}) {
  const { t } = useTranslation("live");
  const dialog = useRef<HTMLDialogElement>(null);
  const [find, setFind] = useState("");
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set());
  useEffect(() => {
    const element = dialog.current;
    if (!element) return;
    if (typeof element.showModal === "function") element.showModal();
    else element.setAttribute("open", "");
    return () => {
      if (typeof element.close === "function" && element.open) element.close();
    };
  }, []);
  const groups = props.groups.items;
  const pins = pinsOf(props.start);
  const full = pins.length >= PINS_AT_MOST;
  const total = groups.reduce((sum, g) => sum + g.channels, 0);
  const current = (view: View) => sameView(props.view, view);

  const row = (g: Group, where: "list" | "region" | "find") => {
    const pinned = pins.includes(g.id);
    const name = g.name || t("channels.noGroup");
    const channels = t("picker.channels", { count: g.channels, shown: count(g.channels) });
    return (
      <li key={g.id} className="lv-pick-row">
        <button
          type="button"
          className="lv-pick-go"
          aria-current={current({ kind: "group", id: g.id }) || undefined}
          onClick={() => props.onChoose({ kind: "group", id: g.id })}
        >
          <span className="lv-pick-name">
            {where !== "region" && <RegionTag region={g.region} className="lv-region" />}
            {name}
          </span>
          <small>
            {where === "find" && g.region ? t("picker.inRegion", { region: regionName(g.region), channels }) : channels}
          </small>
        </button>
        <button
          type="button"
          className="lv-pin"
          aria-pressed={pinned}
          aria-label={pinned ? t("picker.unpin", { name }) : t("picker.pin", { name })}
          title={
            pinned
              ? t("picker.unpinShort")
              : full
                ? t("picker.fullShort", { count: PINS_AT_MOST })
                : t("picker.pinShort")
          }
          aria-disabled={(!pinned && full) || undefined}
          onClick={() => {
            if (!pinned && full) return;
            props.onPin(g.id, !pinned);
          }}
        >
          <Icon name="pushpin" className={pinned ? "lv-icon fill-current" : "lv-icon"} />
        </button>
      </li>
    );
  };

  const q = find.trim();
  let body;
  if (q) {
    const hits = groups.filter((g) => finds(q, g.region ?? "", g.name) || (g.region ? finds(q, g.region) : false));
    body =
      hits.length === 0 ? (
        <p className="lv-pick-none">{t("picker.noneFound", { find: q })}</p>
      ) : (
        <>
          <p className="lv-pick-count" role="status">
            {t("picker.found", { count: hits.length, shown: count(hits.length) })}
          </p>
          <ul className="lv-pick-list">{hits.slice(0, FOUND_AT_MOST).map((g) => row(g, "find"))}</ul>
          {hits.length > FOUND_AT_MOST && <p className="lv-pick-more">{t("picker.more", { count: FOUND_AT_MOST })}</p>}
        </>
      );
  } else {
    const regions = byRegion(groups);
    const noRegion = regions.find((r) => r.region === "")?.groups ?? [];
    const withRegion = regions
      .filter((r) => r.region !== "")
      .sort((a, b) => regionName(a.region).localeCompare(regionName(b.region)));
    const pinnedGroups = pins.map((id) => groups.find((g) => g.id === id)).filter((g): g is Group => !!g);
    const picks = props.start && !props.start.pinned ? props.start.groups.length : 0;
    body = (
      <>
        <ul className="lv-pick-list">
          <li className="lv-pick-row">
            <button
              type="button"
              className="lv-pick-go"
              aria-current={current({ kind: "start" }) || undefined}
              onClick={() => props.onChoose({ kind: "start" })}
            >
              <span className="lv-pick-name">{t("guide.yours")}</span>
              <small>{t("picker.yoursLine")}</small>
            </button>
          </li>
          <li className="lv-pick-row">
            <button
              type="button"
              className="lv-pick-go"
              aria-current={current({ kind: "favorites" }) || undefined}
              onClick={() => props.onChoose({ kind: "favorites" })}
            >
              <span className="lv-pick-name">
                <Icon name="star" className="lv-icon fill-current" />
                {t("guide.favorites")}
              </span>
              <small>
                {t("picker.channels", { count: props.groups.favorites, shown: count(props.groups.favorites) })}
              </small>
            </button>
          </li>
          {/* On phones the guide's pills are gone, so Recently watched is here too. */}
          <li className="lv-pick-row">
            <button
              type="button"
              className="lv-pick-go"
              aria-current={current({ kind: "recent" }) || undefined}
              onClick={() => props.onChoose({ kind: "recent" })}
            >
              <span className="lv-pick-name">{t("guide.recent")}</span>
              <small>{t("picker.channels", { count: props.groups.recent, shown: count(props.groups.recent) })}</small>
            </button>
          </li>
          <li className="lv-pick-row">
            <button
              type="button"
              className="lv-pick-go"
              aria-current={current({ kind: "all" }) || undefined}
              onClick={() => props.onChoose({ kind: "all" })}
            >
              <span className="lv-pick-name">{t("guide.every")}</span>
              <small>{t("picker.everyLine", { shown: count(total) })}</small>
            </button>
          </li>
        </ul>
        <h3 className="lv-pick-h">
          {t("picker.pinnedHead")}{" "}
          <small>{t("picker.pinnedOf", { count: pinnedGroups.length, of: PINS_AT_MOST })}</small>
        </h3>
        {pinnedGroups.length > 0 ? (
          <ul className="lv-pick-list">{pinnedGroups.map((g) => row(g, "list"))}</ul>
        ) : (
          <p className="lv-pick-hint">{picks > 0 ? t("picker.pinHintPicks", { count: picks }) : t("picker.pinHint")}</p>
        )}
        {noRegion.length > 0 && (
          <>
            <h3 className="lv-pick-h">
              {t("picker.noRegion")} <small>{count(noRegion.length)}</small>
            </h3>
            <ul className="lv-pick-list">{noRegion.map((g) => row(g, "list"))}</ul>
          </>
        )}
        {withRegion.length > 0 && (
          <>
            <h3 className="lv-pick-h">
              {t("picker.byRegion")} <small>{count(withRegion.length)}</small>
            </h3>
            <ul className="lv-pick-regions">
              {withRegion.map(({ region, groups: list }) => {
                const channels = list.reduce((sum, g) => sum + g.channels, 0);
                const isOpen = open.has(region);
                return (
                  <li key={region}>
                    <details
                      className="lv-pick-region"
                      open={isOpen}
                      onToggle={(event) => {
                        const now = (event.currentTarget as HTMLDetailsElement).open;
                        setOpen((was) => {
                          if (was.has(region) === now) return was;
                          const next = new Set(was);
                          if (now) next.add(region);
                          else next.delete(region);
                          return next;
                        });
                      }}
                    >
                      <summary>
                        <span className="lv-region">{region}</span>
                        <span className="lv-pick-rname">{regionName(region)}</span>
                        <small>
                          {t("picker.regionCounts", {
                            count: list.length,
                            groups: count(list.length),
                            channels: count(channels),
                          })}
                        </small>
                        <Icon name="down" className="lv-icon lv-pick-chev" />
                      </summary>
                      {/* Drawn when it opens: a region can hold hundreds. */}
                      {isOpen && <ul className="lv-pick-list">{list.map((g) => row(g, "region"))}</ul>}
                    </details>
                  </li>
                );
              })}
            </ul>
          </>
        )}
      </>
    );
  }

  return (
    <dialog
      ref={dialog}
      className="lv-dialog lv-picker-dlg"
      aria-labelledby="lv-picker-title"
      onCancel={(event) => {
        event.preventDefault();
        props.onClose();
      }}
      onClick={(event) => {
        // A click on the backdrop closes it.
        if (event.target === dialog.current) props.onClose();
      }}
    >
      <div className="lv-rule-head">
        <h2 id="lv-picker-title">{t("guide.groups")}</h2>
        <button type="button" className="lv-dlg-x on-paper" aria-label={t("picker.close")} onClick={props.onClose}>
          <Icon name="close" className="lv-icon" />
        </button>
      </div>
      <div className="lv-pick-find">
        <label className="lv-find">
          <Icon name="search" className="lv-icon" />
          <input
            type="search"
            placeholder={t("picker.find")}
            aria-label={t("picker.find")}
            value={find}
            autoFocus
            onChange={(event) => setFind(event.target.value)}
          />
        </label>
      </div>
      <div className="lv-pick-body">{body}</div>
    </dialog>
  );
}
