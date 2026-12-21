# User documentation

DOC1 defines the [design](../site/DESIGN.md#public-documentation).
DOC2 builds the index, search, web app installation, offline viewing and media folder guides.
DOC3 covers development builds on Docker, Synology and Linux, first setup,
playing a movie and moving from Plex.
DOC4 covers finding and playing titles, lists, casting, remote control,
TV mode, Live TV and recordings. Household guides cover invitations,
profiles, library access, age limits and download permissions.
DOC5 covers media organization, libraries and metadata, hardware acceleration,
HTTPS and remote access, single sign-on, Live TV setup, backups, restoration
and updates.
DOC6 covers troubleshooting playback, missing titles and connections,
reading logs, startup configuration, media formats, device compatibility
and keyboard shortcuts.
DOC7 links Settings to the relevant guides and uses the demo household
for [repeatable screenshots](../site/DEPLOYMENT.md#screenshot-refresh).
The [language requirement](overview.md#general-gen) (GEN-4) and
[user docs policy](practices.md#docs) apply. The sample guide covers
offline playback (PLAY-9). Work is tracked in
[#646](https://github.com/sibartlett/bosh/issues/646).

## Finding a guide

Someone watching should be able to solve a playback problem without knowing
who runs the server. Someone setting up Bosh should be able to reach first
playback without reading the developer docs. Lead with those two paths.
Organize guides under Getting started, Using Bosh, Managing your household,
Managing your server, Troubleshooting and Reference. Link to one canonical
guide from every relevant path. Say when an owner or a permission is needed.

Use Astro Starlight inside the existing static site and deployment. Keep
English Markdown under `site/src/content/docs/docs/`. The first directory
names the collection, the second supplies the public `/docs/` prefix.
Use MDX for components, images under `site/src/assets/docs/` and Starlight's
navigation and search. The header uses the shared site navigation. The guide title places the
description and small-screen section links before the first section.
Keep shared website images under `site/public/assets/` to avoid duplication.

Use stable, lower-case, hyphenated task URLs such as
`/docs/using-bosh/watch-offline/`. Preserve links from the app and bookmarks
when titles or navigation change. Redirect moved pages and preserve linked
section IDs. Keep English URLs when adding languages from 1.0. Give each
translation its own locale prefix and label English fallbacks.

Index published guide titles, headings and content in Pagefind for the
selected language. Exclude navigation, marketing pages, demo data and drafts.
A result opens the matching guide or section. Browsing must still work if
search fails or JavaScript is unavailable.

## Writing and checking

Start with the outcome. Use the labels people see, state prerequisites,
give the steps and show how to tell they worked. Include recovery for likely
failures. Keep procedures in the guides. Use sample accounts and media in
pictures, provide useful alt text and identify simulated demo actions.

Give every documentation batch a separate editorial review before merging.
Read each affected guide from start to finish as someone using Bosh for
the first time. Check that readers know where to start, which steps apply
to them, what to expect and where to go next. Follow links between guides
to catch missing context and abrupt transitions. Rewrite awkward or
formulaic phrasing, cut repetition, and explain unfamiliar terms where
readers need them. Check tone and terminology against neighboring guides
and labels in Bosh. Reread the revised guides in full and summarize the
findings and fixes in the pull request.

Before 0.1, identify development builds and verify which packages people can
obtain. At release, document the current public version. Keep unreleased
instructions out of published guides and search. Check the affected guides
in each behavior change and publish them with the corresponding release.

Follow each procedure from its stated starting point on the named build and
device. Record the result and any untested platforms in the pull request.
Check links, anchors, images, navigation and the sitemap in the built site.
Test a known query, no results and a failed index load. Check keyboard use,
focus return, both themes, a 390 px phone and wide screens. Verify the demo
and existing site routes still work.
