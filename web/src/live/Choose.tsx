// Choosing what a large lineup brings in (DESIGN.md#settings--live-tv, "A
// large lineup"; live.md#a-large-lineup): a row a region, its tri-state
// checkbox, opening to its groups; Find a region or group; the suggested
// start (this server's country, without its adult, shopping and radio
// groups) and Clear; and a foot that keeps the sum in view. Nothing of a
// large provider shows until it's chosen; what isn't chosen is hidden, and
// kept. As the provider is added it's step 2, and later its card's Choose
// groups.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link, useLocation, useNavigate, useParams } from "react-router";
import { api, call } from "../api";
import { count } from "../format";
import { AreaHead, asError, useSay } from "../settings/common";
import { serverSettingsQuery } from "../settings/ServerArea";
import { countryName } from "../names";
import { Button, buttonClass, cx, EmptyState, Field, Problem, Skeleton } from "../ui";
import { choiceQuery, LISTED_AT_MOST, liveKey, providersQuery, type Choice } from "./data";
import { finds, regionNames } from "./region";
import { Chevron, Sent, Steps, TriBox, useTyped } from "./parts";

export function ChoosePage() {
  const { id = "" } = useParams();
  const choice = useQuery(choiceQuery(id));
  const providers = useQuery(providersQuery);
  const provider = providers.data?.items.find((p) => p.id === id);
  const justAdded = Boolean((useLocation().state as { added?: boolean } | null)?.added);
  if (choice.error) return <Problem error={choice.error} retry={() => void choice.refetch()} />;
  // Just added, it may not be in the providers read before: wait for the read again.
  if (!choice.data || !providers.data || (justAdded && !provider && providers.isFetching))
    return <Skeleton className="h-96 w-full max-w-[52rem]" />;
  return (
    <Chooser key={id} id={id} name={provider?.name ?? ""} choosing={provider?.choosing ?? false} choice={choice.data} />
  );
}

