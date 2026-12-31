# Code map

Start with the behavior you want to change. The links below lead to code that exists today.
For planned work see [PLAN.md](../PLAN.md). Before adding a dependency, check the
[crate boundaries](../specs/overview.md#boundaries) and [their check](../scripts/check-boundaries.mjs).

[Find a feature](#find-a-feature) · [Change an API response](#changing-an-api-response) · [Shared code and tests](#shared-code-and-tests)

## Find a feature

The [web client](../web/README.md) talks to the Rust server. The [demo](../demo/README.md) runs that same
client with a local API. The [mockup](../mockups/web/index.html) shows proposed designs independently.
For the public website and its guides, start with the [site instructions](../site/AGENTS.md).

| Behavior | Start on the server | Follow it into the client |
| --- | --- | --- |
| [Startup](../specs/ops.md#the-command-line) and [setup](../specs/web.md#first-run-setup) | [main.rs](../crates/bosh/src/main.rs) starts the services. [auth.rs](../crates/api/src/auth.rs) creates the first account. [setup.rs](../crates/api/src/setup.rs) tracks progress. | [First run](../web/src/setup/) |
| [Accounts and profiles](../specs/accounts.md#accounts-and-profiles) | The [accounts crate](../crates/accounts/src/) holds sign-in, invitations and profile rules. [oidc](../crates/oidc/) talks to identity providers. | [Sign-in](../web/src/signin/), [Account](../web/src/account/), [Users](../web/src/users/) |
| [Who can see a title](../specs/accounts.md#limits) | Follow [profile limits](../crates/limits/src/lib.rs) into [catalog access](../crates/catalog/src/access.rs). | [Limit controls](../web/src/limits/) |
| [Jellyfin apps](../specs/jellyfin.md) | Start at the [compatibility routes](../crates/jellyfin/src/lib.rs). See the [Jellyfin 12.4 audit](jellyfin-audit.md), [endpoint results](jellyfin-endpoints.md) and [local comparison](jellyfin-comparison.md). [Moonbase checks](moonbase.md) cover the [extension](../crates/jellyfin/src/moonbase.rs), [app downloads](../crates/jellyfin/src/play/progressive.rs) and [profile store](../crates/accounts/src/moonbase.rs). [App passwords](../crates/accounts/src/app_passwords.rs) belong to accounts. | [Apps and devices](../web/src/account/AppsArea.tsx) |
| [Finding files](../specs/scanning.md#finding-changes) | [Local sources](../crates/sources-local/src/) implement [source traits](../crates/sources-api/src/). Follow [scan](../crates/scan/src/) into [catalog updates](../crates/catalog/src/scanned.rs). | [Adding a library](../web/src/addLibrary.tsx), [scan status](../web/src/scanStatus.tsx) |
| [Identifying a work](../specs/scanning.md#identifying) | [Matching](../crates/metadata/src/) uses [provider traits](../crates/metadata-api/). [Server startup](../crates/bosh/src/main.rs) registers the [TMDB provider](../crates/metadata-tmdb/). | [Work page](../web/src/work.tsx) |
| [Home and rows](../specs/catalog.md#home-and-rows) | [Home rows](../crates/catalog/src/home_rows.rs), [collections](../crates/catalog/src/collections.rs) and [playlists](../crates/catalog/src/playlists.rs) | [Home](../web/src/home.tsx), [collections](../web/src/collections/), [shared shelves](../web/src/browse.tsx) |
| [How a copy plays](../specs/playback.md#how-a-copy-plays) | [Play route](../crates/api/src/play.rs) → [playback decision](../crates/playback/src/decide.rs) → [transcoder client](../crates/playback/src/transcoder.rs) when needed. See [transcoder instructions](../crates/transcoder/AGENTS.md). | [Player](../web/src/Player.tsx), its [requests](../web/src/player/ask.ts), [video](../web/src/player/Playing.tsx) and [other parts](../web/src/player/), [queue](../web/src/queue/) |
| [Playback sessions](../specs/playback.md#sessions) and [quality](../specs/playback.md#quality) | [Sessions](../crates/playback/src/sessions.rs) track progress, with [a file for each part](../crates/playback/src/sessions/). [Automatic quality](../crates/playback/src/automatic.rs) uses measurements from the player. | [Player](../web/src/player/) and [quality choices](../web/src/quality.ts) |
| [An account's devices](../specs/playback.md#an-accounts-devices) | [Records and names](../crates/playback/src/downloads/devices.rs), [device routes](../crates/api/src/downloads.rs) and [names of what's connected](../crates/targets/src/lib.rs) | [Downloads](../web/src/downloads/) and [device menu](../web/src/shell/DeviceMenu.tsx) |
| [Saved device groups](../specs/playback.md#saved-device-groups) | [Account storage](../crates/playback/src/groups.rs), [routes and eligibility](../crates/api/src/groups.rs) and [integration tests](../crates/api/tests/it/remote/groups.rs) | |
| [Synchronized playback](../specs/playback.md#synchronized-playback) | [Session routes](../crates/api/src/synchronized.rs), [clock](../crates/api/src/synchronized/clock.rs), [socket plans](../crates/targets/src/synchronized.rs), [player reservations](../crates/playback/src/sessions/synchronized.rs), [conversion ownership](../crates/playback/src/sessions/conversions.rs), [sharing tests](../crates/playback/tests/it/play/sharing.rs), [shared queue](../crates/playback/src/queue/synchronized.rs), [playback tests](../crates/playback/tests/it/synchronized.rs) and [socket tests](../crates/api/tests/it/remote/synchronized.rs) | |
| [Live TV groups](../specs/playback.md#live-tv-groups) | [Shared timeline](../crates/live/src/tuning/timeline.rs), [coordinator](../crates/api/src/synchronized/live.rs), [browser](../web/src/live/player/synchronized.ts), [AirPlay](../crates/cast/src/airplay/player/synchronized.rs), [mixed tests](../crates/api/tests/it/remote/synchronized/channels.rs) and [browser measurements](../tools/playback/live.py) | |
| [Jellyfin SyncPlay](../specs/syncplay.md) | [Routes and socket bindings](../crates/jellyfin/src/syncplay.rs), [events](../crates/jellyfin/src/syncplay/events.rs), [media](../crates/jellyfin/src/play/joined.rs), [timing](../crates/api/src/synchronized/clock/sparse.rs) and [mixed-player tests](../crates/jellyfin/tests/it/home_assistant/groups/syncplay.rs) | |
| [Joining a running play](../specs/playback.md#joining-a-running-play) | [Internal interface](../crates/targets/src/joining.rs), [coordinator](../crates/api/src/synchronized/joining.rs), [browser](../web/src/player/attachment.ts), [AirPlay](../crates/cast/src/airplay/player/synchronized/attachment.rs) and [integration tests](../crates/api/tests/it/remote/synchronized/joining.rs) | |
| [Converted downloads](../specs/playback.md#converted-downloads) | [Queue](../crates/playback/src/downloads/convert.rs), [readers](../crates/playback/src/downloads/progressive.rs), [transcoder](../crates/transcoder/src/convert.rs) and [protocol and real tests](TRANSCODER.md#checking-progressive-conversion) | |
| [Offline downloads](../specs/web.md#offline-downloads) | [Download routes](../crates/api/src/downloads.rs) and [preparation](../crates/playback/src/downloads.rs) | [Downloads](../web/src/downloads/), [offline playback](../web/src/offline/), [service worker](../web/worker/sw.ts) |
| [Casting and remote control](../specs/casting.md#targets) | The [target registry](../crates/targets/src/lib.rs) checks who can reach each player. [Cast](../crates/cast/src/) handles discovery and device protocols. | [Device menu](../web/src/shell/DeviceMenu.tsx) and [remote controls](../web/src/remote/) |
| [Live TV](../specs/live.md) | [Provider interfaces](../crates/live-api/), [guide](../crates/live/src/guide.rs), [tuning](../crates/live/src/tuning/), [timestamps](../crates/live-api/src/times.rs) and [recordings](../crates/live/src/recordings/) | [Live TV and recordings](../web/src/live/) |
| [Connections](../specs/integrations.md#roles) and [requests](../specs/automation.md) | The [integration registry](../crates/integrations/src/) manages connections. [Automation](../crates/automation/src/) applies request rules. [Radarr](../crates/radarr/) and [Sonarr](../crates/sonarr/) share [API helpers](../crates/servarr/). | [Connections](../web/src/settings/ConnectionsArea.tsx) and [requests](../web/src/requests/) |
| [Moving in from Plex](../specs/moving-in.md) | [Import job](../crates/moving-in/src/run.rs) and [Plex client](../crates/moving-in/src/plex.rs) | [Move wizard](../web/src/movingIn/) |
| [Access from away](../specs/remote.md#one-address) | [Server address](../crates/away/), [proxy handling](../crates/proxies/) and [Tailscale](../crates/tailscale/) | [Address settings](../web/src/settings/address/), [check from away](../web/src/address/AwayCheckPage.tsx) |
| [Notifications](../specs/notifications.md) | [History and preferences](../crates/notifications/src/inbox.rs), [alerts](../crates/notifications/src/alerts.rs), [API](../crates/api/src/notices.rs) and [delivery](../crates/api/src/notices/worker.rs) | [Household](../crates/api/tests/it/household.rs) and [encrypted pushes](../crates/api/tests/it/push.rs) |
| [Download notifications](../specs/notifications.md#downloads-by-web-push) | [Web push](../crates/notifications/src/push.rs) and [collection reminders](../crates/notifications/src/nudges.rs) | [Worker events](../web/worker/sw.ts) and [showing reminders](../web/src/downloads/nudges.ts) |
| [Logs](../specs/ops.md#logs) and [backups](../specs/ops.md#backups) | [Log storage](../crates/logs/), [backup and restore](../crates/backups/) and [CLI commands](../crates/bosh/src/commands.rs) | [Logs](../web/src/settings/logs/) and [Backups](../web/src/settings/BackupsArea.tsx) |

## Changing an API response

1. Find the path in [the OpenAPI document](../crates/api/openapi.json). Follow the route from
   [the API](../crates/api/src/lib.rs) into its handler and the crate that owns the behavior.
   For example, `/api/v1/search` leads from the
   [search handler](../crates/api/src/search.rs) to [catalog search](../crates/catalog/src/search.rs).
   Exercise it through the [search tests](../crates/api/tests/it/search.rs).
2. Check the [API spec](../specs/api.md), its [document tests](../crates/api/tests/it/routes.rs) and
   [access tests](../crates/api/tests/it/access.rs).
   If the contract changes, regenerate and commit the document from the root with
   `BOSH_WRITE_OPENAPI=1 cargo nextest run -p api the_served_document_is_the_committed_one`.
3. Run `bun run generate` in [web](../web/) to refresh the untracked `src/schema.d.ts`. Follow the
   [typed client](../web/src/api.ts) to the [route](../web/src/App.tsx) and
   [search page](../web/src/search.tsx). Check the [demo response](../demo/transport.ts) and [its tests](../demo/transport.test.ts).
4. For interface changes see the [web instructions](../web/AGENTS.md), [mockup](../mockups/web/)
   and [site instructions](../site/AGENTS.md) for affected guides.

## Shared code and tests

- [Context](../crates/context/src/lib.rs) supplies the clock, IDs and randomness.
  The [job queue](../crates/jobs/src/lib.rs) schedules background work and retries.
- The [database crate](../crates/db/src/lib.rs) owns the pool and writer. Follow the
  [migration and SQLx instructions](../crates/db/migrations/README.md) for schema and query changes.
  The [seal crate](../crates/seal/src/lib.rs) protects stored secrets.
- For words people see, use the [server catalog](../crates/i18n/locales/en.json) or
  [client catalogs](../web/src/locales/en/). The [client entry point](../web/src/main.tsx)
  selects online or offline startup. [mount.tsx](../web/src/mount.tsx) sets up routing and shared providers.
- Look beside the implementation for unit tests, except the API crate's, which are in
  [parts](../crates/api/tests/it/parts.rs) ([why](../specs/practices.md#testing)). Rust integration tests share a crate's `tests/it/main.rs`.
  For example, [the API test program](../crates/api/tests/it/main.rs) includes
  [download tests](../crates/api/tests/it/downloads.rs). For browser behavior see
  [the client test helpers](../web/src/testing.tsx) and [hand checks](../specs/hand-checks.md#clients).
- Run [`bun scripts/check.mjs`](../scripts/check.mjs) from the root as described in
  [practices](../specs/practices.md#ci). Update this map when moving a linked entry point.
