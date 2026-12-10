// Who may download where (DESIGN.md#who-may-download-where): a profile's
// three download permissions in its limits, Download on (Off, Any device,
// Only these devices), Start downloads from another device and Manage
// everyone's downloads, then the offline limit; and their line in What …
// sees. The main profile has all three, shown held; an administrator
// turns a member account's downloads off on its main profile's limits.
import { useId } from "react";
import { useTranslation } from "react-i18next";
import { ago, andList } from "../format";
import { Choose, Section } from "../settings/common";
import { Icon, Switch } from "../ui";
import { hasTwin, shortOf } from "../downloads/data";
import type { Limits, LimitsInfo } from "./data";
import { Choice, FieldProblem } from "./parts";

type Device = LimitsInfo["devices"][number];

/** How long downloads play without Bosh: as long as they're kept, or these days. */
const OFFLINE_DAYS = [1, 3, 7, 14, 30];

/** Whether limits narrow what a profile sees: such a profile never manages downloads. */
export const limitsSeeing = (l: Limits) =>
  l.age !== null || l.libraries !== null || l.hidden.length > 0 || l.shown.length > 0;

/** The permissions as they hold: the account's off, the main profile's all three, chosen devices only apps. */
export function downloadRights(info: LimitsInfo, limits: Limits, top: Limits | null) {
  const accountOff = info.main ? !limits.downloads : top?.downloads === false;
  const to: "off" | "any" | string[] = accountOff
    ? "off"
    : info.main
      ? "any"
      : !limits.downloads
        ? "off"
        : (limits.download_devices ?? "any");
  const known = info.devices.filter((d) => Array.isArray(to) && to.includes(d.id));
  // Only apps chosen: no downloads in Bosh, so sending, managing and the offline limit go as at Off.
  const appsOnly = known.length > 0 && known.every((d) => d.kind === "app");
  const noBosh = to === "off" || appsOnly || (Array.isArray(to) && known.length === 0);
  const less = limitsSeeing(limits) || (!!top && limitsSeeing(top));
  return {
    accountOff,
    to,
    known,
    appsOnly,
    noBosh,
    less,
    send: !accountOff && (info.main || (!noBosh && limits.send_downloads)),
    manage: !accountOff && !less && (info.main || (!noBosh && limits.manage_downloads)),
  };
}

