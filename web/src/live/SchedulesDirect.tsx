// Schedules Direct, a page in three steps (DESIGN.md#settings--live-tv):
// sign in; the account's lineups, found by country and postal code (it
// allows 4 an account, and the page says so; each removable); and matching
// the tuners' channels to its stations, by number, then by call sign, the
// rest asked with a select on a `caution-soft` row.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useMemo, useState, type FormEvent, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link, Navigate, useNavigate, useParams } from "react-router";
import { api, BACKGROUND, call } from "../api";
import { forNow, inTurn } from "../askedAs";
import { count } from "../format";
import { countryName } from "../names";
import { AreaHead, asError, fieldError, Section, useSay } from "../settings/common";
import { serverSettingsQuery } from "../settings/ServerArea";
import { connectionsQuery } from "../settings/tmdb";
import { Button, buttonClass, controlClass, cx, Field, Icon, Notice, Problem, Skeleton, useErrorFocus } from "../ui";
import {
  everyPage,
  guidesQuery,
  lineupQuery,
  liveKey,
  noFilter,
  providersQuery,
  SD,
  sdAccountQuery,
  sdCountriesQuery,
  sdStationsQuery,
  type Connection,
  type EditorChannel,
  type SdStation,
} from "./data";
import { OpenProblem } from "./OpenProblem";
import { ChannelLogo, Pill, Steps } from "./parts";

const STEPS = ["", "lineups", "match"] as const;
/** Channels a tuner's lineup is read in, for matching: every page of it. */
const MATCH_PAGE = 200;

function isSd(connection: Connection) {
  return connection.integration === SD;
}

export function SdPage() {
  const { t } = useTranslation("live");
  const { step: raw = "" } = useParams();
  const connections = useQuery(connectionsQuery);
  const step = STEPS.find((s) => s === raw);
  if (step === undefined) return <Navigate to="/settings/live-tv/guides/sd" replace />;
  const sd = connections.data?.items.find(isSd);
  const at = STEPS.indexOf(step);
  return (
    <div className="flex flex-col gap-section">
      <AreaHead
        area="live-tv"
        title={t("sd.title")}
        back={{ to: "/settings/live-tv/guides", label: t("tabs.guides") }}
      />
      <Steps steps={[t("sd.steps.signIn"), t("sd.steps.lineups"), t("sd.steps.match")]} at={at} />
      {connections.error && <Problem error={connections.error} retry={() => void connections.refetch()} />}
      {connections.isPending && <Skeleton className="h-64 w-full max-w-[44rem]" />}
      {connections.data &&
        (step === "" ? (
          <SignIn sd={sd} />
        ) : !sd ? (
          <Navigate to="/settings/live-tv/guides/sd" replace />
        ) : step === "lineups" ? (
          <Lineups sd={sd} />
        ) : (
          <Match sd={sd} />
        ))}
    </div>
  );
}

