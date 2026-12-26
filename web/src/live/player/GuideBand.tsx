// The guide over the picture (DESIGN.md#live-tv, "The guide over the
// picture"): a band at the foot with the profile's Favorites and the
// channel's own group, each with what's on (and how far it is) and next,
// the channel playing marked Watching. The whole guide leaves for the
// guide page; choosing a row changes channel.
import { useQuery } from "@tanstack/react-query";
import { useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import { api, call } from "../../api";
import { PIcon } from "../../player/icons";
import { NamesLine, Unseen } from "../../ui";
import { ChannelLogo } from "../logo";
import { RegionTag, spokenName, twinRegion } from "../region";
import type { ChannelView, ProgramView } from "../watch";
import { nowAndNext, progressAt } from "./data";
import { timeOfDay } from "../../format";

const HOUR = 3_600_000;

function bandQuery(group: string | null) {
  return {
    queryKey: ["live", "guide", "band", group],
    staleTime: 60_000,
    queryFn: async () => {
      const at = Date.now();
      const window = { from: at - 60_000, to: at + 6 * HOUR, limit: 100 };
      const [favorites, own] = await Promise.all([
        call(api.GET("/api/v1/live/guide", { params: { query: { ...window, favorites: true } } })),
        group
          ? call(api.GET("/api/v1/live/guide", { params: { query: { ...window, group } } }))
          : Promise.resolve(null),
      ]);
      const seen = new Set<string>();
      const rows: { channel: ChannelView; programs: ProgramView[] }[] = [];
      for (const row of [...favorites.rows, ...(own?.rows ?? [])]) {
        if (seen.has(row.channel.id)) continue;
        seen.add(row.channel.id);
        rows.push(row);
      }
      return rows;
    },
  };
}

export function GuideBand(props: {
  channel: string;
  group: string | null;
  onWatch: (channel: ChannelView) => void;
  onClose: () => void;
  onWholeGuide: () => void;
  /** On a device's remote: the device, which a channel chosen here plays on. */
  device?: string | null;
}) {
  const { t } = useTranslation("live");
  const band = useQuery(bandQuery(props.group));
  const list = useRef<HTMLOListElement>(null);
  const placed = useRef(false);
  // Opening, focus goes to the channel playing (else the first).
  useEffect(() => {
    if (placed.current || !band.data) return;
    placed.current = true;
    const here =
      list.current?.querySelector<HTMLElement>("[aria-current=true]") ??
      list.current?.querySelector<HTMLElement>("button");
    here?.focus({ preventScroll: true });
    here?.scrollIntoView?.({ block: "center" });
  }, [band.data]);
  const at = Date.now();
  return (
    <aside className="lv-pguide" id="lv-pguide" aria-labelledby="lv-pguide-h">
      <div className="p-view-head">
        <h2 id="lv-pguide-h">{t("band.title")}</h2>
        <span className="lv-pguide-sub">{t("band.sub", { time: timeOfDay(at) })}</span>
        <button type="button" className="p-quiet lv-pg-all" onClick={props.onWholeGuide}>
          {t("band.whole")}
        </button>
        <button type="button" className="p-button" aria-label={t("band.close")} onClick={props.onClose}>
          <PIcon name="close" />
        </button>
      </div>
      {band.isPending && <p className="lv-pg-note">{t("band.loading")}</p>}
      {band.error && <p className="lv-pg-note">{band.error.message}</p>}
      {band.data && band.data.length === 0 && <p className="lv-pg-note">{t("band.none")}</p>}
      {band.data && band.data.length > 0 && (
        <ol ref={list} className="lv-pg-list">
          {band.data.map(({ channel, programs }) => {
            const here = channel.id === props.channel;
            const { now, next } = nowAndNext(programs, at);
            const region = twinRegion(channel);
            const share = now ? progressAt(now, at) : 0;
            return (
              <li key={channel.id}>
                <button
                  type="button"
                  className={here ? "lv-pg-row is-here" : "lv-pg-row"}
                  aria-current={here || undefined}
                  onClick={() => (here ? props.onClose() : props.onWatch(channel))}
                >
                  <ChannelLogo
                    id={channel.id}
                    name={channel.name}
                    logo={channel.logo}
                    plate={channel.logo_plate}
                    offline={channel.offline}
                    className="lv-pg-logo"
                  />
                  <span className="lv-pg-ch">
                    {channel.number && <b>{channel.number}</b>}
                    <span className="lv-pg-name" dir="auto" aria-hidden={region ? true : undefined}>
                      {channel.name}
                    </span>
                    {region && (
                      <>
                        <span aria-hidden="true">
                          <RegionTag region={region} className="lv-region lv-pregion" />
                        </span>
                        <Unseen>{spokenName(channel)}</Unseen>
                      </>
                    )}
                    <Unseen>{channel.offline && t("guide.offline")}</Unseen>
                  </span>
                  <span className="lv-pg-now">
                    <strong dir="auto">{now ? now.title : t("guide.noGuide")}</strong>
                    {now && (
                      <span className="lv-pg-bar">
                        <i style={{ width: `${share * 100}%` }} />
                      </span>
                    )}
                  </span>
                  <span className="lv-pg-next">
                    {next && (
                      <NamesLine lead={<b>{timeOfDay(next.start)}</b>} text={` ${next.title}`} names={[next.title]} />
                    )}
                  </span>
                  {here && (
                    <span className="lv-pg-here">
                      {props.device ? (
                        <NamesLine text={t("cast.onDevice", { device: props.device })} names={[props.device]} />
                      ) : (
                        t("band.watching")
                      )}
                    </span>
                  )}
                </button>
              </li>
            );
          })}
        </ol>
      )}
    </aside>
  );
}
