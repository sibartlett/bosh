// Removing what another device has of a season asks first, as a title's one
// does (Control.tsx): the files go once Bosh opens there, and nothing here
// brings them back.
import { useTranslation } from "react-i18next";
import { AskFirst } from "../ui";
import { useAct, useEach } from "./acting";
import { endDownload, longName, plainName, shortName, type AccountDevice, type Download } from "./data";

/** A season's episodes on another device. */
export interface OnOther {
  from: string;
  there: Download[];
  /** How many more are on their way there, which stay asked for. */
  coming: number;
}

export function RemoveSeasonFrom(props: {
  season: number;
  /** Its first episode. */
  work: string;
  gone: OnOther;
  devices: AccountDevice[] | undefined;
  onDone: () => void;
}) {
  const { t } = useTranslation("downloads");
  const { season, devices } = props;
  const { from, there, coming } = props.gone;
  const { problem, busy, act } = useAct(props.onDone);
  const { each } = useEach(from, props.work);
  const count = there.length;
  return (
    <AskFirst
      title={t("remove.titleFrom", { what: t("remove.season", { number: season }), device: longName(from, devices) })}
      confirm={count === 1 ? t("remove.it") : t("remove.count", { count })}
      kind="danger-fill"
      busy={busy ? t("remove.removing") : false}
      error={problem}
      onCancel={props.onDone}
      onConfirm={() =>
        void act(
          () => each(there, endDownload),
          t("said.removedCountFrom", { count, device: shortName(from, devices) }),
        )
      }
    >
      <p>
        {t("remove.goesFrom", { count, device: plainName(from, devices) })} {t("remove.again", { count })}
        {coming > 0 && ` ${t("remove.stillComing", { count: coming })}`}
      </p>
    </AskFirst>
  );
}