/** Step 1: the account's user name and password, kept as secrets. */
function SignIn({ sd }: { sd?: Connection }) {
  const { t } = useTranslation("live");
  const client = useQueryClient();
  const navigate = useNavigate();
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [empty, setEmpty] = useState(false);
  const signIn = useMutation({
    mutationFn: () => {
      const settings = { username: username.trim(), password };
      if (sd)
        return call(api.PATCH("/api/v1/connections/{id}", { params: { path: { id: sd.id } }, body: { settings } }));
      return call(api.POST("/api/v1/connections", { body: { integration: SD, name: null, settings } }));
    },
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: connectionsQuery.queryKey });
      void client.invalidateQueries({ queryKey: liveKey });
    },
  });
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const missing = !username.trim() || !password;
    setEmpty(missing);
    if (missing) return toError();
    if (signIn.isPending) return;
    signIn.mutate(undefined, {
      // Not once the page has been left.
      onSuccess: () => navigate("/settings/live-tv/guides/sd/lineups", { state: { said: t("sd.signedIn") } }),
    });
  };
  const [form, toError] = useErrorFocus(signIn);
  return (
    <form ref={form} onSubmit={submit} noValidate className="flex max-w-[34rem] flex-col gap-5">
      <p className="text-base text-ink-soft">{t("sd.line")}</p>
      {sd && (
        <Notice tone="good" title={t("sd.already")} live={false}>
          <Link
            to="/settings/live-tv/guides/sd/lineups"
            className="tap-line font-semibold text-primary-strong underline"
          >
            {t("sd.toLineups")}
          </Link>
        </Notice>
      )}
      <Field
        label={t("sd.username")}
        value={username}
        onChange={(e) => setUsername(e.target.value)}
        autoComplete="off"
        spellCheck={false}
        autoCapitalize="none"
        error={empty && !username.trim() ? t("add.needed") : fieldError(signIn.error, "settings.username")}
      />
      <Field
        label={t("sd.password")}
        type="password"
        value={password}
        onChange={(e) => setPassword(e.target.value)}
        autoComplete="off"
        hint={t("sd.passwordHint")}
        error={empty && !password ? t("add.needed") : fieldError(signIn.error, "settings.password")}
      />
      {signIn.error != null &&
        !fieldError(signIn.error, "settings.username") &&
        !fieldError(signIn.error, "settings.password") && <OpenProblem error={signIn.error} />}
      <div className="flex flex-wrap gap-3">
        <Button type="submit" kind="primary" busy={signIn.isPending && t("sd.signingIn")}>
          {t("sd.signIn")}
        </Button>
        <Link className={buttonClass("quiet")} to="/settings/live-tv/guides">
          {t("cancel")}
        </Link>
      </div>
    </form>
  );
}

