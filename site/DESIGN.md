# Public website design

Use the [product principles](../PRODUCT.md#product-principles) and the section for the page you’re changing.
For the app itself, see the [web client design guide](../DESIGN.md).

## Copy and icons

Lead with the benefit to the reader. Keep the wording concise, natural and specific. Use concrete examples
to explain what makes Bosh different. Avoid marketing clichés, exaggerated claims and unnecessary technical
language. Preserve the first-person voice of the founder’s note.

Use the icon sprite in [Site.astro](src/layouts/Site.astro) on marketing pages. Add a `<symbol>` if the
sprite lacks one. In the guides use Starlight’s `<Icon>`. Follow the [repository rule on emoji](../AGENTS.md#rules-that-are-easy-to-miss).

## Homepage

The [public website homepage](src/pages/index.astro) uses Figtree, green
and dark surfaces, a scroll tour, and a footer dedication.
The hero introduces the library and household profiles. Its primary action
opens the live demo, with the scroll tour as a secondary link. A development
note links to GitHub below both actions. The tour
ends with a link to Features, which links to the checklist at both ends.
All three pages close with a demo invitation and shared footer navigation
above Billy’s dedication. The tour covers
Offline, Live TV, and Devices. On phones, Offline shows a season in
offline Downloads. On wider screens it pairs that view with the laptop’s
Other devices list. The tour’s sticky screenshots start at 900px wide
when the viewport is at least 660px tall.
After the tour, Your library, your rules covers hosting, local accounts,
telemetry, and the open source license in three columns that stack on phones.
Why I’m building Bosh follows with a first-person note about the
household experience. Five design principles follow it. They cover the web
app, family use, compatibility with Jellyfin apps, low resource use, and
thoughtful defaults.
The headings sit beside the text on wide screens and above it on phones.

## Features

The public [Features page](src/pages/features.astro) keeps that palette
and type. Its chapter links sit beside the lede on wide screens and below
it on phones, with a Profiles and age limits link to the household section.
Demo screenshots show the Open Movies collection, a movie queued for an iPad,
the Live TV guide with a recording marked, and Maya’s birthday-based age limit.
The Plex migration section has its own green
band. The homepage's Take the tour stays on the homepage. The header's Features
link opens the full overview.
The Plex migration guide connects three steps horizontally on wide screens
and vertically on phones. It explains that Plex keeps working during the move.

## Feature checklist

The overview links to the [Feature checklist](src/pages/features/checklist.astro).
Its [social preview](public/assets/social-checklist.jpg) and green introduction identify the two statuses.
The road to 1.0 sets out the single-server household goals above the tables
and explains that public releases start at 0.1. On small screens a link skips
straight to the checklist. The filter counts every
status and stays with the index beside the tables, or above them on phones.
All and Implemented group rows by topic. Planned groups the remaining work
under Next, Later, and On the horizon, independently of internal phases.
On phones the sticky menu switches between Topics and Roadmap. Without JavaScript the full list and its
topic links still work.
The [site deployment guide](DEPLOYMENT.md) covers the build, demo routing,
and screenshot refresh.

## Public documentation

The [documentation](../specs/user-documentation.md) shares the website’s
Figtree, ticket logo and green header.
Docs sits between Features and Try Bosh and stays underlined throughout.
Start from the device theme. The moon button switches between warm paper
and the site's dark green without changing the header or the reading position.

**Home.** Put search under Documentation. Give Watching Bosh and Running
Bosh equal width and a short list of task links separated by fine rules.
On phones, align the heading and search to the left and put watching first.
Keep guide titles and order in sync with the sidebar.

**Guide.** Keep the text near 65 characters wide. Show the current guide
underlined in the left navigation and section links on the right. Number
procedures. Caption screenshots with what to look for, especially where
a queued action still needs a step on another device. Below 72 rem
move On this page into a disclosure after the opening sentence. Below 50 rem
replace the guide list with a Guides button opening a scrollable
menu. Keep search and the theme switch beside it on guides.
Install the Bosh web app groups instructions by platform. Keep all four
tabs visible on phones in two rows. Watch offline links to installation
and explains the secure address requirement before the download steps.
Choose media folders uses tabs for Docker and local paths with a Compose example.
Running Bosh starts with Install the Bosh server, Set up your first library
and Move from Plex. Installation uses linked platform headings so people
can bookmark the steps for their server. The first library guide branches
at the same choice as setup. The Plex guide separates preview from import
and explains what Undo restores before someone uses it.

Watching Bosh follows the tasks in order. Find something to watch leads
to search and browsing. Control playback and subtitles covers the player.
Use My List, playlists and collections separates saving a title, playing
in order and browsing shared titles. Watch on a TV gives casting, phone
controls and TV mode separate headings. Watch and record live TV follows
a program from the guide to the finished recording.

Under Running Bosh, Invite someone or add a profile, Choose libraries and
age limits and Choose who can download use the same sample household.
Readers can check what Maya sees and which device she can use in the demo.
Name simulated actions beside their links. The index lists each guide once
and leaves section links on the guide itself.

**Managing your server.** Below the two starting paths, list the server
guides in two columns, reading across each row. Use one column on phones.
Choose media folders shows how to name movies and episodes. Manage libraries
and metadata covers matching titles. Use hardware acceleration starts with
what Bosh detected. Set up HTTPS covers installing Caddy or Tailscale Serve.
Watch away from home covers choosing an access method, setting Bosh’s
address and checking the connection at home and away. Set up single sign-on distinguishes connecting from signing in.
Set up live TV follows a channel from provider to recording. Back up and
restore Bosh and Update Bosh put recovery steps before disruptive changes.

**Troubleshooting and Reference.** Pair the two lists below Managing
your server. Stack troubleshooting first on phones. Fix playback problems,
Find missing or mismatched titles and Fix connection problems start with
what a viewer can check. Check playback details and logs separates player
details from the administrator’s logs. Server configuration, Media formats
and Device compatibility put examples beside lookup tables. Keyboard
shortcuts separates browsing, movies and live TV because the same keys
can do different things.

**Search.** The search button or slash opens a focused search field.
Show suggested tasks before typing, then matching links. Enter takes the
first match. Offer a shorter search or browsing if nothing matches.
Both dialogs have a visible Close button and return focus on Escape.
