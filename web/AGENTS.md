# Web client

Follow the [repository instructions](../AGENTS.md). For local setup and what the server serves, see the
[client README](README.md).

- **Find the screen.** Start with the route in [App.tsx](src/App.tsx), its section in the
  [web spec](../specs/web.md) and the matching [mockup](../mockups/web/). Check the
  [design principles](../DESIGN.md#principles) and [component conventions](../DESIGN.md#components).
- **Reuse controls.** Check [the shared exports](src/ui/index.ts) first. Use `Field` for a labeled control,
  `BareRadio` for a radio that goes off while it saves,
  `Dialog` for a modal, `DialogFoot` for its buttons and `useBackOut` for unsaved changes. Posters and shelves live in
  [browse.tsx](src/browse.tsx), grids in [PosterGrid.tsx](src/PosterGrid.tsx).
  [styles.css](src/styles.css) maps the [tokens](src/tokens.css) to Tailwind.
- **Don't rely on stylesheet order.** A page's styles load when it's first opened, before or after another page's.
  A rule that changes one from another file needs to be more specific than it: name that file's class too
  (`.poster-grid.bs-tab`, not `.bs-tab`).
- **Keep words translatable.** Put copy in the relevant [English catalog](src/locales/en/). Use
  [format.ts](src/format.ts) for numbers, dates and media details. Check [which words load at startup](src/locales/en/index.ts)
  before adding a key to a page that loads later. See [i18n.ts](src/i18n.ts) and
  [the catalog tests](src/i18n.test.tsx).
- **Use the typed client** in [api.ts](src/api.ts). [queries.ts](src/queries.ts) sets freshness and
  [shell/events.tsx](src/shell/events.tsx) refreshes changed data. If an API response changes, follow the
  [generation steps](../docs/code-map.md#changing-an-api-response) and check the demo's matching response.
- **Test the interaction** beside the component. For dialogs and menus, check initial focus, Back or Escape
  and where focus returns. Exercise keyboard and remote navigation as well as touch. See
  [focus and keyboard](../DESIGN.md#focus-and-keyboard) and the [controller tests](src/shell/gamepad.test.tsx).
  Keep the mockup in sync and follow the [screenshot procedure](../AGENTS.md#screenshots).
