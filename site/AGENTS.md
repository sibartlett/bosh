# Public website and guides

Follow the [repository instructions](../AGENTS.md), then read the [copy and icon rules](DESIGN.md#copy-and-icons),
the [rules for every page](DESIGN.md#every-page) and the section for your page in the [website design guide](DESIGN.md).
[Deployment](DEPLOYMENT.md) covers local builds, checking guides and refreshing images.

- **Marketing pages** live in [src/pages](src/pages/). The shared [layout](src/layouts/Site.astro)
  holds the icon sprite. [SiteNav.astro](src/components/SiteNav.astro) supplies the navigation.
  Update [the checklist data](src/data/feature-checklist.ts) when a feature's status or published priority
  changes. Keep it in line with the build notes in the [specs](../PLAN.md#specs).
- **Guides** live in [src/content/docs/docs](src/content/docs/docs/). Start with the
  [documentation spec](../specs/user-documentation.md). The description becomes the opening sentence.
  Use MDX for Starlight components and put guide images in [src/assets/docs](src/assets/docs/).
  Register new sidebar groups in [astro.config.mjs](astro.config.mjs).
- **Preserve links from Bosh.** Check [the Settings links](../web/src/settings/guides.json) and search the client
  for the old URL and section IDs before moving a guide. Redirect moved pages and keep linked anchors.
  Check search against a production build.
- **Verify the instructions** from the reader's starting point. Follow the
  [editorial review and testing steps](../specs/user-documentation.md#writing-and-checking) and record
  the results in the pull request. Guide illustrations can use the sample household. For approval of
  a site layout or a new page, take [screenshots](../AGENTS.md#screenshots) of the built site.
