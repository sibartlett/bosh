// Settings → Automation (specs/web.md#administration, DESIGN.md#requests):
// the Radarr and Sonarr connections, each with its health and why, to add,
// test and edit; and where each movies or shows library's requests go.
// Adding, Test asks the Radarr or Sonarr typed and keeps nothing: Add makes
// the connection. Editing, Test and Save change it, and one that doesn't
// open goes back to what it had.
import { useMutation, useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useRef, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { Link, Navigate, Route, Routes, useNavigate, useParams } from "react-router";
import { api, call, Failure, mayBeDone, type Library } from "../api";
import { inTurn } from "../askedAs";
import { size } from "../format";
import { t } from "../i18n";
import { REQUESTS } from "../requests/data";
import type { components } from "../schema";
import { librariesQuery } from "../shell";
import {
  AskFirst,
  Badge,
  Button,
  buttonClass,
  controlClass,
  Dialog,
  DialogCancel,
  DialogSave,
  cx,
  Field,
  Icon,
  Notice,
  Problem,
  Skeleton,
  useErrorFocus,
  useSent,
} from "../ui";
import { AreaHead, fieldError, Section, useFlash, useSay } from "./common";
import { connectionReason } from "./connectionReasons";
import { FAILING, isService, type Service } from "./tasks";
import { connectionsQuery, type Connection } from "./tmdb";

/** The services, by their integrations' ids. */
export const SERVICES: Service[] = ["radarr", "sonarr"];
export const SERVICE_NAME: Record<Service, string> = { radarr: "Radarr", sonarr: "Sonarr" };
/** The library kind each service fills. */
const LIBRARY_KIND: Record<Service, string> = { radarr: "movies", sonarr: "shows" };
/** The service that fills a library kind. */
const serviceFor = (kind: string): Service => (kind === LIBRARY_KIND.sonarr ? "sonarr" : "radarr");

/** The connections to Radarr and Sonarr, in the order they're listed. */
export function fulfillers(connections: Connection[] | undefined): Connection[] {
  return (connections ?? []).filter((c) => isService(c.integration));
}

/** A connection's setting that isn't secret, as text. */
function setting(c: Connection | undefined, key: string): string {
  const value = (c?.config as Record<string, unknown> | undefined)?.[key];
  return typeof value === "string" || typeof value === "number" ? String(value) : "";
}

/** What opening a connection found or why it didn't, in a fact's or reason's key and values. */
type Said = { key: string; values: Record<string, string> };

/** The facts an answer gave. */
function factsOf(answer: { facts: unknown[] }): Said[] {
  return answer.facts.flatMap((fact) => {
    const f = fact as { key?: unknown; values?: unknown };
    return typeof f.key === "string" ? [{ key: f.key, values: (f.values ?? {}) as Record<string, string> }] : [];
  });
}

/** Why a connection didn't open, from a failure's details. */
function whyNot(error: unknown): Said | null {
  if (!(error instanceof Failure) || !error.reason) return null;
  const values = error.details.reason_values;
  return { key: error.reason, values: (values && typeof values === "object" ? values : {}) as Record<string, string> };
}

/** A reason's words: a health's, or why a test failed. */
export function useReasonWords() {
  const { t } = useTranslation("settings");
  return (said: Said, service: Service) => {
    const name = SERVICE_NAME[service];
    const known = [
      "settings_invalid",
      "cant_connect",
      "dns_down",
      "name_not_found",
      "fulfiller.address_not_web",
      "fulfiller.key_refused",
      FAILING,
      "fulfiller.not_the_service",
      "fulfiller.not_as_the_service",
      "fulfiller.no_root_folders",
      "fulfiller.no_quality_profiles",
      "fulfiller.root_folder_gone",
      "fulfiller.quality_profile_gone",
      "fulfiller.errors",
    ];
    const shared = connectionReason(said.key, name);
    if (!known.includes(said.key) && shared) return shared;
    const key = known.includes(said.key) ? said.key : "other";
    return t(`automation.reasons.${key.replace("fulfiller.", "") as "other"}`, {
      ...said.values,
      name,
      count: Number(said.values.count ?? 0),
    });
  };
}

/** Whether nothing comes of asking it: one that's busy or failing answers, and may be fine in a moment. */
const outOfReach = ({ health }: Connection) => health?.state === "offline" && health.reason !== FAILING;

const waitingTone = (connection: Connection) => (outOfReach(connection) ? "text-danger" : "text-caution");

/** The field a reason is about, going by its code: none where it could be either, or something else. */
const FIELD_OF: Partial<Record<string, "address" | "key">> = {
  "fulfiller.key_refused": "key",
  "fulfiller.address_not_web": "address",
  "fulfiller.not_the_service": "address",
  "fulfiller.not_as_the_service": "address",
  name_not_found: "address",
  cant_connect: "address",
};

export function AutomationArea() {
  return (
    <Routes>
      <Route index element={<Overview />} />
      <Route path="new/:service" element={<NewConnection />} />
      <Route path=":id" element={<EditConnection />} />
      <Route path="*" element={<Navigate to="/settings/automation" replace />} />
    </Routes>
  );
}

function Overview() {
  const { t } = useTranslation("settings");
  const flash = useFlash();
  const connections = useQuery(connectionsQuery);
  const libraries = useQuery(librariesQuery);
  const error = connections.error ?? libraries.error;
  const list = fulfillers(connections.data?.items);
  return (
    <div className="flex flex-col gap-section">
      <AreaHead area="automation" />
      {flash && <Notice tone="good" title={flash} />}
      {error && (
        <Problem
          error={error}
          retry={() => {
            void connections.refetch();
            void libraries.refetch();
          }}
        />
      )}
      {!connections.data && !error && <Skeleton className="h-56 w-full max-w-[44rem]" />}
      {connections.data && (
        <Section id="automation-services" title={t("automation.services")}>
          {list.length > 0 && (
            <ul className="flex flex-col divide-y divide-line border-y border-line">
              {list.map((c) => (
                <ConnectionRow key={c.id} connection={c} />
              ))}
            </ul>
          )}
          <div className="flex flex-wrap gap-3">
            {SERVICES.map((service) => (
              <Link
                key={service}
                className={buttonClass(list.some((c) => c.integration === service) ? "quiet" : "secondary")}
                to={`/settings/automation/new/${service}`}
              >
                <Icon name="plus" />
                {t("automation.add", { name: SERVICE_NAME[service] })}
              </Link>
            ))}
          </div>
        </Section>
      )}
      {connections.data && libraries.data && <Targets connections={list} libraries={libraries.data.items} />}
    </div>
  );
}

/** A connection's health, as a pill: a refused key in its own words, as it answers. */
function HealthPill({ connection }: { connection: Connection }) {
  const { t } = useTranslation("settings");
  const state = connection.health?.state ?? "online";
  if (state === "online") return <Badge tone="ok">{t("automation.health.online")}</Badge>;
  if (connection.health?.reason === "fulfiller.key_refused")
    return <Badge tone="bad">{t("automation.health.refused")}</Badge>;
  if (!outOfReach(connection)) return <Badge tone="caution">{t("automation.health.degraded")}</Badge>;
  return <Badge tone="bad">{t("automation.health.offline")}</Badge>;
}

function ConnectionRow({ connection: c }: { connection: Connection }) {
  const { t } = useTranslation("settings");
  const words = useReasonWords();
  const service = c.integration as Service;
  const health = c.health;
  const what = t(`automation.what.${service}`);
  const said =
    health && health.state !== "online" && health.reason
      ? words({ key: health.reason, values: health.reason_values ?? {} }, service)
      : null;
  let why = said;
  // Bosh asks it again by itself, and requests wait for that.
  if (said !== null && health?.state === "offline")
    why = outOfReach(c)
      ? t("automation.waiting", { why: said, what })
      : t("automation.waitingFailing", { name: SERVICE_NAME[service], what });
  const root = setting(c, "root_folder");
  return (
    <li className="flex flex-wrap items-start gap-4 py-4">
      <span className="grid size-10 place-items-center rounded-md bg-well text-ink-soft">
        <Icon name={service === "radarr" ? "movie" : "tv"} className="size-5" />
      </span>
      <div className="flex min-w-0 flex-1 flex-col gap-1">
        <p className="flex flex-wrap items-center gap-2">
          <strong className="font-semibold">{c.name}</strong>
          <HealthPill connection={c} />
        </p>
        <p className="text-sm break-all text-ink-soft">
          <span className="font-mono">{setting(c, "address")}</span>
          {root && (
            <>
              {" · "}
              <span className="font-mono">{root}</span>
            </>
          )}
        </p>
        {why && <p className={cx("text-sm", waitingTone(c))}>{why}</p>}
      </div>
      <Link
        className={buttonClass("secondary", "min-h-9 px-3")}
        to={`/settings/automation/${c.id}`}
        aria-label={t("automation.editLabel", { name: c.name })}
      >
        {t("automation.edit")}
      </Link>
    </li>
  );
}

/** Where requests go: each movies and shows library, its connection and root folder, and Change. */
function Targets({ connections, libraries }: { connections: Connection[]; libraries: Library[] }) {
  const { t } = useTranslation("settings");
  const taking = libraries.filter((l) => l.kind === "movies" || l.kind === "shows");
  const targets = useQueries({ queries: taking.map((l) => targetQuery(l.id)) });
  const [changing, setChanging] = useState<Library | null>(null);
  if (taking.length === 0) return null;
  return (
    <Section id="automation-targets" title={t("automation.targets")}>
      <ul className="flex flex-col divide-y divide-line border-y border-line">
        {taking.map((library, i) => {
          const target = targets[i]?.data;
          const service = serviceFor(library.kind);
          const choices = connections.filter((c) => c.integration === service);
          const to = target ? connections.find((c) => c.id === target.connection) : undefined;
          const root = target?.root_folder ?? setting(to, "root_folder");
          const down = to?.health?.state === "offline";
          return (
            <li key={library.id} className="flex flex-wrap items-center gap-4 py-3">
              <div className="flex min-w-0 flex-1 flex-col gap-0.5">
                <strong className="font-semibold">{library.name}</strong>
                <span className="text-sm text-ink-soft">
                  {targets[i]?.isPending ? (
                    "…"
                  ) : to ? (
                    <>
                      {to.name}
                      {root && (
                        <>
                          {" · "}
                          <span className="font-mono">{root}</span>
                        </>
                      )}
                    </>
                  ) : choices.length > 0 ? (
                    t("automation.noRequests")
                  ) : (
                    t("automation.needs", { name: SERVICE_NAME[service] })
                  )}
                </span>
                {down && (
                  <span className={cx("text-sm", waitingTone(to))}>
                    {t("automation.targetWaits", { name: to.name })}
                  </span>
                )}
              </div>
              {choices.length > 0 && (
                <Button
                  kind="quiet"
                  className="min-h-9 px-3"
                  aria-label={t("automation.changeLabel", { library: library.name })}
                  onClick={() => setChanging(library)}
                >
                  {t("automation.change")}
                </Button>
              )}
            </li>
          );
        })}
      </ul>
      {changing && (
        <ChangeTarget
          library={changing}
          choices={connections.filter((c) => c.integration === serviceFor(changing.kind))}
          onClose={() => setChanging(null)}
        />
      )}
    </Section>
  );
}

/** The root folders and quality profiles a connection's service has. */
function choicesQuery(connection: string) {
  return {
    queryKey: ["settings", "fulfiller", connection],
    queryFn: () => call(api.GET("/api/v1/connections/{id}/fulfiller", { params: { path: { id: connection } } })),
    enabled: connection !== "",
    retry: false,
  };
}

/** "/movies · 4.2 TB free". */
function folderLabel(folder: { path: string; free_bytes?: number | null; accessible: boolean }): string {
  if (!folder.accessible) return `${folder.path} · ${t("settings:automation.unreachableFolder")}`;
  if (folder.free_bytes == null) return folder.path;
  return `${folder.path} · ${t("settings:automation.free", { size: size(folder.free_bytes) })}`;
}

function ChangeTarget({ library, choices, onClose }: { library: Library; choices: Connection[]; onClose: () => void }) {
  const { t } = useTranslation("settings");
  const client = useQueryClient();
  const say = useSay();
  // Where they go now may load only once it's open: shown until another is
  // chosen. Undefined while it loads, or when that failed.
  const { data: target, isPending: loading } = useQuery(targetQuery(library.id));
  const from = { connection: target?.connection ?? "", root: target?.root_folder ?? "" };
  const [chosen, setChosen] = useState<typeof from | null>(null);
  const { connection, root } = chosen ?? from;
  // Choosing a connection sets its folder too, which the form's own controls don't tell of.
  const dirty = connection !== from.connection || root !== from.root;
  const folders = useQuery(choicesQuery(connection));
  const save = useMutation({
    mutationFn: async () => {
      if (connection === "")
        return call(api.DELETE("/api/v1/libraries/{id}/import-target", { params: { path: { id: library.id } } }));
      return call(
        api.PUT("/api/v1/libraries/{id}/import-target", {
          params: { path: { id: library.id } },
          body: { connection, ...(root ? { root_folder: root } : {}) },
        }),
      );
    },
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: ["settings", "import-target", library.id] });
      void client.invalidateQueries({ queryKey: [REQUESTS] });
      say(t("automation.targetSaved", { library: library.name }));
      onClose();
    },
  });
  const formId = `target-${library.id}`;
  const submit = (event: FormEvent) => {
    event.preventDefault();
    save.mutate();
  };
  return (
    <Dialog
      open
      narrow
      onClose={onClose}
      title={t("automation.changeTitle", { library: library.name })}
      editor={{ saving: save.isPending, dirty }}
      actions={
        <>
          <DialogCancel kind="secondary">{t("automation.cancel")}</DialogCancel>
          {/* With where they go now not known, any choice can be saved, no requests too. */}
          <DialogSave
            form={formId}
            ready={!loading && (dirty || target === undefined)}
            busy={save.isPending && t("automation.saving")}
          >
            {t("automation.save")}
          </DialogSave>
        </>
      }
    >
      <form id={formId} onSubmit={submit} noValidate className="flex flex-col gap-4">
        <Field label={t("automation.sendTo")}>
          {(control) => (
            <select
              {...control}
              value={connection}
              onChange={(event) => setChosen({ connection: event.target.value, root: "" })}
            >
              <option value="">{t("automation.noRequests")}</option>
              {choices.map((c) => (
                <option key={c.id} value={c.id}>
                  {c.name}
                </option>
              ))}
            </select>
          )}
        </Field>
        {connection !== "" && (
          <Field label={t("automation.rootFolder")} hint={t("automation.rootFolderTargetHint")}>
            {(control) => (
              <select
                {...control}
                value={root}
                onChange={(event) => setChosen({ connection, root: event.target.value })}
              >
                <option value="">
                  {t("automation.connectionsOwn", {
                    path: setting(
                      choices.find((c) => c.id === connection),
                      "root_folder",
                    ),
                  })}
                </option>
                {(folders.data?.root_folders ?? []).map((f) => (
                  <option key={f.path} value={f.path} disabled={!f.accessible}>
                    {folderLabel(f)}
                  </option>
                ))}
              </select>
            )}
          </Field>
        )}
        {save.error && <Notice tone="problem" alert title={save.error.message} />}
      </form>
    </Dialog>
  );
}

