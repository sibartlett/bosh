# Public website design

Use the [product principles](../PRODUCT.md#product-principles), [Copy and icons](#copy-and-icons), [Every page](#every-page)
and the section for the page you’re changing.
For the app itself, see the [web client design guide](../DESIGN.md).

## Copy and icons

Lead with the benefit to the reader. Keep the wording concise, natural and specific. Use concrete examples
to explain what makes Bosh different. Avoid marketing clichés, exaggerated claims and unnecessary technical
language. Preserve the first-person voice of the founder’s note. Check a claim against the
[evidence on hand](../PRODUCT.md#evidence-on-hand): quality targets are goals, and there are no users to quote yet.

Use the icon sprite in [Site.astro](src/layouts/Site.astro) on marketing pages. Add a `<symbol>` if the
sprite lacks one. In the guides use Starlight’s `<Icon>`. Follow the [repository rule on emoji](../AGENTS.md#rules-that-are-easy-to-miss).

## Every page

The homepage, Features and the checklist use Figtree with green and dark
surfaces. Each closes with a demo invitation and shared footer navigation
above Billy’s dedication. Everything works by keyboard and meets the
[accessibility rules](../PRODUCT.md#accessibility--inclusion).

## Homepage

The [homepage](src/pages/index.astro) opens with a hero that introduces
movies, shows, live TV and downloads for the whole family. Its primary action
opens the live demo, with the scroll tour as a secondary link. Below both actions,
a note says Bosh is free and open source and still in development, and links to GitHub. The tour
ends with a link to Features, which links to the checklist at both ends.
The tour covers
Offline, Live TV, and Devices. On phones, Offline shows a season in
offline Downloads. On wider screens it pairs that view with the laptop’s
Other devices list. The tour’s sticky screenshots start at 900px wide
when the viewport is at least 660px tall.
After the tour, Your library, your rules covers hosting, viewing limits and
requests, ways to sign in, telemetry, and the open source license.
Why I’m building Bosh follows with a first-person note about the
household experience. Five design principles follow it. They cover the web
app, family use, compatibility with Jellyfin apps, low resource use, and
thoughtful defaults.
The headings sit beside the text on wide screens and above it on phones.

## Features

The public [Features page](src/pages/features.astro) introduces each area in
a chapter. Its chapter links sit beside the lede on wide screens and below
it on phones, with a Profiles and age limits link to the household section.
Demo screenshots show the Open Movies collection, a movie queued for an iPad,
the Live TV guide with a recording marked, and Maya’s birthday-based age limit.
The Plex migration section has its own green
band. The homepage's Take the tour stays on the homepage. The header's Features
link opens the full overview.
The Plex migration guide connects three steps horizontally on wide screens
and vertically on phones. It explains that Plex keeps working during the move.

## Feature checklist

The [Features page](#features) links to the [Feature checklist](src/pages/features/checklist.astro).
Its [social preview](public/assets/social-checklist.jpg) and green introduction identify the two statuses.
The road to 1.0 sets out the single-server household goals above the tables
and explains that public releases start at 0.1. On small screens a link skips
straight to the checklist. The filter counts every
status and stays with the index beside the tables, or above them on phones.
All and Implemented group rows by topic. Planned groups the remaining work
under Next, Later, and On the horizon, independently of internal phases.
On phones the sticky menu switches between Topics and Roadmap.
The index marks the current topic in green with an underline, as On this page does in the guides,
and leaves the other links plain. On phones the mark is inside the menu. A topic becomes current
when its heading reaches the place its link scrolls to, or sooner in a window too tall for the last ones to
get there. The first is current above the list. A long index scrolls to keep the current topic in sight
once the page stops moving, but not from under a mouse or keyboard focus.
Back from another filter returns to the topic that was followed, with the filter it had.
Without JavaScript the full list and its topic links still work.
The [site deployment guide](DEPLOYMENT.md) covers the build, demo routing,
and screenshot refresh.

## Public documentation

The [documentation](../specs/user-documentation.md) shares the website’s
Figtree, ticket logo and green header.
Docs sits between Features and Try Bosh and stays underlined throughout.
Start from the device theme. The moon button switches between warm paper
and the site's dark green without changing the header or the reading position.

**Home.** Put search under Documentation, followed by shortcuts to first
setup, troubleshooting and integrations. Give Watching Bosh and Running
Bosh equal width. Show the first four tasks in each, separated by fine
rules, with the rest in a disclosure. Lead Running Bosh with installation
and the first library. On phones, align the heading and search to the left
and put watching first. The index follows the sidebar. Set a guide’s title
and, for automatic lists, its order in front matter.

**Guide.** Keep the text near 65 characters wide. Show the current guide
underlined in the left navigation and section links on the right. Number
procedures. Caption screenshots with what to look for, especially where
a queued action still needs a step on another device. Below 72 rem
move On this page into a disclosure after the opening sentence. Below 50 rem
replace the guide list with a Guides button opening a scrollable
menu. Keep search and the theme switch beside it on guides.
Put requirements, such as a secure address, before the steps that need them.
Use tabs where steps differ by platform or setup, and keep every tab visible
on phones, in two rows if needed. Give platforms linked headings where people
bookmark the steps for their server. Follow a task in the order someone does
it, and branch where the app asks for the same choice. Explain what an undo
or a restore brings back, and put recovery steps before disruptive changes.

**Manage notifications.** Start with following a show and finding the
alert in the bell. Use _Caminandes_ to show what Undo restores. Separate
profile choices from browser permission and services an administrator
offers. Help readers trace a missing alert from the bell to its destination.

Use the same sample household in guides about profiles, limits and downloads,
so readers can check what Maya sees in the demo. Name simulated actions beside
their links. Leave section links on the guide itself.

**Managing your server.** Below the two starting paths, list the server
guides in two columns, reading across each row. Use one column on phones.

**Monitor your server.** Start with a session in Activity. Highlight
How it plays on Riley’s iPad and show why Alex’s ready download still
needs the phone. Separate visible sessions from whole-server numbers.

**Manage background work.** Follow a movie from scan to poster.
Show the learned hours beside the manual option. Explain when to wait,
retry or make previews now, and what stays when previews are off.

**Understand playback and transcoding.** Keep this reference beside
Media formats. Highlight the video row in the player, change one track
at a time and pair a viewer’s symptoms with the administrator’s checks.

**Create and manage collections.** Keep this guide beside My List and
playlists in Watching Bosh. Use one smart collection to show how watch
history, viewing limits and the library change what each person sees.
Keep the demo exercise to titles chosen by hand and their rows.

**Integrations.** Below the server guides, link to the full directory and
its six sections in two columns. Use the same names and order in the sidebar.
Collapse the individual groups until the reader opens one or visits a guide
in it. Keep the current guide visible even after a search.

On [the directory page](src/content/docs/docs/integrations/index.mdx),
give each purpose one Starlight icon. A consistent set helps people scan
even when a service has no logo. Start each row with the product name,
then say what the reader can do. Make the entire row a link. Keep the
section links and reading width of a guide.

Show the choice between Serve and Funnel for Tailscale, the home
and public certificate options for Caddy, and the redirect and group
settings for Authentik. Keep Radarr and Sonarr here at their original
server guide address. Link from the task where the owner makes the choice.

**Get metadata from TMDB.** Explain both credentials where people get
them. Check one movie before changing its match. Separate a missing
poster from a failed connection.

**Send email from Bosh.** Show how to check SMTP sign-in and delivery
separately. Keep invitations and verification independent of the choice
to offer email notifications.

**Sign in with Keycloak.** Follow one realm from the client to the
sign-in test. Show the full group path, link existing accounts before
opening registration and keep an owner session for recovery.

**Watch with Jellyfin apps.** Help readers choose an app before finding
the server and signing in to a profile. Check progress in both directions
with one movie. Separate the requests Bosh tests from behavior on a
particular device.

**Watch away from home.** Help readers choose by who can connect and
whether they can forward a port. Keep domain setup and the checks at
home and away together. Link to each proxy from its original heading.

**Set up HTTPS with Traefik.** Give Docker Compose and the host file
their own headings. Show which address to trust for each setup.

**Set up HTTPS with nginx.** Get a certificate before loading the HTTPS
site. Check renewals and a playing stream separately.

**Set up HTTPS with Nginx Proxy Manager.** Show the proxy host and
certificate tabs with the private Docker destination and the public
name. Check the forwarded address before trusting the proxy.

**Sign in with Authelia.** Pair the client settings with the redirect
address. Test group membership and link existing accounts before
allowing new ones. Keep a way back in for the owner.

**Send alerts with ntfy.** Give each topic a reader and a publisher.
Separate personal alerts from shared server alerts and explain what
changing the server removes before anyone saves a new address.

**Send alerts with Discord.** Choose who can read the channel before
creating a webhook. Test personal and shared destinations separately.
Explain how to revoke a leaked address and cancel pending deliveries.

**Set up HDHomeRun.** Follow one channel from the tuner scan to playback
and a test recording. Show how to watch without listings and link to
XMLTV setup for a longer schedule.

**Set up IPTV with M3U and Xtream.** Branch by the details the provider
supplies, then check the lineup and a test recording together. Keep
XMLTV setup in the live TV guide. Show how overlapping recordings use connections.

**Troubleshooting and Reference.** Pair the two lists below
Integrations. Stack troubleshooting first on phones. Start with what a viewer
can check, then the administrator’s part. Put examples beside lookup tables.

**Search.** The search button or slash opens a focused search field.
Offer five common tasks before typing and keep All guides in view.
Announce how many matches are shown. Scroll long results between the
search field and All guides. Enter opens the first suggestion or match.
Offer a shorter search or browsing if nothing matches.
Both dialogs have a visible Close button and return focus on Escape.
