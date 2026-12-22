import { useEffect, useRef, useState } from "react";
import { Link } from "react-router";
import { timeZoneChoices } from "../settings/places";
import { Destination } from "../Destination";
import { useQuery, useMutation, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { api, call } from "../api";
import { allowPush, pushBlocked, pushPossible, refusePush, usePushHere, usePushRefusal } from "../downloads/push";
import { choices, destinations, usePreferences, type Preferences } from "../notices";
import { Button, Field, Problem, Switch } from "../ui";
import { AccountHead } from "./parts";

const library = ["new_episodes", "list_available", "requests", "download_ready"];
function clock(minutes: number) {
  return [Math.floor(minutes / 60), minutes % 60].map((n) => String(n).padStart(2, "0")).join(":");
}
/** A time of day, saved once the field or the page is left: each digit typed makes a time of its own. */
function Time({ label, value, save }: { label: string; value: number; save: (minutes: number) => void }) {
  const [typed, setTyped] = useState<string | null>(null);
  useEffect(() => setTyped(null), [value]);
  const leave = () => {
    const [hours, minutes] = (typed ?? "").split(":").map(Number);
    if (typed && typed !== clock(value)) save(hours! * 60 + minutes!);
    else setTyped(null);
  };
  const last = useRef(leave);
  useEffect(() => void (last.current = leave));
  useEffect(() => () => last.current(), []);
  return (
    <Field
      label={label}
      type="time"
      value={typed ?? clock(value)}
      onChange={(e) => setTyped(e.target.value)}
      onBlur={leave}
      onKeyDown={(e) => {
        if (e.key === "Enter") leave();
      }}
    />
  );
}

export function NotificationsArea({ main }: { main: boolean }) {
  const { t } = useTranslation("account");
  const services = useQuery(destinations);
  const columns = (["bosh", "push", "email", "ntfy", "discord"] as const).filter(
    (c) => c === "bosh" || c === "push" || services.data?.some((v) => v.service === c && v.connected && !v.paused),
  );
  const { prefs, save, error, change } = usePreferences();
  const client = useQueryClient();
  const test = useMutation({
    mutationFn: () => call(api.POST("/api/v1/notifications/test")),
    onSuccess: () => client.invalidateQueries({ queryKey: ["notifications"] }),
  });
  const on = usePushHere();
  const refused = usePushRefusal();
  const data = prefs.data;
  if (!data)
    return prefs.error ? <Problem error={prefs.error} retry={() => void prefs.refetch()} /> : <div aria-busy />;
  const server = Object.keys(data.kinds).filter((k) => !library.includes(k));
  const quiet = data.quiet;
  /** Never turns quiet hours back on: a field is left too as they're turned off. */
  function setQuiet(times: { from?: number; until?: number }) {
    if (!client.getQueryData<Preferences>(choices.queryKey)?.quiet) return;
    save.mutate((now) => (now.quiet ? { ...now, quiet: { ...now.quiet, ...times } } : now));
  }
  function grid(title: string, kinds: string[]) {
    return (
      <section>
        <div className="sticky top-[52px] z-10 flex items-center bg-paper py-3 wide:top-[60px]">
          <h2 className="flex-1 font-display text-subheading">{title}</h2>
          {columns.map((c) => (
            <span key={c} className="hidden w-20 text-center text-sm wide:block">
              {t(`nt.${c}`)}
            </span>
          ))}
        </div>
        {kinds.map((kind) => {
          const channels = data?.kinds[kind];
          if (!channels) return null;
          const held = kind === "backup_failed" || kind === "disk_low";
          const name = t("nt.kinds." + kind, { defaultValue: kind });
          return (
            <div key={kind} className="flex flex-wrap items-center border-b border-line py-2">
              <div className="w-full wide:flex-1">
                {name}
                {held && <small className="block text-muted">{t("nt.held")}</small>}
              </div>
              {columns.map((channel) => (
                <label
                  key={channel}
                  className="flex min-h-11 w-1/3 items-center gap-2 text-sm wide:w-20 wide:justify-center"
                >
                  <input
                    type="checkbox"
                    className="size-5 accent-primary"
                    aria-label={name + ", " + t(`nt.${channel}`)}
                    checked={!!channels[channel]}
                    disabled={held && channel === "bosh"}
                    onChange={(e) => change(kind, channel, e.target.checked)}
                  />
                  <span className="wide:hidden">{t(`nt.${channel}`)}</span>
                </label>
              ))}
            </div>
          );
        })}
      </section>
    );
  }
  return (
    <div className="flex max-w-[46rem] flex-col gap-section">
      <AccountHead title={t("areas.notifications.name")} />
      <section className="flex flex-col gap-4">
        <h2 className="font-display text-subheading">{t("nt.delivery")}</h2>
        <Switch
          label={t("nt.browser")}
          checked={on}
          disabled={!pushPossible() || pushBlocked()}
          hint={
            !pushPossible()
              ? t("nt.unavailable")
              : pushBlocked()
                ? t("nt.blocked")
                : refused
                  ? t("nt.refused")
                  : undefined
          }
          onChange={(value) => void (value ? allowPush() : refusePush())}
        />
        {services.data?.map((view) => (
          <Destination key={view.service + view.revision} view={view} />
        ))}
        {services.error && <Problem error={services.error} retry={() => void services.refetch()} />}
        <div>
          <Button kind="secondary" disabled={test.isPending} onClick={() => test.mutate()}>
            {t(on || columns.length > 2 ? "nt.test" : "nt.local")}
          </Button>
          <p role="status">{test.isSuccess && t("nt.sent")}</p>
          {test.error && <p role="alert">{test.error.message}</p>}
        </div>
      </section>
      {error && (
        <p role="alert" className="sticky top-[52px] z-20 bg-paper text-danger wide:top-[60px]">
          {error.message}
        </p>
      )}
      {grid(t("nt.library"), library)}
      {main && (
        <section className="flex flex-col items-start gap-2">
          <h2 className="font-display text-subheading">{t("nt.security")}</h2>
          <p className="text-ink-soft">{t("nt.always")}</p>
          <Link to="/account/sessions">{t("nt.sessions")}</Link>
        </section>
      )}
      <section className="flex flex-col gap-4">
        <h2 className="font-display text-subheading">{t("nt.timing")}</h2>
        <Switch
          label={t("nt.quiet")}
          hint={t("nt.hint")}
          checked={!!quiet}
          onChange={(value) => save.mutate((now) => ({ ...now, quiet: value ? { from: 1320, until: 420 } : null }))}
        />
        {quiet && (
          <div className="flex flex-wrap gap-4">
            <Time label={t("nt.from")} value={quiet.from} save={(from) => setQuiet({ from })} />
            <Time label={t("nt.until")} value={quiet.until} save={(until) => setQuiet({ until })} />
          </div>
        )}
        {!!server.length && (
          <Time
            label={t("nt.summary")}
            value={data.summary_at}
            save={(summary_at) => save.mutate((now) => ({ ...now, summary_at }))}
          />
        )}
        {(quiet || !!server.length) && (
          <Field label={t("nt.zone")}>
            {(control) => (
              <select
                {...control}
                value={data.time_zone ?? ""}
                onChange={(e) => {
                  const time_zone = e.target.value || null;
                  save.mutate((now) => ({ ...now, time_zone }));
                }}
              >
                <option value="">{t("nt.default")}</option>
                {timeZoneChoices(data.time_zone ?? "UTC").map((zone) => (
                  <option key={zone.value} value={zone.value}>
                    {zone.label}
                  </option>
                ))}
              </select>
            )}
          </Field>
        )}
      </section>
      {!!server.length && grid(t("nt.server"), server)}
    </div>
  );
}