function Chooser(props: { id: string; name: string; choosing: boolean; choice: Choice }) {
  const { t } = useTranslation("live");
  const location = useLocation();
  const navigate = useNavigate();
  const client = useQueryClient();
  const say = useSay();
  const server = useQuery(serverSettingsQuery);
  // As it's added: step 2. Nothing chosen yet starts with what's suggested.
  const isNew = Boolean((location.state as { added?: boolean } | null)?.added) || props.choosing;
  const all = useMemo(
    () => props.choice.regions.flatMap((r) => r.groups.map((g) => ({ ...g, region: r.region ?? "" }))),
    [props.choice],
  );
  const suggested = useMemo(() => new Set(all.filter((g) => g.suggested).map((g) => g.id)), [all]);
  const [chosen, setChosen] = useState<Set<string>>(() => {
    const already = all.filter((g) => g.chosen).map((g) => g.id);
    return props.choosing || (isNew && already.length === 0) ? new Set(suggested) : new Set(already);
  });
  const [open, setOpen] = useState<Set<string>>(new Set());
  const [typed, find, setTyped] = useTyped("", 150);
  const save = useMutation({
    mutationFn: () =>
      call(
        api.PUT("/api/v1/live/providers/{id}/choice", {
          params: { path: { id: props.id } },
          body: { groups: [...chosen] },
        }),
      ),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: liveKey });
      navigate("/settings/live-tv", {
        state: {
          flash: isNew
            ? t("choose.addedFlash", {
                name: props.name,
                channels: count(chosenChannels),
                groups: count(chosenGroups.length),
                count: chosenGroups.length,
                rest: count(total - chosenChannels),
              })
            : t("choose.savedFlash", {
                channels: count(chosenChannels),
                groups: count(chosenGroups.length),
                count: chosenGroups.length,
                rest: count(total - chosenChannels),
              }),
        },
      });
    },
  });
  const total = all.reduce((n, g) => n + g.channels, 0);
  const chosenGroups = all.filter((g) => chosen.has(g.id));
  const chosenChannels = chosenGroups.reduce((n, g) => n + g.channels, 0);
  const regionCount = props.choice.regions.filter((r) => r.region).length;
  const toggle = (ids: string[], on: boolean) => {
    const next = new Set(chosen);
    for (const id of ids) {
      if (on) next.add(id);
      else next.delete(id);
    }
    setChosen(next);
  };
  const country = server.data?.country;
  let listed = 0;
  const nameOf = regionNames(props.choice.regions.map((r) => r.region ?? ""));
  const rows = props.choice.regions.map((r) => {
    const region = r.region ?? "";
    const regionHit = finds(find, region);
    const hits = regionHit ? r.groups : r.groups.filter((g) => finds(find, region, g.name));
    if (hits.length === 0) return null;
    const on = r.groups.filter((g) => chosen.has(g.id));
    const onChannels = on.reduce((n, g) => n + g.channels, 0);
    const key = region || "-";
    const isOpen = open.has(key) || (Boolean(find.trim()) && !regionHit);
    const shown = isOpen ? hits.slice(0, Math.max(0, LISTED_AT_MOST - listed)) : [];
    listed += shown.length;
    const name = nameOf(region);
    return (
      <li key={key} className="border-b border-line">
        <div className="flex min-h-[60px] items-center gap-2 py-1 pr-1 pl-2">
          <TriBox
            checked={on.length === r.groups.length}
            mixed={on.length > 0 && on.length < r.groups.length}
            label={t("choose.allOf", { name })}
            onChange={(checked) => {
              toggle(
                r.groups.map((g) => g.id),
                checked,
              );
              say(checked ? t("choose.regionAll", { name, count: r.groups.length }) : t("choose.regionNone", { name }));
            }}
          />
          <button
            type="button"
            aria-expanded={isOpen}
            aria-controls={`live-cg-${key}`}
            onClick={() => {
              const next = new Set(open);
              if (next.has(key)) next.delete(key);
              else next.add(key);
              setOpen(next);
            }}
            className="flex min-h-[52px] min-w-0 flex-1 cursor-pointer items-center gap-3 rounded-md px-2 py-1.5 text-left hover:bg-well"
          >
            <span
              aria-hidden="true"
              className={cx(
                "grid h-7 w-10 shrink-0 place-items-center rounded-sm font-mono text-xs font-semibold tracking-wide",
                on.length ? "bg-tint text-primary-strong" : "bg-well text-ink-soft",
              )}
            >
              {region || "—"}
            </span>
            <span className="grid min-w-0 flex-1 leading-snug">
              <strong className="font-medium">{name}</strong>
              <small className="text-sm text-muted tabular-nums">
                {on.length
                  ? t("choose.regionSome", {
                      on: count(on.length),
                      groups: count(r.groups.length),
                      onChannels: count(onChannels),
                      channels: count(r.channels),
                    })
                  : t("choose.regionCounts", {
                      groups: count(r.groups.length),
                      channels: count(r.channels),
                      count: r.groups.length,
                    })}
              </small>
            </span>
            <Chevron open={isOpen} />
          </button>
        </div>
        <ul
          id={`live-cg-${key}`}
          hidden={!isOpen}
          className="grid gap-x-4 gap-y-0.5 pr-2 pb-3 pl-9 sm:grid-cols-[repeat(auto-fill,minmax(16rem,1fr))] sm:pl-[92px]"
        >
          {shown.map((g) => (
            <li key={g.id}>
              <label className="flex min-h-11 cursor-pointer items-center gap-2.5 py-1.5">
                <input
                  type="checkbox"
                  checked={chosen.has(g.id)}
                  onChange={(e) => toggle([g.id], e.target.checked)}
                  className="size-[18px] shrink-0 accent-primary"
                />
                <Sent>{g.name}</Sent>
                <small className="ml-auto shrink-0 text-xs text-muted tabular-nums">
                  {t("choose.channels", { count: g.channels, shown: count(g.channels) })}
                </small>
              </label>
            </li>
          ))}
          {isOpen && shown.length < hits.length && (
            <li className="col-span-full py-2 text-sm text-muted">
              {t("choose.more", { count: hits.length - shown.length, shown: count(hits.length - shown.length) })}
            </li>
          )}
        </ul>
      </li>
    );
  });
  const any = rows.some(Boolean);
  return (
    <div className="flex flex-col gap-section">
      <AreaHead
        area="live-tv"
        title={isNew ? t("choose.titleNew") : t("choose.title", { name: props.name })}
        back={{ to: "/settings/live-tv", label: t("area") }}
        line={t("choose.line", {
          name: props.name,
          channels: count(total),
          groups: count(all.length),
          regions: count(regionCount),
        })}
      />
      {isNew && <Steps steps={[t("add.steps.connect"), t("add.steps.choose")]} at={1} />}
      <div className="flex flex-col gap-0">
        <div className="mb-4 flex flex-wrap items-end gap-x-4 gap-y-3">
          <Field
            label={t("choose.find")}
            type="search"
            required={false}
            value={typed}
            onChange={(e) => setTyped(e.target.value)}
            placeholder={t("choose.findPlaceholder")}
            autoComplete="off"
            className="max-w-[26rem] flex-[1_1_18rem]"
          />
          <div role="group" aria-label={t("choose.quick")} className="flex flex-wrap gap-2">
            <Button
              kind="secondary"
              icon="home"
              onClick={() => {
                setChosen(new Set(suggested));
                say(t("choose.suggestedSaid"));
              }}
            >
              {country ? t("choose.country", { country: countryName(country) }) : t("choose.suggested")}
            </Button>
            <Button
              kind="quiet"
              onClick={() => {
                setChosen(new Set());
                say(t("choose.clearSaid"));
              }}
            >
              {t("choose.clear")}
            </Button>
          </div>
        </div>
        {any ? (
          <ul aria-label={t("choose.regions")} className="border-t border-line">
            {rows}
          </ul>
        ) : (
          <EmptyState icon="search" title={t("choose.noneFound", { find: find.trim() })}>
            {t("choose.noneFoundLine")}
          </EmptyState>
        )}
        <div className="live-foot mt-6 flex flex-wrap items-center justify-between gap-x-6 gap-y-3 border-t border-line py-4">
          <p role="status" className="max-w-[62ch] flex-[1_1_22rem] text-base tabular-nums">
            {chosenGroups.length ? (
              <>
                <strong className="font-semibold">
                  {t(isNew ? "choose.bringing" : "choose.showing", {
                    channels: count(chosenChannels),
                    groups: count(chosenGroups.length),
                    count: chosenGroups.length,
                  })}
                </strong>{" "}
                <span className="text-ink-soft">
                  {t("choose.stayHidden", { count: total - chosenChannels, shown: count(total - chosenChannels) })}
                </span>
              </>
            ) : (
              <>
                <strong className="font-semibold">{t("choose.nothing")}</strong>{" "}
                <span className="text-ink-soft">{t("choose.nothingLine")}</span>
              </>
            )}
          </p>
          <div className="flex flex-wrap items-center gap-3">
            <Link className={buttonClass("quiet")} to="/settings/live-tv">
              {isNew ? t("choose.later") : t("cancel")}
            </Link>
            <Button
              kind="primary"
              disabled={chosenGroups.length === 0}
              busy={save.isPending && t("saving")}
              onClick={() => save.mutate()}
            >
              {t(isNew ? "choose.bringIn" : "choose.show", { count: chosenChannels, shown: count(chosenChannels) })}
            </Button>
          </div>
        </div>
        {save.error != null && <Problem error={asError(save.error)} />}
      </div>
    </div>
  );
}
