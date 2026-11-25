// Settings → Connections: of it, phase 1a has TMDB's key, which setup lets
// you skip: whether one is built into this copy, yours (by its last four
// characters, never more), or none, with what's missing without it. A key
// is checked with TMDB before it's kept.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { api, call } from "../api";
import type { components } from "../schema";
import { Badge, Button, buttonClass, Field, Notice, Problem, Skeleton } from "../ui";
import { AreaHead, AskFirst, asError, callWithReason, LaterNote, reasonOf, Section, useSay } from "./common";
import tmdbLogo from "./tmdb.svg";

type Connection = components["schemas"]["ConnectionView"];

const KEY = "api_key";

/** Why TMDB didn't take a key, or isn't working, from the reason the server gives. */
const reasons: Record<string, string> = {
  "tmdb.key_refused": "TMDB refused that key. Check it in your TMDB account's API settings.",
  "tmdb.no_key": "TMDB needs a key, and this copy of Bosh has none of its own.",
  cant_connect: "TMDB can't be reached from the server just now. Try again in a moment.",
};

export const integrationsQuery = {
  queryKey: ["settings", "integrations"],
  queryFn: () => call(api.GET("/api/v1/integrations")),
};
export const connectionsQuery = {
  queryKey: ["settings", "connections"],
  queryFn: () => call(api.GET("/api/v1/connections")),
};

export function ConnectionsArea() {
  const integrations = useQuery(integrationsQuery);
  const connections = useQuery(connectionsQuery);
  const error = integrations.error ?? connections.error;
  const builtIn = integrations.data?.items.find((i) => i.id === "tmdb")?.built_in.includes(KEY) ?? false;
  const tmdb = connections.data?.items.find((c) => c.integration === "tmdb") ?? null;
  const loading = integrations.isPending || connections.isPending;
  return (
    <div className="flex flex-col gap-section" aria-busy={loading || undefined}>
      <AreaHead area="connections" />
      {error && (
        <Problem
          error={error}
          retry={() => {
            void integrations.refetch();
            void connections.refetch();
          }}
        />
      )}
      {loading && !error && <Skeleton className="h-56 w-full max-w-[44rem]" />}
      {integrations.data && connections.data && <Tmdb builtIn={builtIn} connection={tmdb} />}
      <LaterNote>The other services Bosh talks to, like TVmaze and fanart.tv, are listed here in a later version.</LaterNote>
    </div>
  );
}