function NewConnection() {
  const { service } = useParams();
  if (!isService(service)) return <Navigate to="/settings/automation" replace />;
  return <ConnectionForm key={service} service={service} />;
}

function EditConnection() {
  const { id } = useParams();
  const connections = useQuery(connectionsQuery);
  if (connections.error && !connections.data)
    return <Problem error={connections.error} retry={() => void connections.refetch()} />;
  if (!connections.data) return <Skeleton className="h-96 w-full max-w-[44rem]" />;
  const found = fulfillers(connections.data.items).find((c) => c.id === id);
  if (!found) return <Navigate to="/settings/automation" replace />;
  return <ConnectionForm key={found.id} service={found.integration as Service} saved={found} />;
}

/**
 * Adding or editing a connection: its name, address and key, Test, and
 * once it answers, its quality profile and root folder.
 */
function ConnectionForm({ service, saved }: { service: Service; saved?: Connection }) {
  const { t } = useTranslation("settings");
  const client = useQueryClient();
  const navigate = useNavigate();
  const words = useReasonWords();
  const name = SERVICE_NAME[service];
  const connections = useQuery(connectionsQuery);
  const [typed, setTyped] = useState(saved?.name ?? null);
  const [address, setAddress] = useState(setting(saved, "address"));
  const [key, setKey] = useState("");
  // The connection this form edits, or added without giving it the libraries.
  const [id, setId] = useState(saved?.id ?? "");
  // The connections there just before it was asked to be added.
  const before = useRef<string[]>([]);
  // One asked to be added, whose answer was lost: what it's told from those by.
  const unheard = useRef<{ name: string; address: string } | null>(null);
  // Its name: typed, or one no other connection has ("Radarr", then "Radarr 2").
  const free = freeName(
    name,
    (connections.data?.items ?? []).filter((c) => c.id !== id),
  );
  const label = typed ?? free;
  const named = label.trim() || free;
  // What the last Test found: what answered, or why it didn't.
  const [found, setFound] = useState<Said[] | null>(saved ? [] : null);
  // Why the last Test or save was refused, until the next: Radarr's or Sonarr's own reason, its name's, or what else went wrong.
  const [refused, setRefused] = useState<Error | null>(null);
  const sent = useSent({ name: named, address, key });
  // Its address or key changed since that was sent: the answer isn't about what's there now.
  const changed = () => sent.changed("address") || sent.changed("key");
  const asking = () => {
    setRefused(null);
    sent.send();
  };
  const failed = whyNot(refused);
  const ofName = failed ? undefined : fieldError(refused, "name");
  // A name changed since isn't the one refused: why is said, and the field isn't marked.
  const nameRefused = sent.changed("name") ? undefined : ofName;
  const problem = failed || nameRefused ? null : refused?.message;
  const [profile, setProfile] = useState(setting(saved, "quality_profile"));
  const [root, setRoot] = useState(setting(saved, "root_folder"));
  const [removing, setRemoving] = useState(false);
  // What a new one has to pick from, as the last Test found it.
  const [offered, setOffered] = useState<components["schemas"]["FulfillerChoices"] | null>(null);
  const tested = found !== null;
  // Left: a change answering later doesn't take the page back to Automation.
  const left = useRef(false);
  useEffect(() => {
    left.current = false;
    return () => {
      left.current = true;
    };
  }, []);
  const kept = useQuery(choicesQuery(saved?.id ?? ""));
  const choices = saved ? kept.data : offered;
  const back = "/settings/automation";

  const settings = () => ({
    address: address.trim(),
    ...(key.trim() ? { api_key: key.trim() } : {}),
  });
  const afterChange = () => {
    void client.invalidateQueries({ queryKey: connectionsQuery.queryKey });
    void client.invalidateQueries({ queryKey: [REQUESTS, "options"] });
    void client.invalidateQueries({ queryKey: ["settings", "fulfiller"] });
    // Its webhook's address follows the route to the service's.
    void client.invalidateQueries({ queryKey: ["settings", "webhook"] });
  };
  const test = useMutation({
    mutationFn: async () => {
      if (saved) {
        const answer = await call(
          api.PATCH("/api/v1/connections/{id}", {
            params: { path: { id } },
            body: { name: named, settings: settings() },
          }),
        );
        return { facts: answer.facts, choices: null };
      }
      return call(
        api.POST("/api/v1/connections/fulfiller/test", { body: { integration: service, settings: settings() } }),
      );
    },
    onMutate: asking,
    onSuccess: (answer) => {
      if (saved) {
        afterChange();
        if (!sent.changed("key")) setKey("");
      } else {
        setOffered(answer.choices);
      }
      // What answered isn't what's there now: that's still to be tested.
      if (changed()) return setFound(saved ? [] : null);
      const facts = factsOf(answer);
      setFound(facts);
      // What it chose for itself, until another is picked; one picked before that this one hasn't is let go.
      const folder = facts.find((f) => f.key === "fulfiller.root_folder")?.values.path ?? "";
      const has = answer.choices;
      if (!root || (has && !has.root_folders.some((f) => f.path === root))) setRoot(folder);
      if (has && !has.quality_profiles.some((p) => String(p.id) === profile)) setProfile("");
    },
    onError: setRefused,
  });
  // The new one's id: "" until it's added. After a lost answer, as the server has it.
  const added = async () => {
    if (id !== "") return id;
    const { items } = await connectionsQuery.queryFn();
    const asked = unheard.current;
    if (!asked) {
      before.current = items.map((c) => c.id);
      return "";
    }
    const made = fulfillers(items).find(
      (c) =>
        c.integration === service &&
        c.name === asked.name &&
        setting(c, "address") === asked.address &&
        !before.current.includes(c.id),
    );
    if (made) setId(made.id);
    return made?.id ?? "";
  };
  // Removed elsewhere since it was added: the next Add adds it afresh, and there's nothing for Cancel to remove.
  const goneSince = (error: unknown): never => {
    if (error instanceof Failure && error.status === 404) {
      setId("");
      unheard.current = null;
    }
    throw error;
  };
  const save = useMutation({
    onMutate: asking,
    mutationFn: () => {
      const chosen = {
        ...settings(),
        ...(root ? { root_folder: root } : {}),
        ...(profile ? { quality_profile: Number(profile) } : {}),
      };
      const change = (id: string) =>
        call(
          api.PATCH("/api/v1/connections/{id}", {
            params: { path: { id } },
            // None picked is none kept: one added with a pick another server hadn't lets go of it.
            body: { name: named, settings: { root_folder: null, quality_profile: null, ...chosen } },
          }),
        );
      if (saved) return change(id);
      // The name it's asked for by is its name now, though the answer is lost and one of that name is there.
      setTyped(named);
      const add = async () => {
        try {
          return await call(
            api.POST("/api/v1/connections", { body: { integration: service, name: named, settings: chosen } }),
          );
        } catch (error) {
          // It may have been added all the same: the next Add, or Cancel, looks.
          if (mayBeDone(error)) unheard.current = { name: named, address: address.trim() };
          throw error;
        }
      };
      // Added before, only the libraries are left.
      const put = async (made: string) => {
        const { connection } = await (made ? change(made).catch(goneSince) : add());
        setId(connection.id);
        return connection.id;
      };
      // It takes the requests of each library of its kind that has nowhere to send them.
      return inTurn([() => inTurn([added, put]), (made: string) => adoptLibraries(client, made, service)]);
    },
    onSuccess: () => {
      afterChange();
      // Not back from another page it was left for.
      if (left.current) return;
      navigate(back, {
        state: { flash: saved ? t("automation.saved", { name: named }) : t("automation.added", { name: named }) },
      });
    },
    onError: (error) => {
      setRefused(error);
      // It may be there all the same.
      if (!saved) afterChange();
    },
  });
  // Why it failed is said under Test: the field it's about is marked, and described by it.
  const whyId = useId();
  const about = failed && !changed() && FIELD_OF[failed.key];
  const marked = (field: typeof about) => (about === field ? { invalid: true, describedBy: whyId } : {});
  const [form] = useErrorFocus({
    error: refused,
    isPending: test.isPending || save.isPending,
  });
  // Its address or key changed: what the last Test or save said was of what was there before.
  const untested = () => {
    if (failed) setRefused(null);
    if (test.isSuccess) test.reset();
    if (!saved) setFound(null);
  };
  const removed = () => {
    afterChange();
    void client.invalidateQueries({ queryKey: ["settings", "import-target"] });
  };
  const drop = useMutation({
    mutationFn: (id: string) => call(api.DELETE("/api/v1/connections/{id}", { params: { path: { id } } })),
    onSuccess: removed,
  });
  // Added, though it couldn't be given the libraries or the answer was lost: gone again. Else it says why it isn't.
  const undo = useMutation({
    onMutate: () => setRefused(null),
    mutationFn: () =>
      inTurn([
        added,
        async (made) => {
          if (!made) return;
          await drop.mutateAsync(made).catch((error: unknown) => {
            // Gone already, as where only the answer to the last Cancel was lost.
            if (!(error instanceof Failure && error.status === 404)) throw error;
            removed();
          });
        },
      ]),
    onSuccess: () => {
      // The page is another's by now, or was left for another.
      if (!left.current) navigate(back);
    },
    onError: setRefused,
  });
  const cancel = () => {
    if (!saved && (id !== "" || unheard.current)) undo.mutate();
    else navigate(back);
  };
  const submit = (event: FormEvent) => {
    event.preventDefault();
    // One at a time: a second Add would add a second connection.
    if (test.isPending || save.isPending || undo.isPending) return;
    if (!tested) test.mutate();
    else save.mutate();
  };
  const version = found?.find((f) => f.key === "fulfiller.found")?.values;
  const profiles = choices?.quality_profiles ?? [];
  // A profile it chose for itself, by name, until one is picked.
  const profileName = found?.find((f) => f.key === "fulfiller.quality_profile")?.values.name;
  const shownProfile = profile || String(profiles.find((p) => p.name === profileName)?.id ?? profiles[0]?.id ?? "");
  return (
    <div className="flex flex-col gap-section">
      <AreaHead
        area="automation"
        title={saved ? t("automation.editTitle", { name: saved.name }) : t("automation.add", { name })}
        back={{ to: back, label: t("automation.back") }}
      />
      <form ref={form} onSubmit={submit} noValidate className="flex max-w-[36rem] flex-col gap-5">
        <Field
          label={t("automation.name")}
          value={label}
          error={nameRefused}
          onChange={(e) => {
            setTyped(e.target.value);
            if (ofName) setRefused(null);
          }}
          autoComplete="off"
        />
        <Field
          {...marked("address")}
          label={t("automation.address")}
          value={address}
          onChange={(e) => {
            setAddress(e.target.value);
            untested();
          }}
          placeholder={t("automation.addressExample", { port: service === "radarr" ? 7878 : 8989 })}
          autoComplete="off"
          spellCheck={false}
          autoCapitalize="none"
        />
        <Field
          {...marked("key")}
          label={t("automation.key")}
          type="password"
          value={key}
          required={!saved}
          placeholder={saved?.secrets_set.includes("api_key") ? t("automation.keyKept") : undefined}
          hint={t("automation.keyHint", { name })}
          onChange={(e) => {
            setKey(e.target.value);
            untested();
          }}
          autoComplete="off"
          spellCheck={false}
          autoCapitalize="none"
        />
        <div className="flex flex-wrap items-center gap-3">
          <Button
            kind="secondary"
            busy={test.isPending && t("automation.testing")}
            disabled={address.trim() === "" || (!saved && key.trim() === "") || save.isPending || undo.isPending}
            onClick={() => test.mutate()}
          >
            {t("automation.test")}
          </Button>
        </div>
        <div role="status" id={whyId}>
          {failed ? (
            <Notice tone="problem" live={false} title={words(failed, service)} />
          ) : found && version && test.isSuccess ? (
            <Notice
              tone="good"
              live={false}
              title={t("automation.answered", { name: version.service ?? name, version: version.version ?? "" })}
            />
          ) : null}
        </div>
        {tested && (
          <>
            <Field label={t("automation.quality")} hint={t("automation.qualityHint", { name })}>
              {(control) => (
                <select
                  {...control}
                  className={controlClass}
                  value={shownProfile}
                  onChange={(e) => setProfile(e.target.value)}
                >
                  {profiles.map((p) => (
                    <option key={p.id} value={String(p.id)}>
                      {p.name}
                    </option>
                  ))}
                </select>
              )}
            </Field>
            <Field label={t("automation.rootFolder")} hint={t("automation.rootFolderHint", { name })}>
              {(control) => (
                <select {...control} className={controlClass} value={root} onChange={(e) => setRoot(e.target.value)}>
                  {root && !(choices?.root_folders ?? []).some((f) => f.path === root) && (
                    <option value={root}>{root}</option>
                  )}
                  {(choices?.root_folders ?? []).map((f) => (
                    <option key={f.path} value={f.path} disabled={!f.accessible}>
                      {folderLabel(f)}
                    </option>
                  ))}
                </select>
              )}
            </Field>
          </>
        )}
        {problem && <Notice tone="problem" alert title={problem} />}
        <div className="flex flex-wrap items-center gap-3 border-t border-line pt-5">
          <Button
            type="submit"
            kind="primary"
            disabled={!tested || test.isPending || undo.isPending}
            busy={save.isPending && t("automation.saving")}
          >
            {saved ? t("automation.save") : t("automation.add", { name })}
          </Button>
          <Button
            kind="quiet"
            onClick={cancel}
            disabled={drop.isPending || save.isPending}
            busy={undo.isPending && t("automation.removing")}
          >
            {t("automation.cancel")}
          </Button>
          {saved && (
            <Button kind="quiet-danger" onClick={() => setRemoving(true)}>
              {t("automation.remove", { name: saved.name })}
            </Button>
          )}
        </div>
      </form>
      {saved && <Webhook connection={saved.id} name={name} />}
      {removing && saved && (
        <AskFirst
          title={t("automation.removeTitle", { name: saved.name })}
          confirm={t("automation.removeConfirm")}
          busy={drop.isPending && t("automation.removing")}
          error={drop.error}
          onConfirm={() =>
            drop.mutate(id, {
              onSuccess: () => navigate(back, { state: { flash: t("automation.removed", { name: saved.name }) } }),
            })
          }
          onCancel={() => setRemoving(false)}
        >
          {t("automation.removeLine", { what: t(`automation.what.${service}`) })}
        </AskFirst>
      )}
    </div>
  );
}