export function DownloadsPart(props: {
  id: string;
  info: LimitsInfo;
  limits: Limits;
  top: Limits | null;
  /** The main profile's name, editing another of its account's. */
  main: string | null;
  name: string;
  admin: boolean;
  hasAge: boolean;
  saved: boolean;
  error?: string;
  onChange: (next: Limits) => void;
}) {
  const { t } = useTranslation("limits");
  const { info, limits, top, name } = props;
  const radio = useId();
  const devicesId = useId();
  const appsId = useId();
  const r = downloadRights(info, limits, top);
  // The account's main profile, whose account it is.
  const owner = info.main ? name : (props.main ?? "");
  const accountWhy = t("downloads.accountOff", { name: owner });
  // Held where it is: the main profile's, or a whole account's off.
  const held = info.main || r.accountOff;
  const some = Array.isArray(r.to);
  const browsers = info.devices.filter((d) => d.kind === "browser");
  const apps = info.devices.filter((d) => d.kind === "app");
  const seenOf = (d: Device) =>
    d.kind === "app"
      ? t("downloads.used", { when: ago(d.seen) })
      : hasTwin(d, info.devices)
        ? t("downloads.opened", { when: ago(d.seen) })
        : t("downloads.lastOpened", { when: ago(d.seen) });
  const choose = (to: "off" | "any" | "some") => {
    if (to === "off") props.onChange({ ...limits, downloads: false });
    else if (to === "any") props.onChange({ ...limits, downloads: true, download_devices: null });
    // Every device, checked, as it's chosen.
    else props.onChange({ ...limits, downloads: true, download_devices: info.devices.map((d) => d.id) });
  };
  const toggle = (id: string, on: boolean) => {
    const now = new Set(Array.isArray(r.to) ? r.to : []);
    if (on) now.add(id);
    else now.delete(id);
    props.onChange({ ...limits, downloads: true, download_devices: [...now] });
  };
  const deviceList = (items: Device[], labelledBy: string) => (
    <ul className="ml-7 flex flex-col" aria-labelledby={labelledBy}>
      {items.map((d) => (
        <li key={d.id}>
          <label className="flex min-h-11 cursor-pointer items-start gap-3 py-1.5">
            <input
              type="checkbox"
              checked={Array.isArray(r.to) && r.to.includes(d.id)}
              onChange={(event) => toggle(d.id, event.target.checked)}
              className="mt-1 size-4 accent-primary"
            />
            <span className="flex flex-col">
              <span className="text-md text-ink">{d.name}</span>
              <small className="text-sm text-muted">{seenOf(d)}</small>
            </span>
          </label>
        </li>
      ))}
    </ul>
  );
  const needs = t("downloads.needs");
  // Why each switch is held, where it is and not just the main profile's.
  const sendWhy = r.accountOff ? accountWhy : !info.main && r.noBosh ? needs : undefined;
  const manageWhy = (() => {
    if (r.accountOff) return accountWhy;
    if (r.less) return info.main ? t("downloads.ownLimits") : t("downloads.notWithLimits");
    return !info.main && r.noBosh ? needs : undefined;
  })();
  // The offline limit, for a profile with an age limit or a PIN whose downloads aren't off; never past the main profile's.
  const offline =
    !r.noBosh && !info.main && (props.hasAge || info.has_pin)
      ? [null, ...OFFLINE_DAYS].filter(
          (days) => !top?.offline_days || days === limits.offline_days || (days !== null && days <= top.offline_days),
        )
      : null;
  return (
    <Section id={props.id} title={t("downloads.title")} saved={props.saved}>
      {info.main && props.admin && (
        <Switch
          label={t("downloads.account", { name })}
          checked={limits.downloads}
          hint={limits.downloads ? t("downloads.accountOn", { name }) : t("downloads.accountOffLine")}
          onChange={(on) => props.onChange({ ...limits, downloads: on })}
        />
      )}
      {!(info.main && props.admin) && (r.accountOff || info.main) && (
        <p className="flex items-start gap-2 text-base text-ink-soft">
          <Icon name="lock" className="mt-0.5 size-4 shrink-0 text-muted" />
          <span>{r.accountOff ? t("downloads.accountLocked", { name: owner }) : t("downloads.main", { name })}</span>
        </p>
      )}
      <fieldset className="flex flex-col gap-1">
        <legend className="sr-only">{t("downloads.on")}</legend>
        <Choice
          name={radio}
          checked={r.to === "off"}
          disabled={held}
          label={t("downloads.off")}
          onChange={() => choose("off")}
        />
        <Choice
          name={radio}
          checked={r.to === "any"}
          disabled={held}
          label={t("downloads.any")}
          onChange={() => choose("any")}
        />
        <Choice
          name={radio}
          checked={some}
          disabled={held}
          label={t("downloads.some")}
          line={some ? undefined : t("downloads.someLine")}
          onChange={() => choose("some")}
        />
        {some && (
          <>
            <span id={devicesId} className="sr-only">
              {t("downloads.devices", { name })}
            </span>
            {browsers.length ? (
              deviceList(browsers, devicesId)
            ) : (
              <p className="ml-7 text-sm text-muted">{t("downloads.noDevices")}</p>
            )}
            {apps.length > 0 && (
              <>
                <p id={appsId} className="mt-2 ml-7 text-sm font-semibold text-muted">
                  {t("downloads.apps")}
                </p>
                {deviceList(apps, appsId)}
              </>
            )}
            {info.devices.length > 0 && r.known.length === 0 && (
              <p className="ml-7 text-sm text-caution">{t("downloads.noneChosen", { name })}</p>
            )}
            {r.appsOnly && <p className="ml-7 text-sm text-caution">{t("downloads.appsOnly")}</p>}
          </>
        )}
      </fieldset>
      <Switch
        label={t("downloads.send")}
        checked={r.send}
        held={held || r.noBosh}
        hint={sendWhy}
        onChange={(on) => props.onChange({ ...limits, send_downloads: on })}
      />
      <Switch
        label={t("downloads.manage")}
        checked={r.manage}
        held={held || r.noBosh || r.less}
        hint={manageWhy}
        onChange={(on) => props.onChange({ ...limits, manage_downloads: on })}
      />
      {offline && (
        <div className="max-w-[22rem]">
          <Choose
            label={t("downloads.offline")}
            value={limits.offline_days === null ? "" : String(limits.offline_days)}
            choices={offline.map((days) => ({
              value: days === null ? "" : String(days),
              label: days === null ? t("downloads.kept") : t("downloads.days", { count: days }),
            }))}
            onChange={(value) => props.onChange({ ...limits, offline_days: value ? Number(value) : null })}
          />
        </div>
      )}
      <FieldProblem error={props.error} />
    </Section>
  );
}

/** The Downloads line of What … sees, worded here (the server words the others). */
export function DownloadsSeesLine({ info }: { info: LimitsInfo }) {
  const { t } = useTranslation("limits");
  const top = info.within?.limits ?? null;
  const r = downloadRights(info, info.limits, top);
  let text: string;
  if (r.noBosh && !r.appsOnly) text = t("downloads.line.none");
  else {
    const where =
      r.to === "any" ? t("downloads.line.any") : t("downloads.line.some", { devices: andList(r.known.map(shortOf)) });
    text = [
      r.send && !r.noBosh ? t("downloads.line.sends", { where }) : `${where}.`,
      r.manage && !r.noBosh ? t("downloads.line.manages") : "",
    ]
      .filter(Boolean)
      .join(" ");
  }
  return (
    <li className="flex items-start gap-2.5 text-sm text-ink">
      <Icon name="download" className="mt-0.5 size-4 text-ink-soft" />
      <span>{text}</span>
    </li>
  );
}
