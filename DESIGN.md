# Bosh's web client: design

Start with the [product principles](PRODUCT.md#product-principles) and the [client principles](#principles).
For the screen you’re changing, read the relevant sections below alongside the [mockup](#web-client-mockup).
The [web spec](specs/web.md) describes behavior and tracks what’s built.

| Working on | Read |
|---|---|
| Shared styles and branding | [Tokens](#tokens), [themes](#themes), [type and spacing](#type-and-spacing), [icons and the brand](#icons-and-the-brand) |
| Navigation and responsive layout | [Shell](#the-shell), [breakpoints](#breakpoints), [focus and keyboard](#focus-and-keyboard), [motion](#motion) |
| Controls and forms | [Components](#components), [buttons](#buttons), [menus and dialogs](#menus-and-dialogs), [fields and errors](#form-fields-and-errors), [folder picker](#folder-picker) |
| Feedback and recovery | [Patterns](#patterns), [empty and offline states](#empty-loading-error-and-offline), [confirmation](#confirming-before-what-cant-be-undone), [saving](#saving-in-a-dialog), [live regions](#notices-and-live-regions) |
| Browsing and title pages | [Posters](#poster), [shelves and grids](#shelf-and-grid), [hero and banner](#hero-and-banner), [title logos](#title-logos), [below the hero](#below-the-hero), [people](#person-page), [episodes](#a-shows-seasons-and-episodes), [choosing a match](#the-candidate-list) |
| Lists and discovery | [Collections and playlists](#collections-and-playlists), [box sets](#box-sets), [requests](#requests) |
| Watching | [Player layout](#the-player), [controls](#the-players-controls), [queue](#the-queue), [downloads](#downloads), [Live TV](#live-tv) |
| Accounts and access | [Account list](#the-account-list), [email](#account-email), [limits](#the-limits-editor), [limited profiles](#what-a-limited-profile-sees), [apps and devices](#apps-and-devices), [links and codes shown once](#shown-once) |
| Sign-in | [Quick Connect](#quick-connect), [single sign-on](#single-sign-on), [signing in safely](#signing-in-safely), [one-time codes](#a-one-time-code-field), [device approval](#approving-another-device) |
| Preferences and messages | [Appearance](#appearance), [languages](#languages), [library language and country](#a-librarys-language-and-country), [notifications](#notifications), [mail server](#settings--connections--mail-server) |
| Server administration | [Activity](#activity), [background work](#background-work), [moving in](#moving-in), [Live TV settings](#settings--live-tv), [logs](#settings--logs), [restoring](#restoring), [Needs attention](#needs-attention) |
| Network and remote access | [Network](#the-network), [places](#places-for-addresses), [reverse proxies](#reverse-proxies), [Bosh’s address](#boshs-address) |
| Implementation and decisions | [Mapping to the stack](#mapping-to-the-stack), [settled with the owner](#settled-with-the-owner), [open questions](#open-questions) |
| Public website | [Homepage](site/DESIGN.md#homepage), [features](site/DESIGN.md#features), [checklist](site/DESIGN.md#feature-checklist), [guides](site/DESIGN.md#public-documentation) |

## Web client mockup

Serve the [mockup](mockups/web/) (`python3 -m http.server 8765` in
`mockups/web`) and open `index.html` or `signin.html`. Artwork isn't in git;
without it, posters and stills show their placeholders. Every state below
is linked from the **Mockup states** button at the bottom right. Routes are
given as `index.html#route`, and sample states as `?state=…`.

## Principles

PRODUCT.md's [product principles](PRODUCT.md#product-principles) hold. In
the design they come out as:

- **Watching first.** The shell, Home, the libraries, a work's page and the
  player get the room and the art; setup and Settings are plain and quiet,
  on the same tokens.
- **The same shell everywhere.** The sidebar, top bar and bottom bar don't
  change between pages; setup keeps the sidebar's shape with the logo in
  it, and sign-in keeps the logo in its corner.
- **Draw what the server sends.** Labels, reasons, errors and the quality
  menu are the server's words. The client adds no wording of its own to a
  server decision.
- **Two kinds of surface.** Paper surfaces (everything outside art) follow
  the theme. Night surfaces (the hero, banners, the player, anything over
  a picture) stay dark in both themes.
- **Say what happened and what to do.** Every empty, waiting or failed
  state names the cause in a sentence and offers the one useful action.
- **Web client copy.** Give a page one short opening sentence or none. Avoid listing the fields below it.
  Leave out hints and notices that repeat what the interface already shows. Explain the decision the person
  makes. Leave implementation details out.
- **Other apps by name only when it's needed.** Interface text and
  messages name no particular tool or app when a general word will do:
  they say "a tool", "a Jellyfin app", "your identity provider", or use
  the name the person gave it (a tool token's name, "Library sync"). A
  product is named when the person needs its name to act, such as: Plex,
  to move in from; Jellyfin apps, the kind that works with Bosh; Radarr,
  Sonarr or Tailscale, to connect; what Bosh runs on or with (Docker,
  FFmpeg, Intel Quick Sync, NVIDIA); casting (AirPlay, Google Cast); and
  where metadata and ids come from (TMDB, IMDb, TVDB). Names an app or
  device gives itself ("Swiftfin · iPad") are shown as they are. A tool
  that signs in with a tool token is always "a tool" or its token's
  name. No examples ("like Infuse") and no products as placeholders. The
  specs may name them; they aren't interface text.

## Tokens

All in [`mockups/web/tokens.css`](mockups/web/tokens.css), named after
Tailwind 4's theme namespaces. Every value in the mockup comes from it; a
new value is a new token, not a one-off.

### Theme

Three choices shape how Bosh looks, kept in two places:

| Choice | Values | Kept | Why there |
|---|---|---|---|
| Light or dark | System, Light, Dark | This browser (`bosh-theme` in local storage) | It depends on the screen and the room, not the person |
| Theme | Bosh, Tide, Plum, Cocoa, Slate | The profile, on the server | It's the person's: it follows them to every browser, phone and TV, and differs between family members |
| Font set | Bosh, Plain, Clear, Marquee | The profile, on the server | The same |
| Text size | Standard, Larger | The profile, on the server | The same; it goes with any font set |

- Each paper color is `light-dark(light, dark)`, with `color-scheme: light
  dark` on the root, so the page follows the system. Every theme has both.
- Light or dark is pinned under **Light or dark** (System, Light, Dark): in
  Account → Appearance and at the foot of the setup pages; sign-in shows none and follows the system, or what was
  pinned before. `theme.js` runs first in `<head>`, reads `bosh-theme` and
  sets `data-theme` on the root, which pins `color-scheme`; nothing flashes.
- The demo runs `theme.js` too, from its own folder (`/demo/`), after a script that starts it dark once per browser; then what's chosen holds, System included ([demo/README.md](demo/README.md#media-and-live-tv)).
- The profile's theme, font set and text size are `data-palette`,
  `data-fonts` and `data-size` on the root (absent for Bosh's own and
  Standard). `theme.js` sets them too, before the
  page draws, from the last profile's choice that the client keeps in
  local storage; when `/api/v1/me` answers with something else (changed
  on another device), it sets that. Pages before a profile is chosen
  (sign-in, "Who's watching?", setup) carry `data-before-profile` and stay
  Bosh's.
- Night colors are plain values, the same in both modes; a theme only
  tints them (see [Themes](#themes)).

### Colors

| Group | Tokens | For |
|---|---|---|
| Surfaces, lowest to highest | `paper`, `sunken`, `well`, `raised`, `tint-soft`, `tint` | The page; the sidebar, panels and empty states; segmented tracks and chosen rows; menus, fields and the chosen segment; icon chips and avatars; where you are (the current destination, a selection) |
| Lines | `line`, `line-strong`, `line-control` | Dividers that only group; stronger dividers; the edges of fields and controls (3:1 or more) |
| Scrollbars | `scrollbar`, `scrollbar-on-night` | The bar of everything that scrolls, set once on the root, over a clear track; the player's panels. As quiet as 3:1 on every surface allows, chosen rows included, since some browsers float the bar over them |
| Text | `ink`, `ink-soft`, `muted`, `media-meta`, `faint` | Body; labels and inactive controls; secondary text; years, runtimes and credits; separators only, never text people read |
| Greens | `primary`, `primary-hover`, `primary-strong`, `primary-soft`, `accent`, `brand` | The main action's fill; its hover; text on tints; icons in chips; link hover and what's coming; the logo's ticket |
| Profiles | `profile-sky`, `profile-sand`, `profile-heather` | Avatars without a picture, with `tint` |
| Focus | `focus` | The same focus ring on every surface, burnt orange in light mode and coral in dark mode |
| Problems | `danger`, `danger-soft` | Errors as text and a field's edge; the fill behind an error notice |
| Needs a look | `caution`, `caution-soft` | Amber, for what waits on an administrator but isn't broken: copies needing a match, files with problems, the filled notifications bell, the Not matched badge. Never green, so it can't read as where you are or what's chosen |
| Recording | `record`, `record-on-night` | A crimson, apart from `danger`'s rust. Live TV's recording mark only: a red 8px dot beside a program or channel that records (filled while it records, a ring when it's to come), as on every remote's red button. Never a fill, a problem or a button; the word beside it says what the dot means ([Live TV](#live-tv)) |
| Charts | `chart-1`, `chart-2`, `chart-3`, `chart-grid` | Activity's sparklines, meters and charts: one hue in three steps, from the theme's `accent` mixed into the page, `accent` (in dark a little of the page in it) and `primary-strong`; gridlines (`line`). Never text ([Charts](#sparklines-and-charts)) |
| Night (dark in both modes; a theme tints them) | `forest`, `night`, `night-raised`, `on-night`, `on-night-soft`, `spring`, `spring-soft`, `on-spring`, `danger-on-night`, `sub-yellow`, `plate-light` | Behind art while it loads; overlays and shadows; the player's menus (and a white channel logo's plate); text on night; secondary text on night; progress on night; the light button on art and count badges; text on spring; problems in the player; the yellow subtitle choice; the light plate under a dark channel logo (the theme's lightest surface, light in both modes) |

Rules:

- Text meets 4.5:1 and controls 3:1 against what they sit on, in both
  modes and every theme. Every pair in the mockup was measured; measure a
  new one. Every text token is measured on every surface it can meet,
  not only where the mockup draws them together. The closest on `tint`
  in Bosh's palette: `muted` 4.52:1 in light and 4.54:1 in dark (#9bac9f),
  `media-meta` 4.54:1 in light (#5c615c), `accent` 4.56:1 in light, and
  4.55:1 or more there in the other themes (`tokens.test.ts` holds it).
- A scrollbar keeps the browser's own width, or `thin`, and looks as the
  browser makes it under the pointer. Shelves, season tabs and a closed
  sidebar hide theirs.
- `faint` is never text. `muted` is the faintest text.
- `record` is a mark, never text alone and never a problem: a red dot
  always has words beside it ("Recording", "Records tonight at 9:00 PM").
- A problem is `danger` text on `danger-soft`, or `danger-on-night` on
  night. Trouble that isn't the person's (busy, offline, retrying) uses
  `well`, not danger. Something waiting for an administrator's look is
  `caution` on `caution-soft`, and so is a warning to stop and check
  before signing something in (Quick Connect's), drawn with a shield.

### Themes

A profile picks one of five themes in Account → Profile → Appearance.
Bosh's greens are the default and the theme of every page before a profile
is chosen. A small, curated set rather than a color picker: each one was
built and measured, and a picker can't promise contrast, or that a theme
still reads as Bosh.

| Theme | Character | Primary, light / dark | Paper, light / dark |
|---|---|---|---|
| **Bosh** | Bosh's greens | `#294936` / `#3c7a57` | `#f5f5ed` / `#0f1a16` |
| **Tide** | Sea blues, cool and calm | `#23455b` / `#2e729c` | `#eff6f7` / `#12181d` |
| **Plum** | Dusky purples, for evenings | `#4d3851` / `#845b8b` | `#f4f3fb` / `#1c151b` |
| **Cocoa** | Warm browns on cream | `#513c24` / `#896333` | `#f9f3ef` / `#1b1610` |
| **Slate** | Quiet grays, a breath of blue in the buttons: the art brings the color | `#38424d` / `#5b6d81` | `#f3f5f5` / `#161719` |

- A theme redefines the paper surfaces (`paper` to `tint`), the lines,
  `scrollbar`, the text (`ink` to `faint`), `primary` and its family, and
  `accent`, in light and dark: `[data-palette="…"]` in `tokens.css`.
  Bosh's own are `:root` and `[data-palette="bosh"]`.
- The night surfaces stay night: `night`, `night-raised`, `on-night-soft`
  and `forest` are only tinted toward the theme's hue, so the hero, the
  player and anything over a picture stay dark in both modes. Progress and
  the light button on art (`spring`, `spring-soft`, `on-spring`) take the
  theme's own pale color: sky in Tide, lilac in Plum, cream-peach in
  Cocoa, a cool gray in Slate. Without that, a brown or purple app kept a
  green core and read as half applied.
- **The logo follows the theme.** In the app (the sidebar, the TV's icon,
  the phone's Home link) the ticket takes the theme's `brand`, its
  `primary` in light and `primary-soft` in dark. The icon's tile is
  `primary` with a `spring-soft` ticket in light; in dark it's `tint` with
  a `brand` ticket (about 5.9:1), so it's no brighter than the bar's
  `ink` text beside it, in every theme; the wordmark's letters stay `ink`, as they are in Bosh's own
  logo, so the logo keeps its shape of one colored mark and dark letters.
  Measured, the ticket is 8.5:1 or more on the sidebar's `sunken` and the
  page in every theme, light and dark. Bosh's green stays where no profile
  is chosen yet: sign-in, setup and Who's watching?.
- Nothing else changes. `focus` (burnt orange, coral in dark), `danger`,
  `danger-on-night`, `caution`, `on-night` and the profile tones stay
  Bosh's, so a problem and the focus ring read the same everywhere,
  and none of the five is orange, red or amber, so none can be mistaken
  for them.
- Each theme was derived from Bosh's palette in OKLCH: the same lightness
  for every token, the theme's hue, its own chroma (Slate's almost none),
  then each foreground nudged until every pair passed. Every text color
  (`ink`, `ink-soft`, `muted`, `media-meta`, `primary-strong`, `accent`,
  `danger`, `caution`, white on `primary` and `primary-hover`) was measured
  against every surface it can sit on, and every control color
  (`line-control`, `scrollbar`, `primary`, `primary-soft`, `focus`) at
  3:1, light and dark. The closest: text `muted` or `media-meta` on
  `tint`, 4.52 to 4.54; controls `scrollbar` on `tint`, 3.01 to 3.03, and
  `primary` on `sunken`, 3.04 (Plum) to 3.14 (Tide). On night,
  `on-spring` on `spring` is 8.8 or more, `on-night-soft` on
  `night-raised` 8.6 or more, `spring` on `night` 11.5 or more. Measured
  in the browser too, every text element of Appearance and the sidebar in
  each theme and mode: 5.1:1 at the least.
- Any element can carry `data-palette`: the swatch cards draw each theme
  in itself. Because tokens are `light-dark()` resolved where they're
  used, a swatch shows light and dark side by side by setting
  `color-scheme` on each half.
- Kids profiles get the same five, with the same names: plain nouns a
  child can say, and the same words when a parent helps.

### Corners and depth

- `radius-xs` (4) rating badges; `sm` (9) posters, stills and rows; `md`
  (12) segmented tracks and secondary buttons; `lg` (16) the hero, banners,
  panels and dialogs; `full` pills and circles.
- Shadows are all `night` at growing strengths: `xs` a chosen segment, `sm`
  a raised chip, `md` menus' triggers and the small player, `lg` menus and
  dialogs, `on-art` text and icons over pictures.

## Type and spacing

### Faces

- `font-display` (Newsreader, a warm old-style serif with optical sizes,
  so titles draw finer than text) for titles and headings; `font-sans`
  (Figtree, round and friendly) for everything else; `font-mono` for
  commands, paths and codes; `font-brand` (Georgia) for profile initials.
  Letters there are italic, and a flag or an emoji is drawn upright.
- Both are open (SIL OFL 1.1) and served by Bosh itself, so every device
  sees the same faces: variable, one file per subset, Latin first. Latin
  costs about 150 KB (Newsreader's optical sizes are 130 of it), loaded
  with `font-display: swap`, outside the JavaScript budget.
- Until they arrive, Georgia and Arial stand in, sized to match
  (`size-adjust` and the ascent and descent overrides), so text barely
  moves when they do.

### Font sets

A profile picks one of four in Account → Profile → Appearance, each shown
as a sample line in its own faces:

| Set | Titles | Text | For |
|---|---|---|---|
| **Bosh** | Newsreader, 400 | Figtree | The default: bookish titles, round text |
| **Plain** | Figtree, 600 | Figtree | All sans; nothing more to fetch |
| **Clear** | Atkinson Hyperlegible Next, 650 | Atkinson Hyperlegible Next | Low vision, early readers, a TV across the room: made by the Braille Institute so letters that look alike (I l 1, O 0, b d p q) can't be mistaken |
| **Marquee** | Big Shoulders, 700 | Figtree | Character: tall and narrow like a cinema's sign, so long titles take fewer lines |

- All open (SIL OFL 1.1; `fonts/OFL-*.txt`), variable, self-hosted and
  split by subset like the others. Atkinson Hyperlegible Next has Latin
  and Latin Extended (53 KB); Big Shoulders those and Vietnamese (76 KB).
  A browser fetches them only when the set is in use.
- Stand-ins while they load: Arial sized to Atkinson (98.9%), Arial
  Narrow sized to Big Shoulders (100.6%), measured in Chrome.
- A set changes four tokens and nothing else: `--face-display` and
  `--face-sans` (the faces), `--font-display-weight` (titles' weight,
  as every heading's `font` names it) and `--font-display-tracking` (how
  much of each heading's tight letter-spacing it keeps: 1 for Newsreader,
  .6 Figtree, .3 Atkinson, 0 for Big Shoulders, which is already narrow).
  Line heights and sizes stay the same in every set: the size is its own
  choice ([Text size](#text-size)), so Clear's face can be had at the
  standard sizes and any set can be had larger.
- `data-fonts` works on any element, as `data-palette` does; the sample
  lines use it.

### Text size

Standard or Larger, the profile's, beside the font set and kept with it.

- **Larger** multiplies every interface size, `text-2xs` to `text-lg`, by
  1.15 (`--size-scale` in `tokens.css`, set by `[data-size="larger"]`):
  14px text becomes 16.1px, a 17px row 19.6px, the reading text (16px)
  18.4px. Enough for low vision to feel, while pages keep their shape:
  rows, cards and the sidebar keep their widths and text wraps within
  them. Where a row has no room, it gives way rather than clipping: on
  phones, Settings → Libraries' tabs take two lines each where they need
  them. The display sizes (titles, headings) are large enough already
  and stay.
- **It multiplies, so it composes.** A TV's own step up (`2xs` 13px to `lg`
  20px, `tv.css`) is times the same scale, so Larger on a TV is a step
  above the TV's: 17px becomes 19.6px, 20px 23px. Arabic's and Hebrew's
  scale (1.18, 1.10) is times it too: 14px Arabic in Larger is 14 × 1.18 ×
  1.15, about 19px. Never added, so no combination jumps.
- Any element can carry `data-size`, as it can `data-palette` and
  `data-fonts`.

### Other writing systems

The faces cover Latin, Latin Extended and (Newsreader) Vietnamese. Text in
another language carries `lang`: the page's own, or a title or summary in
the server's language (`index.html?details=ja`, or Server language in the
mockup's panel). `tokens.css` then picks faces that have its letters,
listing Apple's, then Windows', then Noto (Android, TVs):

| Writing system | Titles | Text |
|---|---|---|
| Japanese, Chinese (simplified, traditional), Korean | Newsreader for Latin letters and digits, then each language's serif (Mincho, Song, Myeongjo) | Figtree, then each language's sans; Korean breaks between words |
| Cyrillic, Greek | Georgia, then Noto Serif | Helvetica Neue, Arial, Noto Sans |
| Vietnamese | Newsreader, with a little more line height | Helvetica Neue, Arial, Noto Sans |
| Arabic, Hebrew, Thai, Devanagari and other Indic scripts | The sans, as serifs for them are rare | Figtree for Latin, then the script's system sans; taller lines |

- Where neither face has a script's letters, the whole text moves to a
  system face, rather than mixing faces inside a word.
- **With a font set**, every list above starts with the set's faces
  (`var(--face-display)`, `var(--face-sans)`) instead of Newsreader and
  Figtree, and goes on to the same system faces. In a set whose titles
  are sans (Plain, Clear, Marquee), titles follow the language's sans list
  rather than its serif one: Chinese, Japanese and Korean keep the set's
  face for Latin letters and digits, then the language's sans; Cyrillic and
  Greek, which none of the faces have, move whole to the system sans;
  Vietnamese too, except in Marquee, whose Big Shoulders has it. Clear's
  text falls back for Vietnamese as Figtree's does. The sizes for Arabic
  and Hebrew, the taller lines, and dropping the tight tracking apply in
  every set.
- Arabic is set 18% larger and Hebrew 10%, as their letters draw small
  beside Latin at the same size. Other scripts drop the headings' tight
  tracking. Japanese and Chinese titles break between phrases and balance
  their lines.
- A summary sets its own direction (`dir="auto"`), so Arabic and Hebrew
  read right to left. A title keeps the page's side and isolates its text
  (`<bdi>`), as does a title inside a sentence ("Starting تينيت", "Back
  to …"), so the words around it keep their order. Where it's cut, see
  [Long names](#long-names).

### Sizes

The interface sizes are fixed: `2xs` 11 (rating marks, counts), `xs` 12
(meta under posters, badges, and group labels, muted and in sentence case:
no uppercase labels anywhere), `sm` 13 (controls,
captions), `base` 14 (interface body), `md` 15, `lg` 16 (reading text).

Four display sizes, each growing with the window from phone to desktop,
in the display face:

| Token | Size | Used for |
|---|---|---|
| `display` | 56 → 96 | The Home hero's title only |
| `title` | 36 → 64 | Every page's title: a library, a work, My List |
| `heading` | 26 → 40 | A work's title on phones; titles before signing in and in setup; Settings' areas, which are tools, not places to arrive |
| `subheading` | 22 → 23 | Shelf titles on Home, a library and search, and every row below a work's hero (Episodes, Cast & crew, Extras), so the posters lead; a work's tagline; menu headings, collection labels, serif body text |

Rules: one `title` per page; headings tighten (`letter-spacing: -.035em`)
and balance; numbers that change in place (times, counts) are tabular.

### Space

- Fixed spacing comes from one scale: 2, 4, 6, 8, 10, 12, 16, 20, 24, 32,
  40, 48, 64 (Tailwind's 4px steps, with 2px steps below 12). 1px is for
  borders and outlines only.
- The page's rhythm is four named distances, each growing from phone to
  desktop: `space-gutter` 16 → 40 (page edges), `space-section` 32 → 48
  (between sections), `space-stack` 12 → 16 (a heading to its content),
  `space-grid` 12 → 24 (gaps between posters and cards).

## Layout

### The shell

- **Sidebar** (`.rail`), from 681px: `clamp(170px, 17vw, 245px)` wide,
  sticky, `sunken`. The logo; Home; My List; Downloads and Live TV where
  the profile has them ([Downloads](#downloads)); Requests where it
  shows ([Requests](#requests));
  Libraries, listing the profile's libraries and Playlists; at the foot
  Activity, for
  administrators, then Settings, each marked like the rest when current
  (`tint`), and under them the control that collapses the sidebar.
  Activity says what's playing while something is ("2 playing", `xs`,
  `muted`, at the row's end) and carries a 7px `primary-strong` dot on
  its icon, which is what shows when the sidebar is closed to its icons.
- **Collapsing the sidebar** (desk widths only, from 681px): the sidebar
  folds to its icons, 72px wide, and the page takes the room (Live TV's
  guide shows more of the evening; Settings keeps its own side list,
  which is part of the page).
  - *Collapsed*: the app icon (34px) in place of the logo, still Home;
    each destination a 44px square with its 20px icon, current ones
    `tint` as before; "Libraries" becomes a hairline (`line`); a library
    whose icon another shares adds its initial (a 15px `primary` badge
    at its corner; on the TV, 20px), and where they start alike, the letters
    where their names part: "M" and "M4" for Movies and Movies 4K, "Mo" and
    "Mu" for Movies and Musicals, "M" and "M2" for two called Movies;
    Settings at the foot.
  - *A short window*: the destinations scroll between the logo and the
    foot, which stay in sight, whether it's open or collapsed. A 10px shade
    at the list's edge says there's more past it. The arrow keys go through
    the whole list, then the foot.
  - *The control*: a 36px icon button beside the logo in the open sidebar
    and a 44px button below the app icon in the collapsed rail. The icon
    is a panel with a chevron
    pointing the way it will go; `well` on hover. Its name says what it
    does ("Collapse sidebar", "Expand sidebar"), with `aria-expanded` and
    `aria-controls` on the sidebar (an `aside` named "Sidebar"). **`[`**
    does the same from anywhere but a field, an open menu or dialog, or a
    player, with AltGr (or Option on a Mac) where the layout needs it, never
    with Cmd, Ctrl or (off a Mac) Alt alone; held down, it
    doesn't repeat.
  - *Labels*: the control in both states and each collapsed destination
    show their names on hover
    (after 350 ms, then at once moving down the list) and on keyboard
    focus (at once): a `raised` label with a `line` border and
    `shadow-md`, `sm` text, 8px from the sidebar's edge; the control's
    adds its key (`[`). The names stay
    in the links for screen readers; the label is drawn only
    (`aria-hidden`). Escape hides it until the pointer leaves that icon.
    Open, long names wrap as they always have; they're only kept to one
    line while the sidebar moves.
  - *Kept*: in this browser (`bosh-sidebar` in local storage), like Light
    or dark: it depends on the window, not the person. Until someone
    chooses, it follows the window: collapsed below 1024px where the
    pointer hovers (so the names can show), expanded from there and on
    touch screens, which have no hover to show them. A choice holds at
    every width.
  - *Moving*: the column eases between widths in 200 ms
    (`cubic-bezier(.16, 1, .3, 1)`); the names go at once when it closes
    and the widening sidebar uncovers them when it opens. Under reduced
    motion it changes at once. The first draw never moves.
  - Not on phones (the bottom bar) or TV browsers, which keep their own
    icon sidebar that opens when focus reaches it, and have no control.
- **Top bar** (`.toolbar`): 60px (52 on phones), sticky, `paper`. Search
  on the left; on the right the notifications bell, casting and
  remote control, then the user menu, always last.
- **Search** (`index.html#search`): with nothing typed (or the field
  cleared), the page is **Search**: Recent searches, newest first, each a
  48px row (a clock, the words, × to remove it) with Clear all and Undo, and
  Browse, the profile's libraries as `well` pills with their icons.
  On TV, focus starts on the first recent search when there is one.
  A library opens on its selected section tab.
  Results lead with the posters: the query is one compact line ("Results
  for “the”" in `lg` sans, the count beside it in `muted`, "12 of 16
  matches" while a kind is chosen), the kinds
  found as a segmented choice with their counts (All 13, Movies 12,
  Collections 1; kept in the address, `#search/the/movies`), then each
  kind under a `subheading`. People come after shows: a round 96px
  photo, the name, and what they're known for with their number of
  titles ("Directing · 2 titles"); a name matches from the start of any of
  its words, so "rob" finds Robert, not Robinson. Under People, the best
  match's work in the libraries, as posters with their part ("With
  Christopher Nolan"), leaving out titles already found by name. A search is kept among
  the recent ones when it's sent or one of its results is opened. Search
  everywhere follows the results ([Requests](#requests)).
- **Bottom bar**, to 680px: the sidebar becomes a fixed bar at the foot
  above the safe area. Home, Libraries, My List, Downloads and Live TV have
  equally spaced icons and labels. Libraries opens a sheet with the
  profile's libraries and Playlists (Requests at its head, above a
  hairline, where it shows), and stays highlighted within those
  pages. Live TV appears when the profile has a lineup it can watch, and
  Downloads by the same kind of rule: when this device can keep downloads
  ([Downloads](#downloads)). With all five on a phone narrower than 375px,
  the labels go a step smaller (11px) and the items edge to edge, so
  "Downloads" keeps a gap from its neighbors at 320px. Settings moves into
  the user menu.
- **Content** (`main`): browsing uses the full workspace with `space-gutter`
  padding. Poster grids add columns as room permits. Settings, Account and
  editors cap their workspace at 1480px.
- **Settings**: a side list of its areas beside the area, in four groups
  named in small muted sentence case (no uppercase): Media (Libraries,
  Moving in, Playback, Live TV), People (Users), This server (Server,
  Network, Connections, Other apps), Upkeep (Backups, Logs, and Notifications during or after setup). An
  area joins the list when it's built, not before: Sharing (People),
  Servers (This server), and Automation (Media, after Live TV) come with their phases. People holds Users alone until Sharing joins it; a group
  of one still reads as a heading over its area, and keeps Users where
  it will stay. Account's side list is the same: Notifications sits under You. Your
  data joins it when built. An area's title is `heading` size. A quiet
  **Guide** link with an external-link icon follows the title and wraps
  below it if needed. Keep the primary action separate. A
  count is shown once: Libraries' tabs carry the match and problem counts,
  and Needs attention lists them; the page doesn't repeat them as rows.
- **Settings → Libraries** gives the library name and folder count their
  own row above the actions on phones. In setup and Settings, Add a library
  offers the kinds the server scans. Existing libraries stay editable.
- **Activity** leads with its tabs and live status. Keep the selected
  tab in view when the strip scrolls or the window changes width.
- **Who's watching?** is the warmest screen: the title at `title` size,
  the server's name beneath, the faces (112px) centered under a soft
  `profile-sand` light, rising in one after another (none with reduced
  motion) and lifting under the pointer or focus.
- **The end of setup** (`signin.html#ready`): centered under a `tint`
  light, the app icon stamped in, "Living room server is ready" at `title`
  size, the library name above a live count ("60 of 240 files ready")
  with time left once known, and Go to Home; Home doesn't
  open by itself. With no library yet, Add a library leads and Go to Home
  follows. After bringing a Plex server over, **Choose what comes over** leads
  ([Moving in](#moving-in)).
- **Sign-in** (`signin.html#signin`): the form on a `paper` card, centered
  on the whole window, over one of the server's backdrops run full-bleed
  behind the logo. The backdrop is blurred heavily (36px) so it reads as
  color and light, not as a face or a scene, under a light `night` tint
  that deepens toward the edges; the logo turns white over it. Without a
  backdrop, or with **Show artwork behind sign-in** off (the default), plain `night`. No Light or
  dark here: the page follows the system.
- **Sign-in and setup** (`signin.html`): the same sidebar's place holds the
  logo (and setup's steps); the panel sits in the rest, 28rem, or 34rem
  for wide forms; Light or dark at the sidebar's foot on setup. Sign-in's
  panels are centered; setup's start level with the sidebar's step list, and
  restoring's at first start at the same height, so the title stays put
  from step to step. On phones the sidebar becomes a band at the
  top. Both setup paths have six steps. The code field and Continue
  precede **Where to find the code**, which opens after a wrong code.
  **Playback limits** summarizes the detected limits and opens to show
  the hardware and steppers. Software-only conversion starts expanded.
  A failed check always shows its warning and retry action. **Look for TVs
  and speakers** stays outside the limits, above Finish setup, with
  Settings → Network's notices under it when devices can't reach Bosh
  (`#setup/playback/local`, `#setup/playback/docker`). An invitation
  from another version uses the expired invitation layout with its own
  heading and a request for a replacement.
- **Fields side by side** share their rows, so the controls line up
  however their labels wrap; they stack on phones.
- **The window's title** is the page's heading, then Bosh: "Zoolander ·
  Bosh"; an area inside Settings, Account, Activity or Live TV puts it
  first ("Users · Settings · Bosh"). In the installed app it's the title
  bar, so it follows every page ([web.md](specs/web.md#shape)).

### Breakpoints

| Width | What changes |
|---|---|
| to 680px | Bottom bar; one column for pages; a work's picture above its title, which sits on a night band, and its actions and story on the page below; full-width buttons in sign-in and setup; the player full screen; menus become sheets from the bottom; Settings lists its areas as a page of its own, in the same groups as its side list |
| 681px and up | Sidebar, which collapses to its icons (72px) by its control or `[`; grids fill the width (`minmax(165px, 1fr)`) |
| 681 to 1023px | With a mouse or trackpad, the sidebar starts collapsed until someone chooses ([Collapsing the sidebar](#the-shell)) |
| to 900px | A work's credits drop to one column |
| 1310px and up | Library grids hold six posters |
| TV browsers | Samsung's and LG's (by their browser's name, or the mockup's switch), and browsers after the first game controller input (for the tab, unless TV mode is disabled): text a step larger (`2xs` 13px to `lg` 20px, titles unchanged); a 1920-wide screen lays out as 1280, half as large again; the sidebar keeps to its icons (88px), a library whose icon another shares adding its initial, or the letters that tell the two apart, and opens over the page when focus reaches it, on the page you're in (Left from a film lands on Movies, never on the logo); casting follows the available destinations on every layout, including TV (From the start is a separate button); Home opens on the first playable Continue Watching card, with its title and time left in view, or on the arrival’s Details when the row is empty; Continue Watching's × appears only on the card with focus, as the queue's Move and Remove appear only on the row with focus; Who's watching? takes the whole screen (no sidebar or Light or dark) in one row of 120px faces. See [Focus and keyboard](#focus-and-keyboard) |
| Up to 500px tall, from 681px wide | A phone on its side: the sidebar keeps to its icons whatever was chosen (its control goes until the window is tall again), and Live TV's guide takes the height ([On phones and short windows](#live-tv)) |
| Container queries | Components that sit in narrow places (Light or dark in the setup foot, the scan status) reflow by their own width |

### The player

The player is a layer over the whole window, not a page in `main`: it
covers the shell on every width and is full screen on phones. Leaving it
while it plays shrinks it to the small player in a corner, above the bottom
bar on phones. If the small player covers focus or a restored card, it
moves to the opposite side when there is room, otherwise to the other
vertical corner. It stays there until it gets in the way again. Back leaves playback for the page that opened it. The
next Back continues through the browsing history, even after playing
several items in a queue. Live TV's small player moves too, with its own state in words ([Live
TV](#live-tv)).

## Components

States common to everything interactive: **hover** darkens or tints;
**focus** shows the ring ([Focus](#focus-and-keyboard)); **pressed** is
`aria-pressed` or `aria-checked`, drawn as the chosen state; **disabled**
uses `aria-disabled` and stays focusable where the person needs to learn
why (an unavailable work's Play), and while it has focus, until focus
leaves it; else `disabled`; **loading** shows a
spinner, sets `aria-busy` and says what it's doing ("Signing in…").

### Poster

- 2:3, `radius-sm`, title under it (`md`), then year (`media-meta`) and
  genre or seasons (`muted`, `xs`). The whole card is one link, named
  "Title, year, genre".
- Shows its dominant color until the picture loads, then fades the
  picture in. Without artwork: the missing art, the
  empty collection's surface (`forest` toward `night`, grain, a low glow of
  `spring`; see Collections, item 3) with the kind's icon (film, show)
  faint, 24% of its width (at most 56px; a still's 9%, at most 28px), a
  little above the middle so it stays clear of the glow, and no title or year: they're under the card, or beside it on a
  page (`index.html#title/raw-sinners`). Every missing picture is one
  family, and none is taken for the loading card (`#covers` shows them
  side by side). A work the first scan has just found carries Bosh's
  ticket mark instead of its kind's icon, drawn as a line and tilted as
  in the logo, as if it had just been let in (`?state=filling`). Jellyfin
  gets no Primary picture for such a work, and its apps draw their own.
- Badges in the top corners: watched, episodes left ("8 left" on the
  card, "8 episodes left" as its tooltip and in the card's name; only once
  a show is begun), a new episode; and the
  state badges **Unavailable** (picture grayed; such works come last in a
  grid) and **Not matched**, which only administrators see: to others a
  work waiting for a match is one whose details are on the way
  (`index.html#library`, `?state=filling`).

### Shelf and grid

- A shelf is a `subheading`, an optional "View collection" or "All …" link,
  and a row that scrolls sideways with no visible scrollbar; arrow buttons
  appear on wider screens when it overflows and are hidden on phones.
  "View collection" is on several shelves at once, so its name says whose
  it is ("View collection Late Night"). So do a library row's link on Home
  ("All movies in Kids Movies") and Requests' See all ("See all Popular").
- A row is inset 8px on both sides, with the same negative margin, so its
  first card lines up with the heading and focus rings aren't clipped.
  On TV and with a controller, 20px on each side leaves room for the
  enlarged card and its ring. Coming back restores the selected card and
  the shelf’s scroll position when the card still exists. Right stops on the last card. An unavailable
  poster is a stop like any other: its page says why it can't play. Down from
  library tabs enters the first playable row and Up returns to the selected tab,
  by way of the row's own link (All, View collection) from the card under it.
- Home opens with **Continue Watching** with Undo, and why another title
  couldn't be taken off on a line of its own under Undo, which stays
  (`?refused#home`), then recent arrivals,
  **Because you watched** and **Coming soon** (RQ9, below), **My List**,
  and the rows administrators pin, Top Unwatched among them. Empty rows
  are left out. With no row left as every title is watched, or every one
  that plays now, it says "You've watched everything here" (`?home=watched#home`).
- **Because you watched Primetime** (RQ9) is a shelf of the library's own
  poster cards, works here only, with no "All" link: it's a choice made
  for the person, not a list to open. **Coming soon** (RQ9) is a row of
  episode cards in Continue Watching's 16:9 shape: the still (the show's
  backdrop when the episode has none yet), the show's name, the code and
  title ("S6 E7 · Old Ghosts"), and when it airs in the line Continue
  Watching gives to time left ("Airs today", "Airs tomorrow", "Airs
  Friday", "Airs December 3", as a season's episodes to come say it:
  airs, not arrives, which on a server with requests reads as a copy
  landing; RQ9 changes the season's words to match), in `muted` with no play mark,
  since nothing plays yet; a card opens its season. No × and no menu:
  following is changed from the show's More. One card shows on its own
  (no arrows). The mock's Home has both
  (`#home`; `?fresh` has no Because you watched); Kids', from what it
  sees, has Because you watched alone, as it sees no shows.
  Home's `h1` is for screen readers. Shelf posters reserve one caption
  block for up to two title lines and two lines of facts. Continue
  Watching reserves two title lines, one episode or year line and one
  playback line. Details follow the title directly. Spare space goes
  below the caption so cards and loading placeholders stay the same
  height. The poster menu sits beside the first lines. Longer text ends
  in an ellipsis. The full name stays in the link's accessible name and
  on the work page.
- Library tabs stay on one line. On phones they share the width. If the
  labels need more room, the strip scrolls sideways and brings the
  selected tab into view.
- A grid is the library's browse view: `space-grid` gaps; sort, filters and
  counts above it.
- **Jumping through a library** (`#library`, `?sort=Newest#library`,
  `#shows`). Title order gets **# A … Z**. Dim and disable empty letters.
  Date order gets the years present, newest first for a descending sort.
  Reverse the stops with the sort. With fewer than two stops or another
  kind of sort, omit the bar.
  - **Desktop alphabet** (1024px and wider, except TV). Reserve space
    on the right of the grid. Fix the letters below the toolbar, centered
    vertically. Give each at least 32 × 24px. On short screens scroll the
    alphabet itself to keep the current letter in view. Use a solid
    `accent` fill for the first letter of the top row still mostly in
    view. After a jump keep the chosen letter until the page scrolls,
    even when the poster is halfway along a row.
  - **Horizontal bars**. Keep years on every screen and the alphabet on
    smaller screens and TV between the active filters and the posters.
    Swipe along the line on a phone. On any touch screen give each stop
    at least 44 × 44px, on TV at least 48 × 52px.
  - Tab visits the bar once. Up and Down move through the desktop
    alphabet, Left and Right through a horizontal bar. On desktop Right
    from the last poster in a row reaches the alphabet, and Up and Down
    among the posters never do. Skip empty letters, keep focus in view
    and let Home and End reach the extremes. Choosing a stop rings the first matching poster even after a tap.
    Keep the rest of the library on either side. A jump adds no filter.

### Hero and banner

- The Home hero (`index.html#home`) is a manual carousel of up to six
  playable movie and show arrivals across the profile's visible libraries.
  Each show appears once, for its newest eligible episode. The slide
  has a backdrop on night, the library label at the top left, previous
  and next with a count at the top right, the title (its logo, where it
  has a light one: [Title logos](#title-logos)), a short synopsis,
  and **Details**. Swipe can also change slides on phones. TV shows
  the count alone and hides the paging buttons on shelves.
  After Continue Watching the carousel is compact, with a smaller title
  and no synopsis. Without that row it leads Home at full size
  (`?fresh=1#home` in the mockup). The tallest slide sets the height
  for the whole carousel at the current width and text size. The copy
  sits at the bottom so **Details** and the shelf below stay in place
  as the person swipes or uses the arrows. The compact carousel and its loading
  placeholder reserve three title lines on phones and two on larger screens.
- A work's page is led by its backdrop, with no poster
  (`index.html#title/film-6821732138`; [Title logos](#title-logos) has
  every state). On desktop and TV the hero spans the page's column, as
  Home's carousel does, and its height follows the screen (30 to 38% of
  its width, at most 72% of its height) and grows with what it holds.
  The picture runs under all of it, and `night` rises over its left and
  foot, so the copy at the left sits on near-solid night. On phones the
  picture sits on top, 16:9, fading into a night band. The back link
  sits on a `night` pill at the top left, so it reads over any
  picture. From a search, "← Search results" returns to the
  query, filter, scroll position and selected result, even after playback.
  The link names the library when the viewer opens a work from there.
  Leaving Search clears the visible field and keeps the query in history.
  People, collections, box sets and playlists also link back to the search
  that opened them. On TV the action row scrolls just far enough to keep
  Play and its focus ring visible when a title wraps. The hero holds the
  `title` (or logo) and facts, and on wide screens the synopsis and
  actions too; below it come the details (tagline, bylines and facts),
  then the page's rows ([Below the hero](#below-the-hero)). On phones the
  actions and story follow the band on the page's surface, then the
  details. The facts don't repeat the actions: Watch status only once
  it's watched (the bar under Resume says the rest).
  One action is filled (Play or Resume); the rest are quiet, `ink-soft`
  with their icons, and no more than three sit beside it: My List, the
  rating, and **More**. A show has no Follow beside them: adding it to My
  List follows it too ("Added to My List. Bosh will tell you when new
  episodes arrive (stop in More).", under the actions), and More holds Follow or Stop
  following. They keep to one line:
  when the row has less than 600px (a container query on the row, so a
  narrow window gets it as a phone does), it becomes the phone's layout
  below, never a row that half wraps.
  **The profile's rating** is one of those actions, before More: a star
  and the number ("★ **4½**", the star filled `primary`), or an outlined
  star and "Rate"; its name says "Your rating" to screen readers and as
  its tooltip. Beside My List it reads as the profile's own, not a
  critics' score. It opens a menu (a sheet on phones) with the five
  stars, 32px drawn in 44px targets (40px in 56px on phones), the value
  in words ("4 and a half stars") and Clear rating. A star's left half is
  one point and its right half two, so halves give 1 to 10; hovering
  shows what a click gives, a click sets it and closes the menu, and
  clicking the rating it has clears it. The stars are one slider for
  keys, the remote and a controller (`aria-valuetext` "4 and a half
  stars"): Left and Right move half a star, 1 to 5 give whole stars, 0 or
  Home clears, Enter closes, and focus goes back to the button. A remote
  passing over the button can't change the rating.
  **Play is one button on movie and show detail pages:** the verb alone ("Resume", "Play", "Resume S5
  E4", "on Kitchen TV" added while Play goes there), never the time
  left. The place hangs from it, no wider than the button (▾
  included): a film's bar and "42 min left" on one line; a show's bar
  alone, with the episode and time beneath; on a TV,
  the bar and the time beneath; the same on the hero. Its fill follows the
  surface: `spring-soft` on art, `primary` on paper.
  The filled button is split: its ▾ (a hairline apart; the half with
  focus rounds its corners there, `radius-sm`, so the ring says which half
  and has no square corners; "More ways to
  play") holds the other ways to play this title, **just this time**:
  actions, not a setting, so no checks. Under "Just this time": first
  **From the start** (when there's a place; "Here", or "On Kitchen TV"
  while Play goes there), then "Resume here" and "Resume on Kitchen TV",
  each with its icon, its kind and what's playing there,
  and, under a rule, where Play goes otherwise with a way to change it
  ("Play goes to **This browser**", and **Change**, which opens
  Casting from its own button in the top bar, focus on the chosen
  device). Choosing one plays this title there at once and
  changes nothing else. On a TV, From the start is a quiet button of its own after Play.
  When the title can't play, why stands under the whole row, never between its buttons.
  Show ▾ there when a remote destination or a local download offers another way to play.
  **A download kept here** (`?state=offline#title/film-1538251548`, with
  Heat downloaded to this device in the mockup's Downloads; States →
  Away from home for away): while Bosh can't be reached, and away from
  home, Play plays it and says so after the verb, "Play · downloaded",
  "Resume S5 E4 · downloaded" (the same filled button; the
  word, not an icon, so it reads the same on art and paper and to a
  screen reader). From the start's line then reads "Here, downloaded";
  away from home, with Bosh reachable, the ▾ offers **Stream** ("From the
  server", the online icon) after it, and while Bosh can't be reached it
  doesn't. At home with Bosh reachable Play streams, and the ▾ offers
  **Play the downloaded copy** (or Resume…, the downloaded icon, its size beneath:
  "Downloaded · 720p") in the same place. Play going to a device always
  streams, so says nothing of the download. A TV keeps nothing: its Play
  is unchanged.
  **The playback line**, under the actions: one quiet button saying how
  it will play, "1080p · English 5.1 · Subtitles off ⌄" with a sliders
  icon, the copy in plain words (format names like Dolby Vision are for
  administrators; a copy that's offline adds "(4K unavailable)" in
  `caution`, for administrators, and one whose files are gone "(1080p
  missing)": a watcher can't fix it, and finds why in How it plays). It opens **How it plays**, always below its line (the
  page moves up to make room, never over the top bar), its groups side
  by side from 900px (Copy | Audio | Subtitles) so it fits without
  scrolling; a sheet on phones, with Done. Copy shows only when there are
  several: "Best for each device" first ("Bosh picks what plays best on
  each screen. Here, 1080p."), then each copy as a watcher needs it, its
  resolution (and edition, when they differ) and what it's like ("Best
  picture, in HDR", "Plays on every device"); formats, size and library
  are for administrators, a long folder kept to its column, broken after
  its slashes (on phones and TVs too). An offline copy can't be chosen and says why in
  `caution` ("Offline: its folder can't be reached"). Then Audio and
  Subtitles as radio groups, and, where the copy has subtitles, "Bosh
  remembers the subtitles you choose for this movie." (the copy and the
  audio are for this play). Focus opens on the checked choice; a change says so to screen readers and rewrites the line. While the title
  plays on a device, a line under Play says so (the cast icon in
  `accent`, "Playing on **Kitchen TV**", and Stop); casting from the
  work's page doesn't open the cast menu. While the device Play goes to
  is already playing this title (the same episode), Play is its pause:
  "Pause on Kitchen TV" with the pause mark, then "Continue on Kitchen
  TV" (the line then says "Paused on"). A device that can't pause, and one
  still starting, leave Play as it is. Stopped from the line, focus goes to
  Play. To restart, choose From the start. The server casts, not the
  browser: each cast is its own session on its device, so two films can
  play on two TVs at once. The top bar's cast menu, **Casting**, opens on
  **Now playing** when anything casts, then **Play goes to**, which sets
  where this browser's Play and Resume send things: This browser first,
  then each device as a toggle (`aria-pressed`, a check), with what's
  playing on it beside its kind. A browser is one row however many tabs
  it has; one with no name of its own says when it was last used in
  place of its kind ("Used 2 days ago"). What plays and the browsers used
  in the last day come first, then Cast and AirPlay devices, then a
  **More** row (a chevron, "2 browsers not used today", `aria-expanded`)
  that unfolds the idle browsers beneath it. While another tab of this
  browser plays, "Playing in another tab" sits under This browser,
  indented to its name, with what plays and round Pause and Stop
  buttons, as in Now playing. Choosing one makes every Play and Resume
  say so ("Resume on Kitchen TV") and play there,
  and moves what plays in this browser there; choosing This browser, or
  the device again, only changes where Play goes, and stops nothing.
  In Now playing, each cast has its device, its title and round Pause
  and Stop buttons of its own. While Play goes to a device, the cast
  button is `tint-soft` with its icon in `primary-strong` and, from
  900px, the device's name beside it ("Kitchen TV"); its name says so to
  screen readers ("Casting and remote control, Play goes to Kitchen
  TV"). The cast icon carries an `accent` dot while anything casts. A Live TV channel in Now playing has its logo, Live, channel up and down and Stop, and Open the remote where a film's queue line goes ([Live TV → Casting a channel](#live-tv)). TV layout keeps
  the cast menu and shows Play’s ▾ when another playback option is available.
  More holds Mark as watched or unwatched (for a show, Mark all as
  watched or unwatched: its aired episodes here at once) and, for a show, Follow or Stop following (a bell,
  "An alert when new episodes arrive"), said under the actions with
  **Undo**. A followed show says so after its facts: a bell and
  "Following" in `primary-strong`, the profile's own state, quiet. Marking says so under the actions, "Marked as
  watched." with **Undo**; a film marked watched part way through keeps
  its place, and Mark as unwatched ("Back to Resume, 42 min left") brings
  Resume back.
  **A show's place** hangs from Play the same way in every state: in
  progress, the bar and "“Missiles” · 14 min left"; not started, or its
  next episode not begun, the episode and its length, "“Circus” · 44 min",
  with no bar. Only when there's nothing next does a line sit after the
  playback line instead: "You're caught up. S2 E5, “Go Time!”, airs
  tomorrow." or "You've watched every episode." Play then begins the first again, or,
  where it was left part way the first time, resumes it with its place, and
  the line stays. On a TV, a show part
  way through an episode gets From the start after Play, as a film does.
  A show's facts keep **Watched** ("27 of 36 episodes") in every
  state, since the bar under Play is one episode's; and, when the library
  lacks some aired episodes, **In the library** ("18 of 20 aired
  episodes").
  On phones (and wherever the row is under 600px), Play is full width
  with its place hanging right under it (the bar across the button's
  width and the time at its end, "“Missiles” · 14 min left" for a show;
  or a cast), then one row of the other actions sharing the width, each
  its icon over a short label (My List, 4½ or Rate, More), 60px tall,
  then the playback line; ▾, More and How it plays open as sheets from
  the bottom. For administrators, their items follow in More under "For
  administrators", after a rule: Fix the match, Edit details, Choose
  artwork, Scan its folder; for a show, **Episode order** after Fix the
  match ([A show's seasons and episodes](#a-shows-seasons-and-episodes));
  on a work waiting for a match, Choose the match (the same candidates
  as Needs a match, in a dialog on the page) and Scan its folder. A
  show's Fix the match lists shows, and says why by its seasons too
  ("The folder has 6 seasons and 36 episodes, and so does this show");
  another match matches its episodes again by their numbers, and
  watched marks stay. A work no watcher's More would hold still gets
  More for them, never a button of its own. The story keeps to 60ch.
  "Directed by" and "Starring" link each name that's in the credits
  (underlined at 40%, full on hover). Credits list a person once, with
  their jobs together, and each name opens their page: the whole row is
  the link, its focus ring goes round the row, and a quiet chevron at its
  end (`faint`, `ink` on hover) says so without a hover, for touch. For administrators, Copies and files is
  folded at the foot, its copies folded too; a number keeps its unit on
  its line (`68.4&nbsp;Mbps`). Each copy's facts end with **Seek
  previews**: "Made · 9 sheets, 3.2 MB"; "Being made now, since this page
  opened · 62 %" with a small spinner (opening a title queues them in
  Waiting, so an administrator looking usually sees them being made);
  "In line behind another title someone opened"; "Couldn't be made" with
  the transcoder's reason and **Try again**. Try again keeps it marked
  until it ends: "Trying again: next in line", then "Being made again, as
  you asked · 38 %", then "Made just now, when tried again · 9 sheets,
  3.2 MB" with a `primary` check, or "Failed again just now, the same
  way: …" with Try again. "Off for Movies" with Change, to the library's
  Edit page; "Waiting for its folder to come back" when offline. A copy
  Bosh can't make them for says so with a minus and what players do
  instead, and has no action: "None: .strm copies don't get them. The
  seek bar shows the time and chapter, without a picture.", for one in
  several files (`cd1`, `cd2`), "None: copies in several files don't get
  them. The seek bar shows the time and chapter, without a picture.", and
  for a location that isn't a folder on this server (a bucket), "None:
  only copies in folders on this server get them. …". A figure keeps its
  unit on its line (`38&nbsp;%`), tabular. Watchers see none of this: a work's page says
  nothing about previews. The other kinds add their rows here as they're
  built ("Intro: from its chapters").

### Title logos

A film's or show's logo (TMDB's title art, a transparent PNG kept as its
`logo` picture) stands in for its title where the title sits on night or
over art: Home's carousel, and a work's page, which its backdrop leads
(`index.html?fresh=1#home`, `index.html#title/film-6821732138`; the
**Title logos** group in Mockup states holds every state below). Logos
are drawn on night, never on paper: TMDB's are made for dark art, white
or colored, and rarely come in a version for a light page. The player
has no pause or details screen that shows the title over the picture,
only its top bar's small title, so it shows no logo.

- **Home's carousel**, full and compact, on every layout, TV's included:
  the logo takes the title's place over the slide's art.
- **A work's page** has no poster. Its hero is a night panel with the
  backdrop under it, and the logo (or the title as text) and the facts
  line sit on near-solid night, never on the picture.
  - *Wide screens (desktop, TV)*: the hero spans the page's column, the
    edges of the rows below it. The picture runs under the whole hero;
    `night` covers its left 28%, then fades (86% at 42%, 40% at 60%,
    none past 76%), with a lighter fade up from its foot. The copy is
    the left 54% (at most 660px), bottom aligned: the logo or title,
    the facts, three lines of the synopsis with **More** for the rest,
    Play and its quiet actions in one row (when they can't all fit, as
    on a TV with From the start, the quiet ones take a row of their own
    under Play, never a half-wrapped row), and the playback line. Below
    the hero come the details, then the rows ([Below the
    hero](#below-the-hero)).
    The hero's height follows the screen, 38% of the width between 400
    and 640px and at most 72% of the height (on a TV, divided by its
    1.5 zoom), and grows with what it holds. What the night covers is
    lost from the picture: The Sheep Detectives' three leftmost actors
    sit under it.
  - *The copy is a dark island*: it takes the dark theme's colors
    (`color-scheme: dark`), so Play, the quiet actions, links and the
    focus ring are their night versions in both themes.
  - *Phones*: the picture sits at the top, 16:9, and fades into a
    `night` band below it; the logo or title and the facts sit on the
    band, so no face is under them. Play, the actions and the story
    follow on the page's surface. In light mode it's a dark hero at the
    top of a light page: a night surface, as art areas are in both
    themes (the band is part of the art's frame, not a dark page). In
    dark mode the band meets the page's dark surface, and the hero's
    rounded frame still marks it.
  - *No backdrop*: the poster, blurred (40px), enlarged and darkened to
    half, fills the panel (`?backdrop=none`), so the work keeps its
    colors; `&bfallback=plain` shows the plain `forest` to `night` panel
    it was weighed against, which makes every work without art look
    alike.
  - *A plain backdrop with no logo* (Fall 2: Deadpoint, a climber on a
    cliff): the serif title on the night names it at once.
  - *Seasons keep their posters*: people know a season by its poster,
    so a show's season row is poster tiles (2:3, `radius-sm`, the chosen
    one ringed in `primary-soft`, its name below), scrolling sideways
    past six. A show with a season that has no poster keeps the tabs
    (`?seasons=tabs` shows them). A season page leads with the show's
    backdrop.
  - *What hung off the poster*: nothing did. Choose artwork and Edit
    details stay in More → For administrators.
  - *Considered*: the wide layout's other way, the hero holding only the
    title and facts with two columns under it (actions, playback line and
    story on the left, the side facts on the right; `?wide=columns`), is
    in the mockup for the owner to compare ([Open
    questions](#open-questions)). Also considered and set aside: a
    logo on the backdrop beside the poster (it sat on faces on busy art,
    over the poster's own title art), and logos on Home's carousel only,
    keeping the poster page. The backdrop-led page covers no faces on a
    busy backdrop, doesn't repeat the title art, and needs no light or
    dark versions of a logo, as it's always drawn on night.
- **The busy backdrop** (a cast lined up edge to edge on a bright sky,
  The Sheep Detectives; `?busy=1` puts it first in the carousel):
  - *Carousel*: the logo reads on desktop and TV, covering two faces
    dimmed under the left gradient; on a phone it crosses the lead's
    chin. The phone's gradient already gives 40 to 75% night where the
    logo sits, so the logo reads; a stronger one was tried and changed
    nothing but how dim the faces are, so it stays.
  - *A work's page*: the logo covers no face on any layout.
- **A dark logo** (`logo_tone: "dark"`) isn't drawn: the title shows as
  text. Tried and rejected (`?darklogo=shadow`, `?darklogo=plate`): a
  soft light shadow behind dark letters reads as a smudge on the art,
  and the light plate channel logos use reads as a sticker on a picture
  made to be cinematic.
- **No logo**: the title as text. A carousel can mix the two from slide
  to slide; the size rules below keep their weight close.
- **Size**: every logo gets the same area, whatever its shape, so a wide,
  short logo and a tall, square one weigh the same; then it's held inside
  a maximum width and height. Its width is the least of the maximum
  width, the copy's width, the maximum height times its ratio, and the
  area's side times the square root of its ratio. Left aligned, its
  bottom where the title's baseline was.

  | Where | Area (side of the square) | Max width | Max height |
  |---|---|---|---|
  | Carousel, full | 200px | 500px | 150px |
  | Carousel, compact (after Continue Watching) | 160px | 440px | 112px |
  | Carousel on phones (to 680px) | 150px (136px compact) | 300px, and the copy's width | 104px (96px compact) |
  | A work's hero | 190px | 420px, and the copy's width | 140px |
  | A work's band on phones | 130px | 72% of the band | 76px |

  A TV lays out 1920 as 1280, so the same rules draw the logo half as
  large again (a 2.6:1 logo about 480 pixels wide on the screen), with
  its text sized as the TV's `title` is. The sample logos come out: The
  Odyssey 322 × 124, Stick 140 × 150, Dark Matter (15:1) 500 × 33.
- **A soft shadow** under every logo (`night` at 45%, 10px) keeps thin,
  light strokes off bright patches of art; it isn't a glow.
- **Arriving**: the picture's width and height come with the work, so
  the title's box is held at the logo's size before it comes and nothing
  below it moves; the logo fades in (200 ms) once decoded. Not there
  after 2 seconds, or failed, the text title fades in in its place,
  growing upward from the same baseline (the carousel's height and
  Details don't move), and a logo that comes later crossfades over it
  (300 ms). Under "reduce motion" each swaps at once
  (`?logoload=wait|slow|fail`).
- **For screen readers** the heading is always the title as text, kept
  in the heading while the logo shows; the logo is `alt=""`, so the name
  never waits on a picture. In the carousel the title is a heading, not
  a link: **Details** is the slide's one link and holds its focus ring,
  so the logo has none. On a TV focus lands on **Details** in the
  carousel and on Play on a work's page, as without a logo.
- **Choose artwork** gets a **Logo** tab after Poster and Backdrop: each
  logo the provider offers on a night tile, as it shows over art, with
  its tone, size and language ("Light · 612 × 236 · Automatic choice";
  a dark one says "over art, the title shows as text"); then **No logo**
  ("The title as text"), drawn as the serif title on night; then Add a
  picture (a PNG, see-through around the words). More's item says
  "Poster, backdrop and logo".

### Below the hero

What follows a film's or show's hero (`index.html#title/film-521035514`,
`#show/show-slow-horses`; the **The page below the hero** group in Mockup
states holds every state, and `?body=before` shows the page as it was).
The page reads from this work out to others: first what it is and who's
in it, then what goes with it, then what's like it, then where else it
is. The hero is unchanged ([Title logos](#title-logos)).

- **One rhythm.** The details sit right under the hero (28px; 20px on
  phones). After them every part of the page is a row: its heading at
  `subheading`, its link ("See all 29") and paging buttons on the right,
  then the row, with `space-section` between rows and no rules, every
  row on the same left edge (Episodes has no inset of its own). Episodes,
  Extras and Cast & crew used to be page sections at `heading` with a
  rule above; now they're rows like Home's. Only **Copies and files**
  keeps its rule: it's a fold for administrators, not one of the page's
  rows. A row with nothing in it is left out, never an empty state.
- **A film's order**: the details, **Part of** (its box set: [Box
  sets](#box-sets)), **Cast & crew**, **Extras**, **More like this**,
  **In collections**, **Where to watch**, then **Copies and files** for
  administrators. Part of comes first because it can change what someone
  watches tonight (the first film before this one).
- **A show's order**: the details, **Episodes**, **Cast & crew**,
  **Extras**, **More like this**, **In collections**, **Where to watch**.
  Episodes stays first: it's what a show's page is for, and Play's
  episode is in it.
- **The details** are two columns on wide screens, the lead on the left
  (5 parts) and the facts on the right (7 parts), one column on phones:
  - *The lead*: the tagline in the serif at `subheading`, `ink` (none
    when the work has none), then the bylines, each a sentence of linked
    names at `base` in `ink-soft`: Directed by, Written by and Starring
    (the first three cast) for a film; Created by and Starring for a
    show. On a wide screen the story is in the hero above, so the tagline
    reads as a line under it; on a phone the story comes first, after the
    actions, then the tagline.
  - *The facts*: a grid of term and value (`xs` `muted` over `base`
    `ink`), as many columns of at least 170px as fit (two on phones), in
    this order, each only when there's a value: **Released** (a show:
    **First aired**, **Status**: Continuing, Ended or Canceled, and
    **Network**), **Studio** or Studios, **Country** or Countries,
    **Original title** (only when it isn't the title, in its own
    language: `lang`), **Original language** (only when it isn't the
    library's), **TMDB score** ("7.2 out of 10 · 22k votes", the source
    named and no star, since the star among the actions is the profile's
    own), **Picture and sound**, two columns wide, and for a show
    **Watched** and **In the library**, and for a film **Watch status**
    once it's watched.
  - **Labels** comes last, across the full width of the facts. Separate
    names with middle dots and let them wrap. An administrator gets
    **Edit labels** beside the names or **Add labels** when there are
    none. Another main profile sees just the names when present. Omit
    the whole fact for everyone else.
    The narrow administrator dialog names the work and warns that access
    can change. Show its labels checked first, then other server labels,
    a New label field, Cancel and Save. Cancel or Back discards the draft.
    Return focus to the action. See `#title/film-6817052242`,
    `?labels=reader#title/film-6817052242` and `#show/show-ted-lasso`.
  - *Picture and sound* is for everyone, in plain words: what the library
    holds, not what will play (the playback line in the hero says that).
    Each copy's picture, best first, then the languages it can be heard
    in and audio description when there is one: "4K HDR, 1080p · English
    and French 5.1 · Audio description". Format names (Dolby Vision,
    HDR10, codecs, bit rates) stay in Copies and files.
  - *A sparse work* (`?body=sparse`) has only what it has: no lead, the
    facts in fixed 230px columns so two facts don't spread across the
    page (Released and Picture and sound, for a film with nothing else).
    The page is then the hero, a line of facts and, for administrators,
    Copies and files; it doesn't pad itself out.
- **Cast & crew** is a row of faces: the cast in billing order, then the
  directors, writers and creators (at most four), 20 in all, each person
  once (who acts in what they made shows their part); producers and the
  rest wait in See all, and lead the row only when there's no one else.
  A row with no cast whose bylines already name everyone See all would
  list (a film with only its director) is left out: the byline is the
  way to them. With producers or others besides, the row stays.
  Each face is round (people are round in
  Bosh, works are rectangular), 100 to 132px wide (92px on phones), with
  the name in `md` and the character or jobs in `sm` `media-meta`, each
  at most two lines. A person with no photo gets their initials in the
  serif on `tint-soft`. The whole card is one link to the person; its
  focus ring goes round the face (3px out; 4px on a TV, where the name
  takes `primary-strong`, as a poster card's does). The heading's link
  says **See all 29** when See all lists someone the row doesn't.
- **See all** opens the full list as a page of its own
  (`#title/film-521035514/cast`): "← The Hunger Games", **Cast & crew**
  as the page's `title` with its count, the search field past 24
  credits, then Cast and Crew in columns, every row a link with its
  chevron (the list the page used to hold, unchanged). A page, not a
  dialog, so opening a person and coming back returns to the list where
  it was, and a TV's Back works as everywhere else.
- **Extras** is a slot: the owner hasn't decided what extras and
  trailers are. The row sits after Cast & crew, 16:9 stills with the
  name and length, as a show's extras are today; the mockup marks it
  "Slot · undecided".
- **More like this** (built in RW1): TMDB's recommendations and similar
  titles that are in the libraries and that the profile may see, best
  first, at most 20, as poster cards like Home's. Films for a film, shows
  for a show. With none, the row is left out (`?like=none`), as Home
  leaves out an empty row: a sentence saying there's nothing like it
  would only take the place of the next row.
- **In collections** is the shelf of collection covers it already was,
  at the row's heading size.
- **Where to watch** is words, not buttons: each service in `ink` with
  how ("Northlight+ with a subscription · Reelbox to rent or buy"), then
  "Elsewhere, in the United States, from JustWatch" in `xs` `muted`. It
  sits last before Copies and files, as it's about watching somewhere
  other than here. Left out when there are none, or when an
  administrator turned it off.
- **TV**: every row is a shelf like Home's, reached with Down; a face is
  a stop like a poster, and See all is reached as a shelf's own link is
  (Up from the row). The details hold no stops but the bylines' names.
- **Phones**: the night band (logo or title, facts) and the actions are
  one block in the client (`WorkHero`), so a menu or sheet opened from
  the actions lives through a turn of the phone. That fixes only that the
  actions follow the band, which this order keeps: band, actions, story,
  the details, then the rows. Nothing below the hero needs to sit between
  them, so it doesn't matter to this page.
- **The facts line in the hero** is one piece for films and shows, built
  once (today each page builds its own): the year (a show's years,
  "2022–2026"), the length (a film's runtime; a show's seasons, a link to
  Episodes), the age rating in its box, up to two genres, then the
  profile's state (Watched; a show's Following). The original title
  leaves it for the details.

### Person page

`index.html#person/robert-pattinson`, from a credit or from search. The
person's work in this house, the posters leading:

- A back link to where they came from ("← Tenet"; from a work's See all,
  "← Cast & crew · Tenet"); opened from its address, "← Search".
- The head: a round photo (`clamp(112px, 11vw, 152px)`, `shadow-sm`; their
  initials on `tint-soft` without one) beside the name in the display
  face at `title`, then what they're known for, by how many titles
  ("Acting · Producing"), and when and where they were born, in
  `media-meta`. Their biography sits under the name at 50ch of its own size
  (about 70 characters a line, a TV's too), kept to three
  lines with More when it runs longer (More shows only when the clamp
  hides something).
- **In your libraries** (`subheading`, the count beside it): every work
  of theirs this profile may see, newest first, as the library's poster
  grid. Under each title, the year and their part ("as Neil",
  "Director, Producer, Writer"); a show's card keeps its badges. An
  episode they guest in has its show and number between the two ("Harbor
  Lights · S1 E3"), as a playlist's row does. A long name wraps.
- Their jobs as a segmented choice with counts (All 3, Producing 1; in
  the address, `#person/robert-pattinson/producing`): only the jobs that
  narrow the grid, so one they did in every title isn't offered, and
  no choice at all when none narrows it. A job in every title names
  the first choice in place of All ("Acting 3 · Producing 1"), so every
  job in the facts line is in the choice.
- Nobody by that name: "Nobody by that name here", with a link to
  Search. Their works outside the libraries come with requests
  ([Requests](#requests)).
- Phones: the photo at 96px, the name at `heading`, the biography and
  the jobs across the width, the posters two up as in a library (not a
  shelf). TV: the same page at the TV's sizes.

### Episode row

`index.html#show/show-slow-horses`. Still (16:9, `radius-sm`) with
progress, then the number and title, runtime and air date, and two lines
of summary. The still plays the episode (Resume when it's part way); a
round button in its corner is the episode's watched toggle
(`aria-pressed`, named "Watched: S5 E3, title"; each change is
announced): filled `primary` with a tick when watched, an empty ring
(`on-night`) when not, so the two differ by shape as well as color. It
shows on hover or focus, and always on touch screens, where its target
is 44px. On a TV it shows only on the row with focus, reached with Up
from the still, so going down the list with OK never marks one; a
watched episode keeps its tick, drawn. Beside a season's summary, **Mark
season 5 as watched** (or unwatched, once it all is; "Mark specials as
watched" on Specials) marks its aired episodes here at once, with Undo
beside it, and the page stays on that season.
While something plays where Play goes, each aired episode's heading ends
in a quiet **More** (⋯, 36px, 44px to a finger, `ink-soft`), opening a
menu with Play next and Add to queue for that episode
([The queue](#the-queue)); with nothing playing there it isn't drawn, so
the row stays as it was.

**The title opens the row.** An episode has no page of its own: its title
is a button (`aria-expanded`, a quiet chevron after it) that opens the row
in place, with the whole summary and, for administrators, its file's path
in `media-meta`. Its address is the show's, with the season and the
episode (`#show/show-slow-horses/season-5/episode-4`): opening it shows
the season with that row open and in view. Anything that opens an
episode rather than playing it links there.

The row's states:

| State | Still | Meta line | Toggle |
|---|---|---|---|
| Watched | The still | "45 min · Sep 24, 2025 · Watched" | Filled |
| Part way | The still with its bar | "39 min · Oct 15, 2025 · 14 min left" | Ring |
| Watched, part way again | The still with its bar | "30 min · Aug 14, 2020 · Watched · 11 min left" (`?again=1#show/show-ted-lasso/season-1`) | Filled |
| To come | Grayed, not a button | "Nov 25, 2026 · Airs tomorrow" in `accent` | None |
| Not in the library | A dashed frame (`line-control`) with the number in the display face (`faint`, hidden from screen readers), not a button | "Dec 27, 2024 · Not in the library"; title and summary `ink-soft` | Ring, for one seen elsewhere |
| Two episodes in one file | The first's still | "99 min · May 8, 2024 · Two episodes, one file", under "1–2 Are You Happy in Your Life? / Trip of a Lifetime" | One, for both |

### A show's seasons and episodes

What 1b2's shows add to a show's page, its cards and Continue Watching
(the mock's "Shows (phase 1b2)" group links each):

- **Seasons** are their posters, as tiles in the show's order (tabs when
  a season has no poster: [Title logos](#title-logos)), opening on the
  season of Play's episode and kept in the address (`/season-2`). A change on the
  page (a mark, Undo) redraws it on the season in view.
- **Specials** (season 0) are the last tab, **Specials**, after the show's
  own seasons (`#show/show-ted-lasso/season-0`). They aren't counted
  among its seasons ("4 seasons"), its episodes or its episodes left, and
  are never Play's or Next up's; a special's code is "Special 1", never
  "S0 E1". Played from Specials, the next special follows it. Extras
  aren't specials: trailers and featurettes keep their own row.
- **To come**: an episode still to air is listed in its place with when it
  arrives, and can't be played or queued.
- **No still**: a row without a picture (one to come, or a show waiting for
  its details) has its number in `faint` on the `well`, the missing frame
  without its dashes, in both modes; never a solid `forest` block. A season all still to come is a
  tab of its own. With nothing next, the line after the actions says
  what's coming and when (`#show/show-stick/season-2`).
- **Not in the library**: an aired episode with no file here is listed in
  its place, quiet (the row's states above), so a gap shows where it is.
  It isn't counted (the counts are of the episodes here, as catalog.md's
  "12 of 24 episodes"), isn't next up and isn't marked with its season;
  its own toggle marks it. A season only partly here says so in its
  summary ("10 episodes · 2024–2025 · 2 not in the library",
  `#show/show-silo/season-2`), and the facts add In the library.
- **Two episodes in one file** with no chapters to split them are one
  row, numbered "1–2", the titles joined with a slash, the runtime the
  file's, and one toggle (`#show/show-dark-matter/season-1`). Their code
  is "S1 E1–2" wherever it's written: Play, Continue Watching, the player,
  search, the queue, Downloads, Activity ("Specials 1–2" for specials).
  Numbers that don't follow on are each named, as in a file of three whose
  second is a row of its own: the row is "1, 3", its code "S1 E1, E3", its
  meta line "3 episodes, one file" where there are three in the row.
  Search names an episode as its row does, with every title ("S1 E1–2 ·
  Pilot / Second Shift"), so the one typed is there.
  With chapters, they're two rows as usual.
- **A limited profile** sees a smaller show, never a fenced one. An
  episode or season its limits hide (by a label on it; age limits go by
  the show) isn't listed, isn't counted, isn't next up and is skipped by
  the queue; it's never drawn as missing. Two episodes in one file are
  hidden together. Numbers aren't changed, so a gap can show: with "See it
  as Robin", Ted Lasso's season 2 goes from 7 to 9 and says "11 episodes".
  A season with nothing left is no tab; a show with nothing left isn't
  there.
- **Episode order**, for administrators, in More where the providers give
  more than one: a dialog of the orders as radio rows (Aired order, "As
  it was first shown: 6 seasons, 36 episodes. From TMDB."; DVD order;
  Absolute order, "One run, numbered 1 to 36"), the current one marked
  **Now**, and **Use this order**. It changes the numbers for everyone,
  so it waits for the button rather than saving on its own; then the
  page says "Slow Horses now goes by DVD order. Bosh is numbering its
  seasons and episodes again." Watchers never see the order, only its
  numbers.
- **Continue Watching** (Home and a library's Recommended) uses 16:9
  cards. A movie uses its backdrop, else the missing art, landscape, with its
  title, year, and remaining time. An episode uses its still (else the show's backdrop, else the missing art with the show's icon: `?still=none#home`) with its bar, then the show's name, then "S5 E4 ·
  Missiles" (`ink-soft`, one line, cut with an ellipsis), then "14 min
  left", or "Next episode" for one not begun. "Up next" is the queue's
  word, so the card doesn't use it. If the duration is unknown, show
  "Resume" without a progress bar. Movies without a saved position show
  "Play". Pressing a card resumes from any saved position, even without
  a duration. A movie or an episode seen before and stopped part way again has the same
  card, with nothing to say it was seen (`?again=1#home`); its poster and page still say Watched. A play triangle precedes the label. On touch screens the Home row’s 44px Remove button
  aligns with the top of the title, clear of the still.
- The season count beside a show's title takes focus to the selected season
  or to Episodes on a single-season show.
- **The show library** has Sort and Filters as Movies has: Watch status
  (Not started, Started, Watched), Genre and Availability, the chosen
  filters shown as removable chips.
- **A show waiting for its match** (`#show/nm-severance`) is named from
  its folder, its poster the missing art with the show's icon (the ticket mark while
  the first scan runs), its episodes numbered rows from their files. For
  administrators the notice ends "Choose the match from More, or with the
  others in Needs a match", linked, and More holds Choose the match and
  Scan its folder; its facts give the folder and how many episodes.
  To others its details are on the way.

### Collections and playlists

Groups of works ([catalog.md](specs/catalog.md#collections-and-playlists)):
a **collection** is a library's, made by administrators for everyone; a
**playlist** is a profile's own. A film series as TMDB lists it is
neither: it's a [box set](#box-sets). Both are lists of works, so one
collection or playlist can hold what a copy, a scan or a match changes
underneath. Drawn in `collections.js` and `collections.css` (**Mockup
states → Collections and playlists**).

**A library's Collections tab** (`index.html#library/collections`): one
grid of the library's collections (the four Bosh starts with among them),
A to Z unless another order is chosen. Pinning one to Home or the
library's home is how it's highlighted; the tab doesn't group them. Above
the grid, the bar the Library tab has (`.tools`, ruled above and below):

- **Sort**, a select: A to Z (by sort title, so "The" doesn't count),
  Recently added, Recently updated (its name, summary, artwork, rule, order or
  works last changed). The order stays in the address (`?sort=added`;
  the mockup's `?order=`), so Back returns to it.
- **Find a collection**, a search field with the search icon inside it
  (`.cl-find`, up to 280px; on a phone a whole line of its own, first), shown
  only once the library has more collections than fit on a screen (more
  than 24). It finds by name as you type, a moment after the typing
  stops: anything in the name, or words that start the name's, whose order
  and accents don't count. When nothing has that in its name, one line
  says so in place of the grid, with **Clear the search**.
- The count beside it, quiet (`sm`, `muted`): "12 collections", or "3
  found" while searching, said once the whole list has loaded (the server
  doesn't count them, and the grid loads a page at a time as it's
  scrolled). It's the bar's status, so a screen reader hears it change; when nothing is found only a screen reader hears it, as the
  line in the grid's place says so.
- For administrators, **New collection** at the bar's end.

**A collection's cover** is 2:3 like a film's (`.collection-cover`), with
the name under it, never over it, and how many ("12 films"); the name is
the card's accessible name too. One rule for every collection, by hand or
by a rule, so a cover never tells anyone how a collection is made
(`#covers` lays out every case):

1. **A poster an administrator chose**, or one brought from Plex: the
   picture whole, with nothing drawn over it. A poster made for a
   collection nearly always carries its title, so Bosh adds no name, as a
   box set's adds none (the mockup's stock pictures are lettered to stand
   in for that title).
2. **Otherwise, an automatic cover**: the posters of its cover works
   (picked as below) as **four whole posters** (`.cc-auto.quad`), so no
   flat color shows and no film leads. The cover is a 2×2 of cells, each itself 2:3 (half the
   cover's width and height, less a 2 px seam of `night`), so every
   poster is whole, uncropped and the same size. Three works: the first
   two above, the third across the foot, cropped to a band 40 % down it. Two:
   side by side, each cropped to a strip. One: it stands whole in the
   middle, 76 % of the width, on its own poster enlarged, blurred and
   darkened, so a collection of one is never a bare film. A work without
   a poster yet is passed over for the next that has one; only when none
   of the first has one does the cover show the poster's missing art, with the
   film's icon. A TV's scale and ring are
   the poster's. It stays apart from a playlist by its shape: a
   playlist's 2×2 is square, a collection's 2:3. What it costs: each film
   is half a poster's width, so at a phone's two-across grid a title is
   still known, but on a shelf at 120 px or the rows page's 48 px no
   single film is. The other arrangements weighed are on `#covers`: a
   poster wall of five, the right column half a poster lower (Q2, set
   aside: its halves crop titles at the edges, and next to Q's fallback a
   grid shows two patterns), the front poster framed by the next two (F,
   the runner-up when one film should lead), the same balanced (F2),
   three in a row overlapping (G), a tight fan on a field of its front
   poster's color or on its own blur, the front poster with the next two
   as wings, and three strips.
   - **Each viewer's own**: a collection made for whoever is looking
     shows the works that viewer sees, so it differs by profile, as its
     grid does; one that leaves a viewer nothing shows what it would hold.
   - **No two alike in a library**: each collection's cover works are
     picked once by the server, so a library's collections don't show the
     same posters where they can avoid it (Recently Added,
     Recently Released and Trending don't all open on the newest film);
     the rule is [catalog.md](specs/catalog.md#a-collections-cover). It
     doesn't depend on what's beside a cover, so one picture serves every
     page. (The mockup approximates it in each grid.)
   - **Made by the server**: the build composes the automatic cover on
     the server, into one 2:3 picture served at the collection's poster
     address like any other, so the web client and Jellyfin's apps show
     the same cover. The mockup draws it in CSS only to show the layout;
     the web client draws nothing but the picture. It's made the first
     time it's asked for, in tens of milliseconds, so nothing stands in.
3. **An empty collection gets the empty cover (H1)**, drawn by the web
   client itself, as it draws the loading card: `forest` taken 38 % toward
   `night`, a fine grain, and one low, soft glow of `spring` rising from
   below its foot, with a Q card's radius and `shadow-sm` and no line
   (`.missing-art`, shared with a work without a poster). It is the same on every empty collection: the name under
   the card tells them apart. Its tokens follow the palette, as the
   loading card's do, so it sits in every theme; it's darker than the
   loading card's plain `forest` and lit from below where the loading
   card's shade falls, so the two are never taken for each other (`#covers`
   shows them side by side). No text: a name or a letter on it would treat
   some scripts worse than others. An empty **playlist** gets the same,
   square. The server sends no picture for an empty one: Jellyfin's apps
   draw their own placeholder, as for an empty collection on Jellyfin's
   own server ([catalog.md](specs/catalog.md#a-collections-cover)).
   Weighed and dropped: a picture of its own drawn by the server for each
   empty collection (two soft lights placed by its id, in several palettes
   and strengths, with and without frosted glass, with the Bosh mark
   etched in it, and shapes from the ticket), a big initial (one letter
   doesn't work across scripts), a spotlight, a title card, dashed cells,
   and one shared picture as a ticket band or an empty frame. Each either
   looked like a stock gradient or a placeholder, competed with real
   posters, or cost the server drawing, storage and a hash for a card that
   says only "nothing here yet".

**A library's cover** is only for Jellyfin's apps, which show libraries as
wide tiles; the web client shows none. The server draws it, 16:9
(1280×720):

- **Three posters side by side**, each filling the height and a third of the
  width, cropped equally at its sides (about a ninth of it in all), with a
  collection's 2 px seam of `night`. They're the library's best rated titles
  that everyone who sees the library may see ([catalog.md](specs/catalog.md#a-librarys-cover)).
- **Two, or one**, stand whole in the middle, 76 % of the height, on the
  first's own poster enlarged, blurred and darkened, as a collection of one
  does.
- **None**: no picture. The app draws its own icon.
- **No text**: apps write the library's name themselves, and a name drawn on
  it would treat some scripts worse than others.
- Weighed: ten posters in two rows (no title can be told on a phone), and
  three whole posters on the blurred field for every library (nothing
  cropped, but smaller, and most of the tile is blur).

A collection's cover stays apart from its neighbors while plainly of their family: a
film is one poster; a [box set](#box-sets) is drawn as a collection is, its
own poster from TMDB or the same automatic cover; a playlist's cover is square, four posters in
a 2×2, which the server composes too. At the smallest sizes (a shelf on a phone, about 120px; the rows page's
48px; a picker's row) the four stay whole, too small to tell one film by,
but plainly a collection of films. Administrators also read what keeps it, under the cover
("Smart · 12 films"). Nobody else sees how a collection is made.

**A collection's page** (`#collection/late-night`):

- **The top**, [as every list's page has it](#the-top-of-a-lists-page):
  its backdrop, when it has one: the one an administrator chose, else
  its first work's (the first of its first eight with one, in the
  collection's own order whatever the grid's sort, as its cover is; each
  viewer's own), with "← Movies’ collections" on it
  (`#collection/oscar-nights`). Without one, or with **No backdrop**
  chosen, the plain back link (`#collection/animation`).
- Its facts are how many, the years they span and how long they run. **Play**
  plays them in the page's order and the queue names the collection
  ("Next in Late Night", [The queue](#the-queue)); **Shuffle** (quiet);
  **More** for administrators. Then the grid, with a Sort above it (the
  collection's own order first: "Collection order", or "The rule’s order"
  for a smart one; Release date, Title, Date added) and the count.
- **What only administrators read**, in the quiet box under the
  summary:
  - *Updates itself*, and where any part is the viewer's own, a
    `tint-soft` pill **Different for each person** with a person icon
    beside it; then the rule in words as a lead and a short list, one
    line for each condition at the top, so it never needs brackets ("The
    first 20 movies, newest added first, where:" · "genre is “Thriller” or
    “Horror” or content rating is “R”" · "the person looking hasn’t
    watched it").
  - *Kept by Library sync*, named as the administrator named the tool's
    token ("Kept by another tool" without one): "A tool makes this
    collection on its own schedule: what you change here lasts until its
    next run." More says it again where it matters: Edit and Change the
    order read "Library sync puts it back at its next run".
  - *Brought from Plex as a fixed list*: why ("its Plex filter used
    “Unmatched”, which Bosh doesn’t have", the move's own reason,
    [moving-in.md](specs/moving-in.md#smart-collections-and-playlists)),
    and **Give it a rule**, which opens the editor on the rule.
- **What a watcher reads** of a collection that is different for each
  person: one quiet line with the person icon, "Made for whoever is
  looking: it leaves out what you’ve watched." Never the rule, a label or
  how it's kept.
- **More** (administrators): Edit (or Edit the rule), Change the order (a
  collection by hand in its own order), then under "Show as a row on",
  **Home** and **Movies’ home** as checks, each saying where it sits
  ("Row 3 of 4, for everyone"); **Choose artwork** ("Its poster and
  backdrop", [below](#choosing-a-collections-artwork)); **Delete the collection**
  in `danger`, saying the films stay. Deleting asks first, naming the rows
  it leaves and then, as a line of its own, what uses it in a rule ("The
  rules of “Best” and someone else’s playlist use it, and may find other
  titles, or none, once it’s gone."), three of them named at most and the
  rest counted; a built-in one says New collection
  can make it again. Pinning or unpinning
  says so under the actions with Undo, and where to arrange the rows.
- **Change the order** turns the grid into the ordered list ([Reordering a
  list](#reordering-a-list)) with "Drag a film, or use its arrows.
  Changes save as you go, and everyone sees the new order." and **Done**.
- A work's page lists the collections it's in after More like this, as a
  row of their covers, "In a collection" or "In collections"
  (`#title/film-521035514`). Its box set isn't one of them: it has its
  own strip ([Box sets](#box-sets)).

**The editor** (`#collection/late-night/edit`, `#collection/new/library`,
`#playlists/new`, `#playlists/<id>/edit`): a page, not a dialog, so a rule
has the room it needs and a phone gets the whole screen. Its title at
`heading` ("New collection in Movies", "Edit Late Night"), then:

- Name; for a collection, Summary (optional), then **Artwork**: the
  cover at 72px, a line saying what it shows ("A cover made from its
  first films, with its first film’s backdrop.", "A chosen poster, with
  no backdrop.") and **Choose artwork**, the same dialog, whose primary
  reads **Use these**: the choice joins the editor's other changes and is
  written by its Save, and Cancel drops it with the rest.
- **What’s in it**, a segmented choice: *Titles you choose* or *Whatever a
  rule finds*, with a line under it saying what that means.
- **A rule this version of the server can't read** is kept as it is: *Whatever
  a rule finds* stays chosen, and under The rule the [notice its page
  shows](#states) is in the builder's place, with no preview and no line
  under the choice. Save leaves the rule alone. **Give it a new rule** opens
  the builder on a blank one, which Save puts in its place. If the server
  can read the rule again meanwhile, the builder shows it in the notice's
  place, unless a new one was begun. Made a list instead, it's refused: a
  `problem` notice under the choice, in place of its line, in the server's
  words, with the same button, which has focus
  (`?cl=unreadable#collection/calm-evenings/edit/list`).
- **A list another rule uses** can't be made smart, as that rule would find
  nothing: Save is refused with a `problem` notice at the head of The rule, in the
  server's words, naming the smart collections and your own playlists that
  use it and only counting other people's
  (`#collection/holiday-favorites/edit/in-use`).
- **The rule**, under a rule (`line`), headed at `subheading`:
  - *It lists*: the kind (Movies; Shows, Seasons or Episodes in a show
    library; any kind for a playlist).
  - *Titles that match [All | Any] of these*: a small segmented choice
    inside the sentence. Each condition is a row: the field (a select
    grouped The title, People, Dates, Ratings, The copy, **For whoever is
    looking**), how it compares (is, is not, contains, is at least, is in
    the last…), the value (chips for genres, people, labels: "Thriller ×",
    a long one [cut to its line](#long-names), with "or…" to add another; a number and a unit for "in the last 30
    days"; a date; a select), and × to remove it, named for what it
    removes ("Remove: genre is “Thriller”"). Below 681px a condition
    takes two lines, the field and how it compares side by side, then
    the value; All | Any keeps its own width, so "of these" stays on its
    line.
  - **Library**, under The title, is offered for a playlist alone, once the
    profile sees a library holding what the rule lists; its libraries are
    chips, as collections are. One that's been deleted, or that the profile
    no longer sees, is a chip reading "A library that isn’t here", with ×,
    and in words "library is one that isn’t here".
  - A rule listing shows has **Any episode’s release date** and **Latest
    episode’s release date** under Dates, and "newest episode first" and
    "longest without a new episode first" under In order of. Listing
    something else, it goes back to newest first by release date.
  - Between rows, the group's word in a small `well` pill, **and** or
    **or**, so the rule reads down the page as a sentence.
  - **Add a condition** and **Add a group** at each group's foot. A group
    is a box (`line-strong` edge, `radius-md`) on `sunken`, a group inside
    it on `paper`, so nesting reads by its edges and not by an indent that
    phones can't afford; its head is "Match [All | Any] of these" with ×.
    The builder offers three levels; a deeper rule (from Plex, a tool or
    the API, which take eight) is drawn the same, further in.
  - **Conditions about the person looking** (Watch state, Times watched,
    Last watched, Their rating, My List) sit on `tint-soft`, with a line
    under them: "For whoever is looking: each person sees their own." In
    words they read as the viewer: "the person looking hasn’t watched it".
  - *In order of* and **Only the first** (a switch, then the number).
- **The preview**, beside the form from 901px (sticky, `sunken`,
  `radius-lg`): the count in the display face at `heading` ("7 movies for
  Simon", announced politely as it changes), the rule in words in the
  display face, and the first eight posters, "and 12 more". A condition
  with nothing chosen yet is left out of the count, and the preview says
  so ("So far: Genre is left out until chosen."). Where the rule
  has a viewer's condition, "Part of the rule is about the person looking,
  so each person sees their own." and, for administrators, **See it as**,
  a profile picker that recounts as that profile, as What … sees does.
  Below 901px the preview follows the form and the count rides in the
  sticky foot beside Save; under The rule's heading a small `sunken` box
  holds the count and opens to the rule in words, so it's never out of
  reach while building on a phone.
- For a collection, **Show it as a row on**: Home, and the library's home,
  as checkboxes with where each goes.
- The foot: **Make the collection** (or Save) and Cancel.
- **Unsaved changes**: Cancel and the way back leave as they say. Any
  other link away, the browser's Back, searching from the top bar, the bell,
  opening the small player, switching profile or Sign out, with something changed,
  asks first in the usual question ([Confirming before what can't be undone](#confirming-before-what-cant-be-undone)):
  "Leave without saving?", "Your changes to Late Night aren’t saved." (or
  "The new collection isn’t made yet."), Cancel, which has focus and stays,
  and **Leave without saving** in filled danger. Closing or reloading the
  tab asks as the browser does. Autoplay's next title and Play from another
  device ask nothing: they start in the small player, over the page as it is.
  A channel that stops in the small player waits there too, with
  [its sign](#live-tv), until it's opened.
- **Errors**: Save checks first: a missing name on its field; a condition
  with nothing chosen on its row ("Choose a genre, or remove this
  condition."), focus on the first. Then the server checks the rule; what
  it refuses is a `problem` notice at the rule's head in the server's
  words, with the fix when it has one ("No director named “Chris Nolan” is
  in Movies: Director, condition 3." with a link to that row, and **Use
  Christopher Nolan**; `#collection/late-night/edit/check`), and the row
  itself has the danger edge and the same words under it, so a long rule
  never needs searching.
- **Labels** are offered only to administrators (and an account's main
  profile): a member's playlist rule has no Label field, since a child
  mustn't read what labels say ([What a limited profile
  sees](#what-a-limited-profile-sees)).

**Rows on Home and a library's home** (`#rows/home`, `#rows/library`;
administrators): reached from a quiet "Arrange Home’s rows" at Home's
foot and "Arrange the rows on Movies’ home" at Recommended's. A page at
`heading` size with what it means ("The same for everyone, in this order.
A row shows its first 30 titles that the person looking may watch, and a
row left empty for someone isn’t shown to them."), then the list:
Continue Watching, Because you watched, Coming soon, My List and Live TV now first, on `well` with a lock,
"Each person’s own" (the lede says once that these rows follow them); then each collection's row with its
cover, its name as it shows on Home ("Recently Added in Movies" for a
built-in one untouched), its library and kind, Move up, Move down and
**Take off**. **Add a row** (a select of the rest) puts one last. Each
change saves on its own, "Saved" beside it. Recommended shows Continue
Watching (where the library has it), then its rows, each with View
collection.

**Playlists** (`#playlists`, the sidebar's Playlists): one list, each row
a square cover (`clamp(64px, 8vw, 88px)`; four posters in a 2×2 when it
has four, else its first; the empty cover, square, when empty),
the name in the display face at `subheading`, and "5 titles · 7 h 8 min"
("Updates itself · …" with the rule icon for a smart one). **New
playlist** at the head. Empty: "No playlists yet", what a playlist is
("yours alone: films and episodes in the order you choose"), how to add,
and New playlist.

**A playlist's page** (`#playlists/sunday`): [the same top](#the-top-of-a-lists-page)
with a square cover and never a backdrop or a summary: the name, "Your
playlist · 5 titles · 7 h 8 min", Play, Shuffle and More (Rename, Make it
update itself, Delete the playlist). Then its entries as the ordered list,
films and episodes mixed: an episode as its still and "Slow Horses · S5
E5", a film as its poster in the still's width and "2026 · Action &
Adventure"; a show as its poster and how many seasons, playing on from the
profile's next episode. A smart playlist's entries are numbered rows
without Move or Remove, its rule in words in the quiet box above them.

#### The top of a list's page

A collection's, a playlist's and a [box set's](#box-sets) page start with the
same top section (`ListHead`, and `boshListHead` in the mockup). From the top:

- **Out of date**, when the page couldn't be refreshed: the `trouble`
  notice, above everything else.
- **The way back**: the plain back link every page uses or, with a
  backdrop, on its `night` pill at the banner's top left. The banner is
  the page's width, 2.7:1 and at most 44 % of the window's height; 16:9
  on a phone; `radius-lg` (`radius-md` on a phone) on `forest`. A picture
  that doesn't load leaves the plain back link.
- **The head**: the cover (`clamp(112px, 15vw, 200px)`, `shadow-md`)
  beside the name at `title`, a facts line (tabular) and the summary
  (`lg`, 60ch). Under a banner it sits inset, the cover over the banner's
  foot by 40px (28px on a phone) with a `paper` edge.
- **The quiet box**: `sunken` with a `line` edge, `sm`, the icon in
  `primary-soft`, its first words bold: a rule in words, what keeps the
  list, or that it's hidden.
- **The actions**: **Play** (filled, `primary`), then the page's own,
  quiet. With nothing to play, Play is dimmed and pressing it says why.
  What an action did is said in a line under them.

On a TV or with a controller, the page starts on Play once its list has
loaded, or on the way back when there's nothing to play. Someone who has
already moved stays where they are. **Loading** is the same shape in
skeletons, the way back included. While a collection's new sort loads, the
order before stays, dimmed, and Sort keeps focus.

#### Choosing a collection's artwork

The work's **Choose artwork** ([Saving in a dialog](#saving-in-a-dialog)),
for a collection (administrators; not on a TV), reached from three
places: the collection's More, its card's ⋯ in a grid or shelf, and the
editor's Artwork (`?art=poster#collection/oscar-nights`). A wide dialog,
"Choose artwork", one line, "Without a choice, Bosh makes them from Oscar
Nights’ first films.", then **Poster** and **Backdrop** tabs, each a grid
of tiles with a radio (posters at 2:3, backdrops at 16:9), the one shown
now checked:

- **Automatic** first, its tile the automatic cover itself (or the first
  film's backdrop): "Its first films’ posters, kept up to date".
- **Your choice**, "Shown now", when the picture chosen is none of the
  others (one uploaded or fetched before).
- **From Plex**, with its size, when the move brought one
  (`?art=poster#collection/holiday-favorites`).
- **Its films' pictures**: the posters (or backdrops) of its first eight,
  each named by its film, "Its film’s poster".
- **Add a picture**, "From this computer · JPEG, PNG or WebP": the file
  picker; the picture becomes a tile, checked.
- **From a link**, "A picture on the web": the tile opens a field under
  the grid (on `sunken`), "A link to the picture", with **Fetch it** and
  "Bosh keeps its own copy, so the picture stays if the link goes."
  (`?art=link`). Fetched, it becomes a tile, checked, and the field
  closes, its focus going to From a link. One that isn't a picture says so
  on the field, which takes focus: "That link isn’t a picture Bosh can read.
  Use a link that ends in the picture itself: JPEG, PNG or WebP."
  (`?art=linkerror`).
- On Backdrop, **None**, "The plain head", after Automatic.

One picture is added at a time, for either side, and never while a choice
is saved: until it's here or refused, the tiles, Fetch it and Save (or Use
these) are off, as is a box set's Show this box set. Add a picture and From
a link then look off (60%), but for their hints, and the other side's Add a
picture says why in place of its own: "Waiting for the poster you’re
adding" (`?art=adding`, Backdrop). One on its way counts as a change, so closing the dialog asks first.

Once it's here a screen reader hears "Fetched. It’s chosen; Save to use
it.", or "Added." for one from this computer; from the editor, "press Use
these to use it."; in a box set's editor, "It’s chosen, and being saved.";
and "It’s chosen, as it was before." when that leaves nothing to save. The
same picture added again keeps its one tile, named for how it came last.
Adding another to the same side clears what was wrong with the last.

Save is disabled until something changes; Cancel and the rest back out
as every dialog does, asking first with changes ("Your changes to Oscar
Nights’ artwork aren’t saved."). After Save the dialog closes, focus goes
back to More (or to the card whose ⋯ opened it) and the page says quietly what changed: "Saved." then, for the
poster, "This poster shows for everyone." or "Bosh makes the cover from
its first films again.", and for the backdrop, "This backdrop shows for
everyone.", "Bosh uses its first film’s backdrop again." or "The page
shows no backdrop." (None chosen, or Automatic with no film's backdrop to
take); both when both change. Backing out from a card's ⋯ returns focus
to that card's ⋯ too. Uploads and
fetched pictures are kept by the server, so a chosen poster or backdrop
is in every [backup](specs/ops.md#backups) and survives its link
going.

Its card's ⋯, for everyone, is in [Adding to a playlist](#adding-to-a-playlist) › From a card.

#### Reordering a list

The queue's rows ([The queue](#the-queue)) on paper: a grip, the number
(tabular, `muted`), the picture, the title and its line, then Move up,
Move down and Remove as 36px round buttons. The row's picture and title
are **Play**. On a desk the buttons show on the row pointed at or holding
focus; with a touch screen the grip goes (nothing drags) and the buttons
are 44px; on phones one **⋯** per row swaps them in over the row's end.
The first's Move up and the last's Move down are disabled, not hidden.
Removing says so in the page's note with **Undo**, and focus moves to the
next row; moving is said to screen readers ("Moved to 3 of 5.") and focus
stays on the button, in its new row. On a TV the buttons show on the row
with focus, which is tinted.

#### Adding to a playlist

- **From a work's page**: More holds **Add to a playlist** ("In Family
  Night and 1 more", or "Yours alone, in the order you choose"), after
  Play next and Add to queue; for administrators, **Add to a collection**
  ("Everyone sees it") under it.
- **From a card**: every card in a shelf or grid (a film's, a show's, a
  collection's or a box set's) and every playlist's row has a **⋯**, for
  everyone. On a card it sits on the caption line, beside the title and
  year: off the art, whose top corners are the badges' (36px, `ink-soft`
  on nothing, `well` on hover; on hover and focus, and always, at 44px,
  on a touch screen); on a playlist's row, at its end. It isn't a tab
  stop of its own, or a grid would have twice as many: the context-menu
  key or Shift+F10 on a card opens it, as a long-press does, and a screen
  reader reaches it as a button. Backing out returns focus to it. It
  opens the card's menu, in full: under the ⋯, its end at the ⋯'s end,
  when the whole menu fits there; otherwise beside the card, on its right
  (its left in the last column, or where the right has no room), its top
  level with the caption line and slid up only as far as the menu needs,
  over the neighboring cards but never its own; above the caption line
  only when neither side has room. The sidebar counts as no room: a menu
  never covers it. It scrolls within itself only where it fits nowhere,
  as in a very short window. A second level beside the card keeps
  its side, re-fitted up and down; one too tall to fit whole under the ⋯
  is placed again, as the first level is. Once a level has settled it keeps
  its place, scrolling rather than move if a note makes it taller. In a
  right-to-left language the left side comes first. On a
  playlist's row the row is the caption line: the menu opens under or
  over the row, never beside it. **A card's ⋯ holds what its page's More holds,
  with the administrators' items behind Manage, but for Change the order,
  which needs the page to see the order.** Two items open a second
  level inside the menu, ending in a chevron: **Rate**, the page's five
  stars ("Rated 4½" once rated), which goes back to the menu once a star
  is chosen; and **Manage**, after a rule with a pencil, for administrators
  only, holding the page's "For administrators" items in its order. A level
  has a back step named for the card at its top (Escape too), which returns
  focus to the item that opened it; on phones it's the
  same sheet. Its dialogs open over the grid, and closing one returns
  focus to the ⋯; the card changes in place (a new poster, or its new
  title, at once). A limited profile's menu leaves out what its page leaves out:
  - **A film**: Play next and Add to queue while something plays, Play or
    Resume, My List, Rate, Add to a playlist (and Add to a collection for
    administrators), Mark as watched (not for a limited profile), then
    Manage: Fix the match, Edit details, Choose artwork, Scan its folder.
    An administrator's has 7 items, Manage last; a member's 5.
  - **A show**: the same, Mark all as watched in its place, and Follow;
    Manage adds Episode order after Fix the match. Chosen from a card it
    opens over the grid as the others do; its "Bosh is numbering its
    seasons and episodes again" is said, as nothing on a grid is
    renumbered.
  - **A work shown as a placeholder** (waiting for a match, its details on
    the way, or just found): what its page has, Play (Play episode 1 for a
    show) and My List; Manage holds Choose the match (while it waits) and
    Scan its folder.
  - **A collection**: Play and Shuffle; Manage holds Edit (or Edit the
    rule), **Show as a row on Home** and **on its library's home** (each a
    check with where it sits; the menu stays open and its foot says it as
    the page's note does, with Undo and Arrange the rows), **Choose artwork** and **Delete the
    collection**. Delete asks the page's question over the grid; once done,
    the card leaves the grid, focus moves to the next card (the one before
    if it was last; with none left, Clear the search, the empty state's New collection, else the page's heading) and "Deleted" with its name is said. As on the page, there's no
    Undo.
  - **A box set**: Play, from the first film here the person hasn't
    watched, named as on its page; Manage holds Edit, where its poster and
    backdrop are chosen. No Shuffle.
  - **A playlist**: Play, Shuffle (with two or more), and Rename (Edit
    the rule for a smart one), as its page's More: they're the owner's,
    not administrators', so there's no Manage.
  A collection's, box set's or playlist's page has no Play next or Add to
  queue, so their menus don't either. A watcher's collection with nothing
  in it for them has no ⋯. A TV has none: OK opens the page, where More is.
- **From the player**: the queue's Now playing row has **Add to a
  playlist** (a list with a plus); Up next's head adds **Save as a
  playlist** beside Shuffle and Clear, with two or more, which names it
  ("Up next, Friday") and leaves the queue as it is.
- **The picker** is a menu (a sheet on phones), "Add to a playlist" and
  the title, then the profile's playlists, each a checkbox row with its
  cover and count, ticked where it's in already: a tick adds it at the
  end, an untick takes it out, at once, said in the picker's foot ("Added
  to Family Night, as number 6."). Smart playlists aren't offered. Under
  them, **A new playlist**: a name and **Make it**, which makes one with
  the title in it; an empty name or one already used is said on the field.
  From the player it's drawn on night, as the player's menus are.

#### Collections and playlists for a limited profile

A collection is its library's: a profile sees a library's collections only
where it sees the library, holding only the works it may see, so Kids
sees Kids Movies' collections and never Movies'. A collection left with
nothing it may see isn't listed for it, and its address answers **Nothing
here**, as a work it can't see does; a row on Home left empty isn't shown.
No limited profile reads how a collection is made, or a label. Its
playlists are its own, made and ordered as anyone's; a playlist entry its
limits later hide drops out of the list and its count.

#### States

- **Loading**: [the top's skeleton](#the-top-of-a-lists-page) and the grid's
  (`?cl=loading#collection/late-night`); a grid for the tab;
  rows for Playlists.
- **Out of date**: the `trouble` notice above the page ("This page
  couldn’t be brought up to date.", the server's words, Retry;
  `?cl=error`).
- **Empty**, each saying why and the one useful action:
  - No collections: administrators, "No collections in Movies yet" with
    what one is and New collection; others, "No collections here yet …
    Simon, who runs this server, makes them." (`?cl=nocollections`).
  - A search that finds nothing: "No collection’s name has “zebra” in
    it." in the grid's place, with **Clear the search**, which puts the
    cursor back in the field (`?cl=many#library/collections`, then type).
    A search that fails is the `problem` notice with Try again.
  - A rule that finds nothing (administrators): "Nothing matches this rule
    yet", Edit the rule.
  - **Nothing here for this profile**: a collection different for each
    person that leaves this one nothing, "You’ve watched everything in Top
    Unwatched", "It fills again as new films arrive", and Browse Movies
    (`#collection/top-unwatched`, as Alex). It isn't an error and doesn't
    say anything about the rule.
  - A playlist with nothing in it: "Nothing in Family Night yet" and how
    to add; a smart one, "Nothing matches right now".
- **A rule this version of the server can't read** (a newer version wrote
  it, and the server went back): the page isn't drawn as empty. A `trouble`
  notice with the alert icon takes the list's place, "**This version of
  the server can’t read this rule.** Update the server, or give it a new
  rule.", with **Give it a new rule**, which opens the editor on a blank
  one (`?cl=unreadable#collection/calm-evenings`, `#playlists/quiet-nights`).
  The facts line still says it's smart ("Smart · 0 films", "Your playlist ·
  Updates itself · 0 titles"). A TV, which edits none, shows the notice
  without the button. A collection's is for administrators: to anyone else
  it holds nothing, so it isn't listed and its page is "Nothing here".
- **TV**: the collection and playlist pages at the TV's sizes, Play first
  with focus, no card menus and no editing (the rule builder and Rows are
  for a desk or a phone); the ordered list's buttons only on the row with
  focus.

### Box sets

A film series as TMDB lists it ([catalog.md](specs/catalog.md#box-sets)):
its films and their order are TMDB's, so nobody makes, fills or orders
one. It isn't a collection: the Collections tab, Home's rows and "In
collections" never show one. Drawn in `box-sets.js` and `box-sets.css`
(**Mockup states → Box sets**).

**The name** is TMDB's as given, "Collection" and all ("The Hunger Games
Collection").

**The cover** is a collection's card, drawn exactly as one is, with
nothing behind it ([A collection's cover](#collections-and-playlists)):
1. the poster an administrator chose;
2. else the set's own poster from TMDB, where a collection has one brought
   from Plex;
3. else the automatic cover from its films here that the person may see:
   four whole posters, or one film's on its own blur.

No lettering is drawn over it: a set's poster carries its own title, as a
film's does (the mockup's stock pictures are lettered with the name to
stand in for one). What keeps it from reading as a film is where it is and
what's under it: the Box sets tab holds only box sets, search heads them
**Box sets**, and the line under each says "2 of 6 films". Empty (rare: a
set is listed only from two films) it gets the empty cover.

**A movie library's Box sets tab** (`#library/box-sets`), after
Collections in the section links; a show library has none. One grid of
covers, A to Z without "The", each with its name and how many: "2 of 6
films", the films here of those TMDB lists. A set is listed when the
library has two of its films; one with a single film here shows only on
that film's page. Administrators see hidden sets under a rule at the foot,
headed **Hidden**, their covers in grayscale at three quarters and "2 of
5 films" under them (`?bs=hidden`); nobody
else sees them anywhere. Empty:
"No box sets in Movies yet", "When Movies has two films of a series,
they're gathered here.", and Browse Movies (`?bs=none`).

**A box set's page** (`#box-set/hunger-games`): a collection's page
([Collections and playlists](#collections-and-playlists)) without what
people make.

- **The top**, [as every list's page has it](#the-top-of-a-lists-page):
  its backdrop (the one an administrator chose, else the set's own from
  TMDB, else its first film's here), with "← Movies’ box sets" on it.
  With None chosen, the plain back link. (`#box-set/toy-story` has no TMDB
  poster or backdrop: its cover is the automatic one, its banner its
  film's backdrop.)
- Its facts are "2 of 6 films · 2012–2026 · 5 h": the years TMDB's films
  span, the running time of those here. The summary is TMDB's. **Play**
  starts at the first film here the person hasn't watched, and
  names it, by its own title without the series' name, once they've
  watched one before it ("Play Catching Fire"), the queue going on
  through the rest in order; **Edit** (quiet, a pencil) for
  administrators, not on a TV. No Shuffle and no Sort: a series has one
  order.
- **The films**, every one TMDB lists, in release order, a numbered list
  (`ol`) laid out as the grid. A film here is its poster, title, and the
  year, with "Watched" where the person has seen it; it opens its page. A
  film the server doesn't have is an empty frame (a dashed `line-strong`
  edge on `well`, the film mark in `faint` at its middle), its title and
  "2013 · Not here" in `muted`: Bosh fetches no pictures for films it
  doesn't have. It isn't a link and has no hover or menu; it reads as
  "Catching Fire, 2013, not on this server". The frame and the words both
  say it, so it never rests on color.
- A hidden set (administrators only) says so in the quiet box under the
  summary: **Hidden**, "Nobody else sees it.", and **Show it again**, which opens the editor
  (`?bs=hidden#box-set/home-alone`).

**On a film's page** (`#title/film-521035514`): "Part of **The Hunger
Games Collection**" right under the details, the first row, above the
cast, at the row heading's size, the set's name a link to its page, and "2 of 6 films"
beside it in `muted`. Under it, a shelf of the films here only, in release
order, smaller than a library's (`clamp(112px, 11vw, 150px)`): this film
outlined in `primary-soft` with "2012 · This film" in `primary-strong`,
not a link (`aria-current="page"`); the others open their pages. When
it's the only film of the set here, the heading line stands alone,
closer to the details (32px), "Part of Toy Story Collection · 1 of 5
films", and opens the page with the rest as missing
(`#title/film-6791110621`). A hidden set shows nothing.

**The editor** (`#box-set/hunger-games/edit`; administrators, not on a
TV): a page like a collection's editor, its title at `heading` ("Edit The
Hunger Games Collection"), one line, "Its films and their order follow
TMDB.", then three parts under rules, each saving on its own with
"Saved" by its heading ([Saving on its own](#saving-on-its-own)):

- **Poster**: a collection's Choose artwork tiles, on the page: the set's
  own poster, "From TMDB · Its own poster", first where TMDB has one;
  "Automatic · Its films’ posters, kept up to date" (the automatic cover);
  each film here's poster; Add a picture. Choosing one saves it.
- **Backdrop**: the same, as a collection's: "From TMDB · Its own
  backdrop" where TMDB has one; "Automatic · Its first film’s, kept up to
  date"; **None** ("The plain head"); Add a picture.
- **Who sees it**: the switch **Show this box set**, on unless hidden.
  Under it, "When it’s off, nobody sees it. Its films stay." Hiding isn't
  asked about first: the same switch brings it back.

Nothing else is edited: not its name, summary, films or order.

**Search** lists box sets as their own kind, "Box sets" after Collections
in the kinds, each with its cover and count (`#search/home`).

#### Box sets for a limited profile

A box set shows to a profile only through the films it may see. A profile
that sees the whole server reads "2 of 6 films" and the films that aren't
here, as empty frames. A profile with any limit (on libraries, age or
labels, a library limit included) reads only the films it may watch: "2
films", no missing ones and no "of" (`#box-set/home-alone` as Kids). A
film its limits hide and a film the server doesn't have are alike to it:
neither is shown or counted. Showing the missing ones would put titles a
limit exists to keep away in front of a child (the server can't check a
missing film's rating or labels), and showing them while leaving hidden
ones out would let the gaps in TMDB's list tell which films the server
keeps from them. The tab lists a set with two films the profile may see in
that library; the strip on a film's page needs another film it may see; a
set with none answers **Nothing here** at its address.

#### Box set states

- **Loading**: a collection's skeleton for the page (`?bs=loading`); a
  grid of poster skeletons for the tab.
- **Out of date**: the `trouble` notice, as on a collection's page.
- **TV**: the page at the TV's sizes, Play first with focus; the films
  not here aren't focusable; no Edit, and the Hidden shelf isn't drawn.

### Requests

Asking for a film or show that isn't here, following it until it's ready,
and, under the profile's requests, rows of titles that aren't here to
request
([automation.md](specs/automation.md#phase-7-requests-through-radarr-and-sonarr),
[catalog.md](specs/catalog.md#requests-rows)). Designed in RQ1, built in
phase 7; Discover, designed in RQ1 and built in RQ6, was split in RQ9:
its rows of titles that aren't here became Requests' rows, its rows of
what's here Home's Because you watched and Coming soon
([Shelf and grid](#shelf-and-grid)), and the rest went. No approvals,
which come in phase 8. Script `requests.js`, styles `requests.css`. The
mock's **Requests (RQ1, RQ9, RQ12)** group links every state below, sets Dune:
Part Two's request to each state, and has See it as Alex (may request,
sees only their own requests), Kids (limited) and Simon. `?rq=off` is a
server with no Radarr or Sonarr, `?rq=radarr` one with only Radarr,
`?rq=trouble` one whose Radarr can't be reached, `?rq=failing` one whose
Radarr is busy or failing, `?rq=empty` one with no
requests; `?lists=none` TMDB's lists not fetched yet, `?lists=thin` only
one row with a line's worth, `?lists=done` every title on them here or
requested, `?lists=slow` a See all still loading, `?tmdb=off` no TMDB
connection. Posters of
titles that aren't here are the mockup's stock pictures, lettered with
the title; Coming to cinemas' films and their dates are made up.

Who meets what: requesting needs a Radarr or Sonarr connection and a profile
whose Wanting limit lets it request; titles that aren't here are only for a
profile that sees the whole server (Robin and Kids meet none). A missing
season of a show the profile sees is the exception: any profile that may
request sees its Request.

- **The Request button**, one control in two sizes:
  - *On a page* (`.action.rq-ask`, the hero's secondary action on the art):
    a circle-plus icon and **Request**. Where there's a choice to make (a
    show, or more than one library a film could go to) it carries a caret
    and opens a popover (`.rq-menu`, the More menu's surface) holding a
    small form: **Which episodes** (All of it, "Every season, and new ones
    as they come"; Only what's still to come, "From the next episode on";
    Some seasons, with a checkbox each, the latest ticked, offered only
    with more than one season) and **Add it to** (the libraries, as
    radios, only with more than one), then **Request** (primary) and
    Cancel. Opening it focuses the chosen option, not Request, so a
    second press doesn't send a choice unseen; on a TV it's a panel in
    the middle of the screen, as Download's menu is. With no choice, Request asks at once and a live region says
    "Requested Arrival."
  - *On a card* (`.rq-small`, under the title and year): a 32px outlined
    pill, 44px on touch screens, with the same icon and **Request**, its
    name "Request Arrival"; a show's opens the same popover.
  - *Not offered*: with no connection for the title's kind (a show with
    only Radarr), for a profile that may not request, or with no library
    to put it in, the control isn't drawn at all; the title keeps its
    "Not here". An administrator sees **Add Sonarr** in its place, to
    Automation's form.
  - *Radarr or Sonarr can't take it*: nothing is requested, and what's said
    names it for whoever asked, without its address: "Radarr can't be
    reached. Try again later.", or, busy or failing, "Radarr answered, but
    it's having trouble. Try again in a moment."
- **Its states**, the same words everywhere, each with an icon:
  Requested (`clock`; "Out December 18" for a title not out yet, "As each
  one airs" for coming episodes, and for a whole show or its seasons unless
  something out of what they name isn't here; otherwise "Waiting for a
  copy"), Looking
  for a copy (`search`), On its way · 42% (an arrow into a frame; "About
  25 min left"), Adding to Movies ("Almost ready"), Ready to watch
  (`check`), Not here (`request`; it came, and was deleted since), Partly
  here (`request`; some of it was), Can't play right now (`alert`; its
  files can't be reached for now, as its page says), Couldn't get it
  (`alert`, `danger`, with why: administrators
  get Radarr's or Sonarr's words, "Radarr found no copy that fits its
  HD-1080p profile.", everyone else what they mean, "No copy turned up in
  the quality this server takes."). "On its way", not
  "Downloading", so it isn't taken for [offline downloads](#downloads).
  - *On a page* (`.rq-status`, in place of Request, on a row of its own so
    My List keeps its place under it): the state's line in
    `lg` weight 500, a progress bar while it's on its way (a 4px track,
    the fill `spring` on the art and `primary` on a phone's page) or a slow
    sweep while it's looked for or added (a held segment under reduced
    motion), then a quiet line: the sub-line, what was asked
    ("Season 3"), who asked ("Requested by Simon and you"), and the library
    when there's more than one. Couldn't get it adds **Request again**.
    **Remove request** sits beside My List as a secondary action, for the
    one who asked or an administrator; a member who shares the want is
    only taken off it, and the want goes with the last who asked.
  - *On a card* (`.rq-line`): the icon and the state's words in `sm`,
    toned (`ink-soft` while it waits, `primary-strong` on its way or ready,
    `danger` failed), and a 4px progress line along the poster's foot while
    it's on its way. One line, cut short if need be; being added reads
    "Almost ready" on a card.
- **A title that isn't here** (`index.html#tmdb/<id>`; `tm-dune-2`,
  `tm-arrival`, `tm-shogun`, `tm-past-lives`, `tm-dune-3`): a work's page
  without the library. The hero is the poster blurred behind (the
  [fallback](#title-logos) a work without a backdrop gets) with the sharp
  poster at its right; the title, facts ("2016 · Film · Not here", a
  show's seasons, "Out December 18"), the overview, then Request or its
  state (a show's names only who made the request, as [a season's
  box](#requests) does), My List and Remove request; no Play, Picture and sound or Cast &
  crew. Once requested, its back link goes to the library it's going to.
  Phones: the poster at 106px stands in the band, centered above the title
  and facts (beside it, a long title was cut short); the actions and
  overview under the band, as on a work's page. For a profile that doesn't see
  titles that aren't here, the address answers Nothing here.
- **Where it's met**:
  - *A show's missing seasons* (`#show/show-silo/season-2`, `season-3`):
    a season tile with episodes missing carries a small mark under its
    name ("Partly here", or the request's state), a season with none here
    reads "Not here" and its tile goes gray. Its panel adds a box after the
    season bar: "2 episodes aren't here" with **Request season 2**
    (primary: the box's one action), or the request's state as on a page
    (its words, its bar, then the sub-line, what was asked and who made it),
    **Request again** (primary) once it failed, and Remove request. The state
    and Remove request are the whole request's, so what was asked is said when
    it's more than that season ("Every season, with specials"). Who made it
    is named alone: others who share some of its episodes may not have asked
    for the rest, and All requests names them. All this is
    said once there and not again on each missing episode, nor in the season
    bar's line above it, which keeps "1 not in the library" only where there's
    no box. The hero adds a quiet Request whose popover lists
    the seasons with episodes missing, and "Everything that isn't here"
    when more than one is. A season that came for a request and has gone
    since reads as one not asked for. With only some of it gone, and the
    rest on its way, the box keeps the state and adds **Request season 2**
    before Remove request. The hero lists both, without "Only what's still to
    come" where the person's request follows the show. Its choice goes to one
    library, so a season that was asked for into another is requested only from
    its own box
    (`?rq=gone#show/show-silo/season-2`). Specials with episodes missing get
    the box too, with **Request specials**, even with the whole show asked for (which
    leaves them out); their tile is marked only once they're asked for, and
    the hero's Request doesn't offer them (`#show/show-ted-lasso/season-0`).
    Tabs without posters widen as the marks arrive: the chosen one stays in
    view, unless the person has scrolled the row or moved focus to another
    tab. Another tab chosen, or a phone turned, brings the chosen one back;
    it also stays in view while a remote or the keyboard is on it.
  - *A box set's missing films* (`#box-set/hunger-games`): the empty
    frames stay; Request (or the state) sits under the title and year.
    Once requested, the state takes Request's focus (it isn't announced
    as well), so a keyboard or remote isn't sent back to the page's top.
  - *A person's other work* (`#person/jennifer-lawrence`): a **Not here**
    section after their work in the libraries, as the same grid, with
    Request on each.
  - *More like this* (`#title/film-521035514`): titles that aren't here
    take their place in the row by TMDB's order, "2014 · Not here" under
    each, with Request.
  - *My List* (`#my-list`): a title that isn't here keeps its card, marked
    and with Request, until it arrives and becomes the work.
  - *Search*: see **Search everywhere** below.
  - *Requests' rows*: [below](#requests).
  Plain posters mean here; "Not here" and Request mark the rest. Cards
  that aren't here open the title's page, never a library's.
- **Search everywhere** (`#search/hunger`, `#search/hunger/everywhere`,
  `#search/dune`): below the libraries' results, a hairline, **Search
  everywhere** (secondary) and "Films and shows that aren't here, to
  request" in `muted`. Pressed, the address gains `/everywhere` and a
  **Not here** section follows the libraries' own, its count ("6 titles")
  in `muted`, as posters with Request; with nothing here the
  count line reads "None here · 2 elsewhere", and with nothing elsewhere
  either, one line says so. With no match here, the empty state leads
  with **Search everywhere** (primary) and Edit search follows. Only for a profile that sees titles that aren't here.
- **Requests** (`#requests`, `?rq=done`, `?rq=empty`): the page icon and
  title, then (RQ9) **Your requests**, the profile's own as one row of
  cards in the shape of the rows to request under it, its heading's
  **All requests** link as Home's "All of My List". Couldn't get first,
  then on the way, then ready and not yet watched, then what has been
  deleted since it came; Following and watched
  requests stay off it, though a Following one that couldn't be got is on it. Each card's state sits at its foot: a 4px bar
  in `spring` along the poster's foot and "On its way · 42%" while it
  comes, "Requested" or "Looking for a copy" (`clock`, `search`), a
  small outlined **Play** once ready, a small **Request**, as on the rows
  below, once it has been deleted (its caption adds "Not here", or "Partly
  here" beside Play with only some of it gone: `?rq=gone`), "Can't play
  right now" with neither, and "Couldn't get it" in `danger`
  with `alert`, underlined, which opens All requests at its line
  (`#requests/all/<id>`): the line in view, focused, tinted `well` for a
  moment (held still under reduced motion). The state line is as tall as
  Play, so a row's states sit on one line. Then the rows to request (below). With
  nothing in progress (`?rq=done`) the row goes, the page opens on
  Trending this week, and a small secondary **All requests** button
  (the page's icon and words) sits at the right of the head while
  there are any requests to list. A member who may not request (in the
  mockup, Robin) sees the row and its link only; with nothing on it,
  "Nothing on its way" and **All requests**. Empty, with no rows under
  it either: "Nothing requested yet", "Search for a film or show to
  request it." and **Search**; with no TMDB connection
  (`?rq=empty&tmdb=off`), an administrator gets "Films and shows to
  request come from TMDB, which needs a key." and Go to Connections, a
  member the line about missing seasons (none with no Sonarr). RQ1 and
  RQ7 led to Discover. A profile that may not request gets Nothing here,
  unless it has requests it made while it could: the page and its entry
  stay while it does.
- **All requests** (`#requests/all`, `#requests/all/everyone`; RQ9, what
  Requests held before): "← Requests", the title "All requests" (no
  icon: it's a page under Requests, which stays highlighted in the
  navigation), then, for administrators, a segmented **Yours ·
  Everyone's** with counts. Groups, each a `subheading` with its count:
  Couldn't get, On the way, Ready to watch, Not here (it came, and was
  deleted since) and Following, a whole show
  or its coming episodes; each newest first, every request shown. A
  request the profile has watched leaves Yours (in the mockup, Project
  Hail Mary); on Everyone's it stays, its line ending "· Watched"
  ("Watched by you" when more than one asked). A row is a 56px poster,
  the title and year, what and where ("Season 2 · For TV Shows"), who and
  when ("Requested by Simon and you, 2 hours ago"), the state with its
  bar (under Ready to watch, only since when, "Since 4 days ago", as the
  heading says the rest; "Partly here · Since 4 days ago" with some of it
  gone; "Can't play right now" alone), and the actions (Play once ready,
  Request for what has gone, Request again when it failed, Remove), in a column wide enough for Request again and
  Remove so the states line up from group to group. One ready to watch has
  Remove only when it's followed, or the profile may not request or its
  limits keep some titles from it. The whole row opens
  the title; on touch screens its buttons are 44px. Remove is immediate,
  announced, with no confirmation: asking again undoes it. Why Request
  again or Remove didn't go through is said in `danger` under the buttons,
  as under Request on a title's page. Under 860px
  the row stacks: poster and words, then the state, then the actions.
  Empty: "Nothing requested yet" (Everyone's:
  "Nobody has requested anything") and Go to Requests. Other people's
  requests that couldn't be got are under [Needs attention](#needs-attention), "Couldn't get Past Lives"
  (`alert`) with who asked and when, opening Everyone's at its line.
- **Settings → Automation** (`#settings/automation`), in Media after Live
  TV, listed once a connection exists or while the first is added; its
  line "What fetches requested films and shows, and where they go.":
  - *Radarr and Sonarr*: a row each, the kind's icon in a 40px `well`
    square, the name and a health pill (Connected; Needs a look in
    `caution`, when it reports a problem or answers that it's busy or
    failing, `?rq=failing`; "Can't reach it" in `danger`, or "Key refused"
    when Radarr answers but refuses the key, `?rq=refused`), the address and root folder
    in `mono`, what's wrong in a line under them (why, in the same words a
    failed Test gives, "Radarr reports a problem. Its System → Status says
    what." for its own problems, "Requests for films wait until it
    answers." when it can't be reached, and "Radarr answered, but it's
    having trouble. Requests for films wait until it's working." when it's
    busy or failing), and **Edit**. Then **Add Radarr** and **Add Sonarr** (quiet once
    one of the kind exists). Can't reach it also appears under
    [Needs attention](#needs-attention).
  - *Where requests go*: each library that can take requests, with its
    connection and root folder ("Radarr · /kids"), "Takes no requests" or
    "Needs Radarr" when it has none, "Requests wait for Radarr" in `danger`
    while it can't be reached (`caution` while it's busy or failing), and
    **Change**, a dialog titled "Where requests for Kids Movies go" with two selects
    [saving in a dialog](#saving-in-a-dialog): **Send requests to** (Takes
    no requests, or a connection of its kind) and **Root folder** ("The
    connection's own (/movies)", or one of its folders), with "Choose the
    folder that is one of the library's, whatever Radarr or Sonarr calls
    it, so what arrives is found." under it.
  - *Adding or editing* (`#settings/automation/new/radarr`,
    `#settings/automation/radarr`): a page. Name (the service's, or
    "Radarr 2" and on, apart from those there), Address, API key (with
    Show, and "In Radarr's Settings → General." under it), then **Test**.
    Untested (`#settings/automation/new/radarr`, and again once the address
    or key changes), there's no answer line, no Quality or Root folder,
    and **Add Radarr** is disabled. Tested, a line says what it found
    ("Radarr 5.14 answered."), or why not ("Radarr answered, but refused
    the key. Copy it again from Radarr's Settings → General.", or "Radarr
    answered, but it's having trouble. Try again in a moment.", which marks
    no field); only then
    do Quality and Root folder appear, as selects filled from Radarr, and
    **Add Radarr** is enabled. Test keeps nothing: only **Add Radarr**
    makes the connection, so **Cancel**, or leaving the page any other
    way, leaves nothing behind. Added, it takes the requests of each
    library of its kind that has nowhere to send them, and Automation says
    "Added Radarr." Editing adds **Remove Radarr…** (quiet danger), which [asks
    first](#confirming-before-what-cant-be-undone): "Requests for films
    sent to it stay there; new ones can't be made until another takes
    its place."
  - *Webhook* (editing, after the form): "Add this address in Radarr's
    Settings → Connect as a webhook, so Bosh hears at once when something
    is grabbed or imported.", the address in `mono` on a `well` (the
    server's own on Radarr's network, "http://192.168.1.10:2674/api/v1/…",
    never the browser's, which may be a domain or this computer Radarr
    can't reach; the browser's only where the server can't tell), **Copy**
    ("Copied."), and **Make a new address** (quiet), which asks first:
    "Make a new webhook address?", the old one stopping at once.
  - *Before the first*: Connections (`?rq=off#settings/connections`) has a
    **Radarr and Sonarr** section, "Let people request films and shows
    that aren't here.", with Add Radarr and Add Sonarr; once one exists it
    links to Automation instead.
- **Requests' rows** (`#requests`, `?rq=empty#requests`,
  `?lists=thin#requests`, `?lists=none#requests`; RQ9), under Your
  requests, for a profile that may request titles that aren't here:
  Trending this week, Popular, Coming to cinemas and More like what you
  requested, as Home's shelves (a `subheading`, the arrows, a row that
  scrolls), each heading's **See all** (RQ12) as Home's "All of My
  List", only when the row's list holds more than the row shows
  (decided by the owner, #675; the mock's rows hold 7, so Coming to
  cinemas, which has no more, has none). Every card is a title that isn't here,
  the "not here" card above with Request but without its "Not here",
  which every card on the page would repeat: the poster, the title and
  the year, or, on Coming to cinemas, the year and the date it's out
  ("2026 · Out December 4"). Request keeps to the card's foot, so a
  title on two lines doesn't push its pill below its neighbors'. The
  page's own stay at the top: Your requests first, as they need a
  decision or a look, then the rows. No heading over the rows and no lede:
  each row's title says what it is, and the rows are a region named "To
  request" for screen readers.
  A title requested from a row keeps its card, its Request turned to
  the state, until the page is opened again; the request joins Your requests
  above at once (the row appearing if it wasn't there, and the page
  scrolling by as much, so the card stays under the pointer). Only titles of a kind a library takes requests
  for: with only Radarr (`?rq=radarr#requests`) the rows hold no shows. With
  nothing in progress the page leads with the rows; with a short day only the rows with six cards show
  (`?lists=thin`); with none (lists not fetched yet, `?lists=none`) the
  page is Your requests alone, or its empty state. Never for a limited profile or one that may not request: as Alex,
  Requests has rows; as Kids, no Requests at all.
- **See all** (`#requests/list/<kind>`, `?lists=done`, `?tmdb=off`,
  `?lists=slow`; RQ12, after the owner compared Pley's Discover; its
  taste calls decided by the owner in #675: no count in the title or
  the link, Search as the empty state's action, no lede and no icon,
  Request a TV stop of its own, and every list's posters fetched ahead): a
  row's whole list as a grid, up to 100 titles (60 of More like what you
  requested). "← Requests", then the row's title as the page's (no icon,
  no count and no lede: it's a page under Requests, which stays
  highlighted in the navigation, as All requests), then the library
  grid of the same cards as the row: the poster, the title and the year
  (on Coming to cinemas, "2026 · Out December 4"), and Request at each
  card's foot, so a line of the grid lines up as a row does. In the
  list's own order: nothing moved back for leading a row above, and
  Coming to cinemas soonest first. A title requested there keeps its
  card, its Request turned to the state, until the page is opened
  again; its label then says the state, so the request isn't announced
  as well. Loading: the back link, a title bone and the grid's cards as
  bones: each poster, its title's and year's lines, and Request's pill
  at its height, so nothing moves as the list arrives. Nothing left (`?lists=done`, also a list of a kind nothing takes
  requests for, or More like what you requested before any request):
  "Nothing to request", "Nothing on this list can be requested now." and
  **Search**. No
  TMDB connection (`?tmdb=off`): "Nothing to list", an administrator's
  "Films and shows to request come from TMDB, which needs a key." and
  Go to Connections, a member's "Titles to request need TMDB. Ask whoever runs this
  server to connect it." alone. A profile that may not request
  titles that aren't here gets Nothing here; a kind the client doesn't
  know opens Requests. On TV, the grid is reached and walked by the
  arrows as any library grid, each card's Request down from its poster
  (up and down pass a card with none, never landing on a neighbor's);
  once requested, the poster keeps the focus Request had.
- **Discover** (built in RQ6) goes: its page, its compass in the
  sidebar and its place at the head of the phones' Libraries sheet;
  `#discover` opens Requests for a profile with rows to request, else
  Home. Genre, network and studio rows are an
  administrator's smart collections, put on Home like any other.
- **In the navigation**: Requests after Live TV, the list icon; on
  phones, at the head of the Libraries sheet, which stays highlighted on
  its pages ([The shell](#the-shell)). Shown while the profile may
  request or has requests, as before.
- **TV**: the same pages at the TV's sizes. Request, Request season and
  each card's Request are reached by the arrows (a card's from its
  poster, down; on Requests, Down from the last request's row enters the
  first row of titles); the choice opens as a centered panel, its radios moving
  with up and down; Requests' row actions sit to the right of the state.

### Buttons

| Kind | Look | Where |
|---|---|---|
| Primary | `primary` fill, `on-night` text, `full` corners; hover `primary-hover` | The one main action of a form or empty state |
| On art | `spring-soft` fill, `on-spring` text | Play and Resume on the hero and banners (split with ▾, as on paper); the player's main actions |
| Secondary | Outline in `line-control`, `ink` text | Other actions beside a primary one |
| Quiet | Text with an icon, no fill | Actions in a row (My List, More; From the start on a TV), the playback line, "Skip for now" |
| Danger | `danger` text or outline | On a page, or at the far end of an editor's foot: what opens the question before something is removed |
| Danger, filled | `danger` fill, `paper` text (`.btn.danger-fill`) | The one final confirmation inside a dialog that removes or replaces something for good (Restore, Delete, Withdraw, Discard changes); never on a page |
| Icon | 32–44px circle, a drawn icon, an `aria-label` and a `title` | Shelf arrows, the top bar, the player |

On a touch screen (`pointer: coarse`) every control is at least 44px
tall: buttons (40px, and 36px small, on the desk), segmented choices,
checkbox, radio and switch rows, and back links. Where a taller or wider
control would move what's around it, the drawn size stays and the target
grows around it. The desktop alphabet's letters are the exception, so
that all 27 fit.

### Menus and dialogs

- The user menu (`profiles.js`), in three groups split by two rules:
  1. The current profile, marked with a check, and the other profiles
     share full-width rows with 32px avatars. Alternatives switch in place,
     with a lock where a PIN is needed. With more than four alternatives,
     **More** takes the fourth row and opens "Who's watching?"
     (`signin.html#profiles`).
  2. **Account**, and on phones **Settings** and, for administrators,
     **Activity**. Account → Appearance
     brings together Light or dark and the profile's theme, fonts and text size.
     **TV mode** follows Account from 681px up. In TV mode the same row
     says **Exit TV mode** at every width. Both keep the current page and
     return focus to the profile button. The browser remembers the choice
     across profiles and visits, ahead of automatic detection.
  3. Sign out.
  A PIN is asked inside the menu, in place of the profiles, with Back, the
  field and a number pad; closing the menu drops it. No uppercase labels,
  and no row that's only a link to somewhere a row above already goes.

- Menus are popovers on `raised` with `line`, `radius-lg` and `shadow-lg`,
  placed by their trigger and kept inside the window; on phones the
  player's and the cast menu become sheets from the bottom (up to 85% of
  the screen, scrolling past that, over a dimmed page), headed with their
  name and **Done**, since they cover their own button. Escape closes the innermost
  one, and a tap outside closes it without doing anything else.
  With a remote or a controller, a menu opened by its trigger comes into
  sight whole, below the top bar and never over search; a taller one
  scrolls its own choices, and focus moving in it leaves the page still.
- Dialogs (`<dialog>`, modal) for questions and the administrator's
  editors: a `heading`, a line saying what will happen, and
  [its buttons](#a-dialogs-buttons), the action named for what it does
  ("Remove the library"). A dialog that
  edits never saves on its own: nothing is written until its Save
  ([Saving in a dialog](#saving-in-a-dialog)). The card is `raised` with
  `shadow-lg` and a `dialog-line` edge (`line`, or `line-strong` in dark,
  where a shadow doesn't show), over the page dimmed with `dialog-dim`
  (`night` at 68%), so its words don't compete with the dialog's. None is taller than the
  screen: what's in it scrolls. A TV's zoom enlarges `vh` and `dvh`, so a
  height set by the screen is said in `--dvh`, which leaves the zoom out: a
  page's too (`min-h-window`), so a short one doesn't scroll. On a TV its
  title, with a close button there, stays in view while the rest scrolls
  under it, and what takes focus stops clear of the title and the foot
  (`DialogHead`); on phones and desktops the title scrolls away.

#### A dialog's buttons

Every dialog ends the same way, whether it asks, edits or proves who you
are (`DialogFoot`):

- **The order**: at the right, **Cancel, then the action**. Another action
  goes between them, outlined (a notification channel's **Test**, before
  Save). Tab and a remote meet them in the order they're drawn.
- **Cancel** is always quiet, as is what stands in its place: Close, Keep
  editing, Not now, Back to the passphrase.
- **The action** is primary, or filled danger where it removes or replaces
  something for good. What can be undone (Disable, Sign out) stays primary.
- **Removing what an editor edits** (**Remove**) is red text at the foot's
  other end. It opens the question.
- **On a phone** an editor's Cancel and Save share the width, and Remove
  takes a line under them. Where the buttons don't fit side by side,
  Cancel is above and the action under it.
- **Focus**: a question opens on Cancel. An editor opens on its first
  field, or what it says of itself. One that asks who you are opens on
  what proves it: the password, or the provider's button where only that
  will do. Once that's proved, it's a question again.

A form on a page isn't a dialog: its primary button comes first, at the left.

### Form fields and errors

- A visible label above every field, never a placeholder alone; a hint
  under it; `line-control` edge on `raised`, `radius-sm`; 48px tall.
- Selects draw a chevron in `ink-soft` at the end, not the browser's own
  arrow.
- On a touch screen (`pointer: coarse`, not a TV) a field's text, in a
  text box, a select or a textarea, is 16px at least, or its own size
  where that's larger (Larger text, a PIN's digits): an iPhone zooms the
  page in when a field set smaller takes focus, and leaves it zoomed.
  Desktop and TV keep the sizes above. Zooming stays allowed; the viewport
  never sets `maximum-scale` or `user-scalable`. A stylesheet that sizes a
  field itself writes `max(var(--field-text-min), …)`.
- Passwords have **Show**; codes are mono and formatted as they're typed.
- An error is drawn beside its field (`danger` text with an icon, the
  field's edge `danger`), linked by `aria-describedby`, with
  `aria-invalid`; focus goes to the first field in error.
- Rules that can be checked as typed (a password's) are listed under the
  field and ticked off.
- Switches (`role="switch"`) for settings that are on or off; a number
  with − and + for limits, the same in setup and Settings, with the same
  labels (Video conversions, All streams).
- Segmented choices (radios in a `fieldset` with a visible `legend`) for
  two to four short options: a `well` track sized to its options, equal
  widths, the chosen one `raised` with `shadow-xs` and a 1px `line-control`
  edge, so it shows at 3:1 in both themes and not by color alone.

### Folder picker

The one way to choose a folder on the server's disk: Add a library,
Settings → Libraries (a new library's folders, and a folder added to one),
and a Plex library's folder when moving in (`web/src/ui/FolderPicker.tsx`).

- **Closed** by default. Where it holds the choice, a `paper` box with a
  `line-control` edge shows the folder in mono, or "No folder chosen" in
  `muted`, and **Choose folder…** (a secondary button) at its end; once
  one is chosen, the button says **Change…**. Where it adds folders to a
  list in Settings, **Add a folder** shows under the list.
- **Open**: the button (`aria-expanded`, `aria-controls`) opens it in
  place under itself: a labeled region ("Choose a folder", or the
  question it answers), focused as it opens, with where it is ("Folders on
  the server: `/media`"), **Use this folder** and **Cancel**, then Up and
  the folders inside as 44px rows. A folder that can't be read says so,
  with Go back.
- **Closing**: choosing a folder, Cancel or Esc closes it, and focus goes
  back to the button. Adding to a list closes it after each folder; the
  button opens it again.
- An error (a folder refused, or none chosen when one is needed) is
  `danger` under the box, the box's edge `danger`, and described by the
  button.

### The player's controls

All on night (`index.html#play/film-1538251548/resume`), with black (`letterbox`) around the picture, as on any screen that shows a film:

- **Top**: back to the small player, the title (and "S5 E4 · Title"), the
  cast button, keyboard help, close.
- **The cast button** ("Watch on another device") is between the title and
  Keyboard shortcuts, at every size, as in the live player: the bottom bar has no room for
  it on a phone. It shows while the title plays here and there's a device to
  move it to, so a download played offline has none. It opens the player's
  panel under it (a sheet on phones), "Watch Tenet on"
  (`#play/film-1538251548/resume/state-cast`): a hint ("It goes on from the
  same place there, with the same audio and subtitles."), This browser,
  checked, then each device with its kind and what plays there, in the cast
  menu's order without the browsers under its More. Focus opens on the
  checked row, and goes back to the button when the panel is closed.
- **Moving to a device** (`state-cast-starting`): the picture pauses under a
  starting card, "Starting Tenet on Kitchen TV", with the place it goes
  on from and one button, **Keep watching here**, which has the focus. Once it plays there the player closes to
  the page behind it, which says where it plays. If it doesn't
  (`state-cast-failed`), it plays on here and the player's notice says why
  ("Can't play on Kitchen TV: …"). The small player has no cast button; a title moved
  from it by the top bar's Casting says "Starting on Kitchen TV" under its
  name, then why if the device didn't play it, read in full over as many
  lines as it takes.
- **Bottom**: the seek bar, a `role="slider"` with the time as its value
  text, chapter ticks, and a preview picture over the pointer or the
  thumb, with the intro marked on it as a range of fine
  vertical stripes (`on-night` at 70 %, 2px on, 3px off), so they read
  as a stretch without a second color, and the credits as the same
  stripes slanted (−55°), one family, told apart by their angle; then play, ±10 s, volume, the
  time; at the right, the play-mode badge, audio and
  subtitles, settings (quality, speed, how it plays), **the queue**,
  picture in picture, full screen. A muted stream keeps Unmute on phones,
  with the volume slider hidden. Previous where there's a show or
  playlist; Next wherever the queue has something next, named for it
  ("Next: Project Hail Mary").
- **The seek bar's preview** (`index.html#play/show-slow-horses/5/4/resume/state-seeking`):
  over the pointer, the finger dragging or, for the keyboard and a TV's
  remote, the thumb, kept inside the bar's ends by half its width, as
  measured. The picture
  first, from the file's seek previews: 240px wide (160px on phones,
  256px on a TV, from the server's one 320px width), its height from the
  sheet's own shape, so a 2.39:1 film's is short and wide, never cropped
  to 16:9; a 2px `on-night` border, `radius-sm`, `shadow-lg`, the
  sheet's slice drawn as a scaled background
  (`background-size: columns×100% rows×100%`, its position by the
  thumbnail's column and row). Under it the time (semibold, tabular) and
  what's there (`text-xs`, `on-night-soft`, one line with an ellipsis at
  the picture's width), each on a small `night-raised` plate: "Intro" in
  an intro, "Credits" in the credits, else the chapter, by its name where
  the file names it and by its place where it doesn't or only numbers it
  ("Chapter 6", the first chapter 1). A file without chapters, or of one
  chapter only numbered, shows no chapter. In an intro or the credits, a
  chapter the file names joins the marker ("Intro · The Heist") unless
  it's the marker's own, starting within 10 seconds of it or named for
  it ("End Credits"), which would only repeat it. Where the pointer isn't the thumb, a 2px `on-night` hairline
  marks its place on the bar, so the picture is tied to a point. On phones it shows only while a
  finger drags, never on a tap; on a TV, while the bar has focus and
  Left and Right seek, it sits over the thumb. **Before the file's
  previews are made**
  (`index.html#play/show-slow-horses/5/4/resume/state-seeking-unmade`), and
  for a copy of several parts, the picture is left out: no empty box, no
  placeholder, no "being made" line; the time and chapter stand as they
  are. Previews made while it plays arrive on the event stream and the
  picture appears at the next look, unannounced. It's `aria-hidden`: the
  slider's value text already says the time and what's there, in the
  same words ("2 minutes 30 seconds of 1 hour 40 minutes, Intro, The
  Heist").
- **The play-mode badge**: how it plays in a few words ("Direct Play",
  "Direct Stream", "Direct Stream · Audio Transcoding", "Video Transcoding", "Video and
  audio converted"), a `full`-cornered outline pill in `text-xs` semibold,
  `on-night-soft` with a 38 % `on-night` border, `spring` while How it
  plays is open. It's a quiet status, not a warning: no color says a
  conversion is bad. The whole 44px row height is its target; the words
  end in an ellipsis past 42 % of the width (260px at most), its focus
  ring follows the pill, and its
  accessible name says them whole ("How it plays: Video Transcoding"). It
  opens How it plays, as Settings does. On phones the streaming status
  appears only in Settings, beside How it plays. A downloaded copy still
  shows its quality in the bar.
- **Center**: the big play button, and the starting, buffering and error
  cards. The starting card covers the controls, so while a stream gets ready it
  has **Pause** (the card's main button, with the icon) before Cancel and go
  back. With no connection, the error card says the server can't be reached, with
  **Try again**, rather than the starting card waiting. Pause takes the focus from the card or a control it covers, not from a
  panel.
- Controls hide after 3 s of playing with nothing touched, and come back
  on movement, a tap or a key.
- Menus are panels on `night-raised` with views that drill in (Quality,
  Speed, Subtitle style, Subtitle timing) and back; choices are radio
  rows with a check.
- Subtitles beside the stream are the browser's own text track, drawn in
  the person's size, color and background through `::cue` (kept in the
  browser, as the volume is); a browser that ignores `::cue` draws its own.
  While the controls show, subtitles the file doesn't place itself rise
  above the seek bar, and go back down as the controls hide. One the file
  places shows there, 5 % of the picture in from its edges, and moves only as
  far as it must: below the title, above the seek bar, round the buttons in the
  middle and what's at the bottom right while they show, and clear of another
  cue.

### The queue

What plays after this ([playback.md](specs/playback.md#the-queue)),
drawn the same in the player (night) and in the cast menu (paper), from
one set of rows (`queue.js`, `queue.css`; **Mockup states → Queue**).

- **The Queue button** (a list with a play mark) sits between Settings
  and picture in picture, and carries Up next's count as a small
  `spring-soft` badge with `on-spring` numerals, ringed in `night` so it
  reads on the picture; none when Up next is empty. Its name says the
  count ("Queue, 3 up next"); `spring` while open. Q opens and closes it.
- **The panel** opens beside the picture as How it plays does: the right
  edge, full height, 440px at most, `night-raised` with `shadow-lg`,
  headed "Queue" in the display face with Close; on phones a sheet from
  the bottom (85% at most), rounded at the top
  (`#play/show-slow-horses/5/4/resume/state-queue`). It and the menus and
  How it plays close each other: one panel at a time.
- **Its sections**, each with a `text-sm` semibold heading:
  1. **Now playing**: one row on a faint `on-night` 7% fill, the title in
     `spring`, and the time left.
  2. **Up next** with its count (a `spring-soft` pill) and, at the
     heading's end, **Shuffle** (with two or more) and **Clear**, quiet
     text buttons. Each entry is a row: a grip (dots), its still (80px,
     16:9, `radius-xs`), the title and a line (a film's year and length;
     an episode's "S4 E1 · Home"), "Added on Study computer" when
     another device added it, then Move up, Move down and Remove as 36px
     round icon buttons (44px to a finger). The row itself is **Play
     now**. On a desk, Move and Remove show on the row being pointed at
     or holding focus; on touch screens, always. Dragging a row moves
     it; the buttons are there for keys and the remote. The first row's
     Move up and the last's Move down are disabled, not hidden, so the
     columns stay put.
  3. **Next in Slow Horses** (or the playlist's name): the source's next
     three, still and "S5 E5 · Circus" with its length, with no controls,
     and a hint: "These play in order once Up next is done." While an
     extra plays, one hint at the end says instead: "Nothing plays after
     an extra: these wait for the next title you play."
  4. At the foot, under a rule, **Autoplay**: the profile's switch, on
     `spring-soft` when on, with what it does beneath ("The next one plays
     after a 10-second count. For your profile, on every device.").
- **Removing, clearing and shuffling** say so at the panel's top in a
  faint note, "Removed The Sheep Detectives." with **Undo** (underlined,
  `spring`); focus moves to the next row, or to Up next's heading
  (after Shuffle, it stays on Shuffle). Moves are said to screen readers
  only; focus stays on the button pressed, now in its new row. A drag
  let go outside the list, or ended with Escape, puts the row back.
- **Empty**: Up next with nothing in it shows the empty pattern small,
  inside the section: the queue icon in a faint chip, "Nothing added
  yet", and how to add ("To add a film or episode, choose Add to queue in
  its page's More."); with no source either, "Nothing's next" and "When
  Heart of the Beast ends, playing stops." first
  (`#play/film-6808370288/start/state-queue-empty`).
- **Up next at the credits** keeps its card (still, title, Play now with
  the ring, Stay) and says where it comes from in the count's line: "In
  your queue · in 8 s", "Next in Slow Horses · in 8 s". A third button,
  **Queue**, opens the panel. With autoplay off there's no ring and no
  count: "Next in Slow Horses. Autoplay is off.", Play and Not now
  (`state-autoplay-off`). After three in a row played on their own, the
  card asks **Still watching?** with "Next: S5 E5 · Circus", Keep
  watching and Not now, and waits (`state-still-watching`). A title that
  ends with autoplay off says "You've finished …" with Play and the next
  one's name first.
- **A queue kept from earlier** (a reload, a closed tab, within 15
  minutes) is said once in the player's corner, as its other notices
  are: the queue icon in `spring`, "Your queue from earlier is still
  here: 3 up next.", and **Show it** and **Clear it** as links
  (`state-queue-kept`).
- **A title's More** begins, while something plays where Play goes, with
  **Play next** ("After Slow Horses here") and **Add to queue** ("After
  3 more here", or "on Kitchen TV" while Play goes there), each with its
  icon, then a rule and the rest of More. Done is said under the actions
  with Undo ("Project Hail Mary plays next here."). With nothing playing
  there, they aren't in More (`state-browse-film`, `state-browse-show`).
  A film's or show's card ⋯ has them too while something plays ([Adding to a
  playlist](#adding-to-a-playlist)).
- **In the cast menu**, each cast under Now playing has a line beneath
  its title, "Next: Sense and Sensibility · 1 more" (or "Nothing next")
  with the queue icon and a chevron, opening that device's queue in the
  menu itself: Back and "Queue on Kitchen TV" at the top (Done too, on
  phones), then the
  same sections on paper (`well` for Now playing and hovers, `tint` for
  the count, `tint-soft` for the note and the empty chip), 400px wide on
  a desk, the sheet on phones. Escape or Back returns to Casting with
  focus on that line. Autoplay isn't here: it's the profile's, set in the
  player and in Account.
- **Account → Profile → Playing**: the Autoplay switch, with the same
  line beneath, between Languages and PIN.
- **On a TV**: the panel is reached with the arrows from the control bar;
  Focus stays in the open queue. Move and Remove show only on the row holding focus, as Continue
  Watching's × does, the row tinted; the grip is gone, as nothing drags.
  Play next and Add to queue are in More, as elsewhere.

### Notifications

One bell before Cast replaces the administrator's separate warning
triangle. Keep it visible with no unread stories. Give it a solid
`caution` fill while [Needs attention](#needs-attention) has items.
Its badge counts unread stories only and disappears at zero. Give both
counts separately in its accessible name and tooltip when present.

#### Desktop preview

Open in place. Show up to three tasks for eligible administrators.
**All 5 tasks**, for example, opens the full page with every task
expanded when there are more than three. Below, show up to five stories,
unread first and newest first within each group. A dot, stronger title
and accessible unread label identify new stories. Keep **View all
notifications** and the Notification settings icon in a fixed footer
while the content scrolls on shorter displays. Focus the first task,
otherwise the first story or the link to history. Escape returns to the bell.

#### Notifications page

`index.html#notifications` opens directly from the bell on phones and TVs
and from **View all notifications** on desktop. No sidebar entry. Put the
Notification settings icon beside the heading. It opens Account → Notifications.

- Keep **Needs attention** above the filters with a count and disclosure
  control. Start collapsed with more than three tasks when there are
  stories, so the first screen still shows notifications. Remember a
  profile's choice while browsing. The tasks link always expands it.
- **All** and **Unread** (`#notifications/unread`) show the profile's
  history newest first, grouped under **Today**, **Yesterday** and
  **Earlier**. Omit empty groups. Show “No notifications yet.” or
  “No unread notifications.” as appropriate. Keep settings available.
- Opening either surface leaves stories unread. Opening a story marks
  it read and follows its link. Each page row offers **Mark as read**
  or **Mark as unread** without navigating. Retain focus on the action
  or move to the next available row when an item leaves Unread.
- **Mark all as read** on either surface covers the whole history.
  When more than five are unread, include the total in the preview
  action. Keep the current surface open. Focus the first story or the
  selected filter if there are none. Read state never clears a task.

- **Together**. One poster for a season arriving together, the count and
  the show as its title ("4 new episodes of Severance") and the episodes
  under it ("Season 3, episodes 1 to 4"). The server waits for ten minutes without another
  episode. Other events about the same subject group as
  [notifications.md](specs/notifications.md#grouping) describes. A
  failed delivery says which channel failed under the story.
- **Security**. A new sign-in names the browser or app, place and time.
  A browser's opens Sessions, an app's Apps and devices. Only the main profile sees account notices. They go
  immediately to Bosh and subscribed web push, and to verified email
  only where email notifications are available to the main profile.
  There are no switches for security notices.
  Never put account notices or viewing in a shared channel.

#### Account → Notifications

`index.html#account/notifications`, under You. Each profile chooses for
itself. The first switch is for this browser. A block or an unavailable
device disables it and says why. Underneath, Email shows the verified account address
only for an eligible main profile. Link to Account → Email to add,
verify, change or remove the address. Keep the current address while a
change is pending. Secondary profiles never see the email channel. Offer setup only for allowed services. Name the fixed ntfy
server above Topic and optional Access token. Discord takes an official
webhook URL. Warn that anyone reading the topic or channel can see
notifications. A saved destination offers Test, Replace and Disconnect without
showing its secrets. Confirm disconnection. **Send a test** tries every
connected channel. When only the bell is available, **Test in Bosh**
adds a test there. The mockup simulates verification and delivery locally.

- **Your library** has one row per kind and one column per channel.
  Bosh and Push start ticked. Extra columns appear as destinations join.
  Column headings stay in view. At narrow widths put the channel names
  with their boxes below each kind, up to three across. Changes save in
  place. Downloads' switch controls just its Push box and can also turn
  on this browser's subscription.
- **Timing**. **Pause notifications every day** starts off (never "Quiet
  hours", which are the server's, in Settings). Turning it on reveals
  From and Until in the profile's time zone. The list keeps filling. Held
  messages go together at the end. Administrators can change the daily summary
  time (09:00 initially) for scan problems and invitations used.
- **Server** follows Timing for administrators' main profiles. Backup
  failures and low disk space stay ticked in Bosh. After two days they
  also come during the pause. Both, playback failures and unhealthy
  connections start on for verified email too.
- **Follow** stays in More on a show and on its card (on TV open the
  show). Watching in the last 60 days or adding to My List follows it.
  Removing from My List ends only a follow that came from the list alone.
  Stop following holds until Follow. A show can still be followed with
  all new episode channels off. More then says so. With only push left
  on, and not allowed on this device, More and My List's message say
  "Alerts go to devices where you allow push notifications." A ticked
  service counts only while it's connected.

#### Settings → Connections

On `index.html#settings/connections`, **Add ntfy** and **Add Discord**
open the first setup in Notifications, as Radarr and Sonarr open in
Automation. Once one is added, Connections names the configured services
and links to Notifications. Add the other one there. A service that
can't be reached is named above the link, with the reason if it's this
server's DNS or an address that can't be found (`?channels=down`).

When the [shared mail server](specs/integrations.md#mail-server)
is connected, **Email notifications** opens the audience setting.
The mail server page also links back to **Notification settings**.
Cancel or Back returns to the page setup was opened from: Connections,
or the email audience in Notifications.

#### Settings → Notifications

`index.html#settings/notifications` in Upkeep. List the area while
adding a service or when one is configured, including SMTP. Keep it
listed if an email audience still needs a mail server. Cancel or Back
from the first setup leaves the list as it was.

- **Add ntfy** (`#settings/notifications/new/ntfy`) asks who can use it
  and for the HTTPS server address. **Add Discord**
  (`#settings/notifications/new/discord`) asks only who can use it.
  No shared topic or webhook is required. Add saves and opens Notifications
  with focus on the new service’s audience.
- **Available to** starts at **Off** independently for ntfy, Discord
  and email notifications. **Administrators only** includes the owner
  and every administrator. **Everyone** includes all profiles. The
  active profile's role decides which services appear in Account.
- In either enabled mode a confirmed administrator can set up a
  shared topic or webhook for server alerts. **Test and save** keeps the
  form open if the test fails.
  Confirm changing the ntfy server before removing everyone's saved
  topics and tokens.
- With email notifications enabled and no SMTP connection, **Set up
  email** goes straight to Mail server in Connections. Once connected,
  **Manage mail server** returns there. Changing the audience leaves
  SMTP settings alone.

When availability or a role changes, a profile that loses access sees
its saved destination as Paused with Disconnect as the only action.
Restoring access resumes future deliveries. Off pauses shared alerts too.

Mockup states → Notifications links the full set (`?channels=on&push=on`),
empty, read and failed delivery (`?notices=empty`, `read` or `failed`),
personal setup (`?channels=available`), administrators only
(`?channels=admins`), server setup and a followed show.
The download push samples work here too.

### Downloads

Offline downloads ([web.md](specs/web.md#offline-downloads)): a
converted copy kept inside the app, in the browser's private storage, to
play with no server. Never a file handed to the device. Asked for on a
device for itself or, where the profile may send them, for another; the
queue is the server's, and the control draws its state (`downloads.js`, `downloads.css`; **Mockup states →
Downloads**, its states by `?dl=…`).

- **Where it shows**: a film's page, a season and an episode, where the
  profile may download (its limits' Download on isn't Off, nor only
  Jellyfin apps; [Who may download where](#who-may-download-where)), the copy can
  be converted. At a plain `http://` address (the one [on this
  network](#boshs-address)), nothing is kept on this device, but Download
  still shows and sends to the profile's other devices: where this device
  could keep downloads at Bosh's address, the line saying why it isn't
  among them (or, with nowhere to send, the menu's one line, with the
  browser icon) is "**Downloads to this device need Bosh's address.**
  Open this page at bosh.example.com", the link underlined, opening the
  same page there; before Bosh's address is set, "An administrator sets
  it up in Settings → Network → Address." in place of the link. A TV, or
  a browser that can't keep downloads anywhere, says what it says at
  HTTPS (`?http=1#title/film-1538251548`).
- **On a film's page** (`index.html#title/film-1538251548`): **Download**,
  a quiet action between My List and Rate, with the download icon (an
  arrow onto a line). A show's page has none of its own: its seasons and
  episodes do.
- **Its state, in place**, as the icon and a word or two, the same at
  every width (on phones the percentage goes, the ring shows it):
  | State | Icon | Words |
  |---|---|---|
  | Not downloaded | arrow onto a line | Download |
  | Queued | clock | Queued (for iPad, when it's another's) |
  | Converting | ring, filling in `primary` | Converting 42% |
  | Waiting for a device | phone | Waiting for iPhone, or for a device |
  | Cleared before it came | clock | Waiting for iPad |
  | Downloading (collecting) | ring with the arrow inside | Downloading 35%; on the narrowest phones, Coming |
  | Short of room | storage (two drives) | Needs room; on the narrowest phones, No room |
  | On this device | phone with a check, `primary-strong` | Downloaded (On iPad, for another's); on the narrowest phones, On device |
  | Failed | warning, `danger` | Download failed; on phones, Failed |
  | Removed from another device, which hasn't opened Bosh since | phone | Removed from iPad (or 2 devices); on phones, Removed |

  Never a plain check: that's Watched's. The control's name says it whole
  ("Converting, 42%: Tenet").
- **With downloads on several devices** the words put this device first:
  its own state where it has one under way or done; else the one other
  device's ("On Mac", "Queued for iPad"), or how many: **On 2 devices**
  (phone with a check, `primary-strong`) once each is there, **For 2
  devices** (phone) while any is still coming. A failed one is said only
  where there's nothing else, and one removed only where none failed
  either.
- **A device's name in the words** is its short name alone ("On Mac"),
  never the long name nor what tells two of one name apart ("2nd, opened
  33 minutes ago"): the menu says which. Where the quiet actions share one
  row under Play (phones), each label is one line; a longer one ("Converting
  for Study computer") is cut with an ellipsis inside its slot, as the row's
  others would be, and never runs over My List or Rate. "Removed from
  iPad" is **Removed** there and on any phone, since cut it would hide
  where from, and "Download failed" is **Failed**, since cut it would hide
  that; the control's name says it whole, and so does its menu. On the
  narrowest phones (360px and under, or wider with Larger text)
  "Downloading" and "Downloaded" would both be cut to "Downloa…", and
  "Needs room" to "Needs ro…", so they're **Coming**, **On device** and
  **No room** there, at the same text size, and the control's name starts
  with that word, so it can be asked for by what's read on it.
- **Choosing Download** opens its menu under the button (a sheet from the
  bottom on phones, with Cancel), headed "Download Tenet"
  (`?dl=menu#title/film-1538251548`). Opened before it's known which
  devices the title is on, it holds that heading, focused, over three
  skeleton rows (`?dl=loading`), then the list or the chooser:
  - **Size**: the ladder's four (1080p, 720p, 540p, 360p; never bigger
    than the copy) as radio rows, each with its size estimated from its
    bitrate and the length, tabular, at the end. The one suggested for
    the device in **For** is chosen, with a `tint` **Suggested** pill; the
    chosen row is `tint-soft` with a check.
  - **Original** heads the list where the copy's video can be copied as
    it is and the device chosen in **For** plays it (H.264, or HEVC on a
    device that says it plays it; SDR, one file, and no picture subtitle
    chosen, which would be burned in): "Original · 1080p", the copy's picture in the
    words people use, its size from the copy's own bitrate, often well
    above 1080p's. It's ready in a minute or two, as only the audio is
    converted. It's the one suggested where it's no larger than the size
    that would be (`?copy=small`; the iPhone's 720p is smaller there),
    its copy has the languages picked, or the profile's usual, and this
    device, where it's for this one, plays its picture's size smoothly.
    Choosing a picture subtitle takes it out of the list, and back once another is
    chosen (in the mockup, Español is pictures). A film in HEVC
    (`?copy=hevc`) has it for the Study computer and the iPhone, not the
    iPad: changing For adds or takes it out, a size picked that's gone giving way
    to the suggested one, and Download waits while a device's sizes are
    fetched. A copy whose video can't be copied (`?copy=hdr`) has none. A download made so says
    "Original" wherever its size is said ("Downloaded · Original ·
    9.6 GB"; `?dl=original` shows one converting).
  - **For**: only the devices this profile may download to. A select,
    this device first ("This device (Study computer · Chrome)") where it
    keeps downloads and the profile may download here, then, where the
    profile may send downloads, the account's other devices it may
    download to, by the names they're known by, the first chosen. There's
    no "any device": a download is always for one. One device alone is
    said, not chosen: "For", then its name as plain text
    (`?perm=here&dl=menu`). A device that can't keep downloads isn't
    offered. Two with the same name (`?twins=1`) each add when they last
    opened Bosh: "iPhone · Bosh app (opened 2 hours ago)", "iPhone · Bosh
    app (opened 3 weeks ago)".
  - **Where this device can't**, the select starts on the first other
    device, and one line under it says why: "To keep downloads on this
    iPhone, add Bosh to your Home Screen." and **How** (to the Downloads
    page and its steps) in Safari, "This TV's browser can't keep
    downloads." on a TV, "This browser can't keep downloads." in one
    without the storage (`?dl=safari`, at phone width). Where this
    device could keep them but the profile may not download here, and it
    may send: "Downloads to this Study computer aren’t on for you; Simon can
    turn them on." (the device by its short name, so it isn't read as the
    one chosen in For; the main profile's name, left out for the main
    profile itself; `?perm=send&dl=menu` as Alex).
  - **Nowhere from here** (`?dl=menu` as Robin at phone width; `?tv&dl=menu`
    as Robin): where the profile may not download here and may not send,
    the menu holds no form, only why and where it can, beside the phone
    (or TV, or browser) icon: "Downloads to this iPhone aren’t on for
    you. Choose Download on Study computer or iPad instead.", "This TV’s
    browser can’t keep downloads. Choose Download on Study computer or iPad
    instead." (on "your phone, tablet or computer" where any device is
    allowed), then
    See all downloads; its head's button says **Done**. The control stays
    on the title: the profile has downloads, just not here, and a control
    gone on one device and there on another would look broken.
  - **Refused** (`?dl=refuse-device`, `?dl=refuse-send`, as Alex): a menu
    drawn before the profile's permissions changed sends a device it may
    no longer download to, or sends at all once sending is off. The
    server refuses it, and the menu stays open with a problem notice at
    its head (`danger-soft`, the alert icon; announced once through the
    status region): "iPhone · Bosh app isn’t one of your download devices
    any more." or "Starting downloads from another device is off for you
    now.", then what happened
    and what's left to do, "Nothing was queued; choose again below." For
    is redrawn with what's left, the first chosen (or Nowhere from
    here's words, and "Nothing was queued." alone, when nothing is).
  - **Audio** and **Subtitles**, side by side, the profile's usual
    choices chosen. Audio lists every language of the copies that asking
    for would get, once each; the sizes and Subtitles follow the copy the
    audio picked takes. Subtitles shows those the download will have, which
    can change with the audio picked, and Off turns them off. Those with
    no language named read "Unknown", and forced ones say so, as in the
    player ("English · Forced").
  - One `muted` line on room: "41 GB free on this device." or "iPad keeps
    them where it has room."
  - **Download**, a full-width primary button. Done, the menu closes, the
    control shows Queued or Converting, and a status says "Tenet queued
    for this device."
- **A download under way or done** opens the same menu, a compact row
  for each device the profile has the work on or coming to (the one under
  way or done over a failed one), **this device's first**
  (`?dl=rows#title/film-1538251548`, `?dl=several`). Its title says where,
  as the control does: "Tenet · on 3 devices", "Tenet · for 2 devices"
  while some are still coming, "Tenet · on iPad", "Tenet · on this
  device"; the title alone where every one failed. Each row is a group
  named by its device:
  - **The device**, `text-base` semibold: "This device", or its name
    ("Mac · Bosh app"), never with a twin note in it.
  - **Its state**, the `muted` line under it (`text-sm`): this device's in
    full ("Downloaded · 720p · 21.6 MB", "Downloading · 1.2 GB of 3.4 GB",
    "Converting on the server · 42% · about 12 min", "Needs 3.4 GB, and
    this device has 1.1 GB free. Remove a download to make room."),
    another's as Other
    devices says it, with its quality while it's on its way ("Converting
    42% · about 12 min · 1080p", "Ready · it comes when Bosh opens there ·
    720p", "Downloaded · 720p · 3.1 GB"); a failed one's reason in
    `danger`, behind the alert icon. A thin bar under the row where it
    moves. One removed says "Removed · it goes when Bosh opens there" until
    it does, with no actions (`?dl=removed`); so does a failed one cleared
    before its device has removed what it has of it (`?dl=failed-there`).
  - **How long converting has left**, wherever its percentage has a line
    of its own (here, both Downloads tabs, Activity's queue): "about 12
    min", "under a minute" below one, "about 2 hr" from 90 minutes, and
    nothing until the server knows. The control and the bar's name leave
    it out, so nothing said aloud changes as it does.
  - **Why it failed** is only what's known: the server's reason, or "The
    file arrived damaged." and "The device no longer has the file." for
    the two things a device reports.
  - **Two devices of one name**: a second `muted` line, "Opened 23
    minutes ago" ("2nd, opened this minute" where the times match too),
    and a small `primary-strong` **Rename** beside it for a profile that
    manages, which closes the menu for the Rename dialog
    (`?dl=rows`). Where no other device has its name,
    there's no line.
  - **Its actions**, icon buttons at the row's end (the Downloads page's:
    36px, 44px to a finger, reached by a TV remote's arrows): the trash can
    removes a copy that's on a device; × cancels one not there yet, or
    clears a failed one; a failed one that could be asked for now keeps
    **Try again** (secondary, small) before its ×. Each is named in full:
    "Remove Tenet from this device", "Remove Tenet from Mac · Bosh app
    (opened 3 weeks ago)", "Cancel Tenet for iPhone · Bosh app", "Clear
    Tenet for iPad · Bosh app", "Try again: Tenet for iPad · Bosh app".
    On phones Try again goes under the reason, × staying at the row's end.
  - **Removing another device's copy asks first**, the menu closing for
    the dialog: "Remove Tenet from iPad · Bosh app?" (an episode as "Slow
    Horses S5 E1"), "The file on iPad goes the next time Bosh opens there.
    It can be downloaded again while Bosh is reachable.", Cancel and a
    filled danger **Remove**. This device's own goes at once, as do × and
    what it cancels or clears.
  - **No Play**: the menu doesn't play. The page's own Play does, and
    online it streams like the menu's Play did (both open the player);
    offline, the Downloads page is the whole app and its rows play.
  No rules between rows.
- **Download to another device**, a full-width secondary button with the
  download icon under a rule, apart from the rows, opens the usual chooser
  in the menu's place, its For limited to the devices the profile may
  download to that don't have the work or have it on the way (a failed
  one's device is left out too: it has Try again). Where no such device
  is left, the button isn't there; where the work is only to be removed
  from devices, it says **Download**. Permissions are as for Download: this
  device only where it keeps the profile's downloads, others only with
  sending on. Opened from here the chooser has **Back**, a round icon
  button before its title (36px, 44px to a finger): it, Escape and a TV's
  Back return to the rows with focus on Download to another device, and
  what was picked stays picked until the menu closes. Cancel, on phones,
  closes the menu.
- **See all downloads**, a `primary-strong` link under a rule at the foot
  of every Download menu (a film's, a season's, an episode's, choosing or
  under way), opens the Downloads page, wherever there is one (a TV and
  Safari on an iPhone included).
- **A season** (`#show/show-slow-horses/season-5`): **Download season 5**
  beside Mark season 5 as watched. With some of it here it says "3 of 6
  downloaded" with a ring for the share, and "Season 5 downloaded" with
  the phone and check once all are. With none of it here but some on one
  other device, "3 of 6 on iPad" with the ring, "On iPad" with the phone
  and check once all are; on several, "On 2 devices" (the phone and
  check) only once each has all of it, else "For 2 devices" (the phone).
  Where every one asked for failed, "Download failed" with the alert icon,
  and where all are only to be removed, "Removed from iPad", as a title's.
  Its menu is a row for each device's share, this device's first, as a
  title's, titled the same way ("Season 5 · on 2 devices" only once each
  has all of it, else "… for 2 devices"): "3 of 6 episodes downloaded ·
  3.1 GB · 2 more coming" in the `muted` line, a bar under it while some
  are still to come, and
  **Download the other 3** (to that device, where it could be asked for
  now; the failed ones it replaces go) as a small `primary-strong` action
  with the download icon right under the line, "720p · about 2.1 GB"
  `muted` beside it. At the row's end, this device's and another's: × for
  what's on its way there ("Cancel the 2 episodes coming to this device",
  "… to iPad · Bosh app"), at once, then the trash can for what's there
  ("Remove season 5 from this device"), which asks first; for another
  device, "The 3 files on iPad go the next time Bosh opens there. They can be
  downloaded again while Bosh is reachable. The 2 still on their way
  aren’t canceled.", Cancel and a filled danger **Remove 3 downloads**.
  Neither does anything while a switch of profile is asked for. A device where every
  one asked for failed has a row too: "2 failed" in `danger` behind the
  alert icon, no bar, and at the row's end **Try again**, for each of them, and ×, as a
  title's failed one has (`?dl=season-failed`); Download the other 4, for
  the episodes that didn't fail there, stays under the line. Then
  **Download to another device**, as a title's,
  for the whole season. Asked for at once, a season is one download per
  episode.
- **An episode**: a 36px round icon button at its heading's end (44px to a
  finger), beside the queue's ⋯ when there is one, drawing its state as
  the icon; once it has one, the state in words joins the episode's line
  ("Downloaded", "Downloading 35%", "Queued").
- **On a TV**: the same control and menu; a TV keeps nothing, so For
  starts on another device and the control says whose it is ("Queued
  for iPhone"). With sending off, the menu is Nowhere from here's.

**The Downloads page** (`index.html#downloads`), a destination of its own:
in the sidebar under My List and in the bottom bar after it, before Live
TV. Like Live TV's, the entry is there only where it can be used: for a
profile whose limits allow downloads.
That includes a device that can't keep downloads (a TV's browser, Safari
on an iPhone or iPad outside the Home Screen app, a browser without the
storage), where the page follows the other devices' downloads instead
(below). At a plain `http://` address the page is as for a device that
can't keep downloads, its panel headed "Downloads to this device need
Bosh's address", over "Installing Bosh as an app does too." and the
link, in place of the install tip, then the other devices' downloads
(`?http=1#downloads`). At
the list's measure (52rem); no lede.

**Two tabs** under the title, the section links Activity's use: **This
device** (`#downloads`, where the page opens) and **Other devices**
(`#downloads/other`). They're there too where installing would let this
device download (Safari on an iPhone or iPad outside the Home Screen
app, for a profile that may download on it): This device shows the
install steps in place of its list (`?dl=safari#downloads`), and Other
devices is as anywhere else (`?dl=safari#downloads/other`). Offline
there's only This device; where this device can never keep downloads (a
TV's browser, a browser without the storage), or the profile may not
download here, only Other devices; neither has the tabs.

**Mine or Everyone**, for a profile that manages the account's downloads
(`?whose=everyone#downloads`): a two-part segmented control (the `seg` of
Settings) at the title's end, on both tabs and where this device can't
keep downloads, **Mine** unless chosen, kept for the visit. Everyone
shows every profile's downloads, titles and all; each row's line then
starts with whose it is, an 18px face (the profile's initial on its tone)
and the name, "You" for the profile's own ("Alex · 1080p · 4.9 GB").
Nobody else has the control: they see their own. With directional navigation,
Left from Mine returns to Downloads in the sidebar without changing the choice.

**This device**:

- **Storage** opens from a single row with the device name and free
  space. It starts open below 2 GB free. Inside are the amount used by
  Bosh, **Rename** for any profile while connected, the meter and device
  settings. The 8px meter shows usage against available space. Free space
  turns `caution` under 2 GB. The device keeps every profile's downloads
  for it (each sees only its own), so Bosh's part counts them all, split
  where another profile's are here: the meter in parts, 2px of the
  panel between them, and a key under it, each part a 10px square and
  its figure, tabular. For a profile that manages, a part each, this
  profile's first ("Yours 3.4 GB · Alex 12 GB · Robin 2.3 GB"); for
  anyone else, two ("Yours 3.4 GB · Other profiles 15 GB"), whose titles
  it never sees. Yours is `primary`; the others take the charts' steps
  (`chart-2`, then `chart-1`; Other profiles `chart-1`). The meter's
  name says it all for screen readers. Opened offline, it's one
  profile's: the amount is "3.4 GB used by your downloads", the meter
  that against the free space, with no word of anyone else's. Where the browser didn't promise to keep
  the site's storage, one line under it: "This browser may remove
  downloads when the device is short of space." (`?dl=unkept`).
- **On this device**, with its count (the profile's own, or in Everyone
  every profile's): films as rows; each show's season
  under a head (a 36px poster, the show, "Season 5 · 3 episodes · 3.0 GB"
  and **Remove season**). A row is a 96px still (a film's poster,
  centered in the same room) and the title ("S5 E1 · Bad Dates"), its
  size ("720p · 1.0 GB"). Downloads don't expire: one stays until it's
  removed, here, from another device, or by a change in what the
  profile may see, carried out at the next check-in. The row plays it, its still showing the play mark
  on hover or focus and always on touch screens. The trash can removes it at once
  ("Remove S5 E1 · Bad Dates from this device"). Another profile's row,
  in Everyone, doesn't play (it may be a title this profile doesn't
  see); its trash can removes it, named whose ("Remove Alex’s Project
  Hail Mary from this device"). Streaming
  still plays it while Bosh answers; the download is for when it
  doesn't.
- **Installing, as a tip** (`?install=prompt`, `android`, `mac-safari`):
  where downloads already work without installing (Chrome and Edge on a
  computer, Chrome on Android, Safari on a Mac) and the app isn't
  installed in this browser, a quiet box under the storage panel (a
  `line` edge, `radius-lg`, no fill): the app icon at 48px, as it will
  sit in the Dock or on the Home screen, "Install Bosh as an app" ("Add
  Bosh to your Home screen" on Android, "Add Bosh to your Dock" in
  Safari), one line on why, "Once it's installed, this browser is less
  likely to clear your downloads." (in Safari, whose Dock app keeps its
  own storage: "Safari clears what a site keeps after a week away; the
  Dock app keeps its own downloads, made again there."), then
  **Install** (secondary, small), which opens the browser's own prompt
  (`beforeinstallprompt`), or in Safari on a Mac the step itself: "In
  Safari's menu bar, choose **File** › **Add to Dock**." × at its end puts
  it away for this browser, named "Not now". Where the browser offers no
  prompt and has no steps to give (Firefox), there's no tip. Installed, or
  put away, it's gone.
- **Coming to this device**: queued, converting and downloading, each
  with its sentence and, where it moves, a thin bar under it (280px at
  most); × cancels. One that's here by then stays: its row is under On this
  device, focus on its trash can where it was on ×, and "Tenet had already
  reached this device." is announced. A second press of × doesn't go on to
  the trash can, which doesn't ask ([Pressed twice](#focus-and-keyboard)).
  Files come one at a time: the one coming in says
  "Downloading · 0.3 GB of 0.9 GB" with its bar, and those ready behind it
  say "Waiting · it downloads once the one before it is done", never a
  bar at 0; those still on the server say "Queued to be converted on the
  server." or how far converting has got. The section runs by stage: the
  one coming in, those waiting behind it, converting, queued. Only the
  file blocked by storage asks for room. Smaller files behind it that fit
  show Waiting. One whose
  file was cleared before it came is queued again as this device opens
  Bosh: "Queued", "Its file was cleared, so it's being made again."
  Offline it says "Cleared", "Made again when Bosh is reached." An
  episode here, outside its show's group, is named by its show and code
  ("Slow Horses · S5 E4"), its name first in the line under it ("Missiles
  · Downloading…"). Another profile's download may be the one coming in,
  unseen in Mine: the first of this profile's waiting then says
  "Waiting · it downloads once another profile’s download is done"
  ("…once Alex’s download is done" for one who manages; `?dl=behind`,
  as Robin). Short of room, the row says so and the free figure in
  the storage panel turns `caution` (`?dl=room`).
- **Failed**, kept 30 days: the still in gray, the reason in the row in
  `danger` behind the alert icon, then **Try again** (secondary, small)
  and ×; another
  profile's, in Everyone, × alone, as asking again is its own. On Other
  devices, **Try again** stays in the row while the profile can still
  send to that device. On phones it goes under the reason, from where the
  words start, as Recorded's actions do, so a long reason has the row's
  width; × keeps its column (`?dl=failed`). It keeps the destination and quality. Refused,
  the server's reason takes the failure's place in the row, drawn the
  same (`?dl=refused`).
- **Remove downloads once watched**: a switch in the storage panel,
  under Notify me, off unless turned on (`?watched=remove`), for a
  profile that manages. It's this device's, kept by the server with the
  device, for every profile's downloads here: a download watched to the
  end (into the end credits) here is removed from it, the next episode's
  left alone. For anyone else, where it's on, one line in its place:
  "Downloads watched to the end are removed from this device." Not shown
  offline.
- **Trash can or ×** (the owner's call): a row's end button is a trash
  can (collections' `trash`, 20px in the same 44px target) where it
  deletes a download that's on a device, This device's rows and those on
  another device in Other devices; × where it cancels one not there yet
  (queued, converting, ready, coming in, cleared) or clears a failed
  row. Its name says which, in full: "Remove Heat from this device",
  "Cancel Heat for iPad", "Cancel Heat for this device" (Coming to this
  device), "Clear Heat" (a failed row, on either tab). Remove season and
  Remove all stay words.
  Everywhere else in the app × stays.
- **Remove all from this device**: a quiet `danger` text button at the
  foot. It and Remove season ask first, in a dialog ("Remove all 3
  downloads from this device?", what it frees, that they can be
  downloaded again while Bosh is reachable; Cancel and a filled danger
  **Remove 3 downloads**). One episode's dialog names its show: "Remove
  Slow Horses S5 E1 from this device?". They remove what the page shows;
  in Everyone, where that's more than one profile's, the dialog says
  whose: "That frees 21 GB: 6 of yours, 2 of Alex’s and 1 of Robin’s."
  In Mine, on a device holding other profiles' downloads too, the foot
  says **Remove all of yours from this device** (not offline, when the
  page is one profile's).
  One row's trash can on this page doesn't ask while Bosh is
  reachable; offline it does, since what's removed can't come back until
  then.
- **None yet** (`?dl=empty`): the empty pattern, "Nothing downloaded yet."
  and "Choose Download on a film or an episode to watch it without Bosh."
- **Where there's no Downloads** (a profile whose limits have downloads
  off), its address answers with the empty pattern saying why
  ("Downloads are off for Kids.") and **Go to Home**.

**Where this device can't keep downloads** (`?tv`, `?dl=nokeep`), or the
profile may not download here (as Robin at phone width): the same page,
its entry in the same places, for following and removing what's on the
account's other devices: Other devices alone, with no tabs, under a
panel on this device. Nothing here is this device's, so there's no
storage panel, no On this device, Coming or Remove all, and rows don't
open a menu or play. In Safari on an iPhone or iPad, where installing
would let it download, the panel is This device's tab instead (above).

- **This device's panel**, in the storage panel's place (`sunken`,
  `radius-lg`), saying what this browser can do about it:
  - **Safari on an iPhone or iPad**, where installing is the only way
    (This device's tab, in its list's place):
    the app icon at 48px, "Keep downloads on this iPhone" (semibold
    `text-md`), "Safari keeps them only in Bosh's Home Screen app.", then
    three numbered steps, each number in a 24px `tint-soft` circle, with
    Safari's own glyphs inline in `primary-strong`: "Tap **Share** [the
    box with the arrow] in Safari's toolbar.", "Choose **Add to Home
    Screen** [the square with a plus].", "Open Bosh from your Home
    Screen." The browser offers no prompt there, so the steps are the
    whole of it.
  - **A TV's browser**: the TV icon in the empty pattern's circle, "This
    TV's browser can't keep downloads" and "Choose Download on a film or
    an episode to send it to your phone, tablet or computer." No steps:
    nothing it could install keeps files.
  - **A browser without the storage, file writing, hashes or a service
    worker**: a browser icon, "This browser can't keep downloads", "Open
    Bosh in a current Chrome, Edge, Firefox or Safari to keep them here.
    Download on a title still sends one to your other devices." (the
    last sentence only where the profile may send).
  - **A device the profile may not download to** (it could keep them):
    the phone icon, "Downloads to this iPhone aren’t on for you", then
    where it may: "You download on Study computer or iPad. Choose Download
    there.", or, where it may send, "Choose Download on a film or an
    episode to send it to Study computer or iPad." With no device at all
    chosen: "Simon chooses the devices you download to." No steps, and
    no ask: it's the main profile's to change, in the profile's limits.
  - On a TV with sending off, the TV's line becomes "Choose Download on
    Study computer or iPad instead." (or "your phone, tablet or computer").
**Other devices** (`#downloads/other`, `?twins=1` for two of one
name): the account's other devices that keep downloads (they're the
account's, not a profile's), with what each holds of this profile's
(every profile's, in Everyone), as it was at its last check-in. A
profile that manages sees every one; anyone else, those it may download
to and any holding its downloads (Robin: the iPad). A device checks in
only when Bosh opens there (nothing does in the background on an iPhone
or iPad), so each device's line says so.

- **Each device**, a section of its own: its name ("iPhone · Bosh app",
  or the one it was given) at `subheading` with its count, the count
  kept on the line of the name's last word so it never wraps alone, and
  at the end, for a profile that manages, ⋯ (a 36px quiet icon button,
  44px on touch, named "More for iPhone · Bosh app"), opening the
  overflow menu (a sheet on phones) with **Rename** (pencil) and
  **Remove** (trash, `danger`); then a `muted` line on when it last
  checked in ("As it was when Bosh last opened there, 2 hours ago.",
  "…, 3 weeks ago."; just "As it was when Bosh last opened there."
  where the heading says when already, beside another of its name), then
  its rows in every state: what's moving first (coming
  in, short of room, ready, converting, queued, cleared), then what's on
  it, then failed. A device with none says "No downloads." There's no
  "Any of your devices" group: a download is always for one device.
- **An older device of a name another has** (`?twins=old`): under its
  line, for a profile that manages, one `ink-soft` line, "Another iPhone
  opened Bosh 2 hours ago. If this one isn’t used any more, remove it.",
  and **Remove** (secondary, small; named "Remove iPhone · Bosh app
  (opened last month)"), which opens the question its ⋯ menu does. Only
  where Bosh hasn't opened there for 30 days, another of the name opened within
  7, and nobody named either ([web.md](specs/web.md#offline-downloads)).
- **A row** is the page's row, with the device left out of its words, as
  the heading says it: "Queued on the server", "Converting 42% · about
  12 min" and "Downloading 35%" with the thin bar,
  "Ready · it comes when Bosh opens there", "Cleared before it came ·
  made again when Bosh opens there", "Downloaded · 720p · 1.0 GB",
  "Removed · it goes when Bosh opens there" (with nothing at its end),
  a failure's reason in `danger` behind the alert icon. Episodes name
  their show. × at the end cancels one under
  way or clears one failed ("Clear Heat"); the trash can removes one that's there (the
  device does it when it next checks in); each named with the device
  ("Cancel Slow Horses S5 E6 for iPhone", "Remove Heat from iPad"), and
  whose where it's another profile's, in Everyone ("Remove Robin’s Shrek
  from iPad"). It doesn't ask, but the row stays until the page is left:
  its still gray, its title struck through, its words in `muted`, a
  failed one's too, "Canceled" (or "Removed · it
  goes when Bosh opens there" for one on its device, a failed one its
  device is still to remove included, "Removed" for any other failed one),
  and **Undo** (quiet, small) where the button was, named
  "Undo removing Heat" ("Undo canceling Heat" for one canceled),
  which takes focus. The heading's count leaves it out (and goes, at
  none). A TV's remote presses OK easily, and a download
  canceled can only be asked for again. One canceled that reaches its
  device before the page is left stays there: its row is back as
  Downloaded, its trash can taking focus from Undo, and "Tenet had already
  reached iPad." is announced; one seen to fail
  is cleared. A title's Download menu closes
  once it's done, with no row left for Undo, so there Remove asks first.
- **Offline**, the other devices' downloads are the server's to say:
  where this device can't keep any, the panel stays and one `muted` line
  replaces the list, "Simon's server
  can't be reached, so your devices' downloads can't be shown."
- **None yet** (`?tv&dl=empty`): under the panel, one `muted` line, "None
  of your devices has downloads yet." ("None of the account’s devices
  has downloads yet." in Everyone). The panel already says how to send
  one.
- **TV**: the same, at the TV's sizes, the × holding focus ringed. A TV
  icon (a screen on two feet) in the panel.

**Renaming a device**: **Rename**, on This device's name for any
profile (the same name as Account → Apps and devices → This browser) or
on a device's heading for a profile that manages, opens a small dialog, "Rename this device" (or "Rename iPad ·
Bosh app"), with one field, **Name**, holding the current name, its
own as the placeholder; 40 characters at most, spaces run together.
Save keeps it; empty, or the device's own name, goes back to the
device's own. Renamed, the dialog adds **Use its own name, iPhone · Bosh
app** (quiet). The status says "iPhone · Bosh app (opened 3 weeks ago) is
now Old iPhone." The name is the person's: the server keeps it, and the
device's own name, sent at each check-in, doesn't replace it. It shows
wherever the device is named: the Download menu, these headings, the
cast menu, Activity and the queue's "Added on".

**Removing a device**, for a profile that manages: **Remove** on a
device's heading asks first, in a dialog: "Remove iPad · Bosh app?",
then what ends, every profile's, as removing it ends them all: "Its 10
downloads end: 4 of yours and 6 of Robin’s. They go from it the next
time Bosh opens there." (`?whose=everyone#downloads/other`, Remove on
the iPad), "Its 4 downloads end, and go from it the next time Bosh opens
there." when all are this profile's, "Its 6 downloads end, all Robin’s,
and go…" when none are; then "If Bosh opens there again, it's added as
a new device.", and, for each profile that downloads only on chosen
devices among them this one, what it's left with: "Robin then downloads
only on Study computer and Swiftfin on iPad." (or "…nowhere, until Simon chooses a device."),
as the device comes back new, on nobody's list. Cancel and a filled
danger **Remove device**. It counts every profile's whether Mine or
Everyone is showing.
Its section goes, and the status says "Removed iPad · Bosh app." A
device unseen for a year with nothing waiting for it is forgotten by
itself.

**Jellyfin apps**, for a profile that manages, last on Other devices
and quiet: a heading with the count, the line "They keep downloads of
their own, so none show here.", then a hairline row for each app the
account signs in to, a 20px `muted` phone or TV icon, its name
("Swiftfin · iPad", weight 500) and "Last used yesterday", then ⋯ with
**Rename** and **Remove**, as a device's heading has them. They never
hold Bosh's converted downloads, so neither tab lists them otherwise,
and a profile that doesn't manage never sees them here; they're there to
be chosen in a profile's limits. Renaming is a device's. Removing signs
the app out, as ending it in Apps and devices does: "Remove Swiftfin ·
iPad?", "Swiftfin on iPad is signed out. If it signs in again, it’s
added as a new device. Robin then downloads only on Study computer and
iPad." (`?whose=everyone#downloads/other`).

**Two devices with one name**, until one is renamed: each adds when it
last opened Bosh, "(opened 3 weeks ago)", in its heading on Other
devices, the Download menu's For, Activity's queue's device column and
sentences on Downloads that name it ("Ready. It comes to iPhone · Bosh
app (opened 3 weeks ago) the next time Bosh opens there."). Where that's
the same too, each is numbered, and listed in that order, each keeping
its number from one look to the next: "Android · Chrome (1st, opened
this minute)", "Android · Chrome (2nd, opened this minute)"
(`?twins=2#downloads/other`). Renaming one is what really tells them
apart.

**The space for downloads** (`index.html#settings/playback`): a
**Downloads** section in Settings → Playback, after Video conversion,
saving on its own. **Space for converted downloads**, a number and its
unit side by side (a select, GB or TB; decimal, so 1 TB is 1,000 GB),
16rem together, 50 GB until changed; the hint: "Converted downloads wait
in the data folder for up to 7 days. Once collected, they stay for up to
30, ready for another device. When it's full, those already collected go
first, then the oldest. They're made again when asked." Under it, what's in use,
tabular ("**12.4 GB** in use now."), and **See the queue in Activity**.
Set below what's in use, that line turns `caution` with the alert icon:
"12.4 GB is in use now, so some are cleared within the hour, those
already collected first." It's kept in whole gigabytes, as the server keeps it (a TB
figure takes three decimals, rounded to the GB). Changing the unit shows
the same space in it and saves nothing. Out of range, the field's error:
"Enter from 1 GB to 100 TB." Changed, **Use the default, 50 GB**
(quiet) follows. The area's line becomes "How media plays on each
device, and what's converted for it."

**When a disk is low** (`index.html#settings/playback`): **Low disk
space**, after Downloads, saving on its own. The line "When a disk has
less free than the smaller of these, administrators are told and new
downloads wait.", then two fields side by side (stacked on phones), 16rem
each: **Free space, in GB** and **Share of the disk, in %**, 5 and 5
until changed. The hint: "On a large disk, the free space is usually the
smaller. Downloads under way always stop at 1 GB free, or at 5% of a disk
smaller than 20 GB, and a disk is always low by then." Each saves as it's
left. Out of range, its error: "Enter from 1 to 1,000 GB.", "Enter from 1 to 50%." Changed, **Use
the defaults, 5 GB and 5%** (quiet) follows.

**Nudges** (web push): a browser can't download in the background
everywhere (an iPhone never does), so the server nudges the device that
downloads wait for. It sends one when downloads are ready and the device
hasn't checked in, or when a collection stalled; grouped per device, at
most one a device every few hours, none while notifications are paused,
only to that device, and none once it checks in. Tapping it opens Bosh at
Downloads, which collects.

- **The ask** (`?dl=ask#title/…`): at a person's first download to this
  device, the menu stays open after Download and asks instead of
  closing: the queued line as its head, a bell, "Get a notification when
  downloads are ready to collect?", then **Allow** (filled) and **Not
  now** side by side. The browser's own prompt follows Allow, from that
  tap, never before it. Either answer closes the menu, and it's never
  asked again. Not asked where push can't reach (a TV, Safari on an
  iPhone or iPad outside the Home Screen app), nor for a download sent
  to another device.
- **What it says**, as the phone draws it (`?nudge=ready`,
  `?nudge=stalled`): "3 downloads are ready for iPhone. Open Bosh to
  download them." and "Downloads paused on iPhone. Open Bosh to finish."
  The device's name, as Downloads names it; no titles, which a locked
  screen would show. The push only shows the notification, on Android
  too (`?nudge=android`): tapped, it opens Downloads, whose check-in
  hands the files to Background Fetch, so Bosh can be closed straight
  away and the browser's own progress notification takes over:
  "Downloading 3 episodes", "1.2 GB of 3.4 GB" and its bar.
- **Turning it off**: one switch in the storage panel, "Notify me when
  downloads are ready", also in Account → Notifications as
  Downloads' Push box. Turning it off leaves other kinds alone. Where the
  browser's settings block it (`?push=blocked`), the switch can't be
  turned on and says "Blocked in this browser’s settings."
- **Refused by the server** (`?push=refused&refuse=full`,
  `?push=off&refuse=unknown`): turned on, from the switch or the ask's
  Allow, and the server says no, the switch turns back off and says why
  under it, in the caution color, until it's touched again: "Turned off:
  10 of your devices already get notifications." or "Turned off: Bosh
  didn’t recognize this device. Try again." The ask's menu closes on
  "Notifications couldn’t be turned on. Downloads says why."

**Opened offline** (`?offline=1#downloads`): when the app opens with no
server, Downloads is the whole app, for the profile last used in this
browser.

- Nothing else in the navigation: the sidebar holds the logo and
  Downloads, the same entry as online, now first under the logo with
  nothing around it, so the app offline is the app online with the rest
  taken away. There's no top bar (search, casting, the notifications
  bell and the user menu all need the server) and no bottom bar on
  phones. Any other address comes back to Downloads.
- Under the title, one quiet line with the offline icon: "Simon's server
  can't be reached." No notice box: it isn't anyone's mistake, and the
  page below is what works.
- On this device as online. Coming to this device stays, still, under one line, "These go on when
  Bosh is reachable.", each row saying where it stopped ("Downloaded
  35%", "Queued"). Other devices goes, and with it the tabs: it's the
  server's to say. Failed rows can only be removed.
- **An offline limit**, for a profile with an age limit or a PIN whose
  limits set one (Settings → Users, the profile's Playing: "Downloads
  play without Bosh for" 1, 3, 7, 14 or 30 days; "As long as they're
  kept" unless set). Offline, On this device's line says until when:
  "These play without Bosh until Friday, 6:40 PM." (`?offline=1&dl=limit`,
  as Robin). Past it (`?offline=1&dl=locked`), the player's address
  comes back to Downloads, and the line reads "These play again once
  Bosh is reached. Without it, they play for 7 days at a time.", in
  `ink-soft`; the rows' stills go gray and they don't play, but stay,
  and the trash can still removes one. Online nothing is said: the limit is for
  time away, and reaching Bosh starts it again.
- **Back online** (`?offline=back#home`): the full navigation returns on
  its own, on the page the person left, where it was scrolled; on Downloads
  where the app opened offline. A playing download continues
  until the person leaves the player, whichever way the connection changes.
- **Playing offline** (`?offline=1#play/show-slow-horses/5/2/resume/state-offline`):
  the same player, with the stored file. The play-mode badge reads
  "Downloaded · 720p" and opens nothing; Settings keeps Playback speed
  and Chapters, and shows Quality as a fact ("720p, as downloaded") with
  no way in; How it plays and the queue's button aren't there, being the
  server's. Played from a work's page in the online app
  (`#play/film-1538251548/resume/state-offline`), × reads "Leave the
  player" and goes back there, and while Bosh answers, Settings ends
  with **Stream instead**, a plain row, which streams from where it is. Audio and subtitles list only those downloaded with it, with
  "Only the audio and subtitles downloaded with it." under them. Skip
  intro and Next work, the next being the next download of the show on
  the device. At an episode's end with nothing more of the show kept
  here and Bosh out of reach, it stops: the picture gives way to the
  offline icon and "Nothing more of Slow Horses is downloaded here, and
  Bosh can't be reached.", as the missing file's line is drawn, and the
  controls stay. Casting, versions and watching together are already the
  shell's, which offline hasn't.
- **A PIN offline**: offline, downloads open with no PIN asked. Account →
  Profile → PIN, for a profile with one, adds a `muted` line with the
  download icon: "Your downloads play without the PIN when Bosh can't be
  reached, so you may want them on a device of your own."

### Progress and status bars

- Playback progress: a thin `spring` bar on art, a `progress` element named
  "Playback progress".
- **Getting ready** (`?state=filling#home`). Before anything can play,
  use this heading and say when watching can start. Once a feature is
  available, let it lead. Replace the heading with “Scanning TV Shows”
  in a slim `sunken` strip between the feature and Recently Added. Offer
  **See the scan** for administrators, opening the stages in Settings.
  On TV start on the featured title's **Details** when present. Down
  reaches the scan action and Up returns.
  - Lead with the library with the most left and keep it there until it
    finishes. Name it beside files ready, a 10px track (14px on TV)
    and the estimate once known. On phones show just the library name
    beside the count and action. Give the 9px track the full line below,
    then put the other library and time left at opposite ends of the
    last line. Show a visible start to the fill at
    small positive percentages. Respect reduced motion.
  - Name the other scan underneath, or give a count for several. Replace
    it with a line for each library as it finishes, even on returning
    Home. Once all finish, **First scan finished** and **Dismiss**.
    Announce milestones and completions politely. Add `&scan=start`,
    `&scan=partial` or `&scan=done` before the hash to inspect the stages.
  - A move from Plex takes the block's place. Keep the slim line with
    its step, the scan it waits for and **See how it's going**, or the
    reason it stopped and **Sign in with Plex** when needed. A profile
    whose history is coming sees progress without the action.
- A library's own first scan (`?state=filling#library`): time left once
  known, and one bar of files ready, for everyone; administrators also get
  Details, which opens the stages (found, read, grouped, identified,
  fetched, each with a count) in Settings.
- The server bar, under the top bar: out of reach (retrying, with Try
  now), connected again, or a newer server (Reload, Later).

### Badges and pills

Small `full`-cornered labels: counts (`spring-soft` with `on-spring`, or
`primary` for unread notifications), states (Online, Offline, Running), "Best
match", "Administrators".

### Long names

A label, or a value in a smart collection's rule, holds up to 255
characters. The name gives way, never the sentence or the control around it,
and nothing scrolls sideways:

- **A label's chip** (a profile's limits, an invitation) wraps to two lines,
  then "…", as wide as its row allows, so labels that begin alike are told
  apart as far as that goes. Its icon, lock and remove button keep their size,
  and its corners are a one-line pill's (22px), so a second line doesn't round
  them further.
- **A chip in a rule** (labels, people, genres, collections) keeps to one
  line, then "…".
- **In a sentence** (the plan of a move from Plex, an invitation's summary,
  What Kids sees, a rule in words, what failed in Tasks), each name past 40 characters is cut to
  39 and "…", and the rest of the sentence stays whole. `NamesIn` does it,
  for sentences the server words too. A name written right to left is set
  apart, so names beside it keep their order.
- **On its own** (a library in the sidebar, a title on a card, a device, a
  profile, a face), a name written right to left is cut at its own end, never
  at its beginning (`dir="auto"` on what cuts it). On one line it keeps the
  page's side (`text-align: left`). On the two or three lines of a card, a
  face or a phone's queue, the lines meet at the right, as wide as the longest
  (`width: fit-content`), so "…" follows the last word.
- **In a line with other words** ("S2 E3 · The Long Night", "On Kitchen TV",
  "Next: Tenet · 2 more"), a name written right to left doesn't turn the line around. The
  time before it keeps its place, what follows is drawn before the name grows,
  and the name is cut at its own end. With no room for a word of it, the name
  goes with what leads to it and what follows. `NamesLine` does it, and leaves a line of other
  names as it was. Several names keep the page's order, each in its own
  direction. A line that wraps (`wraps`) has room for them whole, so it only
  sets them apart. In a line cut after its second (an episode in search, or
  next in a phone's queue), `NamesIn` shortens such a name, as in a sentence.
- **In full**: on the title page, in Edit labels, and to a screen reader
  wherever a name is cut, in the remove button's name too.

### Notices

A box with an icon, a bold first sentence and what to do: **good**
(`tint`), **trouble** (`well`; busy, offline, waiting, unavailable: a
work whose folder is out of reach isn't anyone's mistake, so its icon is
the offline one and never `danger`; on night, `on-night-soft` in a faint
`on-night` circle), **problem** (`danger-soft`; wrong, refused, failed),
**caution** (`caution-soft` with a `caution` edge at 40% and a `caution`
icon; a warning to stop and decide, as Quick Connect's request from
outside the home). Announced as `role="alert"`
when they report an error the person caused, else `role="status"`.

### Appearance

Account → Profile → Appearance (`index.html#account/profile/appearance`),
second on the page, after Name and picture. Choosing saves at once (the
Saved mark, as the page's other sections) and redraws Bosh in it: the page
itself is the preview.

- **Theme**: five swatch cards in a row (three and two on phones), each a
  little page in that theme (its sidebar, a title, two lines, a primary
  button and a tint chip), light in the upper left and dark across the
  lower right, then the name and a few words. The chosen card has a
  `primary-strong` edge on `tint-soft` and a check badge at its corner, so it
  doesn't lean on the color alone.
- **Fonts**: four rows, each the profile's hero film's title and a line
  of its meta in that set's faces, at the profile's text size, then the
  set's name and what it's for, in plain words rather than the faces'
  names; the chosen one is marked as a theme card is.
- **Text size**, between Theme and Fonts so its effect shows in the
  samples right under it: Standard and Larger, a two-part segmented
  control, with a hint that it goes with any font set. Choosing Larger
  redraws the page, samples and preview included, a step up.
- **Light or dark, on this browser**: System, Light, and Dark, with a hint that only
  this browser keeps them.
- **Preview**: beside the choices when the section is 600px or wider, and
  none narrower, where
  it would sit below every choice and the page itself shows them: a film's
  page in small, in the page's own theme and set: a backdrop with its
  title and progress on night, then the title, meta, a line of the
  summary, Resume and My List, and a credit link in `accent`. The film is
  the profile's own hero, so a limited profile sees one it may watch. It shows
  what Account's own page has none of: art, the primary button, the
  display face at size.
- **Only the profile itself sets them.** A main profile setting up
  another profile's limits doesn't see its Appearance, and can neither set
  nor lock its theme, fonts or text size: unlike limits, they protect
  no one, and a child who wants Larger, or Plum, should have it. Kids
  profiles choose their own too.

### Languages

Account → Profile → Languages (`index.html#account/profile`), after
Appearance. Each field saves as it changes, under the section's Saved mark.

- **Your language** first: the server's, named as it is ("The server's
  (English)"), then, after a line, languages, each named in itself. Its
  hint is one line: Bosh uses it wherever you don't choose otherwise.
- **Where Bosh has no translation for Your language**, beside it, it says
  which it's shown in instead, and comes and goes as Your language
  changes. With one language shipped, as today, there's nothing to choose,
  so it's said in plain words at a field's height, not a select of one:
  "Bosh is shown in" over "English", with "Bosh isn't in Dutch yet."
  beneath. With more, it's **Show Bosh in**, a select:
  "This browser's (English)" first, each browser's own, a new profile's;
  then, after a line, the languages Bosh ships, each in itself; with
  "Bosh isn't in Dutch yet." beneath.
- **Audio** next: "Your language (English)" first, the bracket naming the
  language in effect, so it changes with Your language; then The original
  language; then, after a line, languages. Its hint says what plays when a
  copy hasn't it.
- **Subtitles** (Off, When it isn't my language, Always), and, unless
  Off, **Subtitle language**: "Your language (English)" first, as Audio's,
  then, after a line, languages.
- **The line**, in every list here, sets the leading choices (the
  server's, the browser's, Your language, The original language) apart
  from the languages. It is an `<hr>` in the select. Current Chrome,
  Safari and Firefox draw it; an older browser leaves it out, and the
  list reads as it did, without a stand-in.
- The fields sit two to a row (one on phones), in the order above.

### A library's language and country

Settings → Libraries: in Add a library (`index.html#settings/libraries/new`),
between the name and the folders, and on a library's own page under
Language and country (`index.html#settings/libraries/library`). Two
selects, side by side (one on phones), saved as they change on a
library's page:

- **Language for titles and summaries**: "The server's (English)" first,
  followed as the server's changes; then, after a line, languages, each
  named in itself.
- **Country**: "The server's (United States)" first, as Language's; then,
  after a line, countries.
- The line is the one under Languages: an `<hr>` in the select, left out
  by a browser that doesn't draw it.

### Account email

AE1, mock menu → Account email. The [account rules](specs/accounts.md#account-email)
apply before any delivery channel is enabled.

- **Owner setup** (`signin.html#setup/account`) and **Make an account**
  (`#settings/users`) offer an optional email address. Keep the sign-in
  name separate. The person can verify later, even if there is no SMTP
  connection at setup.
- **Account → Email** (`#account/email`) sits between Sign-in and Sessions
  under Your account. Only the main profile sees it, even before a mail
  server is connected. Show a verified address and any replacement
  on separate lines. Label each. Offer the appropriate confirmation
  before changes, including removal. Keep the old address active during
  a change. Distinguish discarding a pending address from removing both addresses.
  A verification link opened on another profile says the main one looks
  after the account's email and offers **Switch profile**.
- **Verification email** (`mockups/web/verification.html`) names the
  server, shows a single action, expiry, fallback link and what to do
  if unexpected. The link opens **Verify email** (`#account/email/verify`)
  for explicit confirmation. A stale link offers a new link when possible, or a return to
  Email. Show unavailable, failed and resend states on the Email page.

### The account list

Settings → Users (`index.html#settings/users`): one row per account, cut
to what an administrator scans for. The main profile's face (the others'
small beside it on the desk), then the name with a role pill (Owner or
Administrator; members have none) and a **Two-step** badge where it's on
(Disabled replaces both); under it one quiet line: sign-in name, how many
profiles, a small house with **Home network** where the account is on it,
and last seen ("Watching now" in `primary-strong`). The list never says
"home" alone: Home is the product's first page. The
row's **+ Profile** button ends it. Sessions, what Home means and the
danger zone are on the account's page. The same two lines serve 3
accounts, 30 and a phone. Above 8 accounts a search field appears; a segmented filter of three
(Everyone, Administrators, No second step) and a **More** menu beside it
(Away from home network, Disabled), each with its count, an empty one left
out, is there from the first account, so 3 accounts and 30 read the same
way (the mock's **30 accounts** switch).
Tabs: Accounts, Invitations (with its count), Home network.

**Email invitations** (TE1, mock menu → Email invitations).

- **Users → Invitations → Invite someone** (`?mail=on#settings/users/invitations/new`).
  With the [shared mail server](specs/integrations.md#mail-server) connected, the optional email address comes just before the action.
  Entering it changes Make the invitation to Send invitation. The
  administrator's private label stays separate. For a home-only address, say
  “The recipient must be connected to your home network to accept this
  invitation.” Keep the separate Tailscale hint for private Tailscale
  addresses. Without SMTP keep the link flow.
- **Invitation made** shows the link once with Copy. **Invitation sent**
  means the mail server accepted it. Both say it's the only time the link
  is shown ([Shown once](#shown-once)). On failure (`?mail=failed`) offer
  Try again on that same invitation. At the send limit (`?mail=limited`)
  say so, with Try again and Copy. If acceptance is uncertain (`?mail=unknown`),
  suggest checking with the recipient before sharing the link again.
  In the list keep send status separate from the
  invitation's state. Give an unlabeled invitation a stable number on
  the result, list and withdrawal confirmation. Never use the recipient
  as the label. Show the original recipient separately on waiting
  invitations to administrators who can manage them. Hide it on use,
  withdrawal or expiry.
- **Join from email** (`signin.html?mail=invite#invite`) prefills the
  optional address on each sign-in path. A copied link leaves it blank.
  Let the person edit or clear it and verify separately. After joining,
  the main profile manages the address in **Account → Email**.
- **Invitation email** (`mockups/web/invitation.html`). A short letter
  with the library and inviter first, a single Accept invitation action,
  expiry and a visible fallback link. Use system type and inline styles
  without external assets. The sample opens the mock join screen. See
  [email invitations](specs/accounts.md#email-invitations) for delivery.

**Account or profile** is said where people choose. Above the list, two
short lines: an account is a person who signs in (invite them); a profile
is someone watching on an account, like a child on a parent's, who doesn't
sign in. An inline reference to a button in running text ("add one with
+ Profile") is plain bold text on the sentence's baseline, its icon sized
in `em` and sunk to the baseline: never a chip with its own line box.
Each account's row ends with its own **+ Profile** button (named "Add a
profile to Simon's account" for screen readers), beside the
link to the account, so adding a profile never goes through Invite
someone. Invite someone's page opens by saying it makes a new account and
offers "Add a profile…" to a chosen account instead. The Make an account
and Add a profile dialogs each say the other exists, and Make an account
says that it starts with every library and no age limit.

### The limits editor

A profile's limits, for administrators (`#settings/users/a/simon/kids`) and
for an account's main profile (`#account/profiles/kids`): the same editor
in both. Every change saves on its own and says "Saved".

- **Three tabs** under the title (and under an administrator's role line),
  in the section-links style of Downloads and Activity. Their names are
  short, as the title names the profile; the tab list's label carries
  the name for screen readers ("Kids' limits"):
  - **Sees** (the profile's own address): Libraries, Age limit and
    Labels. The page opens here, a new profile's too.
  - **Can do** (`/can-do`): Playing (streams, away from home,
    conversion, subtitles), Downloads, Live TV and, for administrators
    once a library takes requests, Requests.
  - **Profile** (`/profile`): Name, PIN and Removing on Account →
    Profiles; Role, PIN and Deleting for an administrator.

  Each tab is its own address, so it can be linked to and Back steps
  between them; arriving on one goes to the top. On a phone the three share
  the width, each on one line. The
  notice of a main profile's limits ("Priya's own limits are as far as Mila
  can go") heads both limit tabs.
- **One page, no tabs**, where there are no limits: an administrator's
  profile (Name, PIN, the notice that limits don't apply, Removing) and
  the owner's.

- **Downloads**, a section of its own: the three permissions and the
  offline limit ([Who may download where](#who-may-download-where)).

- **Age limit**: a segmented choice (No limit, A rating, An age, A
  birthday). All three come down to an age, and a readout under it says so
  in a numeral chip: "Kids is held to age 9. 10 on March 1, 2027, and the
  limit ends at 21." A birthday is a month and year only. Only A rating
  keeps a line under the choice, as what it means can't be seen: "The
  rating a work was given where it was rated counts…". An age and A
  birthday have none (the readout says the rest), and No limit shows
  nothing under the choice.
- **Playing**: Streams at once has no line but the main profile's cap
  ("At most 2, as Priya."); Watch away from home and Convert video have
  none (a locked switch still says why); Add subtitles keeps "Uploading
  them, or fetching them from a subtitle service."
- **Labels** (the same component on a profile's limits and on a new
  invitation): a one-line intro says whose tags they are: an
  administrator reads "Your own tags on works, added on a work's page.", a
  main profile "Tags your server's administrators put on works.". Below it a summary row, "None" or "Hides 1 label ·
  Shows 1", with **Add labels**, **Change** or **Done** (a disclosure button:
focus stays on it). The lists are
  **collapsed while nothing is set** and open once labels are set, so
  what applies is in view; toggling is remembered for the visit. Open:
  "Hide works with these labels" (`danger-soft` chips, a long label's on
  [two lines](#long-names)) and "Also show
  works with these labels", each with a line on what it does and an Add
  select; shown labels take **As well as the rest** or **Instead of the
  rest**; and a closing line: "If a work has labels in both lists, it
  stays hidden." The hide list has no line of its own: its heading says it.
- **Labels follow the age limit.** Hiding works the same with or without
  one (keeping “Scary” from an adult, say). Showing past the limit means
  nothing without a limit, so with none the show list becomes **Only show
  works with these labels** ("Leave it empty to show everything"), and
  labels left from a removed age limit say they change nothing until one
  is set, with **Show only these works instead**. The summary row and
  What Grandad sees leave idle labels out. A new invitation follows its
  own age limit the same way.
- **Beside it, What Kids sees**, on every tab on the desk and on a TV
  (sticky; a TV keeps it on every tab whatever its width), and on Sees
  only on a phone (below): the count of works the profile reaches and a bar of it against the
  whole server, the limits as plain sentences, and **Check a title**,
  which says whether one work would be shown and why. It's the editor's
  proof: change a limit and the count moves. The sentences come in the
  tabs' two groups: what it sees under the count, then, under a `line`
  rule and a small **What Kids can do** heading, playing, downloads,
  Live TV and, for an administrator once a library takes requests,
  Requests ("Requests films and shows." or "No requests.").
- **The age line says the age once.** Set by a rating, it names the
  rating and its country, and the age only where the rating's name
  doesn't carry it: "Works rated up to 15 in the UK.", "Works rated up
  to R in the US, about age 17.", "Works rated up to U in the UK, for all
  ages.". Set by an age or a birthday, it gives the age, and the server's
  rating that age reaches, unless its name already carries the age:
  "Works rated for age 9 and under (PG in the UK).", "Works rated for
  age 17 and under (15 in the UK).", "Works rated for age 15 and
  under.". A rating Bosh no longer knows names only the rating; a birthday adds when it goes up ("Goes up with Kids' birthday:
  10 on March 1, 2027, and the limit ends at 21."). No limit: "Every age
  rating."
- **Each sentence links to where it's changed**: its tab, then its
  section, which takes focus (the age and unrated lines go to Age limit,
  the label lines to Labels, and so on). On its own tab it only moves to
  the section. A sentence is drawn as text, not as a link, with a
  chevron that shows on hover and focus (always on a phone) and a `well`
  wash on hover; screen readers hear "…. Change it in Downloads".
- **Narrow, never widen**: a member's other profiles are limited within
  their main profile's limits. Where the main profile has a limit, the
  editor opens with a notice saying so ("Priya's own limits are as far as
  Mila can go", then those limits) and choices past them are grayed out,
  not hidden. That includes the role: a profile can't be made an
  administrator while its main profile is a member, and the hint says why.
- **A new profile starts at its main profile's limits**, and the Add a
  profile dialog says so; under an administrator that's every library and
  rating, so the dialog says to narrow them on the next page, which it
  opens.
- **A PIN on another profile** is set, changed or removed by that profile
  or by the account's main profile (Account → Profiles → Kids, PIN), and
  the main profile is never asked for it, so a child's PIN can't lock a
  parent out.
- **Live TV**: a **Watch Live TV** switch, its line only when off
  ("Live TV isn't in Kids' sidebar."); under it **Channel groups**,
  Every group ("And new ones as providers add them") or Only these, a
  checkbox a group with its channel count, as Libraries' list is drawn;
  with no line under them; then a **Record programs** switch ("Recordings
  land in the libraries it sees." on, "It watches, but has no Record and
  no Recordings page." off). Groups past the main profile's are grayed out with
  "Not one of Priya's groups". What Kids sees says it in words: "Live TV:
  Kids only, without recording".
- **Requests** (Can do, for administrators, once a library takes
  requests, or while it's on): a **Request films and shows** switch, "Alex
  can ask for what isn't here, and it's fetched straight away." on, "Alex
  can't ask for what isn't here." off. An administrator's main profile
  always may.
- **Live TV with thousands of groups** (the mock's large lineup): Only
  these becomes a picker. The chosen groups sit above it as chips, each
  with its region tag and a remove ×, and a count ("12 groups, 135
  channels"). Under the chips are Find a group and the regions as rows,
  each with a tri-state checkbox (all, some, none of its groups), its
  counts and a disclosure that opens its groups (up to 200 shown; find
  narrows them). The summary names three groups and counts the rest:
  "Live TV: only US Sport, UK News, Kids and 9 more groups".
- **On a phone** (one column, below 900px), What Kids sees shows on Sees
  only (on Can do and Profile its count isn't about the tab), between the
  tabs and the sections, closed to its heading, the count and
  the bar, with **More** (a disclosure button, quiet, a chevron) at the
  heading's end. More opens the sentences and Check a title in place;
  open or closed is remembered for the visit. A sentence's link closes
  it again on its way, so the section lands under the top bar.

#### Who may download where

Three permissions, part of a profile's limits, in the editor's
**Downloads** section, on Robin's Can do tab
(`#account/profiles/robin/can-do`, `/alex/can-do`, `/kids/can-do`; an
administrator's `#settings/users/a/priya/priya/can-do` for a main
profile). Set
by the account's main profile for its other profiles, and by
administrators for any account. Only they open the editor, so a profile
that manages without being the main profile never gives managing (the
server refuses it too). A new profile downloads on any device, and
neither sends nor manages.

- **Download on**: a radio list, as Libraries' is drawn, straight under
  the section's heading, with no visible legend ("Download on" only for
  screen readers). **Off** (no downloads of any kind, none in Jellyfin
  apps either, and no Downloads page); **Any device** (devices added
  later too); **Only these devices** ("Not devices added later"), which
  opens the account's devices that keep downloads as checkboxes, each
  with its name and "Last opened Bosh 2 hours ago" ("Opened 3 weeks ago"
  beside another of its name), all checked as it's chosen. Under a small
  `muted` **Apps** subheading below them, the Jellyfin apps the account
  signs in to, each by the app and the device it's on, "Swiftfin ·
  iPad", with "Last used yesterday": ticked, the profile may download in
  that app there too (Robin, on the iPad and in Swiftfin on it). None checked reads as Off, and says so in
  `caution`: "None chosen, so Robin can’t download." With no device yet,
  one line: "None of the account’s devices keeps downloads yet. Each one
  shows here once Bosh opens on it." Off takes the profile's Downloads
  entry and every Download control with it. Only apps ticked counts as
  Off in Bosh (no Download, no Downloads page; sending and managing held
  off, as at Off, and no offline limit) while the apps still download,
  and says so in `caution`: "Only Jellyfin apps: no downloads in Bosh."
  (`?dlapps=1#account/profiles/robin/can-do`).
- **Start downloads from another device**: a switch, with no line under it
  while it can be changed: on, Download on one device may be for another
  among those above. Off, a profile downloads only to
  the device it's on. Held off, and grayed, while the first is Off:
  "Needs downloading on at least one device."
- **Manage everyone’s downloads**: a switch, with a line only when it
  can't be changed: on, the profile sees and removes every profile's
  downloads, renames and removes devices, and chooses which remove
  downloads once watched. Never for a profile with any limit on what it
  sees, its own or its main profile's (an age limit, only some
  libraries, labels hidden or shown only): held off and grayed, with the
  lock and the line "Not with viewing limits." (Robin, Kids; Alex once
  limited to some libraries). Setting such a
  limit turns it off; taking the limit off doesn't turn it back on. Held
  off too while the first is Off, with the same line as sending.
- **Held where it is**, a switch is grayed, its track faded, with a
  16px lock after its label ("can't be changed" for screen readers), so
  it never reads as one simply off; its line, when it has one, says why
  in a few words.
- **The main profile** has all three, always: the section shows them
  set and grayed, with no line under either switch, under one line with the lock, "Priya is the account’s
  main profile, so has all three." But for managing: with any limit on
  what it sees of its own (an age limit, libraries, labels), Manage
  everyone's downloads shows held off, its line "Off while its own limits narrow what it sees." (decided by the owner, #567; Priya, rated R
  and limited to two libraries, `#settings/users/a/priya/priya/can-do`). Administrators' main profiles, having no limits,
  have all three too.
- **A whole member account, off**, by an administrator: on its main
  profile's limits (Settings → Users), the section opens with a switch,
  **Downloads for Priya's account**, "On: Priya, its main profile, has
  all three, and chooses for its other profiles." Off ("Off for every
  profile on it: no downloads of any kind."), the main profile's three
  show held off, each line "Off for Priya's account.", and so do every
  other profile's, under the lock line "Downloads are off for Priya's
  account, so for all its profiles." (`?dlaccount=off`).
- **The offline limit** follows, unchanged, for a profile with an age
  limit or a PIN whose downloads aren't Off: **Play offline for**, "As
  long as they're kept" (unless set), 1, 3, 7, 14 or 30 days, with no
  hint (Robin, set to 7 days): counted from the device's last time with
  Bosh, after which they wait until it reaches Bosh again. Removing
  the PIN of a profile without an age limit clears it, as there's then
  nothing for it to hold to.
- **What Robin sees** says them in one line, with the download icon:
  "Downloads on Study computer, iPad and Swiftfin on iPad only.", "Downloads on any device,
  and starts them from another device. Manages everyone’s downloads."
  (Alex), "No downloads." (Kids).

What each profile then meets: the Download menu offers only the devices
it may download to ([Downloads](#downloads), For, Nowhere from here and
Refused); Downloads shows its own, with Mine or Everyone, Rename, Remove
device and Remove downloads once watched only for a profile that
manages. The mockup's household: Simon is the main profile (all three);
Alex was given sending and managing; Robin, rated 15, downloads on the
Study computer and the iPad only, and in Swiftfin on the iPad; Kids has
downloads off.

### Shown once

A secret Bosh can't show again appears once, with a Copy button and what
it's for: an invitation's link and an app password on their own page,
with a trouble notice ("This is the only time the link is shown. Copy it
now."); two-step's recovery codes in a dialog with Copy and Print (only
the codes print; no Print on a TV), closed by **I've kept them**
([Signing in safely](#signing-in-safely)). There's no Show again: a lost one is withdrawn or
replaced.

### Apps and devices

Account → Apps and devices (`index.html#account/apps`): this browser's
name, then everything signed in that isn't a browser. The account's main
profile lists the account's, in **Your account**; another profile lists
its own, in **You**, with a line saying so ("This browser, and everything
else signed in as you."). Sessions' rows, grouped, at the list's measure
(52rem).

- **This browser**: a section as Settings' are (its heading with the
  "Saved" mark), a line ("What Bosh calls it when you cast and in
  Downloads.") and a Name field, its placeholder the browser's own name
  ("Safari on Mac"), saved as it's left; emptied, it has its own again.
  It's the same name as the Downloads page's Rename on This device; the
  field waits, disabled, until the server has the browser on record.

- **Groups**: **Jellyfin apps**, then **App passwords**; each a
  `text-subheading` heading with its count beside it, `muted` and
  tabular, a line saying what the kind is, and its rows between `line`
  rules (the last row's rule dropped, so the next group's rule is the
  only one). An empty group says "None.". App grants and tool tokens join
  as groups when they come.
- **A row**: a 40px `tint-soft` tile with the kind's icon in
  `primary-strong` (a TV for a Jellyfin app, a key for an app password),
  the name at `font-medium`, two `muted` lines, and **End** (secondary,
  small) at the end, under the text on phones. A Jellyfin app's lines:
  its device, "As Alex" and where from ("from the home network
  (192.168.1.51)"); then how it signed in ("Signed in with the account's
  password", "Approved by Simon with Quick Connect", "Signed in with the
  app password Home Assistant") and first and last use. An app password's:
  "As Simon" and how many apps it has signed in now; then when it was
  made and last used, or "not used yet".
- **Ending one** asks first, in a primary (not danger) confirm, "End Home
  Assistant?": an app is signed out and signs in again with a new
  sign-in; an app password stops working, with the apps it signed in
  ("…and the app it signed in is signed out"). Focus moves to the next
  row's End, else the one before, else the heading.
- **New app password…** (secondary, a plus) under the list opens a dialog:
  what it's for and that it stands in for the password and two-step code,
  one field, "What's it for?" ("So you know which to end later.", no
  placeholder), and **Make the password**. Made, the
  dialog closes and the password is [shown once](#shown-once) at the top
  of the page: a `tint-soft` panel, `radius-lg`, its heading with a key,
  "App password for Home Assistant", the password in mono with **Copy**
  (beneath it on phones), then where to type it: "In Home Assistant, sign
  in to Bosh as a Jellyfin server with the name `simon` and this as the
  password. It signs in as Simon.", "**You
  won't see it again.** If it's lost, end it below and make another.",
  and **Done**. The field has focus with the password selected. Leaving
  the page forgets it.
- **Sign out everywhere else** stays on Sessions; it ends Jellyfin apps
  and app passwords too, and its dialog says so.

#### Personal key sync (proposal)

After **Jellyfin apps**, a section for the **current profile** even when
the surrounding lists cover the account. Name the profile. Moonfin may
send personal keys automatically even when sync is off. Off means Bosh
discards them. Only name Moonfin here because the person needs to know
which app may still send keys.

- Two [session rows](#apps-and-devices) with the key icon, **TMDB** and
  **MDBList**. Each says **Sync off** by default, with **Turn on…**, or
  **Sync on** with **Turn off…** in danger text. This is permission, never
  evidence a key arrived. No value, preview, entry field, account switch or device picker.
  Only personal keys from Moonfin qualify. Server keys and sign-in tokens
  stay out. Switching profiles loads that profile's choices from the server.
- **Turn on…** requires trusted HTTPS and a freshly authenticated Bosh web
  session for this profile. Without HTTPS, explain how to connect and
  disable turning on. If sign-in is stale, [confirm it's you](#signing-in-safely)
  first. Returning from sign-in still asks the question. A PIN, an upload
  or an app's own sync preference never grants permission.
- **Sync your TMDB key?** Name the profile and make the reach explicit.
  Any client authorized for that profile can read the key, regardless of
  device. Bosh encrypts saved keys at rest and can decrypt them. A proxy
  that ends the HTTPS connection can read them in transit. Old devices
  may send local copies again. **Cancel**, primary **Turn on sync**.
- **Turn off TMDB key sync?** **Cancel**, filled danger **Turn off and
  delete**. Together, revoke permission and delete all this profile's
  saved TMDB keys, including device overrides. Pending uploads mustn't
  bring them back. Leave the other service and other profiles alone.
  Explain that older backups may retain encrypted keys and to remove
  local copies before opting back in. This doesn't revoke the key at its
  provider. Say so in the question. After recovery require fresh consent
  before syncing again.
- Use [dialog focus and button order](#a-dialogs-buttons) and
  [saving in a dialog](#saving-in-a-dialog). Include service and state
  in what the row button announces. Start on Cancel and read the explanation.
  Hold the question open on **Saving…**. A refusal keeps the last confirmed
  state, explains it above the buttons and lets the person retry. If the
  outcome is unknown, check again before reporting success or offering a
  change. On success announce the result, including deletion, and return
  focus to the same row. Discard a question on profile change.
- On phones the row action wraps beneath the name when needed. Keep the
  foot visible when the body scrolls. TV arrows reach both rows and the
  dialog buttons in order. Back or Escape cancels before saving.
  Try either row in `#account/apps`, or open `?keySync=signin`,
  `?keySync=http` or `?keySync=error` there for a fresh sign-in, a connection
  without HTTPS or a refused first save. The mockup keeps only permissions
  in memory until reload.

### Quick Connect

Account → Quick Connect (`index.html#account/quick-connect`), for every
profile, in Account's **You** group beside Profile: a Jellyfin app shows
six digits, and the person approves it here as one of the account's
profiles. The danger isn't guessing (a code only signs an app in to the
account of whoever approves it) but being talked into approving someone
else's code, so the page is built to slow that down. One column at the
content's measure (44rem). The mock's review jumps:
`#account/quick-connect/482913/check` (home), `/731052/check` (away, in
Portugal), `/590317/check` (a private network that isn't the home's),
`/done`, `/locked`, `/off`.

- **Reached** from Account, and by an address with the code filled in
  (`/quick-connect/482913`, a link an app or a QR code can give). The code
  is kept for the tab through signing in, which then lands here, for as
  long as a code lasts. Filled in, it's only filled in: **Continue** stays
  the person's step.
- **Enter**: the warning first, a caution notice with a shield, "Only for
  an app in front of you." and why ("If someone sent you a code, or asked
  you to type one in, don't."). Then the [one-time code
  field](#a-one-time-code-field), labeled "Code from the app", its hint
  saying where the app shows it and that it lasts 10 minutes, and
  **Continue** (primary).
- **The app card**: a `raised` card with a `line` edge, `radius-lg`
  (`radius-md` and 16px padding on phones). At its head a 48px
  `tint-soft` tile with the device's icon (a phone, a computer, else a
  TV, guessed from its name), the app's name at `text-subheading` with its
  version quiet beside it, and under it **"Says it's on Living Room Apple
  TV"**: the device's name is the app's own claim, so it's said as one.
- **From, Asked and Code**: a two-column list under a `line` rule (one
  column on phones), labels `muted`. From is "Home network" with the
  house, or, with a pin, where the address is in semibold ("Portugal",
  "Private network", or "Away from home" with no place), then the address
  in mono ([Places for addresses](#places-for-addresses)); Asked is the
  relative time; Code is the code in mono, spaced "482 913", with "ends
  in 9 minutes", which counts down and, at the end, sends the person back
  to Enter with "That code ended before it was approved." A request from
  away adds a **caution** notice ([Notices](#notices)), "This app asked
  from outside your home."; the last check, "Is this code on a screen in
  front of you right now?", stays a neutral **trouble** notice.
- **The profile choice**: "Sign it in as", radios in a `fieldset` whose
  rows are a face, the name and a quiet line ("You", or "Asks for Kids'
  PIN" with a lock), 56px tall; the chosen row `tint` with a 1.5px
  `primary-strong` inset edge, so it shows without color alone. This
  session's profile is chosen first. Where the server says switching to
  the chosen profile would ask for its PIN, a PIN field ("Kids' PIN")
  follows; its errors (wrong, stopped working, resting) are drawn on it.
  Approving never asks to confirm administration: a Jellyfin token
  administers nothing.
- **The last check**, on every request, right above the buttons: a
  caution notice with a shield, **"Is this code on a screen in front of
  you right now?"**, "If not, don't approve it: whoever has that screen
  would be signed in as Kids." Then **Approve as Kids** (primary, naming
  the profile) and **Don't approve** (quiet), which goes back to Enter.
- **Outcomes**. Approved: a good notice, "Swiftfin on Living Room Apple
  TV is signing in as Kids.", that it shows in Apps and devices, and
  **Enter another code** with **Undo** (quiet) beside it: before the app
  signs in it never does, after, the app it signed in ends. Undone: a
  trouble notice with the undo arrow, "Undone: Swiftfin on Living Room
  Apple TV isn't signed in.", and **Enter another code**. A wrong or expired code: drawn on the field,
  "No app is waiting with that code. Check it against the app, or get a
  new one there: a code lasts 10 minutes and is used once." Locked (10
  wrong codes in a minute): the warning's place is taken by a problem
  notice, "Too many wrong codes.", with the time left counting down and
  "Only type a code from an app in front of you."; the field empties and
  turns read-only and **Continue** goes, until the lock lifts on its own.
  Off: a trouble notice with a lock, "Quick Connect is off on this
  server.", telling an administrator where to turn it on and anyone else
  that an administrator can.
- **Settings → Other apps** (`index.html#settings/other-apps`): under
  "Jellyfin apps", a Quick Connect switch, on by default, whose hint says
  what on means ("an app shows a code, and someone signed in to Bosh
  approves it in Account → Quick Connect") or off means (apps hide their
  button, codes waiting end), saving on its own.

### Single sign-on

Signing in through an OpenID Connect provider (Authentik in the mock) and,
on the server's tailnet, as a Tailscale user
([accounts.md](specs/accounts.md#single-sign-on)). Designed in SSO1, built
in SSO2 to SSO4. The mock's **Single sign-on (SSO1)** group switches the
provider's and Tailscale's states, the person's links and how they
confirm; `signin.html` takes `?sso=1` and `?tailnet=known|unknown|tagged|shared`,
and its own panel lists the sign-in page's states.

Decided by the owner (2026-12-16): Continue as sits above the provider's
button and takes focus; the Tailscale button says a user isn't linked
only once pressed; the provider is on once Check and save passes, with a
try suggested after; Sign-in is its own tab; only the owner sets the
provider up; two-step is hidden without a password; and setting up is a
page in the order the work is done.

- **The sign-in page** (`signin.html#signin`): the other ways in sit
  above the name and password, in `.ways` (a 12px grid), then the
  [`or` rule](#the-shell). In order: **Continue as Simon**, where
  Tailscale says this device's user is linked, a primary button grown to
  a 64px `radius-lg` card with the account's 44px face and a quiet line,
  "Tailscale: simon@example.com", which takes focus on arrival, since
  it's the one-press way in (on a TV the first way in does, so the
  remote goes down through them); then **Sign in with Authentik** (secondary,
  full width, the enter arrow); then **Sign in with Tailscale** on any
  other device on the tailnet. Nothing signs in until a button is
  pressed; each shows its spinner ("Opening Authentik…", "Signing in…").
- **What the provider or Tailscale answered** is a notice above the ways
  in (a password's stays over the form), naming what happened and the
  next step, never a code. Which one a stranger sees follows the
  automatic-accounts choice: for nobody, not linked ("Authentik signed
  you in, but that account isn't linked to one here…", with the
  invitation's link and Account → Sign-in as the ways on); for a group,
  not in the group ("Ask an administrator to add you, or to invite
  you."); for anyone, Bosh turns nobody away. Under any choice,
  Authentik's own access rules saying no, or the person canceling there,
  comes back as `sso-denied`: "Authentik didn't let you into this
  server. Try again, or ask an administrator to let you in." Then refused (`problem`: "Try
  again, or sign in with your name and password."), can't be reached; and
  Tailscale's not linked, a tagged device ("it isn't anyone's to sign in
  as. Sign in another way."), a shared-in one. Once Tailscale has said no, its button goes for
  that page. States: `#signin/sso-unlinked`, `sso-group`, `sso-denied`, `sso-refused`,
  `sso-down`, `ts-unlinked`, `ts-tagged`, `ts-shared`.
- **An invitation** (`#invite`) offers **Continue with Authentik** and,
  on a tailnet device whose user isn't linked, **Join as
  sam@example.com with Tailscale**, above the name and password; the
  lede drops "Choose a sign-in name and password", which the form already
  says. Back from the provider
  (`#invite/sso`), the same panel asks only the sign-in name, filled
  with the provider's (`sam`), its hint saying what it's for now ("This
  name is for apps, with an app password."), **Create account**, and
  **Use a password instead** as the back link. An identity linked to
  another account (`#invite/sso-taken`) gets its own panel, "It's linked
  to another account here, and the invitation still works.", with **Use
  another Authentik account** (which asks the provider to show its
  sign-in again, not reuse the session) and **Choose a password
  instead**, and a back link to sign in to the account it's linked to.
  Joining with Tailscale (`#invite/ts`) still chooses a name and
  password, under "Tailscale says this device is sam@example.com, and
  it's linked once you join.": Tailscale is never an account's only way
  in.
- **Settings → Users → Sign-in** (`index.html#settings/users/sign-in`),
  a fourth tab after Home network. Not set up: a line saying people sign
  in with an account on your own identity provider, and **Set up single
  sign-on…** (primary) for the owner; others read "Only Simon, the
  owner, sets it up." Set up, a section per decision, each [saving on
  its own](#saving-on-its-own):
  - **Single sign-on**, with a state pill (Working, Can't reach it, Not
    working, Off), and a plain **Accounts for anyone** pill beside it
    whenever automatic accounts are for anyone: its facts (the button drawn small as `.so-preview`,
    the issuer, client id, "Kept with the server's keys" for the secret,
    the redirect address, how many are linked and how many have no
    password, when it last answered), **Try a sign-in**, **Change…** and
    **Remove…** (quiet danger), and the **Sign in with Authentik**
    switch. Can't reach it and Not working lead with a `problem` notice:
    what happened and when, then "Check that:" and a short list (the
    address opens from the server's computer, in Docker from inside the
    container; it's running; its certificate; the client id and secret;
    the redirect address), and the one action (Check again, Change…).
    Off is said once, by the pill: the switch's hint stays the same in
    both positions, and a notice shows only when someone is shut out
    meanwhile, naming the accounts that can't sign in for it (no
    password, no passkey that works and no link through another provider
    that signs people in now). Counts are singular for one ("1 account").
    **Set by the server's environment** (the mock's own select): the same
    facts, "Set" for the secret, over the `muted` line with a lock ("Set
    by the BOSH_OIDC_… variables in the server's environment."), as [the
    mail server](#settings--connections--mail-server) has. Try a sign-in, the
    switch and the sections below stay; Change… and Remove… go, and the
    provider's form shows this page. A `trouble` notice leads when
    Bosh has no address for the provider to send people back to, with
    **Set Bosh's address…** and no redirect address, and one names who
    can't sign in as they're linked only through a provider not used now
    (on the page with none set up too). A `problem` notice says when the
    provider doesn't offer what Bosh needs, with **Check again**.
  - **What a try read** (`.so-tried`): a `raised` card under the
    actions, "Authentik signed in simon", the provider's id for them in
    mono, name, groups as small mono chips, second factor, and what it
    means here ("In bosh-admins, so an administrator; the owner either
    way."), "A try signs nobody in, and links and makes nothing.", and
    Done. It's how an owner checks a group's name before relying on it.
  - **New accounts**: a `.choice` of three, "Make an account at a first
    sign-in for": **Nobody** (the default; "People join by invitation,
    and link their account themselves."), **Anyone Authentik signs in**
    ("Authentik's access rules decide who reaches Bosh.") and **People in
    a group** ("Others join by invitation."). Each option's own content
    sits directly under its radio, indented to its label, and shows only
    while it's the one chosen. Under Anyone, until it's saved, the
    confirming, in place: a `trouble` notice, "Turn this on only if
    Authentik's access rules already limit who reaches Bosh. With open
    sign-up there, anyone could make themselves an account here.", with
    **Make accounts for anyone** (primary) and Cancel, which goes back to
    the saved choice. Under People in a group, the group's field (mono;
    its hint points to Try a sign-in to see the names the provider
    sends). A group typed before is kept when another option is chosen
    and back, but isn't used meanwhile. Choosing re-draws around the
    radio, which keeps focus, so arrowing through them neither moves focus
    nor loses anything typed; nothing opens a dialog, and Anyone is never
    saved until its button is pressed. For Anyone or a group (not
    Nobody), after the three, flush: a small heading naming which,
    "Accounts made for anyone Authentik signs in start as members, with:"
    or "Accounts made for people in bosh-users start as members, with:"
    (never administrators: that's only the Administrators group below),
    then Libraries, Age limit and Lives here, as an invitation's (A
    rating opens "Rated up to", An age a number), kept as set across
    choices; labels and a birthday are set on the account once it's made,
    and an account already here is never matched by name or email.
  - **Administrators**: the group's field, its hint saying it's checked
    each time the provider signs them in, that they confirm through the
    provider, and that the owner stays the owner.
  - **Signing out**: **Sign out of Authentik too**, its hint saying what
    each position does.
  - **Tailscale**: Bosh can't reach it (one line saying what it would
    do and that it can't reach Tailscale, and a closed **How to connect
    Tailscale** disclosure with what to mount in Docker and Check again,
    so a server without Tailscale isn't shown a problem it never asked
    about); or its tailnet,
    its tailnet address (mono) and how many are linked, and the **Sign in
    with Tailscale** switch, whose hint names where it works and where it
    never does (tagged and shared-in devices, Funnel, proxies).
  Only the owner changes any of it: for another administrator the fields
  are read-only and the switches disabled, under "Only Simon, the owner,
  changes how people sign in."
- **Setting the provider up or changing it**
  (`#settings/users/sign-in/provider`): a page, not a dialog, in the
  order the work is done, three `fieldset`s headed like sections: **At
  your provider** (a line: add Bosh as an OpenID Connect application and
  have it send the person's groups; this server's address; then the
  redirect address made from it as it's typed, read-only with Copy), **From your
  provider** (issuer, client id, client secret with Show; changing, "New
  client secret (optional)", "Empty keeps the saved one, which Bosh never
  shows", and the issuer's hint saying a new issuer unlinks the accounts
  linked now, with the count), **On the sign-in page** (the provider's
  name, "Your provider" as its placeholder, its button drawn live beside
  the hint, flat and dashed, as a picture of the button rather than one:
  "Sign in with your provider" while the name is empty). **Check and save**
  (primary, "Checking…") saves only when the issuer answers as itself;
  otherwise the error is on the issuer field: it answers as another
  issuer (`…/provider` with an issuer containing "old"), or can't be
  reached ("unreachable"). A name that can't be used is refused before the
  issuer is asked, on its own field ("A name needs 1 to 64 characters,
  none of them unprintable."). An error keeps what was typed; Cancel drops
  it. A new issuer, with accounts linked, asks first ("Change the
  issuer?"), naming those it shuts out. Saved, the
  tab says so and suggests a try. Only the owner reaches the page.
- **Removing it** asks first: "Remove Authentik?", how many are
  unlinked, that setting it up again links nobody back, and, in bold,
  who can't sign in without it, by the same rule as while it's off;
  **Remove Authentik** in filled danger.
- **An account's page** in Settings → Users: Signing in's facts add
  Authentik ("Linked as priya") and Tailscale ("Linked to
  priya@example.com") when each is on; with no password, the Password
  row reads "None: signs in with Authentik" beside **Set a password…**
  (`#settings/users/a/priya`), or only "None" when it isn't linked to
  the provider in use, or that's off. Each link has a quiet **Unlink…** (a lost
  phone's Tailscale user, a provider account that's gone), asking first
  in a primary confirm; the provider's link of an account with no
  password has none, while Tailscale's always does. Every unlink, here
  and in Account → Sign-in, offers a `check-row`, unticked: "Also sign
  out the 2 browsers it signed in" (from the account itself, "the 2
  other browsers", "This one stays signed in.").
- **Account → Sign-in** (`index.html#account/sign-in`): after Password
  and Two-step, a section per provider, headed by its name with a
  **Linked** pill. Linked: "Linked as simon Nov 2…" and **Unlink…**;
  with no password, the provider's Unlink is `aria-disabled` with
  "It's your only way to sign in. Set a password before unlinking it."
  (Tailscale doesn't count as a way in.) In a browser at another address
  than the saved one, the provider's section says where to open Bosh to
  link it, in place of the button; confirming does the same.
  Not linked: **Link Authentik…**, which confirms it's them (the
  password, [with the second step](#signing-in-safely) where two-step is
  on, or the provider again), then goes to the provider; an
  identity linked to someone else comes back as a `problem` notice in the
  section, and the button becomes **Link another Authentik account…**.
  Tailscale's section depends on this browser: on the tailnet,
  "This device is signed in to Tailscale as simon@example.com." and
  **Link simon@example.com…**, its hint and dialog saying that any
  browser on a device signed in as that user can then sign in as you;
  elsewhere, where to open Bosh to link it (its tailnet address); on a
  tagged device, that there's no user to link.
- **An account with no password** (`Your account` → No password): the
  provider's section leads, since it's how they sign in; Password's
  section follows, a **None** pill, "You sign in with Authentik.
  For a Jellyfin app, use Quick Connect or an app password." (both
  links), and **Set a password…**, which signs in again through the
  provider first, then asks for the password in the same dialog. Two-step
  isn't shown: it follows a password. The page's line says changes ask
  for the Authentik sign-in again.
- **Confirming for administration** ([Confirming before what can't be
  undone](#confirming-before-what-cant-be-undone)): with a password and
  the provider, the lede says Bosh asks "you to confirm it's you", then
  the password form, under a rule "or", and **Sign in again with
  Authentik** (secondary); with no password, that button is
  the panel's primary action and the lede says Authentik asks. Someone
  else coming back ("Authentik signed in sam, not jordan, so nothing was
  confirmed. Sign in again as jordan: Authentik asks which account.") or the provider down is a `problem` notice in the panel.
  Tailscale never confirms, so it's never offered here.
- **TV and phone**: nothing of their own. The sign-in page's buttons are
  full width at every size; on TV, Continue as is where focus starts.
  Settings' sections stack on phones (the group's fields lose their
  indent), and the copy row wraps its Copy under the address.

### Signing in safely

Two-step sign-in, passkeys, Require for everyone, password sign-in turned
off while single sign-on is on, and the firm offer once Bosh is on the
internet ([accounts.md](specs/accounts.md#two-step-sign-in),
[Passkeys](specs/accounts.md#passkeys),
[Password sign-in](specs/accounts.md#password-sign-in),
[remote.md](specs/remote.md#being-on-the-internet)). Designed in SEC2a,
built in SEC1 and SEC2b, and SEC7 for passkeys. The mock's **Signing in
safely (SEC2a)** group switches the person's second steps, their
passkeys, this browser's address, Bosh's address, Require for everyone
and password sign-in; `signin.html`'s own panel has the sign-in page's
states (`?pw=off`, `?at=plain|other`, `?home=1`, `?second=both|passkeys`).

**Second steps.** Two-step sign-in is on or off. While it's on, a
password is followed by one of: a code from an authenticator app, any of
the account's passkeys, or a recovery code. It's turned on with an app,
or, by someone who already has passkeys, with those alone. A passkey
signs in by itself whether two-step is on or not.

- **The sign-in page** (`signin.html#signin`): **Sign in with a passkey**
  (secondary, full width, the key icon) joins `.ways`, after the
  provider's button and before Tailscale's, and only where the page is
  open at the name passkeys belong to. The sign-in name field also has
  `autocomplete="username webauthn"`, so the browser offers saved
  passkeys as it's focused. Pressing the button shows its spinner
  ("Waiting for your passkey…"). It ends at the profile picker, or with a
  notice above the ways in: none used (`#signin/passkey-cancel`, "No
  passkey was used. Try again, or sign in another way.") or one on no
  account here (`#signin/passkey-unknown`, `problem`). Opened anywhere
  else, there's no button, and the aside says where passkeys work: over
  plain HTTP or an IP address, "**Passkeys need Bosh's address.** Open
  this page at bosh.example.com", the link to this page there ("Passkeys
  work at bosh.example.ts.net." when they belong to a name other than
  Bosh's address); at another HTTPS name,
  "Passkeys here belong to bosh.example.com. Open Bosh there to use them."
- **The second step** (`#two-step`): a [one-time code
  field](#a-one-time-code-field), "Code from your app", Continue and
  **Use a recovery code** beside it. With passkeys too, **Use a passkey
  instead** sits under an `or` rule below. With passkeys only, the
  panel is "Confirm it's you with your passkey." and **Use your
  passkey** (primary), or, where passkeys don't work, where to open Bosh.
  Its states: a wrong code drawn on the field (`/wrong`); five wrong in
  15 minutes, a `problem` notice, "Too many wrong codes. Try again in 12
  minutes.", the field emptied and read-only on `well`, Continue
  on `well` too (`/locked`); after 100 wrong
  in a row, only a recovery code, "Codes from your app stopped working
  after too many wrong ones, so enter a recovery code." (`/stopped`); no
  passkey used (`/pk-cancel`); a passkey the server couldn't check, a
  `problem` notice, "Your passkey couldn't be checked. Try again, or sign
  in another way." over why (`/pk-unchecked`). What was said of a passkey
  goes once a code is sent. **Back to sign in** under each. Once a code or
  a passkey is sent, everything else on the panel waits for the answer, as
  in [every form that asks it's you](#signing-in-safely): Back and the
  other ways are off, and the field is read-only.
- **After a recovery code** (`#two-step/used`): "Signed in with a
  recovery code", "You have 7 left, and each works once.", Continue.
  After the app stopped (`/used/stopped`), the panel says what that
  means, with an alert chip in `danger` tones: **Someone may know your
  password**, since 100 wrong codes only
  follow the right password, with **Change your password** (to Account →
  Sign-in) and Not now.
- **Account → Sign-in** (`index.html#account/sign-in`): Password, then
  **Two-step sign-in**, then **Passkeys**, then the providers'
  sections. Two-step, off: one line on what it is, **Turn on…**
  (primary), and the line about Jellyfin apps. On: an **On** pill (and
  **Required here** when it is), facts (when the app was set up,
  "Any of your 2 passkeys works in place of a code", "8 of 10 left"),
  and **Move to another app…**, **New recovery codes…** and **Turn
  off…** (quiet danger; gone while required, with a line saying so). With passkeys only, **Add an authenticator app…**
  replaces Move. Two or fewer recovery codes left: a `trouble` notice,
  and New recovery codes becomes primary. The app stopped: a `problem`
  notice leads ("**Someone may know your password.** …change your
  password above, then set up your app again.") and **Set up your app
  again…** is primary.
- **Turning it on** is a dialog: with passkeys already, first a
  `.choice` of **An authenticator app** or **Your passkeys** (naming
  them, and disabled where passkeys don't work, with the line saying
  where they do); with passkeys, the password and then one of them, to
  check it works; then, for the app, the steps line (Your app · Recovery codes),
  the QR code beside the key (with **Copy**, and on a touch screen,
  where the QR code can't be scanned, **Open in your authenticator
  app**, an `otpauth:` link), the password and the first code, **Check the code**; then the recovery codes. Moving to
  another app asks the password and the current second step first (a
  recovery code, once the app has stopped), then the new app's code; the
  old app's codes stop once the new one's is checked. Turning off asks
  the password and a code; recovery codes stop, passkeys still sign in.
- **Recovery codes**, [shown once](#shown-once): ten, in two columns on
  `well`, mono, under one line for every place they're shown ("Each
  signs you in once in place of your second step, and they're shown only
  now."), in a dialog with **Copy**, **Print** and **I've kept them**.
  Print prints only the codes (a print stylesheet applied for that print
  alone); a TV has no Print. Nothing saves them to a file. New codes ask the password and a
  code first, and say the old ones stopped.
- **Passkeys** (Account → Sign-in): one line, "Sign in with your
  fingerprint, face or screen lock, with no password or code.", then a
  row each in `.sess-list`: the key, its name, "Added Oct 2 · last used
  yesterday at 9:10 PM" ("used to sign in here" for this browser's,
  "not used yet"), **Rename…** and **Remove…** (quiet). Under them
  **Add a passkey…** and "2 of 10."; at ten it's disabled, "10 is the
  most. Remove one to add another." Elsewhere than passkeys' name, a
  `well` line says where to open Bosh in place of the button, and the list stays (removing works anywhere). A passkey made at a name
  passkeys no longer belong to reads "Made at bosh.example.com, so it
  no longer works", with Remove only.
- **Adding a passkey** asks the password (and second step), then
  "Waiting for your browser…" while the browser's own window is up,
  then **Name your passkey** (its field "Name", as when renaming), filled with this browser and system as
  Sessions name it ("Chrome on a Mac"), and Save. Canceled or timed out:
  "No passkey was made", with Try again. An answer to Save that's lost is
  looked for in the list: there, the passkey is added as usual; not there,
  the dialog says "Your browser made the passkey, but Bosh may not have it,
  so it may not sign you in. Try again." Once Bosh can't take the one made
  any more (it took over five minutes to name, say), "Your passkey wasn't added", with how to remove it from the
  device. As two-step is set up at sign-in, one found that way leads to
  "Your passkey was added" and where to make new recovery codes; not found, and the next try canceled,
  "No passkey was made" adds "Bosh may not have the one made before, so it may not sign you in." Recovery codes
  due to an account whose passkeys met Require, made and not shown, lead to the same page as "You need new
  recovery codes" (`#two-step/codes-lost/due`). **Removing** asks first ("It
  won't sign you in any more. Remove it from the device too."); the last
  passkey of an account whose only second step is passkeys can't be
  removed: "{name} is your only second step", with what to do first (add
  an authenticator app or another passkey, or, unless it's required, turn
  two-step sign-in off), and OK.
- **Asking it's you** before a change here: the password, then the
  second step where two-step is on: the app's code ("A recovery code
  works too.") with a quiet **Use a passkey instead**, or, with passkeys
  only or the app stopped, **Use a passkey** over a recovery code field.
  Too many wrong codes: the notice says how long to wait and the button
  waits with it, but a passkey still works. Cancel closes the browser's
  passkey window too, and nothing is changed. Once what they gave is sent,
  the rest of the form waits for the answer: its fields are read-only,
  Enter does nothing, and Cancel, the other ways to answer and any tick
  are off.
- **Confirming for administration** ([Confirming before what can't be
  undone](#confirming-before-what-cant-be-undone)): the code field takes
  the one-time code's shape; an account with passkeys gets **Use a
  passkey** under the `or` rule, beside the provider's button, and the
  lede says Bosh asks "you to confirm it's you". Where passkeys don't
  work, the same line says where they do.

**Settings → Users → Sign-in** (`index.html#settings/users/sign-in`)
gains Two-step sign-in and Passkeys ahead of single sign-on, and
Password sign-in after its sections, since it depends on them, each
[saving on its own](#saving-on-its-own):

- **Two-step sign-in**: "With a second step: 2 of the 3 accounts with
  a password" (passkeys count),
  with **See who doesn't** (the accounts list filtered to No second step),
  and the **Require it of everyone** switch, a **Required** pill when on.
  Its hint says what turning it on does (signed out everywhere, set up
  at the next sign-in, Jellyfin apps then through Quick Connect or an app
  password). An administrator without
  two-step can't turn it on: the switch is disabled, its hint sending
  them to Account → Sign-in. Turning it on asks first, naming who is
  signed out ("Grandad has no second step, so is signed out everywhere
  now, Jellyfin apps too…"), with **Require it**; an account with
  passkeys and two-step off isn't signed out: its passkeys become its
  second step, and the question says how many accounts that is. Turning it off saves. "See who doesn't" filters the
  accounts list by the same rule.
- **Password sign-in**, only while single sign-on is set up: the **Sign
  in with a password** switch, an **Off** pill when off, owner-only.
  Its hint says what off means: people sign in with the provider, a
  passkey or Tailscale, Jellyfin apps with Quick Connect or an app
  password, and the owner's password still works on the home network.
  It stays on, the switch disabled, while any account signs in only with
  a password, naming them as links to their pages, and while the
  provider is turned off. Turning it off asks first. Turning the
  provider off, or removing it, turns password sign-in back on, and says
  so.
- **Passkeys**: a `.choice`, "Passkeys belong to", one option per HTTPS
  name the server has (Bosh's address first, the default), each the
  name in mono over what it is, owner-only, and a hint: a passkey works
  only at the name it was made at, and how many were made at the chosen
  one. Choosing another asks first, saying those stop working and that accounts
  whose only second step is a passkey use a recovery code until they add
  one again. With no
  HTTPS name, one line: passkeys need Bosh's address, in Network → Address.

**An account's page** in Settings → Users: Two-step's fact names its
second steps ("On, with an authenticator app and 1 passkey", "On, with 2
passkeys", "Off: sets it up at the next sign-in", "Through Authentik,
which has its own" with no password), and, while it's on, a quiet
danger **Turn off…** for
someone who's lost their phone and recovery codes: it asks first, signs
them out everywhere, and offers an unticked "Also remove their passkey"
(while two-step is required, its line says their passkeys are removed
instead, with no box).
Whoever can set the account's password can do it.

**Password sign-in off** (`signin.html?pw=off`): the ways in are the
whole page, the provider's button primary, with no `or` and no form.
On the home network the aside offers **Sign in with the owner's
password**, which brings the form back under the `or`
(`#signin/owner`). An invitation (`#invite` with `?pw=off`) offers only the provider's button, as the panel's primary
action, with no name and password and no Tailscale join (which chooses a
password); "Choose a password instead" goes too. It sits on sign-in's
card over the night, as signing in does, since the provider's button is
the same way in, and so does choosing the sign-in name after it
(`#invite/sso`, `#invite/sso-taken`). Account → Sign-in's
Password section says password
sign-in is off ("…except yours on the home network" for the owner) and
that the password is kept. Confirming for administration offers the
provider and passkeys; the owner's password still confirms.

**On sign-in's card**: every `#two-step` screen (the code, after a
recovery code, the offer, setting it up, required or offered, and the
recovery codes) is a card over the night, as the sign-in page is, so
the password, the code and setting it up read as one way in, not a
step out to setup's light layout. The sidebar's place is empty but for
the logo, in white, and there's no Light or dark.

**Required, at the next sign-in**: signed out with a notice,
"This server now requires two-step sign-in, so you were signed out. Sign
in to set it up." (`#signin/required`). After the password, **Set up
two-step sign-in** (`#two-step/setup`): "This server requires a second
step after your password, so set one up to go on.", the QR code and key (Copy, and Open in your authenticator app on a
touch screen), the first code, Continue, and, where passkeys work, **Use a passkey
instead** (`#two-step/setup-passkey`: name it, **Add the passkey**). The
aside is Sign out. While the first code or the passkey is saved, the
other way and the aside are off, as in [every form that asks it's
you](#signing-in-safely): the codes its answer brings are shown only then.
Then the recovery codes, whose aside says the
Jellyfin apps were signed out too and to sign them in again with Quick
Connect. Where the server can't be reached as they're kept, a problem
notice under the button says so, and the codes stay.

**The firm offer** (an administrator without two-step, once Bosh's
address is set): it offers, never forces.

- **Saving Bosh's address** (Settings → Network → Address)
  opens a dialog with the shield chip: **Turn on two-step sign-in?**,
  "Bosh is on the internet at bosh.example.com now, so as an
  administrator, a stranger with your password could change the whole
  server.", naming other administrators without it ("…is asked at their
  next sign-in"), with **Not now** and **Turn it on…**.
- **At each sign-in** after it, until it's on
  (`signin.html#two-step/offer`): the same question as a panel, **Set
  it up** (primary) to `#two-step/setup/offered`, where the aside is
  **Not now** instead of Sign out, and **Not now** beside it; the aside,
  "Bosh asks again at each sign-in until it's on."
- **Account → Sign-in**: while it's off, Two-step's section leads with
  the same sentence as a `trouble` notice with the shield.

**TV and phone**: nothing of their own. On a TV, Print isn't offered,
the passkey button is in the ways' order for the remote, and a passkey
there is usually a phone's, through the browser's own QR code. On phones
a passkey's Rename and Remove wrap under its name.

### Activity

`index.html#activity` (Now playing), `#activity/tasks`,
`#activity/downloads`, `#activity/dashboard`, `#activity/history`; for
administrators, after Confirm it's you, as Settings. It's reached from
the sidebar, above Settings (on phones from the user menu, under
Settings), and isn't a Settings area: it's watched rather than changed,
it moves on its own, and its cards and charts want the width Settings'
side list takes. It was listed under Settings → Upkeep until #614: a
link in that list that left the list, with nothing in the sidebar marked
current. The mock's **Activity** group switches a new
server (nothing playing or waiting), lost live updates, Jordan (an
administrator who isn't the owner, who sees fewer sessions), a stop that
fails, and someone starting to play.

- **The head**: "Activity" at `heading` size (it's a tool, like
  Settings' areas), with no line under it (the tabs say what it holds),
  and **Live** at the right, a small `accent` dot breathing slowly
  (still with reduced motion; gray and
  "Updated at 10:41 PM" once updates stop). Under it the tabs, as a
  library's sections: Now playing with its count, Tasks, Downloads with
  its count, Dashboard, History.
- **Now playing**: the [stat strip](#the-stat-strip) (Playing, Sending,
  Transcoder), a caution notice for a disk under its threshold (with
  Storage), then the [session cards](#the-session-card) in a grid
  (`minmax(340px, 1fr)`, aligned to their tops so an open card grows
  alone), and **The server** beside them from 1180px (270–320px wide,
  `sunken`, `radius-lg`), below them under that: Processor and Memory,
  each two figures with keys (the computer as a `chart-1` swatch, Bosh as
  a `chart-3` line) over a [sparkline](#sparklines-and-charts) of the
  last hour; the transcoder as a [meter list](#the-meter-list) (streams
  and video conversions against their limits) and a line on hardware and
  processor conversions; free space as a meter list, a row per disk
  naming what's on it, a disk under its threshold in `caution` with, under
  it, what that affects or what to do: only what Bosh does today. Links
  to the transcoder's limits and to Storage sit at the parts' heads,
  small.
- **Stopping**: Stop… opens a dialog: "Stop Priya's Slow Horses?", where
  it stops and that they can play it again; **A message for Priya** as
  radio rows (No message, three ready ones, Your own words, which opens a
  200-character field); a hint on whether the device can show it; and
  **Stop Slow Horses** (primary: it's undone by pressing play, so not
  danger). The card fades and shrinks a little as it leaves (none with
  reduced motion) and a done notice names what stopped and the message.
  A failure is a problem notice in the dialog, and the button says Try
  again.
- **Tasks**: what the server is doing, by kind of work, never as its
  queue: no classes, job counts or "in line". From the top: [one list, a
  row per kind of work](#a-row-per-kind-of-work), a `muted` line on the
  order work goes in, then **Coming up** beside **The last 24 hours**,
  then **History**. No lede: the rows say it.
- **Coming up**: `subheading`, then hairline rows, the time then what,
  only what's worth knowing, in plain words: when quiet hours start and
  what runs then ("3:00 AM Quiet hours start: seek previews carry on,
  6,221 to go"; "…Seek previews stay paused" while paused), the nightly backup,
  the next Live TV guide update, the daily "Clearing unused pictures", and
  in quiet hours when they end. Checks
  that repeat every few minutes or hourly (reading files, connections,
  artwork, identifying, folder walks, is the backup due) never show:
  they're how Bosh works, not what it will do.
- **The last 24 hours**: `subheading`, one `muted` line saying what
  matters with its figures in semibold ("Busy for **3 h 30 min** of last
  night's quiet hours, giving way while something played at **4:10
  AM**."), then a strip in half hours: **Watching** as `chart-3` columns
  (streams at once, up to 5) over **Background work** as `chart-2` blocks
  (how much of each half hour it was busy), each lane named at its left
  with its key, quiet hours as a band behind both (as the nights chart's), hairline
  bases, four hour ticks and "Now" under it in `text-2xs`. It's small, so
  no tip: it has an accessible name with its line, and **Show as a
  table** (a row a half hour). On phones the lane names go above it.
- **History**: `subheading`, from the server's job record: a row per
  finished job. **Kind** (a select: All kinds, then each kind) and a
  segmented choice, **Everything** or **Failed** with its count, in a
  row. With one kind chosen, [the stat strip](#the-stat-strip) of its
  last week sits above the rows (and for seek previews, The last 7
  nights under it): seek previews say **A night** (about
  134), **Each video** (about 1 min 47 s, or "under a second" with no
  "about"), **Failed, 7 days**; the others
  their own pair and failures ("A day", "Each file", "Runs a day",
  "Size"). Then days (Today, Yesterday, the date) at semibold
  `text-base`, each hairline rows: the time (a span for a run, "3:00
  AM–7:00 AM"), the kind in semibold with its subject, what came of it
  with a `primary` check ("Read 2 new files", "418 MB, checked"), and an
  action at the right. A night's seek previews fold into one row ("132
  videos · Made, giving way once at 4:10 AM"; with some that couldn't be
  made, "Made. 2 couldn't be made"; with none made, just "2 videos
  couldn't be made", or "None made, giving way once at 4:10 AM" with a dash
  if nothing failed, and no count or Which; other kinds' runs [say the
  same](#a-row-per-kind-of-work)) with **Which** opening the
  first 10 videos and, under "And 122 more", **Show more** (50 at a time, 10
  with a remote; focus goes to the first that came); runs that found
  nothing (scans, ordering) fold into a `muted` line at each day's foot ("And 118 checks that found nothing new.").
  Failures never fold: the title, its path in `mono` `text-xs` under it,
  the reason in plain words with a `caution` alert, and **Try again**,
  which gives way in the row to how it's going, with a spinner: "Trying
  again: next in line", then "Trying again · 38 %" (focus stays on the
  row). Then what came of it, in the failure's own row: "Made when tried
  again, 9:02 PM" with a `primary` check, the path and button gone; or
  "Failed again at 9:02 PM, the same way." before the reason, with Try
  again back. The server keeps a failure marked as being tried until it
  ends, so the row never just says "Tried again". Show
  earlier at the foot. On phones a row stacks the time, the kind and
  subject, and the outcome, its action at the right.
- **Downloads** (`#activity/downloads`): the converted downloads' queue,
  every download still on the server (queued, converting, ready,
  downloading to its device, waiting for its device), the oldest asked
  first. Watched, not changed: no actions, as the person who asked
  cancels from their Downloads page. [The stat strip](#the-stat-strip)
  first: **In the queue** (the count, how many people under it),
  **Converting** (its percentage, what and for whom under it, or None)
  and **Space for downloads** ("12.4 GB of 50 GB"). Then days, as
  History's (Yesterday, Today: oldest first here), each hairline rows in
  History's columns: when it was asked, the 52px still, the title in
  semibold with its year or episode, size and file size under it, the
  person's picture and name, the device with its icon ("iPhone · Bosh
  app", "Pixel · Chrome"; two of one person's with one name add
  when each last opened Bosh, "iPhone · Bosh app (opened 3 weeks ago)",
  `?twins=1`), and where it is, the widest column:
  a word or two at weight 500 ("Queued", "Converting · 42 %",
  "Downloading · 35 %", "Ready", "Waiting for iPad") with a 4px bar
  where it moves (10rem at most) and a `muted` line where it adds
  something ("about 12 min", "Since 7:05 PM, for iPhone to collect",
  "Its file was cleared after 7 days. Made again when iPad opens
  Bosh."). The one at the head held back says why under Queued: "Waiting
  for room" or "Waiting for the transcoder" in `caution`, "Giving way to
  playback; starts again after it" in `muted`, as Tasks says it.
  Percentages are Activity's ("42 %"), as Tasks writes them. A `muted`
  line at the foot, as History's:
  "Ready downloads no device collects are cleared after 7 days, or sooner
  when the space for downloads is full." with **Change the space in
  Settings → Playback**. None: the empty state, the download icon, "No
  downloads waiting" and what shows here (`?activity=empty`). Jordan
  sees fewer rows, as elsewhere. It's kept current by asking again every
  few seconds while open (the queue has no event of its own), under the
  same Live dot. On phones a row is History's three lines beside the
  still, where it is under them across the row; on a TV, History's.
- **Dashboard**: a segmented choice (24 hours, 7 days, 30 days, named in
  full for screen readers), then [chart cards](#sparklines-and-charts):
  streams by how they play across the width, then two to a row from
  940px the transcoder and memory, then [the network](#the-network) and
  [Sending now](#sending-now) side by side, so what was sent over the
  range sits beside who it's going to now; the processor across the
  width, then free space.
- **History**: at its foot, a `muted` line: "Plays are kept for a year.
  Change in Settings → Server." (Settings → Server → History is a select:
  3 months, 1 year, 2 years, Forever; shortening it asks first, naming how
  many plays go.) Profile, Library and Device selects in a row (Clear
  filters once one is set), then days (`subheading`: Today, Yesterday,
  then the date), each a list of hairline rows: the time, a 16:9 still
  (52px), the title in semibold with its year or episode and library,
  the profile's picture and name, the device with how it played under it
  (a play brought from Plex says "Played on Plex" there instead),
  and how long with Finished or where it stopped. Earlier plays load
  as the foot comes near, with Show earlier plays there too. On phones a row is three lines beside the still, the time and
  length at the right.
- **States**: nothing playing is an empty state (the film icon, "Nothing's
  playing", what shows here, and See what was watched) while The server
  stays beside it; on Tasks, a new server's cards say "Nothing to do yet"
  (a dash) and "Hasn't run yet", Backups its first time, the charts and Past runs "Nothing yet"; no plays, and no plays for these filters with Clear filters; the
  dashboard's lines say "Nothing yet" over empty axes. Lost updates keep
  everything under a trouble notice with Try now. A profile that isn't an
  administrator reaching the address reads what Activity is and who it's
  for, with Go to Home.
- **Phones**: the tabs scroll sideways if they must; the stat strip is
  three short columns, their second lines under them; cards one to a row,
  their picture a little shorter; The server after the cards; Tasks' cards
  one to a row, those up to date folded to a line each, Coming up above The
  last 24 hours.
- **TV**: two cards to a row, The server after them, the card holding focus
  ringed as a poster is; Tasks' row holding focus ringed the same way,
  its last run [under what it's doing](#a-row-per-kind-of-work); text at
  the TV's sizes.
- Owner or not: Jordan's view (the mock's switch) simply has fewer cards,
  totals and history rows, with nothing marking what's left out. The
  server's numbers are the same for both.

### The session card

One playing session, for Activity and anywhere a session is shown at
size (an account's page could show its sessions this way).

- `raised`, a `line` edge, `radius-lg`. On top, the title's backdrop or
  still at 2.35:1 (2.6:1 on phones) on `forest`, under a `night` gradient
  from the foot, with the title in the display face at `subheading` and
  its line (year and library, or the episode) in `on-night-soft`, the place
  and length at the right in tabular figures, and progress as a 4px
  `spring` bar along the picture's foot. Paused or Buffering sits top left
  on a `night` pill.
- Under it: who (the profile's 28px picture, the name in semibold, the
  device and app in `muted` with the device's icon, wrapping rather than
  cut), **Home** (`tint-soft`, `tint` in dark mode, where `tint-soft` doesn't show on
  the card; a house) or **Away** (`well`, a pin) at the right, the pin's word the country's name when the list places the address
  ([Places for addresses](#places-for-addresses)), cut at 12em with the
  whole name in the details' Network row; the play-mode badge on paper (the player's outline pill, in `ink`
  on a `line-control` edge) beside the quality and what it sends now (the
  rate said once); and "From" the copy in `muted` `text-xs`, naming the
  server only when it isn't this one. The card's name for screen readers
  is the title, who and the device ("Toy Story 5: Kids on Kitchen TV").
- **A live channel's session**: the program's title, with "Live · 101
  World 24" as its line; with no picture, the channel's number large in
  `on-night-soft` on `forest`; in place of the place and length, "Live" or
  "4 min behind live"; progress is the program's. "From" names the
  provider's feed and connection ("From Northwind IPTV's World 24 HD feed,
  connection 2 of 2"), and How it plays's facts give the channel. The
  mockup's Activity keeps Live TV's clock (8:42 PM), so its sessions,
  recordings and connections agree with the guide.
- The foot: **How it plays** (quiet, with a chevron that turns; it opens
  the player's How it plays below, as Why, a table of In and Out, who
  converts it, then the quality and the way here with the address) and
  **Stop…** (quiet). Five red buttons in a grid read as alarm, so Stop
  isn't danger-colored.

### The stat strip

A few headline numbers in one quiet row, not tiles: each a `muted`
`text-xs` label over a semibold `text-lg` figure, with what qualifies it
beside it in `muted` ("5", "1 paused"), split by hairlines. No big hero
number, no colors. On phones, three equal columns, the qualifier under the
figure.

### Sparklines and charts

Drawn from the dataviz method: one hue, ordered, validated.

- **Color**: `chart-1` to `chart-3` are one ordinal ramp per theme (the
  accent mixed 60% into the page, the accent, `primary-strong`; in dark
  the second is the accent at 88%, which keeps it as far from the third as
  from the first), so a theme's charts are its own color. In light they darken and in dark they
  brighten, so more is always further from the page. Measured in all
  five themes, light and dark: lightness rises (or falls) step by step,
  the hue holds, `chart-1` is 2.6:1 or more against the page, and
  neighbors are 15 or more apart (ΔE in OKLab, ×100), as color-blind
  people see them too (`tokens.test.ts`). Streams use them in order of how much the server does
  (as it is, streamed, video converted). Counts are whole numbers, so
  their ticks step by 1, 2 or 5. Text never takes them; a swatch
  or a line key beside the text carries the series.
- **Sparkline**: 40px tall, the width of its column, no axes: the computer
  as a `chart-1` wash, Bosh as a 2px `chart-3` line over it, a hairline
  base, "An hour ago" and "Now" under it in `text-2xs`. Its top is the
  hour's highest, rounded up, so the shape shows; the figures above it
  carry the values. It has an accessible name with both figures.
- **Chart card**: `raised`, `line` edge, `radius-lg`; a semibold
  `text-md` name, one `muted` line saying what matters with its figures in
  semibold ("Busiest at **9 PM**: **8** streams at once"), a legend of
  keys for two series or more, the plot, and **Show as a table** (a
  `details`). Columns at most 24px wide with 4px rounded tops, stacked with
  2px gaps; lines 2px; areas as a wash; a limit as a dashed `ink-soft`
  rule with its label. One y axis, hairline gridlines, tabular ticks in
  `text-2xs`. The plot is drawn at its own width, so its type stays the
  type scale on any screen. Under the pointer or with the arrow keys (the
  plot takes focus), a column tints or a crosshair stands, and a tip
  (`raised`, `shadow-md`) gives the hour or day, each series and the total.

### The network

A chart card of what Bosh sent its clients in each hour or day: every
answer's body, the Jellyfin-compatible API's too, counted as it goes out.
Columns stacked in two of the chart steps, **At home** in `chart-1` at the
baseline and **Away from home** in `chart-3` on top (away is what costs
the connection, so it's further from the page), with a legend of both.
The axis is in GB, or MB while no bucket reaches 1 GB, in round steps;
each amount (the line, the tip, the table) is in the unit that suits it,
so a quiet hour beside a busy one reads "40 MB", not "0.0 GB".
Its line names the busiest bucket and what share of the whole range went
away: "Busiest at **9 PM**: **12 GB** sent. **9%** of everything sent went
away from home." An hour or day Bosh wasn't running shows no column; a
range with nothing sent says "Nothing was sent in this time." The tip
gives both and their total; Show as a table, a row a bucket.

### Sending now

A card beside the network: who Bosh is sending to now, over the last 10
seconds, asked again every 10 seconds; the cards in its row align to
their tops, so a long list doesn't stretch the network's. Its line counts them and adds them
up ("To **3** clients, **14.2 Mbps** in all, over the last 10
seconds."), then a [meter list](#the-meter-list) of up to six, the
busiest first:

- **The name**: the profile its sign-in named, in `ink` semibold; a client
  with no sign-in by its address; the clients past what the server counts
  apart share one line, **Others** (512 lines in all; those with no
  sign-in only while fewer than 256 are counted). A request with no sign-in from
  an address a profile is signed in at counts for that profile, so a
  household's web pages and its TV's player are one line.
- **The figure**: its speed at the right in tabular figures, in Mbps, or
  kbps under 1 Mbps, so nothing that's being sent reads as 0.
- **Under the name**, `muted` `text-xs`, wrapping rather than cut short
  (a tooltip is no use on a phone or a TV): the device as the session card
  names it, a Jellyfin app's name and version, where it is (**Home
  network**, a country, **Private network**, or **Away from home**), and
  the address beside a profile.
- **The bar**: its share of everything being sent, in `chart-2`, drawn for
  the eye only (the figure carries it): a share isn't a ratio to a limit,
  so it isn't a `meter`.

Past six, a `muted` line: "And 4 more, slower." Nothing being sent says
"Bosh isn't sending anything right now."; a list that can't be read says
so and that Bosh tries again every 10 seconds, and once read, a later
failure keeps the rows under "As of **10:41 PM**: Bosh couldn't read who
it's sending to since." An administrator who isn't the
owner sees the profiles Activity shows them and the clients with no
sign-in, with nothing marking what's left out, as Now playing.

### The meter list

Several ratios, one per row: a name in `ink-soft` and its figure at the
right ("214 GB free", "2 of 4"), then a 6px `well` track with a `chart-2`
fill, `full` corners. A row that needs a look turns its fill and figure
`caution` and says why under it with an alert icon. Each bar is a
`role="meter"` with its value in words. With Live TV, The server adds
**Live TV connections**, a row a provider ("Northwind IPTV · 1 of 2"),
with a line on who holds them and the reserve, and a link to Providers;
the dashboard adds **Live TV connections, by provider**, stacked columns
in the three chart steps, a provider a step, its limit in the legend.

### A row per kind of work

Activity → Tasks (`index.html#activity/tasks`): one list with a row for
each kind of work the server does, so the owner reads what each is doing,
not how the queue holds it. The mock's **Activity** group has a **Tasks**
switch for each state below (or `?tasks=quiet`, `yield`, `paused`, `one`,
`failed`, `idle`, `notranscoder` in the address; `?kind=previews` opens
Past runs on a kind; `?moving=running` adds a move from Plex).

- **The kinds**, each a row: **Seek previews**, **Scans**, **Reading
  files**, **Identifying**, **Artwork**, **Backups**, **Live TV guide**,
  **Converting downloads** (`playback.downloads`), **Clearing up
  downloads** (`playback.downloads_clear_up`), and **Moving in from
  Plex** while a move runs. Converting downloads says what it's on and
  for whom ("Working on Sense and Sensibility, for Alex · 42 %"),
  "Giving way: something's playing" with "Sense and Sensibility starts
  again once playback leaves room.", or "Waiting for room" with what it
  needs ("Sense and Sensibility needs 5.2 GB, and the space for downloads
  has 1.2 GB left. Bosh looks again every 10 minutes.") and **Change the space**
  (`?tasks=dlroom`); its actions end with **See the queue** (Activity →
  Downloads) before Past runs. Clearing up says what it last freed ("Last
  ran 8:00 PM: cleared Heart of the Beast after 7 days, 4.7 GB"). Neither
  has Pause. Without the transcoder, Converting downloads says it can't
  run, as Seek previews does. Kinds built later (intro
  and credits markers, chapter pictures, subtitles) join as rows.
  Ordering background work, Counting what's been watched and Clearing
  unused pictures have no row: they decide nothing the owner does, so
  their runs show only in Past runs (the last two under All kinds alone:
  they aren't among Kind's choices).
- **The list**: one `raised` box, a `line` edge, `radius-lg`. Rows sit
  under small group headings (`muted`, semibold `text-sm`), in this
  order: **Working** (working, giving way, waiting its turn), **Needs
  attention** (can't run, its last run failed, failures to look at or
  being tried again, a move from Plex that needs signing in again),
  **Scheduled** (waiting for quiet hours or a time: next at, a failed
  run's try again at), **Up to date** (and nothing to do yet), **Paused**
  (and seek previews turned off everywhere). A group with no rows doesn't
  show. Within a group, the kinds keep the order above (the
  way a new file goes). Rows are split by hairlines.
- **A row** has four columns that line up across every group (a subgrid):
  the kind's **name**, semibold `text-base`, after its state's icon |
  **what it's doing now**, short, `ink` at weight 500, with a `muted`
  line under it only when it adds something, and a thin (4px) scan bar
  when there's a count, its count under it in `muted` `text-sm`, tabular
  ("**979** of 7,162 videos · 6,183 to go, about 46 nights", the nights
  at the pace of the last week's) | its **last run**, `muted` `text-sm`
  ("Last ran 8:31 PM: matched 2 episodes of The X-Files"; with some that
  failed, "read 40 files, but 2 failed"; with none done, only what
  failed: "2 videos couldn't be made", never "nothing new", in the same
  words as Past runs, but for a night of seek previews, one row there, and
  "it failed" where the failures' line says what did and why) | its
  **actions**, at the right. More than two actions (seek previews waiting
  for quiet hours have four) go on a line of their own under the rest,
  across the last three columns and still at the right, as failures do
  under them: they stay on one line, and every row's words keep their
  room. The state names a scan's library only
  ("Working on TV Shows"); its folder is the state's tooltip, and in Past
  runs. Moving in from Plex says its step and where that is ("Finding
  titles here: step 5 of 13"), with the bar, and **Open**.
- **Actions** are all the same small quiet text buttons, none primary:
  Make them now, Back to quiet hours, Change quiet hours, Pause or
  Resume, Back up now, Update now, Transcoder settings, Open, and **Past
  runs** last (it filters Past runs to the kind and moves focus there;
  Seek previews' says **See the last 7 nights**, as that's where its
  chart is). Each is named with its kind for screen readers ("Pause
  Scans", "Backups: back up now"). **Pause** shows only while a kind has
  work going or waiting: a kind that's up to date has nothing to pause.
- **Narrower** than 760px (the list's own width), a row stacks in the
  same order: the icon and name, then what it's doing with its bar, then
  its last run, then its actions, under the name. Actions are 44px tall
  on touch.
- **On a TV**, whose type is larger, a row has three columns: the last run
  goes under what the kind is doing, so each keeps to a line.
- **States, in words** (each with its icon; color never alone):
  - *Working*: a small spinner and what it's on, with how far that video
    has got after it in `muted` at weight 400, tabular: "Working on The
    X-Files S06E14 · 38 %". The figure follows the transcoder's progress
    as it goes, quietly (never announced), and starts again for the next
    video. Under it, "In quiet hours, until 7:00 AM. 38 made tonight." under
    it for a backlog. Its last line drops "Last ran", which would read as
    stale: "Last night, 3–7 AM: made 132".
  - *Up to date*: a `primary` check, for kinds that work through what
    arrives (seek previews, scans, reading files, identifying, artwork).
    For seek previews once all are made, "All 7,162 videos have them."
    (with one, "The one video has them.") and no bar. With some that
    couldn't be made, that line is left out: the state says how many.
  - *Next at a time*: a `primary` clock, with the day when it isn't
    plain: "Next tonight, 3:00 AM", "Next tomorrow, 6:00 AM", "Next on
    Dec 3", or "Next at 6:00 AM" when that's later today. It's for kinds
    that run on a schedule (backups, the Live TV guide), on a new server
    too. Either way "Last ran …" sits under it, with its day too ("Last
    ran this morning, 3:00 AM: 418 MB, checked").
  - *Waiting for quiet hours*: a clock, "Waits for quiet hours, 3–7 AM",
    with **Make them now**, **Change quiet hours** (to Settings →
    Server) and **Pause**.
  - *Giving way*: a clock (pause is Paused's alone), "Giving way:
    something's playing", and "It picks
    up a minute after playback stops." No action: making it go would
    wait just the same.
  - *Made now, as asked*: a spinner, "Making them now, as you asked",
    "Working on The X-Files S06E14, 71 %. It still gives way when something
    plays."; **Back to
    quiet hours** takes Make them now's place, and focus moves to it.
  - *Paused*: pause, "Paused", "By Simon, today at 7:12 PM. Nothing more
    is made until it's resumed."; the name and state go `ink-soft`, the
    bar fades, and **Resume** takes Pause's place. Pausing a kind pauses only
    it; the rest goes on.
  - *Can't run*: a `danger` alert, "Can't run without the transcoder",
    "Bosh can't find FFmpeg on this server.", the bar kept without
    nights, and **Transcoder settings** (to Settings → Playback).
    Coming up says seek previews need the transcoder first.
  - *Failures*: an up-to-date kind's state says it ("Up to date, but for
    1 file"), named everywhere as what the kind counts (seek previews'
    videos, scans' folders, reading's files, identifying's titles,
    artwork's pictures), and it sits under Needs attention; then a `caution-soft`
    line under the row, across its last three columns, a
    `caution` alert and "3 videos couldn't be made" (a scan's names its
    library when one location has them: "Movies: 1 folder can't be read"), **Try them again**
    and **See which** (Past runs, the kind and Failed chosen). Never
    `danger`: they still play, so nothing is added to the attention
    badge. Trying again tries all, one at a time, ahead of the backlog;
    until they end the box stays, its alert a small spinner in
    `ink-soft`: "Trying 3 videos again" and under it which it's on and
    how far ("The X-Files S07E12 · "X-Cops": 38 %", or "next in line"),
    with See which. Those made leave the count; those that fail the same
    way stay, and a polite line says how many. Any that couldn't be tried
    are counted with why, `ink` `text-sm` at the box's foot: "2 couldn't
    be tried: their folders are offline." With none tried, Try them again
    stays, focus on it.
  - *Its last run failed*: a `danger` alert before the kind's name, and the
    same `caution-soft` line, saying what failed and why, once. A backup or
    a guide is one thing, so one that couldn't be made or read says so here,
    never as a count, a guide with why, in the words Guides uses where they
    follow on, after its connection's name: "Antenna: The guide couldn't be read.
    There's nothing at its address or path."
    Each guide and each lineup is read by itself, so one that couldn't be stays
    here until it's read again or removed, though others were read since: the
    last run then says "updated the guide, but 1 failed". A connection's guide
    and lineup are one thing, said with the later one's why; several are
    counted and named, "2 failed: Antenna and Cable", and See which lists them. While a run of another waits
    to try again, both are said: "Antenna: The lineup couldn't be read. 1 run failed and
    waits to try again.", and Try them again tries both. Update now reads every guide and any lineup
    that couldn't be read, and says so: "Updating the guide now, and the lineup
    that couldn't be read." A scan's folder that can't be read stays the same
    way, whichever were scanned since: "Up to date, but for 1 folder".
- **The last 7 nights** isn't in the row: it's part of Seek previews'
  numbers in Past runs (see Past runs on Tasks), under its stat
  strip, as a chart card: **The last 7 nights**, a `muted` line on what
  matters ("Fewest on **Friday**, when something played from 3:50 AM.";
  "**None** last night: the transcoder was missing."), a legend (Quiet
  hours, Making them, Something playing), then a row a night: the day in
  `text-xs`, a strip over quiet hours, widened only to show work that ran outside them
  (quiet hours a band of `chart-1` at 28%, when previews were made as a
  `chart-2` bar, playback as a thin `chart-3` bar above it), and how many
  were made as a short `chart-2` bar with the figure, tabular. Its ticks
  are quiet hours' start and end, and the strip's ends when wider. It has an
  accessible name with each night's count, and **Show as a table**
  (night, made, what played when).
- **The order**: one `muted` line under the list:
  "Work goes in one order: what someone opened first, then new files, then
  what's likely to be watched next. Playback always comes first." That's
  all of the queue the page shows.

### Background work

Settings keeps only settings; how the work goes is Activity → Tasks's.

- **Quiet hours**, in Settings → Server after History, since they're one
  setting for the server and every kind of heavy work that can wait uses
  them: "Quiet hours" at `subheading`, the line "When heavy work that can
  wait is done, like seek previews." with **See how it's going** (to
  Tasks), and radio rows, each saving on its own: **Learn them from when
  things play** ("The four quietest hours, at least: now 3:00 AM to 7:00
  AM.") or **These hours** ("On the server's clock, Eastern Time."), with
  From and To selects over all 24 hours once chosen.
- **Settings → Libraries** has one `ink-soft` line under its tabs, a clock
  (a check once all are made): "Seek previews: 941 of 7,162 made, about 47
  nights to go." with **See Tasks** (with one video, "Seek previews: the
  one video has them."; with failures left, "7,160 of 7,162 made. 2 videos
  couldn't be made."). The section at its foot is gone.
- **A library's own kinds**: its Edit page
  (`index.html#settings/libraries/library`) gets **Background work**
  after the form, before Remove this library: a line on what it is ("What
  Bosh makes from the files in Movies…") with "See how it's going"
  (underlined, to Activity → Tasks), and a switch per kind the
  library can have (no markers for a movies library), each saving on its
  own, its hint saying what it gives. Off, the hint says what was made is
  kept ("Off. The 7.2 GB already made is kept, so it's back at once if
  you turn it on.") and a quiet danger button offers **Remove 7.2 GB of
  seek previews…**, which asks first (what it frees, that the media
  folders aren't touched, what players do without, that they're made
  again if turned back on). A library with `.strm` copies has one more
  switch, **Also for .strm copies** (off: it reads whole streams), and a
  metered location's line says it gets none unless allowed in its
  folder's settings. **First build: seek previews only** (the mock's
  Administration group) shows its one switch.
- **Backups** keep their time in Settings → Backups.
- **Settings → Playback** loses "Extract text subtitles ahead of time":
  its place is a library's Subtitle extraction switch, and a line in
  Subtitles says so with a link.

### Moving in

Settings → Moving in (`index.html#settings/moving-in`, phase 1c), an area
of its own in the Media group, after Libraries: bringing a Plex server
over ([moving-in.md](specs/moving-in.md)). Plex is named here, since it's
what the household moves from; a tool that drew on posters is "a tool".
Built from Settings' pieces (switch rows, notices, facts, pills, the
hairline rows); the mock's **Moving in (phase 1c)** group reaches
every state below.

- **Before anything**: **Move from Plex** explains that the server owner
  can review the move without changing Plex. **Sign
  in with Plex** (primary, the move icon) and "Use a server address and
  token instead" (quiet), then two lists side by side: **Comes over**
  (filled dots) and **Stays behind** (hollow dots, `ink-soft`). One list on
  phones.
- **Signing in** (`…/connect`): a `sunken` panel with a spinner chip,
  "Allow Bosh in Plex's window", what to do there, **Open Plex's sign-in
  again** and Cancel, and a line for a blocked window that links the token
  form; it goes on by itself once Plex says yes. **The token form**
  (`…/connect/token`): the address (mono) and the token (password with
  Show), whose hint says where Plex shows it and that it's never kept.
  Plex refusing it is the token field's error
  (`…/connect/refused`); Plex out of reach is a `trouble` notice with the
  offline icon above the form, never `danger`, saying what to check
  (`…/connect/unreachable`).
- **Choosing the server** (`…/server`): radio rows for the account's own
  servers ("Yours"), one not answering at plex.tv's addresses saying so
  and asking for its address in a field under the list once chosen; shared
  servers drawn dashed and not choosable ("Only its owner can bring it
  over"). An account that owns none gets an empty state with the reason
  and **Sign in with another Plex account**.
- **The steps of choosing**, across the top of each page from here: Plex,
  Libraries, People, What to bring, Check and move in, as setup's marks
  (a number in a ring; `primary` with `on-night` for the current one; a
  `tint` tick, and a link back, for one done). On phones, "Step 2 of 5:
  Libraries". Each page ends with Back (quiet) and the next step
  (primary) under a hairline; full width, the primary on top, on phones.
- **Looking through Plex** (the dry run, first time on Libraries): a
  `sunken` panel, "Nothing is written while Bosh looks: you choose first",
  and its checks ticked off (libraries read, folders being found, people,
  what each watched), `aria-busy`.
- **Libraries** (`…/plan/libraries`): a line naming how the two see the
  files ("Plex `/data/media`, Bosh `/volume1/media`") and what needs a
  look. Missing folders come first, then split libraries, new ones, matches
  and unsupported libraries. Each card shows its kind's icon, name and count, a
  pill, and **Bring it** (a switch). A library **already here** is one line:
  "Into Movies, which has its files", with Plex's paths and the check
  (20 of 20 by name and size) small and `muted`. **New**: the Plex and
  Bosh paths in a `sunken` pair, and "Found by Bosh: all 1,212 of Plex's
  files are there" in `primary-strong`. **Check this** (`caution-soft`
  pill, the card's edge mixed toward `caution`): the split in words and a
  Goes into select. **Where is it?**: the question ("Where is
  `/data/anime` on this server?") over the [folder picker](#folder-picker),
  opening at the deepest folder above Plex's path that's here, else the
  top; a folder chosen is checked at once, and a wrong one is the picker's
  error, naming a file Plex has in it to look for. Continue with a library
  brought and its folder still unchosen doesn't go on: each such card says
  "Choose where its folder is, or turn Bring off.", focus goes to the first
  one's button, and the foot says how many still need one. **Stays behind** (Photos): dashed, no switch. Left
  out: the card goes flat with "Left out. Nothing in it comes over, and
  nobody's history of it." On phones, the pill and the switch share a
  line under the name.
- **People** (`…/plan/people`): a card per Home user with the avatar,
  name and what they are on Plex ("Managed user, Plex's Teen"), then
  **Becomes**, a select: a profile of yours, into a profile here with the
  same name, an account of their own (members with a Plex account), or
  Leave out; a hint only for the choices that need one. Their limits as
  one quiet row of icons and words (up to age 11 from Plex's Older kid,
  the libraries Plex shared, a label never shown), for a new profile only.
  Joining a profile already here, or one an earlier move made, says "Kids
  keeps its own limits here." instead. A PIN-protected user
  asks for **their Plex PIN** with **Check with Plex** (a `caution` "Needs
  a PIN" pill until it's checked); checked, "…checked with Plex. It
  becomes the profile's PIN." with Change. Your own row offers **Type your
  PIN**, optional, only where your Plex profile has one. Friends are one line under the list, with
  Users linked for inviting them.
- **What to bring** (`…/plan/bring`): hairline rows, a
  `tint-soft` icon chip, a switch, and under it what was found in counts
  (watched, resume points, ratings, plays; collections and smart ones,
  with the posters and backdrops chosen for them, playlists; matches,
  edits, chosen posters; recording rules). Collections' own pictures come
  with collections, not with Matches and edits: "31 collections, 6 of them
  smart, with the posters chosen for 9 of them and backdrops for 2, and 14
  playlists." Comes over says "31 collections, 9 with their own posters,
  and 14 playlists".
- **Check, then move in** (`…/plan/check`): **Comes over** and **Stays
  behind** as icon lists built from the choices (the libraries and people
  coming by name, with every name visible). **Needs your attention**
  precedes both when there are missing folders or PINs. **Choose folder**
  and **Enter PIN** lead straight to the existing picker or PIN field.
  Success focuses the next issue or **Move in now**. A missing folder
  blocks the move until found or its library left out. With only PINs
  missing, the button shows how many issues remain. **Back to review** returns
  without changing the selection. Unsupported and deliberately excluded
  items have no action. The lists are followed by a
  `sunken` block of what happens: the backup first, so it can be undone;
  Plex not changed; that it can take a while, and the page can be left.
  **Move in now**. If the
  Plex sign-in ended while choosing, a `trouble` notice with a key says so and
  asks to sign in with Plex again, choices kept, and Move in now is disabled with why under it.
- **Under way** (`#settings/moving-in` while it runs): **Stop** in the
  area's head (it asks, not danger-colored: what came stays); a summary
  ("Hall server → Living room server", started, time left, that Plex keeps
  playing), the whole move's bar and "4 of 9 steps done"; then the steps
  as a vertical line of marks: ticks (`tint`) with what each brought, the
  current one (`primary`, a spinner) with its detail in a `sunken` box
  (a library's files read with time left; titles found; for watch history
  a row per person, ticked, reading with a bar, or next), the rest with a
  clock in `muted`. **Waiting for Plex** and **the Plex sign-in
  ended** are `trouble` notices at the top (offline icon; key icon with
  **Sign in with Plex**), the current mark outlined. Signed in to an account
  that doesn't own the server, the notice is "This Plex account doesn't own
  Hall server", with **Sign in with another Plex account**, and nothing says the
  move carries on. When the owner signed in from another tab meanwhile, the
  notice says instead that the move carries on with the sign-in it has, with no action;
  **Stopped** says what
  stayed and offers **Move in again** and the report.
- **Elsewhere while it runs**: Home's status strip (see
  [Progress and status bars](#progress-and-status-bars)) leads with the
  move for administrators ("Moving in from Plex", the step, the first scan
  it waits on as its progress, **See how it's going**; waiting, signed out
  or signed in to an account that doesn't own the server, the reason and the
  action), and a profile whose history is coming
  sees one quiet line ("What you watched on Plex is on its way."); Needs attention lists
  the move only while it waits for Plex or a new sign-in; Activity → Tasks gives it a card of its
  own while it runs, first, with **Open** in place of Pause,
  since it's stopped where it's run.
- **When it ends** (`#settings/moving-in`): a `tint-soft` banner with a
  `primary` tick ("Moved in from Plex", when, **See everything that came
  over**), or a `sunken` one with a `caution` alert ("Moved in, but for a
  few things"); **Each person** as cards ("412 watched, 23 in progress,
  18 ratings, 4 playlists"), one left out or incomplete edged in `caution`
  with why and what to do; a line for each collection or playlist Plex
  wouldn't give the titles of, or that was too full for all of them, naming
  whose each playlist is ("Alex's playlist Everything is full, so some of
  its titles from Plex were left out. A playlist holds up to 5,000."); **What didn't come over** with links into the
  report; **Still using Plex?** with what moving in again brings and keeps;
  **Undo the move…** (danger, quiet), whose question says the backup's time
  and that everything since is replaced, then goes to Backups' restore.
  After a catch-up: "Caught up with Plex" and what came, and **Undo the
  catch-up…**, which says which run it undoes and what it keeps ("It
  undoes today's catch-up and everything done here since; what came over
  on November 23 stays") and restores the catch-up's own backup; the
  whole move is undone from Backups.
- **The report** (`…/report`, kept a week): a jump line, the same lines for
  collections and playlists, then People (each
  card with its limits and what couldn't be kept), Libraries (a table of
  titles found and not found, then a fold of the titles not found with
  why and what to do, and Copy the list), Collections and playlists (with
  "9 collections' own posters and 2 backdrops, as chosen in Plex. The
  rest show their first films' posters."), Matches and edits, Recording
  rules, How long each step took.
- **Moving in again** (`…/plan/check` after **Move in again**, which signs
  in first): "Catch up with Plex", **New since last time**, and the same
  what-happens block, its backup "so the catch-up can be undone on its
  own"; no steps, since the earlier choices hold. A collection an earlier
  move brought without its Plex poster (before Bosh kept them) gets it
  now, unless a poster was chosen for it here since:
  "Posters for 9 collections brought before, and backdrops for 2. A
  collection whose poster was chosen here since keeps it." A poster
  chosen in Plex since the last move comes too, on the same terms.
  Picking up a stopped
  move (the same page, "Pick up the move") lists what's still to come
  from the step it stopped on, naming the people chosen on People, and
  makes no backup of its own. Signed in to an account that doesn't own the
  server, either page is that same notice in place of all this, since
  nothing on it could be started.
- **Backups** lists each run's backup in its own group, **Before moving
  in** ("Before moving in from Plex", "Before catching up with Plex"),
  each kept a month.
- **At first start** (`signin.html#setup/start`): **Bring over my Plex
  server** sits beside Start fresh. Choosing it puts **Your Plex server**
  in Libraries' place in setup's steps (`#setup/plex`: Sign in with Plex,
  or an address and token; `…/waiting`; `…/server`), with Start fresh
  instead at its foot. Playback then says Bosh is looking through Plex
  meanwhile, and the end of setup leads with **Choose what comes over**,
  which opens Libraries above, Go to Home second.
- **Limited profiles and members** never see the area: Settings answers
  as it does for anyone who isn't an administrator.

### The candidate list

Used by Needs a match and a work's Fix the match
(`index.html#settings/libraries/match`): each candidate with its poster,
title and year, kind, id and runtime, a score bar, and the reasons it
scored as it did (ticks and dashes), with **Choose**; then search again,
enter an id, or Mark as your own.

In Needs a match a movie's row has its file's path and a show's its
folder's, once for all its episodes, with the show's icon and how many
files it has. "Also match" is a movie's alone: a show's choice is the
whole show's.

### Live TV

`index.html#live` (the guide), `#live/day-2`, `#live/channels`,
`#live/program/<id>`, `#live/recordings`, `#live/recordings/recorded`,
`#live/recordings/rules`,
`#live/rule/<id>`, `#live/watch/<channel>` (with `/here` or `/on-<device>` for just this time); scripts `live.js` and
`live.css`. Designed ahead of phase 3. The mock's **Live TV (phase 3)**
group has every state below, No providers yet, the guide running out, and
See it as Kids, Robin or Simon. Channels are fictional, with drawn logos.

- **In the sidebar** after My List, with a broadcast icon, for profiles
  that may watch, once there's a lineup (a provider with a shown group).
  Administrators too: they set Live TV up from Settings → Live TV.
- **The page's head**: the library head (icon chip, the title) with three
  tabs as a segmented track: Guide, Channels, Recordings (Recordings only
  for a profile that records). Under it, on the guide: the day (‹ Today ›,
  the date under it in `muted`), **Now**, and Find a channel; then the
  groups as pills (All channels, Favorites with a star, Recently watched,
  then the server's groups), the chosen one `tint`.
  On phones and in short windows the head and these controls fold into
  one toolbar ([On phones and short windows](#live-tv), below).
- **Channel logos** sit in one plate, the same shape everywhere: 8:5,
  `radius-xs` at every size, a 1px `line` inner edge. The provider's picture is fitted
  **whole** (contained, never cropped), inset by 7% of the plate's width
  (2px at least), so a wide wordmark, a tall crest and an emblem over its
  name all show whole. The picture is placed in the plate's box with
  both sides set, not sized by max-width and max-height, which a grid or
  flex box can leave unresolved, cropping it. A logo that's a box, filled
  to its own edge all the way round (every JPEG, many squares), has its
  corners rounded to the plate's `radius-xs` (a quarter of its shorter side
  at most, for a thin strip), so it reads as a badge on the plate, not as a
  picture cut off; every other logo is drawn as it came. Without a picture,
  the channel's initials on a `tint` or profile tone, in the same box.
  Grayscale at 60% when the channel is offline; where nothing else says
  so (the player's guide band, Watched most, recording a program), the
  channel's name is followed by "Offline" for a screen reader. Sizes, by the plate's
  width: 48px in lists, the player's guide band, Casting, Watched most
  and the phone guide; 56px in the player's top bar; 64px in the guide;
  80px on a TV; 112px as the channel card's stand-in picture and 176px in
  a program's detail.
- **The plate follows the logo.** What decides it is the logo's outer
  edge (the opaque pixels next to transparent ones), where it meets the
  plate. The server works this out once, when it fetches the picture:
  - **mostly white or light** (a logo drawn for dark screens): the
    theme's night surface, `night-raised`, in both modes: green in Bosh,
    blue in Tide, purple in Plum, brown in Cocoa, gray in Slate;
  - **mostly dark ink** (drawn for light screens): the theme's light
    plate, `plate-light` (its lightest surface, light in both modes);
  - **colors, or a box of its own** (no transparency at its edge): the
    theme's `sunken`, so it sits in the page as the initials do;
  - **light and dark both** (a quarter of the edge or more each): the
    mid gray, `#85857f`, where both still read (#272), and the plate
    until the server has read the logo.

  White logos on `night-raised` measure 13.7:1 or more in every theme,
  and dark ink (`#14202b`) on `plate-light` 15.9:1 or more; on the mid
  gray, white is 3.7:1 and black 5.7:1.

**The guide.** One bordered `raised` panel (`radius-lg`) that scrolls both
ways inside itself, up to the window's height less the head.

- The time row and the channel column stay put (sticky) while the
  programs scroll under them; half hours are marked, and **now** is a 2px
  `accent` line down the whole panel, behind the programs (it shows in
  the gaps, so it never crosses what's on), with its time in an `accent`
  pill on the time row (a half hour's mark gives way when they'd touch).
- **Sections**, each a 36px `sunken` heading band with its count: Favorites
  and Recently watched first (the profile's), then the groups in the
  server's order. A section's heading spans what's in view.
- **A row** is 64px: the logo, number (`muted`, tabular) and name, and a
  star (Favorites) at the right of the 220px channel cell. A twin (two
  shown channels from different regions with one name) adds its region's
  tag after the name. Phones narrow the cell to 88px (below).
- **A program** is a `sunken` cell, `radius-sm`, its width its length
  (5.2px a minute; 5 on phones, 6 on TVs): the title in `ink` medium, then
  the start time (or "18 min left" while on) and the episode in `muted`;
  the work's still at 72×40 where the cell is 240px or wider (from 47 minutes on the desktop),
  so a half hour keeps its words; New and Live
  as outline tags at the right. On now: `tint-soft` (`tint` in dark mode, where
  `tint-soft` reads weaker than the cells after it), the title in
  `primary-strong`, and a 3px `accent` progress bar along its foot; pointed
  at in dark mode, its small words go from `muted` to `ink-soft`, since the
  fill gets lighter. Past:
  no fill, the title in `ink-soft`. A program begun before the left edge
  keeps its words (title, time line and tags) beside the channels, at the
  width they had, until 72px of the cell is left, when they leave with it;
  words carried past the cell's end fade out over its last 24px (32px on
  a TV) rather than stop hard; words at rest keep clear of the fade.
  A name written right to left (by its first letter) starts at the cell's
  left like the rest, but ends in "…" at its own end, the left, with its
  marks at its right; on more than one line, on a phone, the lines begin
  at the right. Scrolled, it goes under the channels from its end and its
  beginning stays until the cell's end or its tags, which stay put, reach
  it. Channels' names, the cards', the player's and Recordings' are cut at
  their own end too, and in a line of times and numbers the name alone turns
  around: an episode's after its time ([Long names](#long-names)).
  The fade is no wider than the words can go (the cell less those 72px),
  so a quarter of an hour gives its name nearly all its room. Its
  picture scrolls away under the channels. A conflict: a 1px `caution`
  inner edge. An offline channel's programs keep the panel's fill (`raised`)
  with a `line` edge, so the now line behind them doesn't cross their
  words.
- **Too short for words.** Everywhere (phones, the desk and the TV), a
  program under 56px wide (12 minutes on a phone, 11 on the desk, 10 on
  a TV) has no room for words. Two or more in a row are one cell: "+3"
  over its start time, a `line-control` outline, no fill (on now: the
  on-now fill and progress). It's named for what it holds ("3 short
  programs, 9:00–9:15 PM: Market Minute, Headlines, Weather") and opens
  them as a menu (a sheet on phones), "9:00–9:15 PM on Ledger Business",
  a row each (title, times, length), each opening its detail. One alone
  keeps its cell, drawn the same way (the outline, no fill) with a 4px
  `muted` dot for its words, named and opened as any program. A
  recording shows on both: the alone cell's dot becomes the recording
  mark's 8px `record` dot, and a run that holds one puts the mark before
  its "+3". A clash keeps its `caution` edge on either, and a program's
  address focuses the run that holds it. A past program clipped at the
  left edge is a program like any other: once it's under 56px it has no
  words.
- **The recording mark**: a `record` dot before the title, with the word
  in the program's detail. It and the cast icon keep to the title's first
  word: one that doesn't fit beside them ends in "…" there, so a mark never
  has a line to itself. A phone's narrow cell has room for one mark, the
  dot; the channel's cell has the cast icon.
- **No guide** is a hatch of `sunken` stripes with "No guide" across the
  row; where a guide runs out, "The guide ends here" from that point. The
  hatch means "nothing to show", never decoration.
- Today opens at the half hour at least 30 minutes before now (on phones,
  the half hour at or before now), so what's on keeps its title; another
  day at 6 PM. **Now**
  scrolls back and focuses what's on. A line under the panel says how many
  channels there are, how far the guide reaches, and that times are this
  device's (the browser's clock and time zone).

**On phones and short windows.** The guide takes the screen: on a
390px phone it starts about a fifth of the way down (it was two fifths),
and on a phone on its side four rows show (it was one).

- **The head is the tabs.** On phones the page's head is the Guide,
  Channels and Recordings track alone, full width, 36px; the title stays
  for screen readers, as do the icon chip's words. On every Live TV
  page, so moving between the tabs doesn't jump.
- **One toolbar** under it, 40px controls 8px apart:
  - **Show** (the group): a pill with the chosen group's name (Favorites
    with its star, a region's tag) and a ▾, taking the room left. It
    opens the groups as a sheet: All channels, Favorites, Recently
    watched, then the groups, each with its count, the chosen one `tint`
    with a tick. With many groups it opens Groups, the picker. Gone for a
    profile with one group.
  - **The day**: "Today ▾", opening the guide's days as a sheet (the day
    and the date), the chosen one ticked. No ‹ ›: a day is one tap from
    the sheet.
  - **Now**, as above.
  - **Find**, a 40px round button with the search icon. It opens the
    field over the row (Show and the day give way) with **Done** at its
    end, which clears it and closes it (the field has no clear of its
    own). While something is typed, the
    field stays open.
- **The panel fills the window** down to the bottom bar, edge to edge, so
  the page itself doesn't scroll: the controls above stay put and the
  guide scrolls both ways inside. In a very short window (a page zoomed
  in, say) the panel stops at 200px and the page does scroll, until the
  panel's foot is clear of the bottom bar. The time row is 30px, a section's
  heading 30px. The line on how many channels and how far the guide
  reaches moves inside, after the last row.
- **A row** is 62px; the channel cell 88px, centered: the logo's plate
  (48px), then the number (`muted`, 600, tabular) and the name
  (`ink-soft`) as one block in `2xs`, on two lines at most, never cut to
  half a word on one; a word wider than the cell ends in "…". A twin shows its region's tag (`2xs`) in place of
  the name, which its twin shares ("101 US", "104 UK"); its
  name says the region ("World 24, United Kingdom"). No star (the program
  detail and the channel grid have it).
- **Offline** is a mark, not a word: the plate gray, with an 18px
  `raised` disc at its corner holding the offline icon. The word stays in
  the cell's name ("Watch 203 Racing Live, offline").
- **A program** shows its title on up to two lines (`sm`, medium), then
  the time on one (`2xs`): a half hour (150px) keeps "Football: City v
  United" whole. A cell under 120px wide drops the time line and gives
  the title three lines. Lines break between words, never inside one: a
  word wider than its cell ends in "…" and the next starts its own line
  ("Late / Headli…"), and the whole name is in the cell's name and the
  program's detail. A cell begun before the left edge keeps its lines as
  they were, held beside the channels as on the desk. No New or Live tags
  and no picture: they're in the program's name and its detail.
- **A phone on its side, or any window 500px tall or less** (from 681px
  wide): the sidebar keeps to its icons (72px), the head's tabs lead the
  toolbar's row (Show at most 220px, at its right with the day, Now and
  Find), and the panel fills the window under it. The page's top padding
  is 8px, and the time row's corner is empty (the toolbar names the
  day). Rows are 52px with a 172px channel cell: the 48px plate, the
  number over the name, no star. The time scale is the desk's.
- **Menus** are sheets from the bottom on phones, dialogs on paper
  elsewhere (`radius-lg`, 400px): a 52px row each, the chosen one `tint`
  with a `primary-strong` tick; focus starts on the chosen row.
- **Not on a TV** (`?tv`) or the desk: their head, controls and guide are
  as above. What's shared is the logo's plate.

**The channel grid** (`#live/channels`): the same sections as cards in a
grid, for zapping, each channel once (in its first section: a favorite
isn't repeated under its group): what's on now as the work's picture (or the channel's
plate, large, on `sunken`), the logo as a badge on the picture, the star,
Recording on a `night` pill; under it the number and name in `muted`, the
program, its line and time left, its progress, and what's next. Choosing
a card watches the channel.

**A program's detail** is a dialog (`dialog.lv-dialog`): the work's
backdrop or still (else the channel's plate on `forest`), the channel
over its foot, then the title in the display face, the day and time and
length (with how far it is while on), the guide's line, and the work's
summary. Actions: **Watch** (on now), **Record** ("Record this movie" for
a film) and **Record series** (a profile that records), and, when
matched, a quiet link to the work ("Silo in your library"). A note under
them says what the library has: "Already in your library, so a series
rule skips it", "This episode isn't in your library yet. A recording
would be its copy", or, unmatched, that a recording becomes a work of its
own. Then **Also airs** (its other airings). After Record the dialog
shows the mark with when it records, **Recording options** (or **Change
the rule** for a series) and **Don't record**.

**A recording rule** (`#live/rule/<id>`, a dialog): what it records in a
`tint-soft` box (the title, the channel); **Record** as a segmented choice,
This episode or The series (This program, or The movie for a film);
for a series, **Episodes** (Every episode, "Except ones already in your
library", or New episodes only, "As the guide marks them") and
**Channel** (any it airs on, or only this one) as radios; Start early and
End late (selects); Keep (All, The latest *n*, Until watched); Priority
(Low, Normal, High) for its owner and administrators; the library it goes
to. A rule whose library was removed
(`#live/rule/r-silo/state-library-removed`) has none chosen, "Choose a
library", under a `trouble` notice: "The library this rule used was removed.
It records nothing until you choose another." Saving anything else without
one puts "Choose a library." under the field and focus on it. One whose
library the person doesn't see has none chosen either, but keeps it unless
another is. The foot stays in view while the choices scroll, and on a TV the
head too, as in every dialog: **Stop recording
this series…** at the left (it asks in place: the button becomes "Yes,
stop it: what it recorded stays"), Cancel and **Save** at the right; on
phones the stop takes its own line under them. Opening, focus goes to the
chosen kind.

**Recordings** (`#live/recordings`): three sub-tabs with counts, **Coming
up** (by day, each day headed with its date), **Recorded**
(`#live/recordings/recorded`) and **Rules** (`#live/recordings/rules`).

- **A conflict** comes first, as a `caution-soft` card: "Thursday at
  9:00 PM: 3 recordings, 2 connections", a bar for each recording on a
  shared time scale with the one that will be missed hatched and marked
  "Will be missed", why, and **Ways to fix it**: Record another airing
  (Friday at 11:05 PM); Raise Ted Lasso's priority (the rule's owner, an
  administrator); Add a connection (administrators, to the provider).
  Before a raise, show whether the program would record and what would be
  missed instead. If the program would still be missed, **Change the rule**
  is primary and **Raise priority** stays available. Cancel has focus and
  returns focus to the original action. A fixed conflict leaves a `done` notice that says what
  changed, with **Undo** where it's simple (a raised priority goes back).
  Another profile's recording is "Another recording" to a member.
  The card opens from a single row naming what will be missed, when,
  and the number of recordings and connections. Today's schedule stays
  in view. Recording a program already underway names the time missed
  before confirming. Recording status stays visible beside the title.
- **A scheduled row**: the work's still (or the channel's plate), the
  title and episode, the channel and time, the rule; Recording now has the
  filled mark, one to come a ring.
- **Rules**: one row a rule, its poster, kind ("Every episode · new only"),
  channel, keep and priority, and whose (administrators see everyone's);
  then when it records next, or Now. One whose library was removed
  (`#live/recordings/rules/state-library-removed`) says **Records nothing**
  there, over **Library removed** in `caution` with the alert icon, as a
  recording that failed does; its dialog says what to do.
- **Recorded**: what ended in the last 30 days, the latest first, by day,
  in the scheduled row's shape: the time, the channel's plate, the title
  (a link to its work once recorded), the episode, channel and whose (for
  administrators); then how it went, **Recorded** with a `primary-strong`
  tick and its size ("Recorded, with gaps" when its feed failed for a
  while), or **Missed** or **Failed** in `caution` with why ("No connection
  was free when it started"); **Play** (secondary) where it has a copy,
  which plays that copy from its start; **Download** (secondary) where its
  copy is in a library and downloads are on for the profile, the same control
  and menu as on a film's page, showing its state once asked for; and **Delete**, which asks first ("Its file
  and its copy in your library go. Its rule won't record it again"). In a
  list 760px wide or less the buttons go on a line of their own under the
  name; in a wider one, only where a long download state ("Converting for
  Study computer") would leave the name less than 112px.
- **A scheduled row's action**: **Don't record** for a one-off (its rule
  goes; the `done` notice's **Undo** makes it again), **Skip this one** for a series (the rule stays and skips that
  airing), **Stop** while it records, which asks first (what it wrote
  goes), with the live player's question: it stays until it's answered, and
  says so if the recording ends meanwhile.

**On a work's page**: an episode row adds a line under its meta, "●
Recording now on 402 Drama Box, until 9:05 PM" (filled mark) or "○
Records tonight at 9:00 PM" (a ring), linking to Recordings; a recorded
episode says "Recorded from 402 Drama Box on November 17" in its meta,
and its open row shows the recorded file. A recorded movie is one more
copy in the copies picker and Copies and files, named "Recorded from 303
Family".

**The live player** is the player (night surfaces, the same controls,
`p-` parts) with Live TV's parts:

- **The top**: the channel's logo, the program's title, and "7.1 Seven ·
  S5 E4 · Missiles · 8:00–9:00 PM"; Recording on a pill when it records.
- **The bar is the pause buffer**, not the program: its left end is the
  buffer's start ("5 min back", or "2:10 held" while it fills), its right
  end live. Where the buffer hasn't
  filled yet, `well` stripes. At live, a Live pill (a `spring` dot) at
  the right; behind, "1:24 behind" and **Back to live**, the light
  button. +10 s is off at live.
- **Under the bar**, the program: its start and end times around a thin
  bar of how far it is, and "Next: Slow Horses".
- **Controls**: play and pause, −10 s and +10 s, channel up and down,
  volume; at the right Record (the mark), the guide, subtitles, full
  screen. No speed and no queue.
- **The guide over the picture** is a band at the foot, up to 62% of the
  height on `night-raised`: "Guide", the sections in view and the time,
  **The whole guide**, and a close; a row a channel with now (and a bar
  of its progress) and next, the channel playing marked **Watching**. A
  twin has its region's tag after its name, as in the guide.
- **Record** is the player's panel with three rows: This program (from
  now, since what aired is in the buffer only), The series, Options (the
  rule dialog). While it records, **Stop** asks first ("Stop recording
  Silo?"). The question is about the recording, not the program on now, so
  it stays until it's answered. If the recording ends meanwhile it says "This
  recording has already ended, so there's nothing to stop.", with only
  Close. A program's detail asks the same way, for as long as it's open.
  Between programs Record and its panel go, and the panel stays closed when
  the next one starts.
- **Cards over the picture** (the `p-card`), each with the channel's
  logo and words for what happened:
  - **Switching to another feed…** with the spinner ("Northwind IPTV
    stopped sending Seven. Bosh is trying its HDHomeRun feed, at the same
    place."), then a notice in the corner: "Switched to another feed.
    Northwind IPTV's stopped, so this is Seven from your HDHomeRun, at the
    same place."
  - **Offline**: "Racing Live isn't on air right now", with Next channel
    and The guide.
  - **No connection free for Cinema Classics**: which provider and how
    many at once, then a row for each connection in use (the channel's
    logo, number and name, or "A channel you can't see" beside a plain
    plate where the profile doesn't see it; who, the device and the program for
    administrators, "Someone in your home" to a member for another's; a
    recording "A recording is never taken over"; one they can't take,
    "Only they, or an administrator, can end it"), **Take over** where the
    rules allow, a line on what taking over does ("Taking over stops
    Alex's picture, and tells them why"), and Choose another channel, Try
    again. Someone whose channel is still starting has no picture yet:
    "Alex · Kitchen TV, starting the channel", and "Taking over stops
    Alex's channel, and tells them why".
  - **Taken over**: "Simon took over this connection", what they're
    watching and why it matters ("Northwind IPTV plays only 2 channels at
    once. Channels from your HDHomeRun still play."), with Watch another
    channel and The guide.
- **A card's first focus is its way on** (Choose another channel, Next
  channel), never Take over: one press of a remote's OK mustn't stop
  someone else's picture.
- **Leaving shrinks it to the small player**, the films' one
  (`.player.mini`) with Live TV's bar:
  - the program and, under it, the channel and its state: **Live** (a 7px
    `primary` dot and the word) or "1:24 behind" (`ink-soft`, tabular),
    with **Live** beside it, a small `tint` pill with the skip icon
    (named "Back to live");
  - play or pause, Open the player, and **Stop** (a close: "Stop
    watching Seven", titled "frees the connection");
  - the program's progress along its top edge (its foot on a phone, as
    the films' small player has it).

  Over the guide it sits in the corner and the page scrolls clear of it:
  a cell the arrows reach scrolls up out from under it. It keeps the buffer and the place behind live, and opening it again
  goes on from there. The full player's top bar is the films' too: Leave
  (it keeps playing) at the left; Keyboard shortcuts and Stop at the
  right. A card has nothing playing, so leaving one stops the channel;
  a card that arrives in the small player (taken over, off air) opens the
  player, as the bar has no room to say why. Over changes not saved it
  waits instead: the alert icon and **Not playing**, in `danger`, stand
  where Live does, said once ("Seven isn't playing. Open the player to see
  why."), until the player is opened, which asks about the changes first.
  A film starting stops the channel, and a channel starting stops a
  film's small player.
- **A small player holds a connection**, so "No connection free" names it
  like any other: "Robin · Kitchen laptop, in a small player · Football",
  with Take over.
- **Keys**, added to the player's (and listed with `?`): Page Up and Page
  Down change channel (not seek; up is the higher number, as on a remote),
  E back to live, G the guide, R record.

**Empty and limited.**

- **No provider**: no one has Live TV in the sidebar. Its address takes
  administrators to Settings → Live TV, with the empty state "Set up Live
  TV", "Add an IPTV subscription (M3U or Xtream) or an HDHomeRun tuner, and
  its channels and guide show here for everyone you let watch", and **Add a
  provider**; for others it says "Live TV isn't set up yet. When Simon adds a provider, the channels
  and their guide show here."
- **Live TV off** for the profile: "Live TV isn't on for Theo. Whoever
  manages your profile can turn it on", with Go to Home.
- **The guide running out** (a lapsed Schedules Direct): a `caution`
  notice over the guide for administrators, with Guides; the rows hatch
  "The guide ends here".
- **A limited profile** (Kids): only its groups; no Favorites or Recently
  watched pills when it has one group; no Recordings tab, no Record.

**Many groups** (a provider that sells the world, [live.md](specs/live.md#a-large-lineup)).
The mock's Live TV group turns on **Globe IPTV**: 25,312 channels in 2,048
groups from 80 regions, with the 136 groups its import kept (1,634
channels) or every group.

- **Groups, not pills.** More than 12 groups is more than a row holds, so
  the row starts with **Groups** (a `well` pill, the count in `muted`).
  Then come **Your channels**, Favorites, Recently watched, the pinned
  groups, and the group chosen in Groups while it's chosen.
- **A region is a tag**, not part of the name: "UK| Sport" is drawn as
  "Sport" after a small `well` tag "UK" (10px, 600, tracked, `radius-xs`).
  The region's full name is its title. The tag is used in pills, section
  heads and the picker, but not inside a region's own list, where it goes
  without saying, unless two groups there have one name: "CA| Sport" and
  "CAN| Sport", both in Canada's list, each have their tag, as their
  provider writes it. That holds in every list by region (Groups, choosing
  what to bring in, a profile's limits). Where words stand alone, as in a
  menu, a sentence or what a screen reader says, the tag comes after:
  "Sport (CAN)". A channel's name loses its region prefix the same way
  ("US: Iravel" is "Iravel"); the provider's own name stays the feed's,
  in the lineup. When two channels' cleaned names are the same from
  different regions ("BBC 1 HD" from UK and CA), each wears its region
  tag beside its name in guide rows, the player's guide, channel cards and
  the player's top line, except under its own region's heading. Over the picture the tag
  is white at 18% on the scrim. The lineup editor (Settings → Live TV →
  Channels) is the exception: it lists hidden channels and every region,
  so each channel with a region wears its tag there.
- **The picker** (`dialog.lv-picker-dlg`, a sheet on phones):
  - **Groups**, and a search, "Find a group or a region".
  - Your channels, Favorites, Recently watched (the only way to it on a
    phone, where the pills give way to the toolbar) and Every channel
    ("1,653, by number").
  - **Pinned** ("0 of 8"), or a line on what pinning does.
  - **No region**.
  - **By region**: each region closed, its tag, name and "28 groups ·
    388 channels", drawn when opened.

  A row is the group and its channel count, with a pin at its right (a
  40px round button, `primary-strong` when pinned). The ninth pin is off.
  Searching shows the first 100, and says so; there, each row names its
  region under the count ("Portugal · 12 channels"), so thirty "Sport:
  Football" rows tell apart.
- **Your channels** is where the guide opens: Favorites, Recently watched,
  then the pinned groups, or the Start here groups an administrator chose
  until the profile pins its own.
- **A first look** for a profile with nothing starred, watched or pinned:
  - a `tint-soft` panel above the guide, "1,653 channels. Here's a
    start.";
  - a line on starring, pinning and, on the guide, typing a number (Find
    a channel is already above it). The channel grid's line leaves typing
    out until a number can be typed there; it says it again then;
  - **Browse 144 groups**;
  - at the right, "Watched most in your home this week", four channels
    with what's on; on a phone, a row that scrolls sideways, so the guide
    starts on the first screen.
- **A long list draws what's in view.** Past 120 rows the guide renders
  the rows on screen and six rows' worth either side, between spacers that
  keep the scroll its whole height. The arrows run on through rows not
  drawn yet, and focus and the one tab stop survive the redraw.
- **A number typed** on the guide shows a `night` badge in the panel's
  corner, "Channel **104**". It goes there when typing stops (1.3 s), or
  at Enter, else says "No channel 9999".
- **The channel grid pages**: where it shows several sections (Your
  channels, or every group of a small lineup) a dozen a group with "See
  all 312 in Sport"; a group or what Find found, 60 at a time ("Showing
  60 of 412", Show 60 more).

**TV mode** (`html.tv`): rows 92px and a 300px channel column, an 80px
logo plate; the cell with focus lifts with a `tint` fill and the 4px ring;
Up and Down keep the selected time across channels. The arrows move
through the guide as on a keyboard (tv.js takes over at
its edges, to the toolbar and the sidebar); the player's guide band
reaches 70% with 72px rows. Groups is the same picker, with 56px rows,
and a remote's number keys jump as a keyboard's do.

**Casting a channel** ([casting.md](specs/casting.md#live-tv)). The server
casts a channel as it casts a film: the device's viewer is the profile's,
joining a tuner or taking a free connection, never taking one over, and
the device plays from live with no pause or seek. The mock's **Live TV
(phase 3)** group has each state below, under "Casting a channel"
(Kitchen TV is Google Cast, the Living Room Apple TV AirPlay).

- **Watch goes where Play goes.** While Play goes to a device,
  every Watch says so and casts there: the program dialog's ("Watch on
  Kitchen TV" with the cast icon), the guide's channel cells and the
  channel grid's cards (their names: "Watch 7.1 Seven on Kitchen TV",
  and ", offline" after it for a channel that is),
  and the player's guide band. The dialog's Watch is split as a work's
  Play is: its ▾ holds **Just this time**, Watch here ("This browser,
  with pause and rewind") and Watch on each device (its kind and what
  plays on it), then "Play goes to **Kitchen TV**" with
  **Change**, which closes the dialog and opens Casting on the chosen
  device. A channel already playing on a device for this profile opens
  its remote instead: the dialog's button is "Open Kitchen TV's remote".
- **The live player's cast button** is [the films' player's](#the-players-controls),
  "Watch on another device". It opens the player's
  panel (a sheet on phones), "Watch Seven on": This browser first, then
  each device as a toggle with its kind and what plays there, the chosen
  one checked. Its hint says what the device can't do, once, before the
  choice: "It plays from live there. Pause and rewind stay in this
  browser.", or, behind live, "It plays from live there, so the 1:24
  you're behind is skipped." Choosing a device **moves** the channel, as
  the top bar's Casting does: this browser's viewer ends as the device's
  starts, joining the same tuner (no connection of its own), and the
  device becomes where Play goes; This browser, chosen there, moves it
  back and makes This browser where Play goes. Choosing a device in the top bar's
  Casting while a channel plays here does the same.
- **The player becomes the device's remote** (`#live/watch/seven/on-1`):
  - the picture stands back (the program's still, or a film's backdrop,
    blurred and dimmed; the browser plays nothing) and the middle says
    where: the cast icon in `spring`, "Playing on", the device's name in
    the display face, its kind. The still is dimmed to 32% brightness, so
    every word over it keeps 4.5:1 on an all-white picture. It fades in
    over 0.4 s once it has come (at once with reduced motion), and nothing
    moves for it. A card in the middle hides it. A program with no picture
    leaves the remote plain, and so does a browser set to save data;
  - the top keeps the channel's logo, the program and its line; the cast
    button is `spring`, with the device's name beside it from 900px
    ("Playing on Kitchen TV: choose where it plays"); Stop is a square
    ("Stop Seven on Kitchen TV", "frees the connection");
  - **where the pause buffer's bar was**, one line: the Live pill, "Kitchen
    TV plays from live, with no pause or rewind.", and **Watch here to
    pause**, the light button, which moves the channel back here, from
    live, with its buffer (and makes This browser where Play goes, if
    Play went to that device; a remote opened just this time leaves
    it). That line is the whole of the honesty: no grayed-out pause, no
    ±10 s, no buffer bar, nothing else to explain.
    For the account's own players (a Bosh player), "Pause and rewind on
    Study computer itself." and no button. On phones the line wraps,
    the words first and the button under them;
  - under it the program's start and end around its progress, and Next;
  - the controls: channel up and down ("Channel up on Kitchen TV: 13.1
    Public 13"), then, on Google Cast devices only, the device's volume
    (mute and the slider, "Kitchen TV's volume"), on phones too, the
    slider always out on touch; AirPlay keeps volume to itself, so the
    remote has none. The program's time, hidden as a bar, is said as
    text ("Slow Horses ends at 9:00 PM, 18 minutes left."). At the right Record and the guide. No
    subtitles or full screen: they're the device's;
  - keys: Page Up and Page Down change the device's channel, G the guide
    (a channel chosen there plays on the device: the band marks the
    channel **On Kitchen TV**), R record, M mute where there's volume.
    Space, K, J, L and E say why they do nothing ("Kitchen TV plays from
    live, with no pause or rewind. To pause, choose Watch here."), and
    the shortcuts list says so in a line under its keys.
- **Changing channel** is the server's: up is the next in the profile's
  channel order, wrapping at the ends, as on a remote. The middle says
  "Starting 13.1 Public 13 on" with the spinner while the device starts
  it, then "Playing on" again, said to screen readers ("Public 13 is
  playing on Kitchen TV."). The old viewer ends as the new one starts. A
  channel the device refuses while it plays its own on is said in the
  player's notice, over the remote.
- **A channel that's off air, on the remote**: the off-air card, with
  **Next channel on Kitchen TV**, which goes on from that channel, one a
  press ("Starting 13.2 Public 14 on"; "Starting another channel on" until
  its name is known); a next one off air too gets the card for itself.
  While the device plays its old channel the card's note says "Kitchen TV
  keeps playing what it was."; where that one's connection had to go for
  it, "Kitchen TV stopped what it was playing to make way for it."
- **The small player as the remote.** Leaving it shrinks to the small
  player as watching here does: the picture shows the cast icon and the
  device's name, the bar the program and "7.1 Seven · on Kitchen TV" with
  the cast icon in `accent`, then Open the remote and Stop. No play or
  pause, no Back to live. One thing plays here at a time, and nothing
  does now: a film started here takes the small player's corner, and the
  cast plays on in Casting's Now playing; casting while a film's small
  player is up keeps it, and leaving the remote then closes it.
- **The guide while a channel casts**: the channel's cell names the
  device under its name ("Kitchen TV" with the cast icon, `accent`, where
  "Offline" would go), what's on carries the cast icon before its title,
  and their names say "playing on Kitchen TV: open its remote". The
  channel grid's card has an "On Kitchen TV" pill on its picture.
- **Casting's Now playing**, for a channel: the channel's logo, the
  device, "● Live · 7.1 Seven" (the `primary` dot in place of Pause,
  which a channel has none of), the program with its time left and a thin
  progress bar on one line; then, where a film's queue line goes, **Remote**
  with a chevron (named "Open the remote for Kitchen TV. Next on Seven:
  Slow Horses at 9:00 PM"), with **Channel up**, **Channel down** and
  **Stop** as the round 36px buttons at its end. No queue: a channel has
  none.
- **No connection free when casting.** A channel the device can't start
  opens the remote with the player's card, headed by a pill "For Kitchen
  TV": the same rows, Take over where the rules allow, and the note
  "Taking over plays Cinema Classics on Kitchen TV, stops Alex's picture,
  and tells them why." (a member: "Kitchen TV keeps playing what it
  was."). One Take over does both of the spec's steps: it takes the
  connection from this browser's player and casts again. First focus is
  Choose another channel, as ever; a channel chosen there plays on the
  device. From Casting's channel up and down, the row says it in a
  `caution-soft` note instead and the device stays: "No connection free
  for Cinema Classics, so Kitchen TV stays on Cinema One." with **Who's
  using them**, which opens that card. Pressed again the same way it goes on
  from the channel the device didn't play; the other way, from the one it plays.
- **A change refused, or a Stop that didn't.** The device plays its channel
  on, and the remote's note says why. A small remote opens to say it. Over
  changes not saved, on a page or in a dialog, it stays small and says it
  on its own line, read out over the dialog, until it's opened.
- **Stopped, and why.** A cast that stops opens its remote with a card
  (a small remote opens to say it, or over changes not saved waits, as the
  small player does: the channel the card is about, "Not playing on Kitchen
  TV", and × to close it, which leaves the device what it plays), headed "Was on Kitchen TV", its first
  focus its way on:
  - **taken over**: by whoever may take it, which, from an administrator,
    is only themselves elsewhere: "You took over the connection on the
    Living Room TV" ("Simon took over the connection" to anyone else),
    "Seven stopped on Kitchen TV, because you took its connection for
    Cinema Classics.", Watch 7.1 Seven on Kitchen TV and The guide;
  - **taken back**: "The channel's provider needed the connection", no
    one at the source named, Choose another channel and The guide;
  - **off air**: "Racing Live went off air", Next channel on Kitchen TV
    and The guide;
  - **the device lost** (turned off, another app took its screen, nothing
    fetched for 45 seconds): "Kitchen TV stopped playing", "Bosh lost
    touch with it…", Play on Kitchen TV again, Watch here and The guide;
  - **something else that didn't start**, a channel or a title, where the
    device had let its channel go for it: "Nine didn't start on Kitchen
    TV", "Seven stopped on Kitchen TV to make way for Nine, which didn't
    start.", Watch 7.1 Seven on Kitchen TV and The guide. Casting's row
    says "Nine didn't start, and it couldn't go back". Another profile's
    that this one may not see isn't named: "Seven stopped on Kitchen TV",
    "It made way for something else, which didn't start.", and in the row
    "What was to play next didn't start, and it couldn't go back".

  Casting's Now playing keeps the row, "Stopped · You took over its
  connection on the Living Room TV" in `caution`, wrapping, never cut, with a Dismiss ×, until it's dismissed or the
  device plays again; the cast icon's dot goes, as nothing plays.
- **Phones**: the player's panel and Casting are sheets from the bottom;
  the dialog's ▾ opens as a sheet; the device's name leaves the remote's
  cast button (it's in the middle already) and the guide's channel cell
  keeps only the cast icon (its name still says the device).
- **TV layout** keeps the same casting choices. Show Watch’s ▾ and the
  live player’s cast button when a reachable device can play a channel.
  With no compatible destination selected, Watch plays here.
- **Play goes to a player that takes no channel** (one of the account's
  Bosh players, or a Jellyfin app): Watch plays here. Once there's a
  picture, or as soon as Play is sent there with a channel playing here, the
  player's note in the corner says why for 8 seconds:
  "Channels can't be sent to Study laptop, so this one plays here." The
  small player says it on its own line. It's said, and read out, once, over
  an open dialog too, until Play is sent somewhere else or the page is loaded
  again, and never after Watch here (`#live/watch/seven/state-not-sent`).
- **Said to screen readers**: moving ("Seven is starting on Kitchen TV.
  This player is its remote now."), playing, changing channel, stopping
  ("Stopped Seven on Kitchen TV."), and a card's reason, as an alert.
  Each is said once, over an open dialog where there is one, as the remote
  behind it isn't heard.
  Focus after moving stays on the cast button, which now names the
  device; after Watch here, on play and pause.

### Settings → Live TV

`#settings/live-tv` (Providers), `/providers/new[/xtream|m3u|hdhomerun]`,
`/guides`, `/guides/sd[/lineups|/match]`, `/channels`, `/groups`;
`live-admin.js`, the `lva-` styles in `live.css`, on Settings' parts. The
mock's **Live TV settings** group has Schedules Direct lapsed. Four tabs
as the section links. Providers and Guides say how many need attention
in a `caution` badge ("1 needs attention"): a bare count reads as how many
there are. Groups counts its new ones.

- **Providers**: a library card each (grip, kind chip, the name in the
  display face, its kind and size, a status pill, ↑ ↓, **Test**,
  **Edit**), with facts: Connections as a meter of squares (filled in
  use) and who holds them; Limit ("2, from the account", "4, the tuner's
  count", "1, set here · Change"); Kept for this home (the reserve);
  Subscription; Refreshed. A provider in trouble says so in a `well`
  notice and a `well` pill with the offline icon, not danger, so red stays
  the recording mark's. The pill agrees with the notice: "Can't reach it"
  where nothing answered, else "Needs attention". The line above says the order is the feed order.
  Recording rules a move left waiting for Live TV are offered above the
  list once a guide has programs for its channels, with **Move in
  again**, in Moving in's own notice, gone once none waits.
  Under the cards, **Watching and recording**: the pause buffer (a
  stepper, 1–60 minutes, and what it costs on disk) and the recordings
  folder.
- **Add a provider**: the kind as three cards (Xtream, M3U playlist,
  HDHomeRun), then its form: Xtream's server, user name and password; a
  playlist by address or file with its guide's address; an HDHomeRun
  found on the network after a moment (radios, "Already added" grayed),
  or Not listed? Enter its address. **Test**, then **Add**. Where one
  doesn't open, added, edited or tested, the `problem` notice leads with
  why ("It refused the sign-in"), as a guide's does.
- **Guides**: a card each, the provider's own guides, XMLTV by address
  (kept as a secret) or file, Schedules Direct; each with what it lists
  and when it was fetched, **Fetch now** and **Edit**. **Days kept ahead**
  (a stepper, 1–14, and what it costs). Add a guide opens a dialog of
  the kinds.
- **Schedules Direct**, a page in three steps (a numbered step line): sign
  in; lineups by country and postal code (Schedules Direct allows 4 an
  account, and the page says so; each removable);
  match stations, a table of your channels against its stations, matched
  "By number" or "By call sign" as pills, and the rest as a select on a
  `caution-soft` row ("To match").
- **Channels** (the lineup): filters (provider, group, name or number),
  then a segmented state (All, Shown, Hidden, No guide, Offline) with
  counts; a row a channel, a checkbox, the logo, number and name, its
  group, its guide channel, tags (Kept apart, Offline and Hidden as `well`
  pills with icons, No guide as `caution`),
  **n feeds** (a disclosure: each feed's provider, name in the mono face,
  quality, state, **Split off**) and Edit. Choosing channels raises a
  sticky bar: Merge, Hide, Show, Clear. **Merge** says what one channel
  they'll make, **Split off** makes a feed its own channel, and **Keep
  apart** stops two being merged again. A channel's own edit: number,
  name, group, logo, guide channel, and the channels it's kept apart from.
- **Groups**: a row a group (grip, checkbox, the name and where it comes
  from in the mono face, Rename, a Shown switch, ↑ ↓); choosing two or
  more merges them. Under it, **Providers' order**: a switch a provider,
  Sort its groups A to Z, in the places its groups take.

**A large lineup** (the mock's Large lineup: Globe IPTV, 25,312 channels in
2,048 groups across 80 regions; [live.md](specs/live.md#a-large-lineup)):

- **Adding it** (`/providers/new/xtream/large`): Test finds it's large and
  says so, and Add becomes **Next: choose what to bring in**, step 2 of a
  numbered step line. Nothing is shown before that choice.
- **Choose what to bring in** (`/providers/new/xtream/choose`, and
  `/providers/globe/choose` later): Find a region or group; **Only this
  server's country (United States)** and Clear; then a row a region (its
  code, name, counts, a tri-state checkbox) that opens to its groups,
  each a checkbox with the provider's name in the mono face and its
  channel count. The sticky foot keeps the sum honest: "Bringing in 1,634
  channels in 136 groups. 23,678 stay hidden: turn them on any time in
  Groups." The default is the server's country without its adult,
  shopping and radio groups, never everything.
- **The provider's card** adds Shown ("1,634 channels, in 136 of 2,048
  groups", **Choose groups**) and New groups ("Wait for you in
  Groups").
- **Channels at 25,000**: pages of 50 with a pager (first, last and the
  pages around this one); filters for region, group, state and provider
  that hold across pages; counts on the states for the whole filter, not
  the page. Choosing a page's channels offers **Choose all N
  matching**, and the sticky bar's Hide and Show act on all of them. The
  rows stay ticked and live: unticking one leaves it out ("1,280 chosen,
  everything matching but 2"). While another filter's or page's channels
  come (or a name is still being typed), the last page stays at half
  opacity, `aria-busy`, and the count line is the spinner and
  "Updating…"; its rows, choosing the page and the sticky bar's actions
  wait for the answer. Another filter starts on page 1.
  Merge takes 2 to 10 and says why when more are chosen.
- **Groups at 2,048**: the groups by region, each region with **Show
  all** and **Hide all** and its counts; a group row has **Start here**
  (up to 8: where a profile with no pins starts, as the guide's quick
  pills) and the Shown switch. Groups from other providers keep the plain
  list under them.
- **Channels in Jellyfin apps**, on Providers: every shown channel (the
  default), or only each profile's Favorites and pinned groups;
  above 1,000 shown channels a hint suggests the second.

### Settings → Connections → Mail server

EM1 (`#settings/connections/smtp`, mock menu → Mail server).
A confirmed administrator opens **Set up email**. Pair encryption with
its port, then show the sender and group the sign-in fields together.
**Test and save** keeps the form intact on failure (`?mail=test`).
On success show the host, port, encryption and sender with **Test
connection**, **Replace** and **Disconnect**. Replacement (`/smtp/edit`)
keeps the old connection until the new one works. Disconnect asks first.
While the server can't be reached or refuses Bosh, its section in Connections
shows **Not working** and the reason (`?mail=down`), as TMDB's does.
After the first save, focus moves to **Test connection**.
**Set by the server's environment** (`?mail=environment`): the same facts
over a `muted` line with a lock ("Set by the BOSH_SMTP_… variables in the
server's environment."), as [Reverse proxies](#reverse-proxies) has.
**Test connection** stays. Replace and Disconnect go, and `/smtp/edit`
shows this page.
**TMDB's key** set there (the mock's TMDB key select) keeps its pill, its
last four characters and any `problem` notice. The same line, naming
BOSH_TMDB_API_KEY, takes the place of the field, Save, the link to get a
key and Remove your key….
See the [shared mail server](specs/integrations.md#mail-server).

### Settings → Logs

`#settings/logs` (the server's), `#settings/logs/transcoder`,
`#settings/logs/request/<id>`; `logs.js` and `logs.css`, on Settings'
parts. The mock's **Logs** group has the transcoder gone, Scan raised and
a request too old to find; `?logs=` opens each screenshot's scene. It's an
Operate page that's read more than changed: the owner comes after
something went wrong, or because someone asked for help. **It reads like a
terminal**: oldest first, the newest line at the bottom, and the page opens
there, following.

- **The head**: "Logs" at `heading` size, its line, and **Log more
  detail…** at the right.
- **Which log**: the section links Server and Transcoder, as Libraries'
  tabs. A transcoder the server can't reach adds "Not connected" in
  `caution` to its tab, and its page opens on a `trouble` notice ("The
  transcoder isn't connected, since 10:12 AM. Bosh is starting it
  again. Below is what it wrote before it stopped." with Go to Playback);
  the lines before are still there, and the bar says "Waiting for the
  transcoder" instead of following.
- **Where it scrolls**: on desktop and TV the lines are their own
  scrolling area under the filters and the bar, filling the window's
  height down to its foot, so the filters never leave the screen; day
  headings stick to its top. On phones the page scrolls, and the filters
  stick under the toolbar as one line saying what's chosen ("Everything ·
  All areas · Last hour"), which opens the four fields in place, with the
  bar under it.
- **Filters**, in one row (two on a TV; two columns on phones, behind their summary): **Level** (Everything
  written, Info and up, Warnings and errors, Errors), **Area** (the log's
  own: the server's Requests, Sign-in, Scan, Metadata, Playback, Live TV,
  Background work, Backups, Connections, Database, Settings (who changed
  what, from where); the transcoder's
  Streams, Probing, Previews, Hardware, FFmpeg), **Time** (Last 15
  minutes, Last hour, the default, Today, Last 24 hours, Last 7 days,
  Between… which adds From and To) and **Find** (words in a line; a
  request id pasted in opens that request). Level only hides: what's
  shown is what was written, so raising an area shows its extra lines
  without touching the filter.
- **The bar**, under the filters: "Following new lines" with a beating
  dot (a still one with reduced motion) while the newest line is in view.
  Between two times there's nothing to follow, and the bar counts what's
  in the window. When the level isn't narrowed, the window's errors and
  warnings are counted beside it as two small buttons ("1 error", "4
  warnings", in their colors), each setting Level: the way in for an owner
  who came because something went wrong. **Copy N lines** sits at its
  right (an icon alone on phones).
- **Following**: new lines are added at the bottom and keep it pinned
  there. Scrolling up stops following without moving anything: the bar
  says "Reading earlier lines" (its dot still and `muted`; both states are
  read out politely), and **Jump to newest** rises in a strip under the
  lines (`primary`, a pill with a shadow), counting what came since
  ("Jump to newest · 12 new lines"). The strip takes its height from the
  area, so the pill never covers a line. Pressing it, or scrolling back to
  the bottom, follows again; there's no Pause. On phones it floats above
  the bottom bar, and the page scrolls lines out from under it.
- **Earlier lines** load when the top is reached ("Loading earlier
  lines…" with a spinner), added above while the reader's place stays
  put. At the start of the window the top says so ("Nothing earlier in
  the last hour. A longer time shows more; the log goes back to November
  17."), or that the log starts there.
- **A line** is one row, oldest first, a day's heading when the window
  spans days: the time (`HH:MM:SS`, tabular), the level, the area, then
  the message in `ink` with its fields after it as `key=value` in the
  mono face, keys `muted`. FFmpeg's own lines (commands, codec messages)
  are in the mono face too. **Color stays in the level column**: Error in
  `danger` with the alert icon and the message at 500, Warning in
  `caution`, both bold; Info `ink-soft`; Debug and Trace `muted`, their
  messages too, so raised detail reads as quieter than the log's own
  lines. No row is tinted, so an hour of errors is a column of red words
  down the left, not a red page. A line that arrives settles in from
  `tint` (none with reduced motion).
- **Opening a line** (it's a button, `aria-expanded`): a `well` panel
  under the message with when it was written to the millisecond, its
  file (`logs/bosh.log` or `logs/transcoder.log`) and its request id,
  with **All this request's lines** and **Copy this line**.
- **A very long line** (an FFmpeg command, a panic's backtrace) shows
  three lines of itself and "Show the whole line" in `accent`; opening
  it shows it whole. Words break anywhere, so nothing scrolls sideways.
- **One request** (`#settings/logs/request/<id>`, titled "One request",
  back to Logs): what it was (its route, in the mono face), then facts:
  the request id, when (first line to last), and how many lines each log
  holds, and its outcome ("Ended in an error" in `danger` when one did). Its lines
  from both logs, merged, **oldest first** as a story, each naming its
  log above its area and its time to the millisecond. An error elsewhere
  that names a request id links here for administrators. A request the
  log no longer holds says so, and how far back the log goes.
- **Nothing matches**: a `sunken` box with a check, saying what was asked
  for ("No errors from Scan in the last hour.") and **Show all N lines**
  when the level hid some, else **Clear the filters**.
- **Log more detail for an hour** (a dialog): the area (or Every area),
  How much (Debug, or Everything, which, once chosen, warns that it can
  write thousands of lines a minute into a 40 MB log), and **Log more
  until 11:14 AM**; its lede only says it goes back after the hour, or at
  a restart.
  While it lasts, a `tint-soft` strip above the filters says "**Scan** is
  writing debug lines until 11:13 AM, then goes back to info." with
  **Another hour** and **Back to info now**. It goes back on its own after
  the hour, or at a restart.
- **Copying for a support request**: no file saved (the client has no
  buttons that save files to the device); **Copy N lines** copies what's shown as text, oldest
  first as it reads, with
  titles, paths and names swapped for placeholders (`title-17`), as a
  support bundle has them, and says so in place of the button, so the
  page doesn't move. **Copy this line** copies the same way. Copy isn't offered on a TV.
- **Phones**: a line puts its time, level and area on one row and the
  message under them; the Transcoder tab's "Not connected" shrinks to its
  `caution` dot (still read out).
- **TV**: the filters in two rows, Level, Area and Time then Find across
  the page, as the larger text needs; no lede, so the lines get the
  height; wider columns. Focus starts on Logs' link in
  the list, as on every other settings page, with the newest line in view
  and followed. The remote moves through
  lines with Up and Down, one at a time, the area scrolling with focus;
  any move up through the lines stops following, as scrolling does.
  **Jump to newest** is reached with Right from any line (a line has
  nothing else to its right); Enter on it goes to the newest line, with
  focus there, and follows again. Enter on a line opens it; Up from the
  first line loaded reaches the bar, then the filters.

### Places for addresses

Where an address is, said beside it wherever Bosh shows one: Account →
Sessions, Quick Connect, Apps and devices, a user's **Signed in on** in
Settings → Users, Activity's session card and Sending now, and an opened
log line. `places.js` and `places.css`; the mock's **Places for
addresses** group picks the list's state, and `?places=` opens each
(`off`, `downloading`, `on`, `failed`, `stale`, `filenew`, `file`,
`filebad`).

- **How it reads**: the place first, then `·` and the address in mono,
  which never goes: "Portugal · 203.0.113.42". The dot and the address
  wrap together.
  - **Home network** for the server's own network, in every list and
    detail line (Quick Connect, Sending now and Apps too); **Home** on a
    pill, as Activity's session card's.
  - **Private network** for a private address that isn't the home's, a
    VPN or another subnet; **Tailscale** in Tailscale's range.
  - **A country**, by its name in the person's language (the browser's
    region names), with no flag: a flag is a picture of a country, not its
    name, and Windows shows two letters in its place.
  - **Away from home** when there's no list, or the list doesn't have the
    address. The two read the same: the person can't act on the
    difference, and Settings says which.
- **The credit**: DB-IP's license asks for a link on each page that shows
  its places, so a quiet `text-xs` `muted` line closes the list or
  section: "Places: IP Geolocation by DB-IP", the link underlined, in the
  words of whoever made the list (the answer says). Only when a country is
  shown; a home or private address needs none.
- **Activity**: the session card's pill says the country in place of
  "Away"; the details' Network row adds it before the address
  ("Away from home, through Tailscale Funnel, United Kingdom ·
  81.2.69.142").
- **Logs**: an opened line with an address field adds **Place** to its
  facts. The line itself stays as written.

**Settings → Network** (`#settings/network`) holds the switch, under
Casting, as a section headed **Places for addresses** with its state as a
pill: none while off, Downloading (a spinner), Working (`ok`), Out of date
(`caution-soft`), Not downloaded or Can't read the file (`bad`). Its line
says what it does and that no address leaves the server.

- **Off**, the default: **Show places**, with a hint saying what turning
  it on fetches (DB-IP's free country list from db-ip.com, about 8 MB, and
  a new one each month), and **Use a file on this server instead**
  (quiet), which turns it on with an empty file field, no pill and no
  error until a path is tried, and fetches nothing.
- **On**: a segmented choice, **The list**: DB-IP's, updated monthly, or
  A file on this server. Under it, by state:
  - **Downloading**: "Downloading December's list from db-ip.com…", the
    megabytes so far, a scan bar, and that addresses show without a place
    until it's in.
  - **Working**: facts (List, Updated, Next) and the credit, with the
    license named.
  - **Couldn't download**, with no list yet: a problem notice, the reason,
    when Bosh tries again, and **Try now**.
  - **Out of date**: more than two months since the list it has, as the
    updates failed. A trouble notice ("Couldn't update since Oct 1"), that
    places still come from September's list, and **Try now**; the facts
    stay.
  - **A file**: its path in mono, with "Bosh reads it again when it
    changes, and downloads nothing.", **Use this file**, then facts from the
    file's own heading (whose list, which month, when read). A file Bosh
    can't read is an error on the field naming what it reads: `.mmdb`
    files like DB-IP's or MaxMind's GeoLite2 Country.
  - **Set in the config file** (`places_file`, built in G1, not drawn):
    the switch on and disabled, no choice of list, the path read-only in
    a `well` field with no border, its hint naming `places_file`, and no
    **Use this file**. The facts and credit as for a file.
- In the web client the section follows Casting's devices and AirPlay
  pairings, the network's other sections, all under the address's
  summary and [Reverse proxies](#reverse-proxies), which lead the page.
- Turning it off deletes the downloaded list, and places go at once.
- Phones: one column; the choice keeps its two segments.

### Reverse proxies

The proxies in front of Bosh (Caddy, nginx, cloudflared, a NAS's own
reverse proxy) whose forwarded headers it believes
([remote.md](specs/remote.md#named-proxies), `trusted_proxies` in
[ops.md](specs/ops.md#configuration)). Most owners come here once, after
putting a proxy in front of Bosh and seeing everyone as one address.
`proxies.js` and `proxies.css`; the mock's **Reverse proxies** group picks
the scene, and `?proxies=` opens each (`empty`, `list`, `adding`, `bad`,
`catchall`, `wide`, `home`, `public`, `internet`, `suggest`, `docker`,
`file`, `filesuggest`, `env`, `flag`, `admin`, `silent`).

**Settings → Network** opens with it, after the address's summary
([Bosh's address](#boshs-address)), as a section headed **Reverse
proxies**: it decides every address the page's other sections, and the
rest of Bosh, see. Its line says what it does: "Bosh sees each person's
own address through the proxies listed here, and through no others."

- **The list**: one row per address or network, as a ruled list (the
  facts' rules, 44rem at most). The address in mono, then a `text-sm`
  `muted` line: what it is in [Places](#places-for-addresses)' words,
  with **This computer** for a loopback address and the count for a
  network ("Private network, 65,536 addresses"; an IPv6 one by its
  size, "Private network, a /48"), and its last request
  ("Last request just now", "No requests through it yet"). A quiet
  **Remove** ends the row (named "Remove 127.0.0.1" for screen readers).
  Empty: "None. Each request's address is the one it arrives from.", in
  `text-sm` `muted`.
- **You reach Bosh from …**: under the list, the server's view of this
  browser's own request, "You reach Bosh from 192.168.1.20 (home
  network), through 127.0.0.1 (this computer)." It's the check that the
  list works, and shows the proxy's address to someone who doesn't know
  it.
- **Adding**: a field under the list, **Add an address or network**,
  with **Add** beside it; its hint says what goes in ("The proxy's
  address as Bosh sees it, or a network holding proxies alone, like a
  Docker network's 172.18.0.0/16. Separate several with commas.").
  It saves on its own ([Saving on its own](#saving-on-its-own)): the row
  appears, **Saved** shows by the heading, and the live region says
  "Trusted 192.168.1.2. Requests through it now show each person's own
  address." Confirming for administration applies as to any change
  ([Confirming before what can't be undone](#confirming-before-what-cant-be-undone)).
- **Refused**, as a field error that keeps what was typed and gives the
  reason in the owner's terms:
  - not an address: "That isn't an address or a network. Try one like
    192.168.1.2 or 172.18.0.0/16.";
  - a catch-all (`0.0.0.0/0`, `::/0`): "Bosh can't trust every address:
    anyone could then say who they are. Add the proxy's own address.";
  - a public network wider than /12 (IPv4) or /28 (IPv6), the widest
    being Cloudflare's own: "198.0.0.0/8 covers about 17 million
    addresses on the internet, too many to all be your proxies.";
  - the whole home network, or a network holding it: "everyone at home
    would count as a proxy and seem to be away.";
  - one already listed, however it's written (`127.0.0.1/32` is
    `127.0.0.1`), or typed twice. With several typed, the first refused
    one is named and nothing is added.
  - A network counts as private only when all of it lies in one private
    block: `10.0.0.0/1` is mostly the internet, and is refused as such.
- **An address on the internet** asks again, in a small dialog (not
  `danger`, Cancel focused): "Trust 203.0.113.80, an address on the
  internet?", that proxies are almost always on this computer or the home
  network, that one that isn't yours could pass anyone off as someone at
  home, and to trust it only for a proxy you run there. The button names
  it (**Trust 203.0.113.80**; "Trust 15 networks" for a pasted list).
  Once trusted, its row keeps the warning in `caution`, with an alert
  icon: "On the internet, confirmed by Simon on Dec 9".
- **Removing** a row that has seen no request is immediate. One that has
  asks first ("Stop trusting 127.0.0.1?", that everyone who reaches Bosh
  through it then seems to be at that address). When everyone through it
  would then count as home ([remote.md](specs/remote.md#named-proxies) says
  when), a second sentence says so (`silent`): "It doesn't say where people
  are, so everyone through it then counts as home, even when they're away."
- **The suggestion**: when forwarded requests arrive from a nearby
  address not on the list (the server has noticed one in the last day),
  a notice on `tint-soft` with the proxy icon follows the
  list: **"Requests from 127.0.0.1 (this computer) look like they come
  through a proxy."** What trusting it means follows, in the check's words
  ([the notice](#checking-through-a-proxy-bosh-doesnt-trust)): "Trust it
  only if you run a proxy there.", what Bosh then believes, and "Not sure,
  or Bosh runs in Docker?" with the guide's link; for one on the internet
  (a phone's check came through it), "Trust it only if it's a proxy you run,
  or a service you've put in front of Bosh." Then one button, **Trust
  127.0.0.1**. The
  owner's [Needs attention section](#needs-attention) lists it too
  ("Requests come through a proxy Bosh doesn't trust", "From 127.0.0.1,
  so everyone through it counts as away"), linking here. Until it's
  trusted, its clients count as away (decided 2026-12-20, N3), and the
  line about this browser says so when it's one of them: "You reach Bosh
  through 127.0.0.1 (this computer), a proxy Bosh doesn't trust, so you
  count as away." Bosh's address's checks offer the same trust
  ([Bosh's address](#boshs-address)).
- **Docker's gateway** (`docker`): when Bosh runs in a container and the
  address is its own default gateway, or Docker Desktop's or Podman's,
  other connections can arrive from it too, so one press doesn't trust it.
  There's no button: the words end at the guide's link. The field still
  takes it.
- **Set by the server's configuration** (`bosh.toml`,
  `BOSH_TRUSTED_PROXIES` or `--trusted-proxies`): the rows without
  Remove, no field, and a `muted` line with a lock naming where it's set
  ("Set in bosh.toml, as trusted_proxies.", "Set by
  BOSH_TRUSTED_PROXIES in the server's environment.", "Set by
  --trusted-proxies where Bosh is started."). The suggestion stays, and
  says where to add it ("To trust it, add it to trusted_proxies in
  bosh.toml. Then restart Bosh."); so does the item under Needs attention.
- **Another administrator** sees the list read-only, with "Only Simon,
  the owner, changes these." in the lock's place, and the suggestion
  without its button ("Simon, the owner, can trust it here."). The
  item under Needs attention is the owner's alone.
- **Logs**: each change is a line in the **Settings** area, "Trusted
  proxies changed", with the account, the address it came from, what was
  added or removed, and the list after.
- Phones: the address over its line, Remove beside both; the field and
  Add share a row. TV: as desktop, larger.

### Bosh's address

The one HTTPS address the household uses at home and away
([remote.md](specs/remote.md#one-address)): the installed app, downloads,
passkeys and notifications each belong to one address, so a home address
beside an away one would split them. **Settings → Network → Address**
(`#settings/network/address`) sets it and checks it, from away and from
home. Designed in SEC5. `address.js` and `address.css`, with
`away-check.html` for the phone's page; the mock's **Bosh's address
(SEC5)** group picks the scene, and `?address=` opens each (`home`,
`choose-proxy`, `choose-tailscale`, `saved`, `pass`, `away-waiting`,
`away-running`, `away-noshow`, `away-dns`, `away-elsewhere`,
`away-unreach`, `away-cert`, `away-other`, `away-slow`, `away-home`,
`away-wifi`, `home-running`, `home-long`, `home-proxy`, `home-silent`, `home-unreach`,
`home-away`, `funnel-long`, `lan`, `lan-proxy`, `admin`, `environment`,
`environment-proxy`; and for [a proxy Bosh doesn't trust](#checking-through-a-proxy-bosh-doesnt-trust),
`away-proxy-first`, `away-proxy-other`, `away-proxy`, `away-proxy-trusted`,
`away-proxy-another`, `away-proxy-internet`, `away-proxy-docker`,
`away-proxy-admin`, `away-proxy-file`; `away-proxy-silent` for
[a trusted proxy that doesn't say where the phone is](#a-trusted-proxy-that-doesnt-say-where-the-phone-is)).

**On this network**: the server's own address at home
(`http://192.168.1.10:2674`) keeps working beside Bosh's address, for a TV
or an app at home, and Bosh encourages Bosh's address without hiding or
hindering it (the owner's call, 2026-12-20). Wherever addresses are shown
or handed out, both go together, ranked: Bosh's address first and larger,
then a row with "On this network" (`text-sm`, `ink-soft`), the address in
mono a size down, and its purpose under it in `muted` ("For a TV or app
at home"), with a quiet **Copy**. Never "primary", "secondary" or "main".
Before Bosh's address is set, the row alone. Copying the local address,
as an administrator, says under the rows "Copied the address on this
network. Downloads and passkeys need Bosh's address." (without the second
sentence before it's set, or for others; "Copied Bosh's address." for
the other). The handouts: an invitation's page (its link
at Bosh's address in the field, the local one beneath, "Works only on
your home network"), and Quick Connect's page, which ends with **Adding
Bosh to an app**, "In the app, add a server at" and both rows, Bosh's
address with a secondary Copy. At the local address, what needs Bosh's
address says so where it's asked for, and nowhere else: the Download
menu and Downloads page ([Downloads](#downloads)), passkeys in Account →
Sign-in and on the sign-in page. No banner, no redirect.

**Network's page** leads with a section headed **Address**: one bordered
row with the globe, linking to the page, and a secondary **Copy** beside
it; under it, the On this network row. "Only at home" over "Set up Bosh's
address to watch away from home too" (no Copy), or bosh.example.com in
mono over "At home and away, through a reverse proxy" ("At home only"
for HTTPS at home only). A pill: none at home only, **Checked** (`ok`)
when both checks passed, **Not checked**, or **A check failed** (`bad`),
the row adding "see what failed".

**The page** has no lede. Its back link is **Network**, its guide the
website's away-from-home guide. Three sections:

- **The address**, whose heading is the address itself, the page's one
  large line (`subheading` size, sans, no section title above it):
  - **Home only** (the default): "Only at home", the On this network row,
    and one line on what Bosh's address gives, the one place it's said:
    "Once Bosh has its own address, people can install it as an app,
    keep downloads, and use passkeys and notifications, at home as well
    as away." Then **How it's reached**, one bordered choice per way,
    each its name over a `muted` line, the chosen one on `tint-soft`:
    Home only, HTTPS at home only, Tailscale, Tailscale Funnel, A reverse
    proxy with a domain. The away relay isn't offered until it's built.
  - **Choosing a way** opens under the choices: its guide, as a small
    secondary button with the external icon ("Set up a reverse proxy
    with a domain", the website's guide), then **Bosh's address**, a
    field with `https://` fixed before it in a well, the name in mono.
    Tailscale's name is filled in when Bosh sees it ("Bosh found this
    name from Tailscale on this computer."). **Use this address** and
    Cancel.
  - **Saving** a way on the internet (Funnel, a reverse proxy) asks
    first, not `danger`: "Put Bosh's sign-in on the internet at
    bosh.example.com?", that anyone who finds it can try a password
    (Bosh slows guessing and says so), that Jellyfin apps can sign in
    from anywhere by the same rules, and that everyone at home uses it
    too once it's checked; **Use bosh.example.com**. Then the firm offer
    of two-step sign-in ([Signing in safely](#signing-in-safely)).
    Tailscale saves at once, unless it narrows Funnel (below).
  - **Set**: "Use **bosh.example.com** at home and away", the name in
    mono and `primary-strong`; a fact, Reached through ("A reverse proxy
    with a domain"); **Copy the address** (to the clipboard) and
    a quiet **Change how it's reached…**, which opens the choices and the
    field in place; then, past a rule, the On this network row. Nothing
    lists what the local address lacks. Choosing Home only from there asks first, filled danger:
    "Stop watching away from home?", the address stopping for everyone,
    at home too, and what was made at it staying behind. Saving another
    name asks the same way ("Move Bosh from bosh.example.com to
    media.example.org?", each device installing, downloading and signing
    up again), then the internet question if the old way wasn't on it.
    Keeping the name but reaching fewer people asks too ("Stop watching
    away from home?" for HTTPS at home only, "Only devices with
    Tailscale?" from Funnel to Tailscale). Saving the same name the same
    way just closes the choices; the checks stand. A name that isn't one
    ("Type a name, like bosh.example.com, with a port only if it needs
    one. An IP address has no certificate.") is a field error.
  - **HTTPS at home only**: "Use bosh.example.com at home"; only the check
    from home is shown, and no internet question or firm offer.
  - **Another administrator**: the address and Copy, without Change, and
    a `muted` line with a lock, "Only Simon, the owner, changes this."
    (at home only: the line in place of the choices). The checks are
    theirs to run.
  - **Set by the server's environment**: the same for the owner, the line
    saying "Set by BOSH_ADDRESS and BOSH_ADDRESS_WAY in the server's
    environment.", as [Reverse proxies](#reverse-proxies) has.
- **Check from away** and **Check from home**, each a section with its pill:
  Checking (spinner), **Passed** (`ok`), **Slow** or **Check from a
  phone** (`late`), **Failed** (`bad`). A report is a list of steps, each
  a round mark (a check on `tint-soft`, a cross on `danger-soft`, an
  alert on `caution-soft`, a spinner, or a dot for not yet, each named
  for screen readers) and a title over a `text-sm` `muted` line. A
  passed check is one line ("Reached directly in 84 ms, with a valid
  certificate, at 41 Mbps.", "Devices at home reach Bosh directly.")
  with **What was checked** to open its steps; a failed one shows them.
  A failure is followed by **What to do**, a `sunken` panel listing the
  fixes for the way in use. Then when it was checked, a `muted` line
  ("Last checked today at 9:14 AM, from a phone on mobile data."), and
  **Check again**: primary after a failure, secondary after a pass.
- **Address health**, above the checks: one line saying what the server's
  own DNS lookup last found and when, in the danger color when it failed,
  and in the caution color when the name leads somewhere else, which is as it
  should be behind a proxy service.
  Not there for Tailscale, whose names the server doesn't look up.
- **The check from away**:
  - **Not checked**: "Not checked yet." and **Check from a phone**
    (primary).
  - **The code**: a QR code (on white, 176 px; 200 px on phones; 280 px
    on a TV, to scan from the sofa) beside "Scan this with a phone on
    mobile data, with Wi-Fi off." ("…with Tailscale on" for a Tailscale
    address), the check page's address and a short code to type there
    instead, and "Waiting for the phone… The code works for 10 minutes."
    with a spinner. On a phone, **Open the check on this phone** ("Turn
    Wi-Fi off first."). Cancel puts back the last result, which shows
    above as "Last passed today at 9:14 AM." while the new one runs.
  - **Running**: the steps fill in as the phone reports: Reached from a
    phone on mobile data (direct, in 84 ms), The certificate is valid
    (for the name, until when), It's this server (the signature), the
    speed ("Downloading 10 MB… 6.2 MB so far", then "41 Mbps", "Enough
    for 4K from away"), Outside counts as away (Jellyfin apps' sign-in
    screen lists no one).
  - **No phone after two minutes**: Bosh can't hear why, so it asks,
    "No phone has reached Bosh yet. What did the phone show?", with four
    small buttons: It couldn't open the page, It couldn't find the name,
    It warned about the certificate, Something else opened. Each gives
    that failure.
  - **Failures**, each with its fixes: the name isn't found (Bosh looks
    it up too: add an A record pointing to the home's address, with
    dynamic DNS; for Funnel, turn it on); the name leads elsewhere (a
    caution before any phone, as a service in front of Bosh may stand
    elsewhere); nothing answered (forward TCP 443 to the proxy's
    computer; a provider that shares one address among homes; for
    Tailscale, that it's connected); the certificate (the proxy gets one
    once 80 or 443 reach it; for Tailscale, HTTPS certificates in its
    console); another server answered (an old address, or the port
    forwarded to another computer); taken for a device at home (Docker
    Desktop's address; the proxy on Bosh's network, trusted).
  - **Slow**, a caution: "3.1 Mbps", "Enough for 480p from away, not
    1080p", and that Bosh converts to fit; lowering guests' quality in
    Users, or Funnel's own limit.
  - **The phone was at home**: a caution notice, to turn Wi-Fi off and
    scan again, with **Show the code again**.
  - **Through a proxy Bosh doesn't trust**: a caution, not a failure
    ([below](#checking-through-a-proxy-bosh-doesnt-trust)).
  - **Through a trusted proxy that doesn't say where the phone is**: a
    caution too ([below](#a-trusted-proxy-that-doesnt-say-where-the-phone-is)).
- **The check from home** runs from this browser: **Check from this
  browser**.
  - **Passed**: this browser reached Bosh directly (from 192.168.1.20,
    through Caddy on this computer, the name the proxy has in Reverse
    proxies), and devices at home this week all
    came directly.
  - **The long way**: "This browser came the long way", from the home's
    own address, "out to the internet and back", and the devices that
    did too this week by name. **What to do, either of**: point the name
    at the server in the home's DNS (the router's, or their own), with a
    link to how; or turn on the router's NAT loopback. With Funnel, the device
    that doesn't run Tailscale is named, and the fixes are Tailscale on
    it, or the address on this network for a TV that can't run it. On Tailscale's
    ways a direct connection on the home network passes. When Bosh can't
    confirm one, the pill says **Over Tailscale** (`late`) and the browser
    counts as away.
  - **Through a proxy Bosh doesn't trust**: that browser's request came
    through 127.0.0.1, and the notice below,
    "Is 127.0.0.1 your proxy?", that until it's trusted everyone through
    it counts as away and shares one address, and **Trust 127.0.0.1**,
    which checks again. When the list is set outside Settings, it says
    where to add it in the button's place, as Reverse proxies does. Both
    checks use the same notice, and ask once
    ([below](#checking-through-a-proxy-bosh-doesnt-trust)).
  - **The name doesn't work at home**: this browser couldn't open it, and
    the long way's fixes.
  - **This browser is away**: where it is ("in Portugal (81.2.69.142)"),
    to run it from home, and the button disabled.
- **The phone's page** (`away-check.html`, `?scene=running|pass|slow|
  home|wifi|proxy|proxy-silent|other|code|unknown|expired`): no sign-in and no app shell, the logo
  over a heading that names the address ("Checking bosh.example.com from
  away", "bosh.example.com works from away"), the same steps, and a
  result panel (`tint-soft`, `caution-soft` or `danger-soft`), then
  "Sent to Bosh. You can close this page." Another server's page says
  "This isn't your Bosh" and to answer Something else opened on the
  other screen. Typing the code: one field in mono, uppercase, and
  **Check**; a code the server doesn't know says it was mistyped or
  another server answered. A code used or past its 10 minutes says to
  show a new one.
- **"Watch away from home too?"** at the moments remote.md lists, to the
  owner alone, while nothing plays away (Home only, or HTTPS at home
  only): a small dialog with the globe chip, one sentence
  for the moment (the first invitation to someone who doesn't live here,
  the first Jellyfin app by Quick Connect, the first sign-in from a phone
  at home), **Not now** and **Set up an address**, which opens the page.
- Phones: one column; the code over its words; the steps' lines wrap
  under their titles. TV: as desktop, larger, the code bigger.

#### Checking through a proxy Bosh doesn't trust

Designed in SEC5d. Through such a proxy a phone at home looks
the same as one away, so the check from away can't pass
([remote.md](specs/remote.md#from-away)). Nothing is broken, so it's a
caution: the pill says **Not checked** (`late`), and Network's summary
does too. Each state is one step with a caution mark, the notice below,
a `muted` line and a secondary button:

- **Before any phone** (`away-proxy-first`), in place of "Not checked
  yet.": "Requests come through a proxy Bosh doesn't trust", "From
  127.0.0.1 (this computer)". **Check from a phone** stays, under "If it
  isn't your proxy, you can still check from a phone.": Bosh only knows
  that something sent the headers, and the phone's own request settles it.
  A phone that comes another way passes as usual (`away-proxy-other`).
- **Once a phone came through it** (`away-proxy`), in place of the code:
  "The phone came through a proxy Bosh doesn't trust", "Through 127.0.0.1
  (this computer)", then "A phone tried today at 9:14 AM." and **Check
  again**. The code isn't used up. After a day it goes back to "Not
  checked yet.", or to before any phone.
- After a failure, that failure and its fixes show alone.

**The notice** is Reverse proxies' suggestion, asked by the check:

- **"Is 127.0.0.1 your proxy?"** Until it's trusted, every phone that
  comes through it seems to be away, even one at home. "Trust it only if
  you run a proxy there. Bosh believes whatever a trusted proxy says about
  where people are, so the wrong one could pass a stranger off as someone
  at home." "Not sure, or Bosh runs in Docker? Leave it until you've read
  how to tell if it's yours.", linking to the guide's Trust the proxy,
  which has what to check for Docker's gateway. Then **Trust 127.0.0.1**,
  never primary.
- **On the internet** (`away-proxy-internet`), known only once a phone
  came through it. It may be a service someone uses but doesn't run, so
  there it says "Trust it only if it's a proxy you run, or a service
  you've put in front of Bosh.", then what Bosh believes as above. It
  leaves out "Not sure, or Bosh runs in Docker?". In the button's place,
  "To trust it, add it in Reverse proxies. A service in front of Bosh has
  many addresses, so add them all." [Reverse proxies](#reverse-proxies)
  asks again there.
- **Docker's gateway** (`away-proxy-docker`), when Bosh runs in a container
  and the address is its own default gateway, or Docker Desktop's: other
  connections can arrive from it too, so there's no button. "To trust it, add it in Reverse
  proxies." follows the guide's link.
- **Several proxies** (`away-proxy-another`): one at a time. The one the
  phone came through comes before this browser's own, and that before the
  one noticed lately.
- **The list set outside Settings** (`away-proxy-file`,
  `environment-proxy`): in the button's place, "To trust it, add it to
  trusted_proxies in bosh.toml. Then restart Bosh.", whichever
  administrator is asking.
- **Another administrator** (`away-proxy-admin`) isn't asked whose it is:
  "Only Simon, the owner, can trust 127.0.0.1." and what goes wrong until
  then.

**After trusting it** (`away-proxy-trusted`), the code shows at once, with
"Trusted 127.0.0.1" and a check beside the pill, and focus on the
section's heading. Before any phone it's a new code. After a phone, it's
the same code with its 10 minutes started again, under "Turn Wi-Fi off on
the phone and press Check again there, or scan this."; if that code has
run out, it's a new one, as before any phone. Trusted anywhere
else, the state goes back to "Not checked yet.". Cancel does too.

**The check from home** says "Check from away, above, says what to do." in
its notice's place while both ask about the same proxy (`home-proxy`), so
the page asks once. Trusting it there runs a failed check from home again
too. Alone (`lan-proxy`), the check from home keeps the notice, with its
own reason: everyone who comes through it counts as away, and shares one
address for sign-in limits. Where trusting it shows this browser is away,
neither runs it: the part says so instead.

**The phone's page** (`?scene=proxy`): "Bosh can't tell where this phone
is", "It came through a proxy Bosh doesn't trust, so it looks the same at
home as away.", "Go back to Settings, which says what to do. Then turn
Wi-Fi off and check again here.", and **Check again** (primary, the page
keeps the check's id). It never gives the proxy's address, since nobody
has signed in.

**Taken for a device at home** stays a failure of its own (`away-home`):
there no proxy said anything, and Bosh saw an address of the home's own.
Its fixes have no **Trust** button.

#### A trusted proxy that doesn't say where the phone is

Designed in SEC5d. The proxy is on the list but sends no
address for the phone, so again Bosh can't tell a phone at home from one
away ([remote.md](specs/remote.md#through-a-trusted-proxy-that-sends-no-address)).
In Settings (`away-proxy-silent`) it's a caution of the same form: the
pill **Not checked**, one step with a caution mark, "Your proxy didn't say
where the phone is", "Through 127.0.0.1 (this computer)", then "Set it to
send the phone's address in `X-Forwarded-For`, then check again." (the
header in mono), whether it sends none or one with no address in it, "A phone tried today at 9:14
AM." and **Check again** (secondary). There's no trust notice, since it's
trusted already. The code isn't used up. It's the same for every
administrator, and wherever the list is set. It ends as
[remote.md](specs/remote.md#through-a-trusted-proxy-that-sends-no-address)
says.

**The check from home** (`home-silent`) says the same about this browser:
"Your proxy didn't say where this browser is", "Set it to send this
browser's address in `X-Forwarded-For`, then check again.", with the same
pill and secondary button, never "This browser is away from home".

The phone's page (`?scene=proxy-silent`) is the one above without its
sentence about a proxy Bosh doesn't trust.

## Patterns

### Empty, loading, error and offline

- **Empty**: a drawn icon in a `tint-soft` chip, a `heading` saying what's
  missing, one line on how it fills, and the action for those who can take
  it (`?state=empty#home`). Someone who can't is told who can. Where the
  empty state is the whole page (a search with no matches), its heading
  is the page's `h1` and it's said once: no count above it.
- **Loading**: skeletons in the shape of what's coming (shelves, the grid, a
  work's page), and posters' dominant colors; no spinners for pages
  (`?state=loading#home`). Shelf skeletons reserve the same space for
  titles and facts as the cards. Home matches the compact or full
  carousel and the shape of the first row in the mockup. While the row shape is unknown, show only a heading placeholder.
- **Filling**: real content arriving into the final layout, never a
  separate progress page (`?state=filling#home`).
- **Errors**: the server's message, never a code, with Try again where it
  can help; for the player, a card over the picture
  (`index.html#play/film-1538251548/resume/state-not-playable`).
- **Offline**: the bar retries while Bosh checks the connection
  (`?state=offline#home`). After a second failed check, about ten seconds
  after the first, the app switches to
  [Downloads alone](#downloads), just as when it opens offline.
- **Out of date**: when asking again for what's shown fails while the
  server is in reach, what's on screen stays, under a `trouble` notice
  ("This page couldn't be brought up to date.", the server's message,
  Retry). Out of reach is the bar's to say.
- **A rule stops it**: when something can't happen because of a setting
  (the server converts no video, a profile's limits), the message says
  why in plain words, offers what still works (another copy, Play on…,
  which opens the work's Play ▾),
  and says who can change the rule by name ("Simon, who runs this
  server, can turn video conversion on"). An administrator gets the
  setting itself as a link instead (`#play/…/state-not-playable`,
  `state-not-playable-profile`). Codec names (HEVC, Dolby Vision) are for
  administrators, in brackets; a watcher reads "this browser can't play
  its video".

### Confirming before what can't be undone

On a page, undoable changes save on their own; a dialog waits for its
Save ([Saving in a dialog](#saving-in-a-dialog)). Anything that can't be undone (the
files are gone, removing a library) asks first in a dialog naming the
consequence, with the action named for what it does. Where files are
involved, it says first that nothing on disk is touched ("Forget the 212
unreachable files in Movies?", Forget 212 files): Bosh only reads. The
action that opens it is **Forget files…** wherever files are forgotten. Opening Settings asks
nothing: when the server refuses a change because administration hasn't
been confirmed in the last 4 hours, Bosh asks for the password (and the
code, with two-step), a passkey or a single sign-on sign-in, then sends the
change again (`index.html#settings`). Changes refused together share one
prompt; a PIN never confirms.

### Settings → Backups → Where

The folder backups go to: a field with **Save**, how large each backup is,
and **Use the data folder again** when it's another.

**Set by the server's environment** (the mock's Backups group): the folder
in mono under its label, over the `muted` line with a lock ("Set by
BOSH_BACKUP_DIR in the server's environment."), as [Reverse
proxies](#reverse-proxies) has, with no field or button. A `problem`
notice leads while Bosh can't use the folder ("Bosh can't back up to this
folder."), with the reason a failed backup gives.

### Restoring

Restoring replaces everything since the backup, so it asks harder than
other confirmations, without asking anyone to type a name:

- **The dialog** (`#settings/backups`, Restore…) first checks the backup,
  then gives its facts (made, opens on this version, keys in it), the
  passphrase field, and a `danger-soft` block: "Everything since November
  24 at 3:00 AM is replaced", what that covers, how many are watching now,
  and, last, that Bosh backs up the server as it is first. The action
  says what it does: **Replace everything with November 24's backup**. A
  wrong passphrase is a field error with **Restore without the keys
  instead…**, which says what's lost without them.
- **While it restores**, the whole window is one screen (`.restore-screen`)
  with its steps (checking, unlocking the keys, putting it in place,
  backing up the server as it is now, starting the restored server),
  following the stages the server reaches: ticks for each done, a spinner
  for the current one, announced politely. Settings opened meanwhile, or
  reloaded, follows a restore already under way on the same screen, and
  says so if it stopped part-way. Then the sign-in page says the server
  was restored and everyone signs in again (`signin.html#signin/restored`).
- **On a new server's first start** (`signin.html#restore`): "Restore it
  from a backup" sits under the setup code. The setup code first, then the
  file, the same facts and passphrase, and the same steps
  (`#restore/check`, `#restore/going`). A backup copied into place by hand
  starts the server asking for the setup code and the passphrase, or to
  go on without the keys (`#restore/keys`).

### What a limited profile sees

A profile with limits sees a smaller server, never a fenced one. Home, the
sidebar's libraries, search, collections, playlists and a work's page all
come from the same works, so their counts agree, and the Availability
filter and a library's count match. Nothing says what's left out: an
address the profile can't see, a work's page or its player, answers
"Nothing here", as one that doesn't exist does, with nothing in the
sidebar marked as where you are. A copy it can't reach doesn't exist for it either: Toy Story
5's 4K copy in Movies leaves no trace for Kids, whose only copy is on an
unplugged disk, so for Kids it's unavailable (with no folder path: that's
for administrators), and the notice names who can bring it back ("Simon,
who runs this server"). Only administrators and an account's main profile
see labels, limits and birthdays; a child's profile never does, in an
error or anywhere else. A conversion or streams limit can be named in a
playback error, since it's about the device, not the person; an age limit
or a label never is. Try it with **See it as Kids** in the mock's
"A limited profile" group. A show is smaller the same way: an episode a
label hides is simply not in it, its counts and Next up without it
([A show's seasons and episodes](#a-shows-seasons-and-episodes); "See it
as Robin").

### Later phases on today's pages

Settings shows only what's built. What a later phase adds isn't drawn
there: no notes saying what comes in a later version, no disabled
stand-ins, no phase pills. A whole area or page that isn't built isn't
listed either ([The shell](#the-shell)), and an area's line says what it
does today. Account → Sign-in is the same: it shows the password until
two-step sign-in and passkeys are built ([Signing in
safely](#signing-in-safely) is drawn ahead, for SEC1, SEC2b and SEC7). **More like this in Kids
Movies** (a later phase) will sit under an unavailable work's notice and
on Nothing here, offering works the profile can play from the same
library; it isn't drawn, since those pages face the person watching.

### A one-time code field

For a short code read off another screen (Quick Connect's six digits,
two-step sign-in's codes; the same field suits a pairing code):

- A visible label naming where the code comes from ("Code from the
  app"), and a hint saying where to find it and how long it lasts.
- Mono at 32px, 64px tall, sized to the code (`11ch` for "000 000") and
  not the column, with `tabular-nums` and a little letter spacing; the
  placeholder "000 000" is the code's shape in `muted` at full opacity,
  never the label.
- Formatted as it's typed (digits only, a space after the third),
  accepting the code pasted with spaces or dashes; `inputmode="numeric"`
  and `autocomplete="one-time-code"`. A field that takes a recovery code
  too ("A recovery code works too.") is left as typed, without
  `inputmode`, so the code's letters and dash go in whole; spaces and
  dashes are dropped when it's checked.
- Checked for its length before it's sent ("Type the 6 digits the app
  shows."); the server's answer is drawn on the field.
- Read-only on `well`, and emptied, while a lock holds.

### Approving another device

Quick Connect's shape, for anything that later signs a device in from
here: say what asked as its own
claim ("Says it's on …"), where from (home network or away, and the
address) and when; let the person choose who it signs in as; put a
caution notice with a shield right above the approve button, asking
whether the device is in front of them; name the result in the button
("Approve as Kids"); and offer a quiet way out beside it.

### Saving on its own

On a page (Settings, Account, a profile's limits, Appearance, a box set's
editor, Rows on Home), fields save when they change and say "Saved"
quietly beside themselves (`role="status"`); a wrong value shows its error
and isn't saved; a change that needs a restart says so and offers it
(`index.html#settings/playback`, `#settings/server`). Only pages save on
their own; a dialog never does.

A saved value Bosh can no longer use is a `trouble` notice above its field,
naming it, what Bosh uses instead and the one button that settles it: an
unknown time zone (`?zone=unknown#settings/server`) offers **Use the
server's own**. Focus goes to the field as the notice goes.

A select, or radios, saved as they're chosen stay on and keep focus while
they save: the new choice shows at once, another made meanwhile is saved
after it, and a refusal is said and shows what's saved again. Those that wait
for the server go off without losing focus, as a button does
([focus and keyboard](#focus-and-keyboard)).

### Saving in a dialog

A dialog is somewhere to decide, and people expect to be able to back out
of one, so a dialog that edits (Edit details, Choose artwork, a channel,
a provider, a recording rule) changes nothing until its Save
(`#title/film-1538251548`, More → Edit details):

- **The foot**: Cancel, then the primary button
  ([a dialog's buttons](#a-dialogs-buttons)). It reads **Save**, or names
  what it does where that says more
  ("Use this order", "Save the PIN"). A tall dialog's foot stays in view
  while its body scrolls, as a recording rule's does.
- **Nothing is written before Save.** Typing, choosing a tile, or a
  field's own **Use TMDB's** (Edit details' way back to the value a field
  replaced) only change the form: Use TMDB's fills the field and its line
  reads "TMDB's: “Action, Thriller, Science Fiction”. It goes back on Save.",
  with **Keep mine** to undo it. A rating's line says its country too:
  "From TMDB, for the United States", nothing where it isn't known, and
  the replaced rating's only where it's another. A field changed since the dialog opened
  says nothing extra; its value is the change.
- **Save is disabled until something changes** (`aria-disabled`, still
  focusable, so the foot doesn't shift under a remote's focus), and again
  when every change is put back by hand. Pressing it disabled does
  nothing; the form already shows there's nothing new, so no note says
  why.
- **Errors**: Save checks first, then the server; each error is drawn on
  its field ([Form fields and errors](#form-fields-and-errors)), focus goes
  to the first, and nothing is saved, not even the fields that were
  right. What the server refuses that isn't one field's is a `problem`
  notice above the foot. The dialog stays open with every change kept.
- **While it saves**, Save shows its spinner ("Saving…") and the dialog
  can't be closed; Cancel waits.
- **After Save** the dialog closes, focus goes back to what opened it
  (More), and the page's polite live region says what changed, quietly:
  "Saved: Tenet's title and genres." or "Saved. This poster shows for
  everyone." The page itself shows the change (the new title, the new
  poster), so there is no notice on it.
- **Backing out**: Cancel, Escape, the close button, a TV remote's Back,
  the browser's Back, a click outside and a link in the dialog all close
  it. With nothing changed they close at once. With something changed they
  ask first, in a small dialog over it
  ([Confirming before what can't be undone](#confirming-before-what-cant-be-undone),
  as the editor's "Leave without saving?"): **Discard changes?**, "Your
  changes to Tenet's details aren't saved.", **Keep editing**, which has
  focus, and **Discard changes** in filled danger. Keep editing (and
  Escape or Back on the question) returns to the dialog as it was, focus
  where it was; Discard closes both, writes nothing, and focus goes back
  to what opened the dialog. Closing or reloading the tab asks as the
  browser does.
- **Something else starts playing**: with changes in the dialog, Autoplay's
  next title and Play from another device start in the small player, behind
  it, and the dialog stays as it is, as the collection editor does.
- A dialog that only asks a question (Delete, Stop, Restore) has no
  changes to lose, so it never asks again.

### Needs attention

The [bell](#notifications) pins this section above the profile's stories
until the underlying work is resolved. Omit it entirely for other profiles
and when there is nothing to do. Each row links to the relevant screen.
Group unmatched copies and file problems by kind. Keep separate rows for
offline locations, connection failures, blocked moves and other people's
failed requests. A Radarr or Sonarr that answers but is busy or failing "is
having trouble", as in [Automation](#requests), never offline. Use the existing `danger` and `caution` icons with a short
explanation. “Couldn't get Past Lives” names who asked and when and opens
Everyone's at that request. Only the owner sees a [proxy to trust](#reverse-proxies).

A task has no unread dot or dismiss button. Following its link leaves
the profile's read state alone. Resolved tasks disappear even if the
original notification remains unread.

### Notices and live regions

- One polite live region per screen for progress and quiet changes ("Saved",
  "Quality lowered to 8 Mbps 1080p", a scan's milestones); alerts only for
  errors.
- Progress announces milestones (time left once known, each quarter done,
  finished), never every tick.
- Messages are filled into regions that are already in the page, so screen
  readers hear them.

## Motion

What the mockup uses, and the rules for the client:

| What | Duration and easing |
|---|---|
| Hover and pressed colors | 150 ms |
| Menus and panels opening, controls showing and hiding; the sidebar collapsing or expanding | 200 ms |
| Screens entering (sign-in, setup), cards arriving, the small player | 300–500 ms, `cubic-bezier(.16, 1, .3, 1)` |
| Pictures fading in over their color | 450–600 ms, ease-out |
| A title logo arriving; crossfading over the text title | 200 ms ease-out; 300 ms |
| Progress bars | 400 ms ease-out, or linear while time runs |
| Spinners | 1 s linear, repeating |
| Skeleton shimmer | 1.6 s linear, repeating |
| Moving between pages | the browser's view transition, the sidebar kept in place |

- Under "reduce motion", nothing moves: no entering, arriving, shimmer or
  spinning, and no view transitions; changes happen at once. Spinners stay
  still and the words say it's working.
- The mockup has a spinner per file; the client has one spinner component
  and three durations (150, 200, 300 ms) with the one easing curve.

## Focus and keyboard

- **The focus ring**: 3px solid `focus` with 2px offset on paper, on night and
  over artwork. A dark surround separates the ring from the picture on
  hero and banner links and on player controls. Use `:focus-visible` on
  desktop and show focus throughout TV and controller navigation. Section
  tabs draw the ring inside the focused tab so the strip and neighboring
  tabs cannot clip it. A card rings its picture and underlines its title.
  Never remove a focus indicator without a replacement.
- **Skip to content** comes first: hidden until focused, then a filled
  pill at the top left that takes focus to the page.
- **`/` goes to search** from anywhere but a field or the player; the
  empty search field shows a small `/` key on desktop (not on phones,
  touch screens or TVs).
- **`[` collapses or expands the sidebar** on desk widths, from anywhere
  but a field, an open menu or dialog, or a player; focus stays where it
  was, and an icon in the sidebar with keyboard focus shows its label. The
  control's label shows the key.
- **Order through the shell**: the sidebar (logo, Home, libraries,
  Activity, Settings, the collapse control), then the top bar (search, the bell, casting, the user
  menu), then the page. On phones, the page, then the bottom bar. After a
  route change, focus goes to `main` (or the page's `h1`), without
  scrolling. With directional navigation, selecting a sidebar link keeps
  focus on that link so Up and Down continue through the menu.
- **Recovering focus**: with a remote, desktop arrows or a controller,
  honor a restored position or a choice the viewer made while loading.
  Otherwise start on the preferred action when ready, such as Play or
  Resume on a title. If the focused action disappears, look for another
  action on the page. An empty page with no action returns focus to its
  sidebar link, or to the top bar when the sidebar is hidden. Left can
  reach the sidebar while the page loads. A dialog keeps focus inside it.
- **Pressed twice**: once a press takes its own button away, with a row of
  a list, a dialog or a menu, a second quick press isn't one of what's in
  its place, which may delete or play without asking. By a key, a remote or a
  controller that's what focus moves to; by a pointer, what slides under it.
  The wait is 200 ms from when the button went, or focus moved on: quick
  double presses come sooner, and someone clearing a list at three a second
  is slower. A key held down presses nothing but the button it went down on,
  and not that once it has gone off; a stepper's still repeats. Moving on by
  Tab or an arrow ends the wait, and so does another page. A press ignored
  isn't said, and the next one counts.
  [pressedTwice.ts](web/src/pressedTwice.ts) hears every press, so a new
  list needs nothing more.
- **Clear of the bars**: at every width, what focus goes to stops clear of
  whatever is drawn over the page, with its ring: the top bar and the
  server's under it, a phone's bottom bar, the small player and what a page
  holds in place itself, such as Save for a collection or Logs' filters. So
  it is whether Tab takes focus there or a closed dialog gives it back, to a
  keyboard or a controller. What's clicked or tapped stays under the
  pointer, in a wider window than a phone's a click never moves the page, and
  Back returns to where it was scrolled. A TV keeps focus in sight its own way.
  [clearOfBars.ts](web/src/shell/clearOfBars.ts) finds the bars as they're
  drawn, so a new one needs nothing more.
- **Inside**: tabs and segmented choices move with the arrows; menus close
  with Escape and give focus back to their trigger; dialogs trap focus and
  return it; reordering a list has up and down buttons beside its drag
  handle.
- **Shelves and Home arrivals** share the same arrow behavior on desktop
  and TV. Left and Right step between titles. On **Details** they change
  slides and keep focus on **Details**. Left from the first title reaches
  the sidebar. Right from the last stays put. Up and Down skip paging
  buttons and return to the last card visited in each row. Up from a card
  directly below a shelf link reaches that link. On a short row, Up from
  the last card reaches it. Desktop keeps
  the paging buttons available by pointer and Tab.
- **Desktop arrows** (681px and up) move between cards and controls on
  browsing pages using the remote's directions and the desktop focus ring.
  Desktop opens without a directional focus ring. With no control focused,
  the first arrow reveals the last visible stop on this page or focuses
  the first action. Further arrows move from there.
  Enter opens the selected title with focus on Play or Resume. Tab and
  Shift+Tab resume normal focus order with visible keyboard focus.
  Moving or clicking the pointer hides the desktop arrow ring. TV and
  controller navigation show the ring even after a mouse click.
  In a single-line text field reached by arrow, Up and Down leave the field.
  Left leaves at the start and Right at the end. Down from Search goes
  back to the last focused result, or the first available result after a
  query or filter change. Selected text, open suggestions,
  multiline fields and fields reached by click, Tab or `/` keep their keys.
  Selection controls, playback, the guide, other form controls and scrolling
  text keep their keys. The layout stays the same.
- **A TV's remote** (TV browsers only): the arrows move focus to the
  nearest control that way, preferring one in line. Up and Down keep to
  the part focus is in, since the sidebar and top bar stay put while the
  page scrolls: the sidebar is reached with Left, the top bar with Up from
  the top of the page. Left and Right never land in the top bar.
  Skip to content stays in Tab order only.
  Settings and Account keep their list of areas as a part of its own,
  as the sidebar is: Left from the page lands on the area you're in,
  Right returns to the control Left came from (else the page's first, or
  its current tab),
  Up and Down stay in the list, and choosing an area keeps focus on it.
  The list stays put beside the page. Where it's taller than the screen
  it scrolls on its own, with the thin scrollbar Logs' lines have, so
  the page opens at its top and moving through the list leaves it there.
  Such a page opens on its area in the list, never in its first field
  (one that scrolls itself to a section, as Appearance does, opens on
  what shows there);
  a tab or a choice that changes the page keeps focus on itself.
  Their forms, Activity's Tasks and every dialog's move by the rows they're drawn in
  instead of by distance: Up and Down go to the row above or below (the
  control most in line; Up after Down returns where Down began), Left
  and Right along the row and no further, so every control can be
  reached. Into tabs or a set of choices, focus lands on the current
  one. OK ticks a checkbox and chooses a radio. Along choices side by
  side, Left and Right choose as they go and never go round: past the last,
  and from radios one above another, they leave as from any control.
  A sideways move never lands on a part of the page out of sight.
  A button or a radio that goes off (while its change saves, or as its row
  reaches the end of a list) keeps focus. One that goes gives it to its neighbor; Logs'
  Load earlier lines, to the nearest line it brought. Closing a dialog returns
  focus to what opened it. Nothing scrolled out of a list's or a
  shelf's view is a target from outside it.
  Up from a card reaches a button in its corner
  (Remove from Continue Watching), Down goes back to the card; where
  touch puts Remove beside the title, Down reaches it and Up goes back.
  A text
  field keeps Left and Right until its caret reaches the end; a date
  or a time gives up its arrows until OK starts editing its parts, and
  OK again, or leaving, ends it; a number gives up Left and Right; tabs keep
  them. OK on a dropdown opens the choices with the
  current one checked and focused. Up and Down move through available
  choices. OK applies the choice and Back cancels. Both return to the field.
  Back closes a menu or dialog (one with changes asks "Discard changes?"
  first), else goes back a page; in the player it
  does what Escape does, and from any of the player's buttons the arrows
  move between them (Left and Right on the seek bar still seek). A page
  opens with focus on its first action.
  The focus ring is 4px with a 4px offset. In the sidebar and menus it
  sits inside each row. On artwork the Back link has a dark surround.
  A poster's ring sits 3px outside the frame. The picture zooms within it
  (scale 1.06, none with reduced motion) and the title turns `primary-strong`.
  In every layout a shelf stops snapping while focus is inside it to keep
  the ring visible. Moving Left or Right reveals each card immediately.
- **A game controller**, in any browser (the Gamepad API's standard
  layout) leaves the layout and focus alone until the first input.
  That input turns TV mode on for the tab unless the user menu or
  `?tv=0` turned it off. With no selection, the first direction or A
  highlights the page's first action. The D-pad or left
  stick are the remote's arrows, repeating when held, as a remote's do;
  A is OK (presses what has focus); B is Back. Left and Right move a
  text field's caret and pass over a dropdown without changing it, as a
  remote's do (A opens its choices); a radio is chosen with A. A on a date or
  a time starts editing it, as OK does: Left and Right go along its parts,
  the one they're on filled with `primary`, Up and Down step it, and an empty
  field starts at today or the time now. A again, or leaving, ends it (in the
  client alone: the mockup's are for a keyboard or a remote). In the player: A plays and pauses with nothing focused (or on the
  seek bar), LB and RB are −10 s and +10 s, LT and RT the previous and
  next item (in the live player, channel down and up), Y Skip intro
  while one plays (as S), and Start shows the controls with focus on Play (on a
  device's remote, which has none, on its cast button).
- **The player's keys**, listed with `?`: space or K pause, J and L ±10 s,
  arrows seek 5 s and change volume 5 %, Page Up and Page Down seek a
  minute on the bar, F full screen, M mute, C subtitles, Q the queue, S
  skips the intro while one plays, N next (the queue's next), Shift+N previous, < and > speed, 0 to 9 jump to a tenth of the way, Escape
  closes a panel (the queue among them), then a menu, then leaves to the
  small player.
- **Live TV's keys**: the guide is one stop in the tab order (a roving
  focus): the arrows move by program across and by channel down, Home and
  End to a row's ends, Enter opens the program, a channel's cell watches
  it. Its star is a stop between the channel and its programs (phones draw
  none), and Up and Down on one go along the stars. Numbers typed go to that channel. On TV, Down into today's guide
  starts on the current program, and Left from a channel's cell returns
  to the sidebar. With desktop arrow navigation, Up from
  the first channel returns to the toolbar. Arrows in program details move
  from the heading to the actions within the dialog. Returning to the grid keeps the chosen
  time until the viewer selects Now. A line above the time
  scale shows the focused program’s full name and time, even for a
  narrow cell, or the channel’s name and number on its cell or star. With
  focus outside the grid it shows where focus would go, so it is empty only
  while a row loads. In the live player, Page Up and
  Page Down change channel, E goes back to live, G opens the guide, R
  record; Esc leaves it for the small player, which takes no player keys.

## Icons and the brand

- **Icons** are drawn: 24px SVG paths on a 24 grid, `stroke: currentColor`,
  1.5–1.7 wide, round caps and joins, no fill. Never a text character as
  an icon. Keep emoji out of client copy too. Decorative ones are `aria-hidden`; an icon alone in a button
  takes the button's `aria-label`.
- **The logo** ([`brand/logo.svg`](mockups/web/brand/logo.svg)): the
  ticket mark and the italic "bosh" wordmark, `brand` and `ink`, lighter
  in dark. The client draws it in the page (`Logo` in `web/src/ui/`)
  colored by the tokens, so it follows light or dark as the page does,
  pinned or not, and the profile's theme ([Themes](#themes)); the mockup's
  sidebar draws it inline the same way. The file, which sign-in and setup
  use, stays Bosh's green and switches itself by the system's setting
  only.
  In the sidebar at 118px wide, 100px on phones.
- **The icon** ([`brand/icon.svg`](mockups/web/brand/icon.svg)): the ticket
  on `primary` with rounded corners, for the favicon. The phone's Home
  link, the TV's sidebar and the collapsed sidebar draw it in the page, in the theme
  ([Themes](#themes)): quieter in dark. **The app icons** come as two sets, declared separately in
  [`manifest.webmanifest`](mockups/web/manifest.webmanifest):
  `app-icon-any.svg` is the icon as drawn, rounded with clear corners, for
  `purpose: any`; `app-icon-maskable.svg` is `primary` to every edge with
  the ticket at 0.7, inside the safe zone's circle (40% of the width), for
  `purpose: maskable`. Each has 192 and 512 PNGs. The Apple touch icon
  stays full-bleed, since iOS rounds it.
- Earlier ideas for the mark are in `mockups/brand/`.
- **Credits**: TMDB's own logo ([`credits/tmdb.svg`](mockups/web/credits/tmdb.svg),
  its "primary short", unchanged, in its own colors) beside the line its
  terms ask for, wherever Bosh credits it: setup's Your server step, and
  the About page.

## Mapping to the stack

- **Tokens**: `tokens.css` goes into the client as is and into Tailwind 4
  with `@theme inline { --color-paper: var(--color-paper); … }`, so the
  utilities (`bg-paper`, `text-muted`, `rounded-lg`, `shadow-md`,
  `text-title`) follow the theme at run time. The display sizes' line
  heights come along as `--text-*--line-height`. `theme.js` stays a file of
  its own (`web/public/theme.js`), loaded by a plain `<script>` in
  `index.html`'s head: the server's Content-Security-Policy allows no
  inline script.
- **First components**, the ones phase 1a needs, in about this order:
  1. The shell: `Sidebar`, `TopBar`, `BottomBar`, `UserMenu` (with
     Light or dark), the notifications bell.
  2. `Button`, `IconButton`, `Field` (with its error and hint), `Switch`,
     `NumberStepper`, `Notice`, `Badge`, `Dialog`, `Menu`, `Skeleton`,
     `Spinner`, `EmptyState`, `ServerBar`; with them `AskFirst` (the
     question before what can't be undone, everywhere it's asked),
     `MenuButton` (a menu's trigger: More, ⋯, Rate) and `UndoNote` (the
     status line under a page's actions: what was done, and **Undo**).
     Text kept for screen readers only is Tailwind's `sr-only`
     (`@apply sr-only` in a part's CSS), and the focus ring is the rule in
     `styles.css`: a part's CSS doesn't repeat it, and changes it only to
     draw it elsewhere (a card's picture), move it, or put it on paper
     inside a night surface.
  3. Browsing: `Poster` (with its placeholder and badges), `Shelf`,
     `PosterGrid`, `Hero`, `WorkPage` (banner and sheet), `EpisodeRow`,
     `SeasonTabs`, `CopiesPicker`, `ScanStatus`; with collections and
     playlists, `CollectionPage`, `PlaylistPage`, `ListHead` (the top of
     both and of a box set's), `OrderedList` (shared
     with the queue's rows), `CardMenu`, `PlaylistPicker`, and, loaded on
     demand, `RuleBuilder` and `RowsEditor`.
  4. Sign-in and setup: `SignInForm`, `SetupSteps`, `LibraryForm` with
     `FolderPicker` (one, in `web/src/ui/`, for adding a library, for
     Settings' folders, and for moving in).
  5. The player, loaded on demand: `Player`, `SeekBar`, `PlayerMenu`,
     `HowItPlays`, `UpNext`, `MiniPlayer`, `KeyboardHelp`.
  6. Settings, loaded on demand: `SettingsNav`, `LibrariesSettings`,
     `CandidateList`, `FilesWithProblems`, `PlaybackSettings`,
     `ServerSettings`, `ConnectionsSettings`, `MailServer`, `ConfirmAdmin`,
     `LogsSettings` (`LogFilters`, `LogLine`, `RequestLines`,
     `LogMoreDialog`);
     with phase 1c, `MovingIn` (its steps, `PlexFolderQuestion`, `MoveRun`,
     `MoveReport`).
  7. Activity, loaded on demand: `ActivityTabs`, `StatStrip`,
     `SessionCard` (with `HowItPlays`' table shared with the player),
     `StopDialog`, `ServerPanel`, `Sparkline`, `MeterList`, `ChartCard`
     (one small SVG renderer for columns, lines and areas, no charting
     library), `TaskList`, `HistoryList`.
- The mockup builds some pieces twice (notices, pills and fields in
  `signin.html` and again under `.adm` in `admin.css`; four spinners); the
  client has one of each.

## Settled with the owner

- **Activity** (approved with #238): its own area, reached from the sidebar (from Settings → Upkeep until #614). It opens on Now playing. The server's
  totals count every session, as `/metrics` does, even ones the viewer
  can't see. Stop stays quiet, not danger-colored, and the ready-made stop
  messages stay. History is kept a year by default (3 months, 1 year, 2
  years or Forever, in Settings → Server → History); the dashboard keeps
  30 days of minute averages.

- **A birthday limit's month**: the limit goes up on the first of the
  birthday's month, a few weeks early at most, and the editor says so
  where the birthday is set. Only the month and year are kept.
- **Invitations' limits**: an invitation carries the role (Member, or
  Administrator when the owner makes it), libraries, an age limit (a
  rating, an age, or a birthday it grows with, #199) and labels. The list
  writes a birthday as its month and year and the age it comes to now
  ("Born March 2017: up to age 9 now").
- **Withdrawing an administrator's invitation** is the owner's alone: an
  administrator who isn't the owner sees no Withdraw on one (the server's
  `owner_only` stays the fallback). Withdrawing one already used says, in
  words for the administrator, that it has made an account and to disable
  that account to stop it signing in.
- **Home** stays an account's setting, not a profile's: on the account's
  page and, for all accounts at once, on Users' Home network tab.
- **The restore's notice** says how many people are watching, never who.
- **The account filter** keeps three segments (Everyone, Administrators,
  No second step); Away from home and Disabled are in More.
- **A new profile** starts at its main profile's limits, and the dialog
  says so.
- **PINs**: a profile's PIN is set only by that profile or the account's
  main profile, and the main profile is never asked for one.
- **Home network**, with a house, in the account list and its filter, not
  "Home" (specs keep "home").
- **The filled danger button** is the one final confirmation inside a
  dialog, in every one (2026-12-20). Cancel comes first, then the action.
- **Unavailable is trouble**, not a problem: `well` and the offline icon;
  danger stays for real failures.
- **Missing is not offline**: a work whose files are gone says "Its files
  are missing from /media/Movies" and that it plays again if they're put
  back; one whose folder can't be reached says the folder. An
  administrator gets a quiet danger "Forget files…" under it (and in
  More), asking "Forget the missing file?" ("Forget 3 missing
  files?", "unreachable" for files in a folder that's offline, "that
  can't play" for a mix); the heading doesn't name the title, as the
  page does, and the text says what happens to it ("Heat leaves its
  library…"). A folder whose missing files
  Bosh is keeping, as so many went at once, says "120 files missing." on
  its row in Settings → Libraries, with Forget files…, asking "Forget the
  120 missing files in Movies?". When their drive is away it says that
  instead ("They're on a drive Bosh can't find. Bosh is keeping them until
  the drive is back."), and how many where only some are on it ("40 of
  them are on a drive Bosh can't find…"). It never says the drive is
  disconnected: one that was emptied or replaced counts as away too.
- **Account pages a profile can't open** answer Nothing here, with Go to
  your Profile.
- **The limits editor in three tabs** (Sees, Can do, Profile), each line
  of What … sees linking to its tab and section, and on phones the panel
  closed to its count with More, on Sees only (LE1, in place of the jump
  list).
- **Backups** has no second "Backups" heading, and a row doesn't repeat
  its group's name (Daily, Weekly).
- **More like this in a library**, on unavailable and Nothing here, is a
  later phase, recorded under Later phases on today's pages.
- **Touch targets** are 44px on touch screens; a switch's hint sits right
  under it; the no-keys list has bullets.
- **Dialogs don't save on their own** (2026-12-05): a dialog that edits
  writes nothing until Save, beside Cancel; backing out with changes asks
  "Discard changes?" first. Pages (Settings, Account, a profile's limits)
  keep saving on their own.
- **Box sets are their own thing** (2026-12-01): TMDB's film series leave
  collections for a Box sets tab, a "Part of" strip and a page of their
  own; administrators choose only the poster and whether it shows; the
  "Make collections from TMDB" setting goes. With no backwards
  compatibility: the old box-set collections are removed, none kept as an
  ordinary collection. Each set has its own poster and backdrop from
  TMDB; its name stays TMDB's, "Collection" included; missing films are
  empty frames, never pictures; any limit, a library's included, hides
  them.

## Open questions

- **Below a work's hero** ([Below the hero](#below-the-hero)), each drawn
  as recommended: Part of before Cast & crew; round faces, not portrait
  cards; See all as a page, not a dialog; the tagline under the hero, not
  in it; Picture and sound as what the library holds, not the one copy
  that plays; an empty More like this left out; Where to watch kept, last,
  as words; every row at `subheading` with no rules.
- **A work's page on wide screens** ([Title logos](#title-logos)): the
  synopsis and actions in the hero (recommended, the mockup's default),
  or two columns under a hero holding only the title and facts
  (`?wide=columns`).
- **Picture in picture** couldn't be shown with a still; it's the
  browser's own window.
- **Requests** ([Requests](#requests)), RQ1's, each drawn as recommended
  (Discover's own went with it in RQ9):
  - *On phones*, Requests at the head of the Libraries sheet
    (recommended), rather than a sixth item in the bottom bar, which would
    crowd it to 11px labels on every phone.
  - *"On its way"* for downloading (recommended), so it isn't taken for
    offline Downloads; "Downloading" is the other choice.
  - *Marking*: "Not here" and Request on what isn't here, and plain posters
    for what is (recommended); not a badge on the poster, which would
    cover the art the library's own cards show.
  - *The not-here page* leads with the poster over a blur of itself
    (recommended), as a work without a backdrop does; TMDB's backdrop
    would mean fetching another picture per title.
  - *Requests grouped* Couldn't get, On the way, Ready to watch (and Following from RQ9)
    (recommended), what needs a decision first; not one list by date.
  - *Automation in Media* (recommended), beside Libraries and Live TV,
    since it fills the libraries; [web.md](specs/web.md#administration) had it in
    Upkeep.
  - *Where requests go* lives with each library's connection and root
    folder on Automation (recommended), not on the library's own page.
  - *The not-here page holds TMDB's basics* (title, year, poster,
    overview) and ends at its hero (recommended for phase 7): cast and
    More like this would cost a call per title opened; they could follow.
  - *Failed, in words for the watcher*: Radarr's or Sonarr's own words only
    for administrators (recommended), a plain line for everyone else.
- **Discover split** (RQ9; [Requests](#requests), [Shelf and grid](#shelf-and-grid)),
  each drawn as recommended:
  - *Requested titles leave the rows*: a title with a request, anyone's,
    isn't offered again, as it's in the list above or on its way; one
    requested from a row keeps its card with its state until the page is
    opened again (recommended), rather than vanishing under the pointer
    or every row showing states.
  - *No heading over the rows*: a section's space after the last
    group's closing line, and each row's own title (recommended); a
    "To request" heading or a hairline of its own doubled the line the
    groups already end with.
  - *No "Not here" on Requests' rows* (recommended, from the
    critique): every card there is one, so it only repeated the page;
    Coming to cinemas shows the date it's out instead ("2026 · Out
    December 4"). "Not here" stays where here and not here mix.
  - *Coming soon as episode cards*, Continue Watching's 16:9 shape with
    when it airs (recommended), rather than show posters, which can't
    say which episode or when.
  - *Because you watched and Coming soon are each person's own*, fixed
    after Continue Watching and before My List and locked on Arrange
    Home's rows (recommended), rather than rows administrators place.
  - *No least count on Home's new rows*: a single Coming soon card
    shows (recommended), as Home's rows do; Discover's six-card floor
    would hide the one show airing tomorrow.
  - *Requests stays in the Libraries sheet on phones* (recommended), not
    the bottom bar, though it's now where titles are found: a sixth
    item crowds the labels.
  - *The empty state leads to Search* (recommended); its rows, when
    there are any, stand in for it.
  - *`#discover` opens Requests* for a profile with rows to request,
    where Discover's titles to request went, else Home (recommended);
    Home for everyone is the other choice.
  - *The job becomes `tmdb.lists`* (recommended), as it fetches only
    TMDB's lists now; keeping `discover.lists` spares a rename.
  - *The failed card opens All requests at its line* (recommended):
    why, Request again and Remove are there, with the household's other
    failures; the title's own page would show only its state, and a
    film that's here has no place for why.
  - *Your requests in card shape*, the rows' own (recommended), so the
    page reads as one set of shelves; the full list's rows are for
    reading states side by side, on All requests.
  - *All requests has no icon* and a back link (recommended): it's a
    page under Requests, as a collection is under its library.
  - *The All requests button only when the row is gone* (recommended):
    with the row there, its heading's link is enough; two links to one
    page would be noise.
  - *Your requests' order*: couldn't get, on the way, then ready
    (as asked, recommended); ready before on the way, the one card a
    watcher can act on now, is the other choice (from the critique).
  - *Other people's failures under Needs attention* (recommended), since
    Everyone's is a page further in; a red count on Requests'
    navigation entry is the other choice.
  - *Watched requests stay on Everyone's* until they go, marked
    "Watched" (recommended): it's the household's record of what was
    asked for; leaving them out would hide who asked for what.
  - *Following after Ready to watch* (recommended), last, as it's
    standing rather than news; a failed one stays in Couldn't get, which
    needs a decision.
  - *Newest first in every group* (recommended), On the way included,
    rather than by how near each is; Ready to watch by when each
    arrived.