/** Step 2: the account's lineups, and adding one by country and postal code. */
function Lineups({ sd }: { sd: Connection }) {
  const { t } = useTranslation("live");
  const client = useQueryClient();
  const say = useSay();
  const account = useQuery(sdAccountQuery(sd.id));
  const countries = useQuery(sdCountriesQuery(sd.id));
  const server = useQuery(serverSettingsQuery);
  const [picked, setPicked] = useState<string | null>(null);
  const [postal, setPostal] = useState("");
  const [search, setSearch] = useState<{ country: string; postal: string } | null>(null);
  const [left, setLeft] = useState<number | null>(null);
  const items = countries.data?.items ?? [];
  // This server's country first, where Schedules Direct has it.
  const home = server.data?.country ? items.find((c) => c.name === countryName(server.data?.country ?? "")) : undefined;
  const country = picked ?? home?.code ?? items[0]?.code ?? "";
  const chosen = items.find((c) => c.code === country);
  const headends = useQuery({
    queryKey: ["live", "sd", sd.id, "headends", search?.country, search?.postal],
    queryFn: () =>
      call(
        api.GET("/api/v1/connections/{id}/schedules-direct/headends", {
          params: { path: { id: sd.id }, query: { country: search?.country ?? "", postal_code: search?.postal ?? "" } },
        }),
      ),
    enabled: Boolean(search),
    staleTime: 5 * 60_000,
  });
  const changed = (answer: { changes_remaining?: number | null }, words: string) => {
    setLeft(answer.changes_remaining ?? null);
    void client.invalidateQueries({ queryKey: sdAccountQuery(sd.id).queryKey });
    void client.invalidateQueries({ queryKey: sdStationsQuery(sd.id).queryKey });
    void client.invalidateQueries({ queryKey: guidesQuery.queryKey });
    say(words);
  };
  const add = useMutation({
    mutationFn: (lineup: { id: string; name: string }) =>
      call(
        api.PUT("/api/v1/connections/{id}/schedules-direct/lineups/{lineup}", {
          params: { path: { id: sd.id, lineup: lineup.id } },
        }),
      ),
    onSuccess: (answer, lineup) => changed(answer, t("sd.addedSaid", { name: lineup.name })),
  });
  const remove = useMutation({
    mutationFn: (lineup: { id: string; name: string }) =>
      call(
        api.DELETE("/api/v1/connections/{id}/schedules-direct/lineups/{lineup}", {
          params: { path: { id: sd.id, lineup: lineup.id } },
        }),
      ),
    onSuccess: (answer, lineup) => changed(answer, t("sd.removedSaid", { name: lineup.name })),
  });
  const mine = account.data?.lineups ?? [];
  const most = account.data?.max_lineups ?? 4;
  const full = mine.length >= most;
  const regions = useMemo(() => {
    const by = new Map<string, typeof items>();
    for (const c of items) by.set(c.region, [...(by.get(c.region) ?? []), c]);
    return [...by.entries()];
  }, [items]);
  const find = (event: FormEvent) => {
    event.preventDefault();
    if (!country) return;
    setSearch({ country, postal: chosen?.one_postal_code ? (chosen.postal_code_example ?? "") : postal.trim() });
  };
  const found = (headends.data?.items ?? []).flatMap((h) =>
    h.lineups.map((l) => ({ ...l, transport: h.transport, location: h.location })),
  );
  const error = add.error ?? remove.error;
  return (
    <>
      {account.error && <Problem error={account.error} retry={() => void account.refetch()} />}
      {account.data?.lapsed && (
        <Notice tone="trouble" icon="alert" title={t("guides.lapsedTitle")} live={false}>
          {t("guides.lapsedLine")}
        </Notice>
      )}
      <Section
        id="live-sd-mine"
        title={t("sd.mine")}
        badge={account.data && <Pill>{t("sd.ofMost", { count: mine.length, most })}</Pill>}
      >
        <p className="max-w-[44rem] text-base text-ink-soft">{t("sd.mostLine", { count: most })}</p>
        {account.isPending ? (
          <Skeleton className="h-20 w-full max-w-[44rem]" />
        ) : mine.length === 0 ? (
          <p className="text-base text-muted">{t("sd.noneYet")}</p>
        ) : (
          <ul className="flex max-w-[44rem] flex-col divide-y divide-line rounded-lg border border-line bg-raised">
            {mine.map((l) => (
              <LineupRow key={l.id} name={l.name ?? l.id} transport={l.transport} location={l.location}>
                <Button
                  kind="quiet-danger"
                  busy={remove.isPending && remove.variables?.id === l.id && t("sd.removing")}
                  aria-label={t("sd.removeName", { name: l.name ?? l.id })}
                  onClick={() => remove.mutate({ id: l.id, name: l.name ?? l.id })}
                >
                  {t("sd.remove")}
                </Button>
              </LineupRow>
            ))}
          </ul>
        )}
        {left != null && <p className="text-sm text-muted">{t("sd.changesLeft", { count: left })}</p>}
        {error != null && <Problem error={asError(error)} />}
      </Section>
      <Section id="live-sd-find" title={t("sd.addLineup")}>
        {countries.error && <Problem error={countries.error} retry={() => void countries.refetch()} />}
        <form onSubmit={find} noValidate className="flex max-w-[44rem] flex-wrap items-end gap-3">
          <Field label={t("sd.country")} className="min-w-[14rem] flex-[1_1_14rem]">
            {(control) => (
              <select
                {...control}
                value={country}
                disabled={!items.length}
                onChange={(e) => {
                  setPicked(e.target.value);
                  setSearch(null);
                }}
              >
                {regions.map(([region, list]) => (
                  <optgroup key={region} label={region}>
                    {list.map((c) => (
                      <option key={c.code} value={c.code}>
                        {c.name}
                      </option>
                    ))}
                  </optgroup>
                ))}
              </select>
            )}
          </Field>
          {!chosen?.one_postal_code && (
            <Field
              label={t("sd.postal")}
              value={postal}
              onChange={(e) => setPostal(e.target.value)}
              autoComplete="postal-code"
              placeholder={chosen?.postal_code_example ?? undefined}
              className="min-w-[9rem] flex-[1_1_9rem]"
            />
          )}
          <Button
            type="submit"
            kind="secondary"
            icon="search"
            disabled={!country || (!chosen?.one_postal_code && !postal.trim())}
            busy={headends.isFetching && t("sd.finding")}
          >
            {t("sd.find")}
          </Button>
        </form>
        {headends.error && <Problem error={headends.error} retry={() => void headends.refetch()} />}
        {headends.data &&
          (found.length === 0 ? (
            <p className="text-base text-muted">{t("sd.noneFound")}</p>
          ) : (
            <ul
              aria-label={t("sd.found")}
              className="flex max-w-[44rem] flex-col divide-y divide-line rounded-lg border border-line bg-raised"
            >
              {found.map((l) => {
                const has = mine.some((m) => m.id === l.id);
                return (
                  <LineupRow key={l.id} name={l.name} transport={l.transport} location={l.location}>
                    {has ? (
                      <Pill tone="ok" icon="check">
                        {t("sd.onAccount")}
                      </Pill>
                    ) : (
                      <Button
                        kind="secondary"
                        disabled={full}
                        busy={add.isPending && add.variables?.id === l.id && t("sd.adding")}
                        aria-label={t("sd.addName", { name: l.name })}
                        onClick={() => add.mutate({ id: l.id, name: l.name })}
                      >
                        {t("sd.add")}
                      </Button>
                    )}
                  </LineupRow>
                );
              })}
            </ul>
          ))}
        {full && headends.data && <p className="text-sm text-muted">{t("sd.full", { count: most })}</p>}
      </Section>
      <div className="flex flex-wrap gap-3">
        <Link
          className={cx(buttonClass("primary"), !mine.length && "pointer-events-none opacity-50")}
          aria-disabled={!mine.length || undefined}
          to="/settings/live-tv/guides/sd/match"
        >
          {t("sd.next")}
        </Link>
        <Link className={buttonClass("quiet")} to="/settings/live-tv/guides">
          {t("sd.later")}
        </Link>
      </div>
    </>
  );
}