/** The address Radarr or Sonarr calls when something changes, so it's read at once, not at its next turn. */
function Webhook({ connection, name }: { connection: string; name: string }) {
  const { t } = useTranslation("settings");
  const client = useQueryClient();
  const say = useSay();
  const key = ["settings", "webhook", connection];
  const hook = useQuery({
    queryKey: key,
    queryFn: () => call(api.GET("/api/v1/connections/{id}/webhook", { params: { path: { id: connection } } })),
  });
  const [asking, setAsking] = useState(false);
  const renew = useMutation({
    mutationFn: () => call(api.POST("/api/v1/connections/{id}/webhook", { params: { path: { id: connection } } })),
    onSuccess: (made) => {
      client.setQueryData(key, made);
      setAsking(false);
      say(t("automation.webhookRenewed"));
    },
  });
  // The server's, by its own address on the way to the service; the browser's, where it has none.
  const address = hook.data ? (hook.data.address ?? new URL(hook.data.path, window.location.origin).href) : "";
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(address);
      say(t("automation.webhookCopied"));
    } catch {
      say(t("automation.webhookCopyFailed"));
    }
  };
  return (
    <div className="mt-10">
      <Section id="automation-webhook" title={t("automation.webhook")}>
        <p className="text-sm text-muted">{t("automation.webhookLine", { name })}</p>
        {hook.isError ? (
          <Problem error={hook.error} />
        ) : (
          <div className="mt-3 flex flex-wrap items-center gap-3">
            <code className="min-w-0 flex-1 rounded-md bg-well px-3 py-2 font-mono text-sm break-all">
              {address || "\u00a0"}
            </code>
            <Button kind="secondary" disabled={!address} onClick={() => void copy()}>
              {t("automation.webhookCopy")}
            </Button>
            <Button kind="quiet" onClick={() => setAsking(true)}>
              {t("automation.webhookRenew")}
            </Button>
          </div>
        )}
      </Section>
      {asking && (
        <AskFirst
          title={t("automation.webhookRenewTitle")}
          confirm={t("automation.webhookRenew")}
          busy={renew.isPending && t("automation.webhookRenewing")}
          error={renew.error}
          onConfirm={() => renew.mutate()}
          onCancel={() => setAsking(false)}
        >
          {t("automation.webhookRenewLine", { name })}
        </AskFirst>
      )}
    </div>
  );
}