function Tmdb({ builtIn, connection }: { builtIn: boolean; connection: Connection | null }) {
  const client = useQueryClient();
  const say = useSay();
  const [typed, setTyped] = useState("");
  const [empty, setEmpty] = useState(false);
  const [saved, setSaved] = useState(false);
  const [removing, setRemoving] = useState(false);
  const ending = connection?.secret_endings[KEY];
  const yours = Boolean(connection?.secrets_set.includes(KEY));
  const which = yours ? "yours" : builtIn ? "built-in" : "none";

  const done = (words: string) => {
    void client.invalidateQueries({ queryKey: connectionsQuery.queryKey });
    setTyped("");
    setSaved(true);
    say(words);
  };
  const save = useMutation({
    mutationFn: (key: string) =>
      connection
        ? callWithReason(
            api.PATCH("/api/v1/connections/{id}", { params: { path: { id: connection.id } }, body: { settings: { [KEY]: key } } }),
          )
        : callWithReason(api.POST("/api/v1/connections", { body: { integration: "tmdb", name: "TMDB", settings: { [KEY]: key } } })),
    onSuccess: (answer) => {
      // The connection as saved, at once: the next save changes it, never adds another.
      client.setQueryData(connectionsQuery.queryKey, (list: { items: Connection[] } | undefined) => {
        const others = (list?.items ?? []).filter((c) => c.id !== answer.connection.id);
        return { ...list, items: [...others, answer.connection] };
      });
      done("Saved. TMDB took the key.");
    },
  });
  const remove = useMutation({
    mutationFn: async () => {
      if (!connection) return;
      // With Bosh's own key to fall back on, only yours goes; without one,
      // so does the connection.
      if (builtIn) {
        const answer = await call(
          api.PATCH("/api/v1/connections/{id}", { params: { path: { id: connection.id } }, body: { settings: { [KEY]: null } } }),
        );
        // Bosh's own key at once, whatever reading the list again finds.
        client.setQueryData(connectionsQuery.queryKey, (list: { items: Connection[] } | undefined) =>
          list ? { ...list, items: list.items.map((c) => (c.id === answer.connection.id ? answer.connection : c)) } : list,
        );
      } else {
        await call(api.DELETE("/api/v1/connections/{id}", { params: { path: { id: connection.id } } }));
        // Gone at once: the next key saved makes a connection again.
        client.setQueryData(connectionsQuery.queryKey, (list: { items: Connection[] } | undefined) =>
          list ? { ...list, items: list.items.filter((c) => c.id !== connection.id) } : list,
        );
      }
    },
    onSuccess: () => {
      setRemoving(false);
      save.reset();
      done(builtIn ? "Your key is removed. Bosh uses its own." : "Your key is removed.");
    },
  });

  const submit = (event: FormEvent) => {
    event.preventDefault();
    const key = typed.trim();
    setEmpty(!key);
    setSaved(false);
    if (key && !save.isPending) save.mutate(key);
  };
  const refused = reasonOf(save.error);
  const error = empty ? "Enter the key from your TMDB account." : refused ? (reasons[refused] ?? asError(save.error).message) : undefined;
  const health = connection?.health;
  const badge =
    which === "none" ? (
      <Badge tone="danger">No key</Badge>
    ) : health?.state === "online" || health?.state === "degraded" ? (
      <Badge tone="count">Working</Badge>
    ) : health?.state === "offline" ? (
      <Badge tone="danger">Not working</Badge>
    ) : (
      <Badge>Starting</Badge>
    );

  return (
    <Section id="tmdb" title="TMDB" badge={badge} saved={saved}>
      <p className="text-base text-ink-soft">
        The free movie and TV database Bosh matches against. Titles, summaries, artwork and age ratings come from it.
      </p>
      {which === "none" && (
        <Notice tone="problem" title="This copy of Bosh was built without a TMDB key.">
          Until you add one, movies aren't matched: they play under the titles their files' names give, and wait for a
          match.
        </Notice>
      )}
      {health?.state === "offline" && (
        <Notice tone="problem" title="TMDB isn't working.">
          {(health.reason && reasons[health.reason]) ?? "Bosh tries again by itself."}
        </Notice>
      )}
      <dl className="flex flex-col gap-1">
        <dt className="text-sm font-semibold text-ink-soft">Key</dt>
        <dd className="text-md">
          {which === "yours" ? (
            ending ? (
              <span>
                Yours, ending in <span className="font-mono">{ending}</span>
              </span>
            ) : (
              "Yours"
            )
          ) : which === "built-in" ? (
            "Bosh's own, built into this copy"
          ) : (
            "None"
          )}
        </dd>
      </dl>
      {which === "built-in" && (
        <p className="text-base text-ink-soft">This copy comes with a key, so there's nothing to set. You can use your own instead.</p>
      )}
      <form onSubmit={submit} noValidate className="flex flex-col gap-4">
        <Field
          label={which === "none" ? "TMDB API key" : which === "yours" ? "Replace your key" : "Your own key"}
          type="password"
          value={typed}
          autoComplete="off"
          spellCheck={false}
          autoCapitalize="none"
          className="[&_input]:font-mono"
          error={error}
          hint="The API key or read access token from your TMDB account's API settings. Bosh checks it with TMDB before keeping it."
          onChange={(event) => setTyped(event.target.value)}
        />
        {save.error != null && !error && <Problem error={asError(save.error)} />}
        <div className="flex flex-wrap items-center gap-3">
          <Button type="submit" kind="secondary" busy={save.isPending && "Checking with TMDB…"}>
            Save
          </Button>
          <a className={buttonClass("quiet")} href="https://www.themoviedb.org/settings/api" target="_blank" rel="noopener noreferrer">
            Get a key at themoviedb.org<span className="sr-only"> (opens in a new tab)</span>
          </a>
          {which === "yours" && (
            <Button kind="quiet" className="text-danger hover:text-danger" onClick={() => setRemoving(true)}>
              Remove your key…
            </Button>
          )}
        </div>
      </form>
      <p className="flex flex-wrap items-center gap-3 text-sm text-muted">
        <img src={tmdbLogo} width={96} height={12} alt="TMDB" />
        <span>This product uses the TMDB API but is not endorsed or certified by TMDB.</span>
      </p>
      {removing && (
        <AskFirst
          title="Remove your TMDB key?"
          confirm="Remove the key"
          busy={remove.isPending && "Removing…"}
          error={remove.error}
          onConfirm={() => remove.mutate()}
          onCancel={() => {
            setRemoving(false);
            remove.reset();
          }}
        >
          <p>
            {builtIn
              ? "Bosh goes back to the key built into this copy. To use yours again, you'll need to enter it again."
              : "Without a key, movies aren't matched until you add one again, and what's already matched stays. To use it again, you'll need to enter it again."}
          </p>
        </AskFirst>
      )}
    </Section>
  );
}