function LineupRow(props: { name: string; transport?: string | null; location?: string | null; children: ReactNode }) {
  return (
    <li className="flex min-h-[60px] flex-wrap items-center gap-3 px-4 py-2">
      <Icon
        name={props.transport?.toLowerCase() === "antenna" ? "antenna" : "tv"}
        className="size-5 shrink-0 text-ink-soft"
      />
      <span className="grid min-w-0 flex-1 leading-snug">
        <strong className="font-medium">{props.name}</strong>
        <small className="text-sm text-muted">{[props.transport, props.location].filter(Boolean).join(" · ")}</small>
      </span>
      {props.children}
    </li>
  );
}

type How = "number" | "callSign" | "set" | "ask";
const NONE = "none";

/** How a channel matches a station: its guide channel already, by number, by call sign, or asked. */
function matchOf(
  channel: EditorChannel,
  sdId: string,
  stations: readonly SdStation[],
  tuners: readonly string[],
): { how: How; station?: SdStation } {
  if (channel.guide === sdId && channel.guide_channel) {
    const station = stations.find((s) => s.id === channel.guide_channel);
    if (station) {
      if (channel.number && station.numbers.includes(channel.number)) return { how: "number", station };
      return { how: "set", station };
    }
  }
  // Another guide stays, set by hand or matched; only a tuner's own is matched here.
  if (channel.guide && channel.guide !== sdId && (channel.set.includes("guide") || !tuners.includes(channel.guide)))
    return { how: "set" };
  if (channel.number) {
    const byNumber = stations.filter((s) => s.numbers.includes(channel.number ?? ""));
    if (byNumber.length === 1) return { how: "number", station: byNumber[0] };
  }
  const name = channel.name.toLowerCase();
  const byCall = stations.filter(
    (s) => s.call_sign && name.split(/[^a-z0-9-]+/).includes(s.call_sign.toLowerCase().replace(/-?dt\d*$/, "")),
  );
  if (byCall.length === 1) return { how: "callSign", station: byCall[0] };
  return { how: "ask" };
}

