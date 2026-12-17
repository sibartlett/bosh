# No spoilers

Status: **under consideration** ([PLAN.md](../../PLAN.md#under-consideration)).
Not committed; kept as a design so the decision to take it on starts from
something. It reads where a profile is with a show
([catalog.md](../catalog.md#a-shows-watch-state)).

A thumbnail, summary or title of an episode not yet seen can give away
what happens: in a drama, a still of who's alive; in a competition, who's
still in. Asked for first by a Pley user for game shows and reality TV,
where the spoiler is who leaves, and it's in the title, the cast and the
picture.

## The setting

- **No spoilers** is a profile's: Off, Reality shows, or All shows. Off by
  default, for every show: a blurred picture nobody asked for looks like a
  fault.
- **Reality shows**: shows TMDB types as reality (its show type,
  `Reality`), or files under its Reality genre. This takes in game shows,
  quiz shows, competitions, dating shows and docusoaps alike. The type is
  what's read first: TMDB has no game show genre, and files some under
  Talk or Comedy while still typing them `Reality`. Every reality show is
  treated the same. The owner can set a show's type, like its other
  fields, for one TMDB has wrong or a show from elsewhere.
- **All shows**: reality shows as above, and every other show.
- **A show's own switch**: Hide spoilers, on or off, in the show's menu. It
  shows what's in effect, and setting it keeps the profile's choice for that
  show, whatever the setting is later (a quiz show turned off under Reality
  shows, a drama turned on under Off).
- TV only. A movie's summary is how someone decides to watch it.
- No choice of libraries: libraries say where files are, not what spoils,
  and a library mixes dramas and competitions. Sports is the exception
  ([Later](#later)).

## What's hidden

- **Which episodes**: one the profile hasn't watched and has never played
  (marking by hand leaves history alone, so a show marked unwatched to see
  again hides nothing), that comes after the furthest episode of the show
  it has watched or played, in the show's order, with no place kept in it. A show not started has all its
  episodes hidden, the first included; the show's own poster, summary and
  title stay, so browsing it costs nothing. Rewatching or filling a gap
  hides nothing already seen. Specials never watched are hidden.
- **How much**, from the show's type, never chosen:

  | | Reality shows | Other shows |
  |---|---|---|
  | Thumbnail | Blurred | Blurred |
  | Summary | Hidden | Hidden |
  | Title | "Episode 7" | Shown |
  | The episode's cast and guest stars | Hidden | Shown |

  A show with no type and no Reality genre is an other show.
- **Seeing one**: Show spoilers, in the episode's ⋯ menu (on a card, the
  menu a long-press or the context-menu key opens), shows that episode's
  hidden thumbnail, summary and title; nothing else changes. Tapping the
  blurred still plays the episode, as an unblurred one does.
- **Wherever an episode is named**, a hidden one is hidden: the show's
  page, Next up and Continue Watching, home rows, playlists and collections,
  Up next in the player, Now playing (another of the household's devices
  playing an episode this profile hasn't reached, in the cast menu and in
  Activity), recordings and the guide, and notifications
  ([notifications.md](../notifications.md#what-a-notification-holds)),
  which name the show and the episode numbers and carry the show's poster,
  never the episode's still or title.
- **Search** doesn't match a hidden title, summary or credit for the
  profile, and suggests nothing from them: a contestant's name finds no
  episode they're hidden in.
- **A person's page** leaves out the hidden episodes they're credited in,
  for a reality show; the show itself stays listed.
- Seek previews inside the episode playing stay.

## How it's built

- **The show's type** is a column on `works`, read from TMDB's show
  answer (it's there already), since every listing reads it.
- **The server decides**: each episode in an answer says it's hidden, and
  the hidden fields aren't sent; Show spoilers asks for them. So every
  client behaves the same, and a TV doesn't blur pictures itself.
- **Blurred thumbnails are the server's**: made once per still, and kept
  with the resized pictures in `cache/pictures`, so Clean-up and the
  picture cache's limits treat them as they do the others.
- **Every picture route** serves a hidden episode's blurred thumbnail to
  the profile: `/api/v1`'s artwork by the work's id, and the
  Jellyfin-compatible `Images`, as well as an answer's addresses. The
  blurred picture has its own tag, so a cached copy of one is never the
  other ([catalog.md](../catalog.md#artwork)). The real still comes only
  after Show spoilers.
- **The show's switch** has its own table (profile, show, on or off), not
  `show_watch`, which is worked out and removed on every play.

## Later

- **Sports**: matches seldom have a provider's type, or are a show at all,
  so the owner marks a library as sports, the one place a library says what
  spoils. Its episodes also hide their titles and running time, and seek
  previews.
- Posters and summaries of later seasons (an all-stars season names who
  comes back).

## Open questions

- **The Jellyfin-compatible API**: Jellyfin's apps can't reveal one item.
  Recommended: the same hiding there, with the blurred thumbnail and no
  summary, since a profile turned it on to be safe on every screen.
