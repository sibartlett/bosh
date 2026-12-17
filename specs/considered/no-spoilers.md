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
- **Reality shows**: shows whose provider types them as reality (TMDB's
  show type, `Reality`). This takes in game shows, quiz shows, competitions,
  dating shows and docusoaps alike; TMDB's genres don't (it has no game
  show genre, and files some under Talk or Comedy), so the type is read,
  not the genre. Every show of that type is treated the same.
- **All shows**: reality shows as above, and every other show.
- **A show's own switch**: Hide spoilers, on or off, in the show's menu. It
  shows what's in effect, and setting it keeps the profile's choice for that
  show, whatever the setting is later (a quiz show turned off under Reality
  shows, a drama turned on under Off).
- TV only. A movie's summary is how someone decides to watch it.
- No choice of libraries: libraries say where files are, not what spoils,
  and a library mixes dramas and competitions.

## What's hidden

- **Which episodes**: one the profile hasn't watched, that comes after the
  furthest episode of the show it has watched, in the show's order, with no
  place kept in it. A show not started has all its episodes hidden, the
  first included; the show's own poster, summary and title stay, so
  browsing it costs nothing. Rewatching or filling a gap hides nothing
  already seen. Specials not watched are hidden.
- **How much**, from the show's type, never chosen:

  | | Reality shows | Other shows |
  |---|---|---|
  | Thumbnail | Blurred | Blurred |
  | Summary | Hidden | Hidden |
  | Title | "Episode 7" | Shown |
  | The episode's cast and guest stars | Hidden | Shown |

  A show with no type (not from TMDB, or TMDB has none) is an other show.
- **Seeing one**: tapping the hidden thumbnail, summary or title, or
  pressing and holding on TV, shows that one item; nothing else changes.
- **Everywhere an episode appears**: the show's page, Next up and Continue
  Watching, home rows, search, Up next in the player, and notifications
  ([notifications.md](../notifications.md#what-a-notification-holds)),
  which name the show and the episode numbers and carry the show's poster,
  never the episode's still or title.
- Seek previews inside the episode playing stay.

## How it's built

- The provider's show type is read into the work's `details` (it's in
  TMDB's show answer already), so it needs no migration.
- **The server decides**: each episode in an answer says it's hidden, and
  the hidden fields aren't sent; seeing one asks for it. So every client
  behaves the same, and a TV doesn't blur pictures itself.
- **Blurred thumbnails are the server's**: made once per picture and kept
  in the blob store like other artwork
  ([catalog.md](../catalog.md#artwork)), so the real still isn't on the
  device until it's asked for.
- The show's switch is kept per profile and show, beside its watch state.

## Later

- **Sports**: the owner marks a library as sports, since matches seldom have
  a provider's type. Its episodes also hide their titles and running time,
  and seek previews.
- Posters and summaries of later seasons (an all-stars season names who
  comes back).

## Open questions

- **The Jellyfin-compatible API**: Jellyfin's apps can't reveal one item.
  Recommended: the same hiding there, with the blurred thumbnail and no
  summary, since a profile turned it on to be safe on every screen.