/** `name`, or `name 2`, `name 3` and on: the first no connection in `taken` has. */
function freeName(name: string, taken: Connection[]): string {
  const names = new Set(taken.map((c) => c.name.trim().toLowerCase()));
  if (!names.has(name.toLowerCase())) return name;
  let n = 2;
  while (names.has(`${name} ${n}`.toLowerCase())) n += 1;
  return `${name} ${n}`;
}

/** A library's import target, as the server has it. */
type Target = { connection: string; root_folder?: string | null } | null;

function targetQuery(library: string) {
  return {
    queryKey: ["settings", "import-target", library],
    queryFn: async (): Promise<Target> =>
      (await call(api.GET("/api/v1/libraries/{id}/import-target", { params: { path: { id: library } } })))
        .import_target ?? null,
  };
}

/** Each library of the service's kind with nowhere to send requests sends them to `connection`. */
function adoptLibraries(client: ReturnType<typeof useQueryClient>, connection: string, service: Service) {
  // Asked for directly: what the page keeps may be the next profile's by then.
  const adopt = ({ id }: Library) =>
    inTurn([
      () => targetQuery(id).queryFn(),
      async (target) => {
        if (target) return;
        await call(api.PUT("/api/v1/libraries/{id}/import-target", { params: { path: { id } }, body: { connection } }));
        void client.invalidateQueries({ queryKey: targetQuery(id).queryKey });
      },
    ]);
  return inTurn([
    () => librariesQuery.queryFn(),
    ({ items }) => inTurn(items.filter((l) => l.kind === LIBRARY_KIND[service]).map((l) => () => adopt(l))),
  ]);
}