/** Step 3: the tuners' channels against the account's stations. */
function Match({ sd }: { sd: Connection }) {
  const { t } = useTranslation("live");
  const client = useQueryClient();
  const navigate = useNavigate();
  const providers = useQuery(providersQuery);
  const stations = useQuery(sdStationsQuery(sd.id));
  const tuners = (providers.data?.items ?? []).filter((p) => p.tuner);
  // Every tuner's channels, every page: each tuner has its own numbers to
  // match. A channel merged across tuners is listed once.
  const tunerIds = tuners.map((p) => p.id);
  const lineup = useQuery({
    queryKey: ["live", "sd", "match", tunerIds],
    enabled: tuners.length > 0,
    queryFn: async () => {
      const seen = new Map<string, EditorChannel>();
      for (const provider of tunerIds) {
        const channels = await everyPage(
          (page) => lineupQuery({ ...noFilter, provider }, page, MATCH_PAGE).queryFn(),
          MATCH_PAGE,
        );
        for (const channel of channels) seen.set(channel.id, channel);
      }
      return { items: [...seen.values()] };
    },
  });
  // The guide's stations are read after a lineup is added; a match can only
  // name a station once they're in. Asked again until they are.
  const sdGuide = (data?: { items: { id: string; channels: number }[] }) => data?.items.find((g) => g.id === sd.id);
  const hasStations = (stations.data?.items.length ?? 0) > 0;
  const isReading = (data?: { items: { id: string; channels: number }[] }) => {
    const guide = sdGuide(data);
    // Not listed yet is not read yet.
    return hasStations && (guide === undefined || guide.channels === 0);
  };
  // Asked every 3 seconds while it's read, for 2 minutes from opening at most.
  const [opened] = useState(() => Date.now());
  const guides = useQuery({
    ...guidesQuery,
    refetchInterval: (q) => (isReading(q.state.data) && Date.now() - opened < 120_000 ? 3000 : false),
  });
  const reading = isReading(guides.data);
  const [picks, setPicks] = useState<Record<string, string>>({});
  const rows = useMemo(
    () =>
      (lineup.data?.items ?? []).map((channel) => ({
        channel,
        ...matchOf(channel, sd.id, stations.data?.items ?? [], tunerIds),
      })),
    [lineup.data, stations.data, sd.id],
  );
  const asked = rows.filter((r) => r.how === "ask");
  const save = useMutation({
    mutationFn: async () => {
      const changes = rows.flatMap((r) => {
        const pick = picks[r.channel.id];
        const station =
          r.how === "ask"
            ? pick && pick !== NONE
              ? pick
              : undefined
            : r.how !== "set" && r.channel.guide_channel !== r.station?.id
              ? r.station?.id
              : undefined;
        return station ? [{ id: r.channel.id, station }] : [];
      });
      // With matches to save, they're saved by then: the guide not fetched for them isn't a change lost.
      const refresh = forNow(() =>
        call(
          api.POST("/api/v1/live/guides/{id}/refresh", {
            params: { path: { id: sd.id } },
            headers: changes.length > 0 ? { [BACKGROUND]: "1" } : {},
          }),
        ),
      );
      await inTurn(
        changes.map(
          (change) => () =>
            call(
              api.PATCH("/api/v1/live/lineup/{id}", {
                params: { path: { id: change.id } },
                body: { guide: sd.id, guide_channel: change.station },
              }),
            ),
        ),
      );
      await refresh();
      // The channels that take Schedules Direct's guide now: those just set, and those already on it.
      return rows.filter((r) =>
        r.how === "ask" ? Boolean(picks[r.channel.id] && picks[r.channel.id] !== NONE) : Boolean(r.station),
      ).length;
    },
    onSuccess: () => void client.invalidateQueries({ queryKey: liveKey }),
  });
  const saveAndGo = () =>
    save.mutate(undefined, {
      // Not once the page has been left.
      onSuccess: (changed) =>
        navigate("/settings/live-tv/guides", {
          state: { flash: t("sd.doneFlash", { count: changed, shown: count(changed) }) },
        }),
    });
  if (providers.error || stations.error || lineup.error) {
    const error = providers.error ?? stations.error ?? lineup.error;
    return (
      <Problem
        error={asError(error)}
        retry={() => void Promise.all([providers.refetch(), stations.refetch(), lineup.refetch()])}
      />
    );
  }
  if (providers.isPending || stations.isPending || (tuners.length > 0 && lineup.isPending))
    return <Skeleton className="h-80 w-full max-w-[52rem]" />;
  if (tuners.length === 0 || rows.length === 0) {
    return (
      <div className="flex max-w-[44rem] flex-col gap-4">
        <p className="text-base text-ink-soft">{t("sd.noTuner")}</p>
        <div className="flex flex-wrap gap-3">
          <Button kind="primary" busy={save.isPending && t("saving")} onClick={saveAndGo}>
            {t("sd.fetch")}
          </Button>
          <Link className={buttonClass("quiet")} to="/settings/live-tv/providers/new/hdhomerun">
            {t("sd.addTuner")}
          </Link>
        </div>
        {save.error != null && <Problem error={asError(save.error)} />}
      </div>
    );
  }
  const options = stations.data?.items ?? [];
  const stationName = (s: SdStation) =>
    [s.call_sign ?? s.name, s.numbers.length ? `(${s.numbers.join(", ")}${s.affiliate ? `, ${s.affiliate}` : ""})` : ""]
      .filter(Boolean)
      .join(" ");
  return (
    <>
      <p className="max-w-[44rem] text-base text-ink-soft">
        {asked.length ? t("sd.matchLine", { count: asked.length }) : t("sd.matchedAll")}
      </p>
      <div className="relative max-w-[52rem] overflow-x-auto rounded-lg border border-line bg-raised">
        <table className="w-full border-collapse text-base">
          <thead>
            <tr className="border-b border-line text-left text-sm text-ink-soft">
              <th scope="col" className="px-4 py-2.5 font-semibold">
                {t("sd.yourChannel")}
              </th>
              <th scope="col" className="px-4 py-2.5 font-semibold">
                {t("sd.station")}
              </th>
              <th scope="col" className="px-4 py-2.5">
                <span className="sr-only">{t("sd.how")}</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {rows.map(({ channel, how, station }) => {
              const label = [channel.number, channel.name].filter(Boolean).join(" ");
              const pick = picks[channel.id] ?? "";
              return (
                <tr
                  key={channel.id}
                  className={cx("border-b border-line last:border-b-0", how === "ask" && !pick && "bg-caution-soft")}
                >
                  <th scope="row" className="px-4 py-2 text-left font-medium">
                    <span className="flex items-center gap-3">
                      <ChannelLogo id={channel.id} name={channel.name} logo={channel.logo} />
                      {label}
                    </span>
                  </th>
                  <td className="px-4 py-2">
                    {how === "ask" ? (
                      <>
                        <label htmlFor={`live-m-${channel.id}`} className="sr-only">
                          {t("sd.stationFor", { name: label })}
                        </label>
                        <select
                          id={`live-m-${channel.id}`}
                          value={pick}
                          onChange={(e) => setPicks({ ...picks, [channel.id]: e.target.value })}
                          className={cx(controlClass, "h-11 w-full min-w-[9rem] sm:min-w-[14rem]")}
                        >
                          <option value="">{t("sd.choose")}</option>
                          {options.map((s) => (
                            <option key={s.id} value={s.id}>
                              {stationName(s)}
                            </option>
                          ))}
                          <option value={NONE}>{t("sd.leave")}</option>
                        </select>
                      </>
                    ) : how === "set" && !station ? (
                      <span className="text-muted">{t("sd.otherGuide")}</span>
                    ) : (
                      station && stationName(station)
                    )}
                  </td>
                  <td className="px-4 py-2 text-right">
                    {how === "ask" ? (
                      pick ? (
                        <Pill tone="ok">{t("sd.chosen")}</Pill>
                      ) : (
                        <Pill tone="caution">{t("sd.toMatch")}</Pill>
                      )
                    ) : (
                      <Pill>{t(`sd.by.${how}`)}</Pill>
                    )}
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
      {reading && (
        <Notice tone="trouble" icon="guide" title={t("sd.readingTitle")} className="max-w-[52rem]">
          {t("sd.readingLine")}
        </Notice>
      )}
      {save.error != null && <Problem error={asError(save.error)} />}
      <div className="flex flex-wrap gap-3">
        <Button kind="primary" disabled={reading} busy={save.isPending && t("saving")} onClick={saveAndGo}>
          {t("sd.save")}
        </Button>
        <Link className={buttonClass("quiet")} to="/settings/live-tv/guides">
          {t("sd.later")}
        </Link>
      </div>
    </>
  );
}
