export const priorities = {
  next: "Next",
  later: "Later",
  horizon: "On the horizon",
} as const;

type Feature =
  | readonly [name: string, status: "implemented", detail: string]
  | readonly [name: string, status: "planned", detail: string, priority: keyof typeof priorities];
type Topic = { id: string; title: string; features: readonly Feature[] };

// Check implemented rows against the current code and the specs' build notes.
// Public priorities are set independently of the engineering phases in PLAN.md.
export const topics: readonly Topic[] = [
  {
    id: "library",
    title: "Library management",
    features: [
      ["Movie libraries", "implemented", "Scan movie folders, including multipart files and different editions."],
      ["TV show libraries", "implemented", "Organize shows into seasons and episodes, with specials and artwork."],
      ["Automatic library scans", "implemented", "Watch local folders for changes and run scheduled scans."],
      ["Metadata and artwork", "implemented", "Match titles on TMDB and read local NFO files and artwork."],
      [
        "Match and edit titles",
        "implemented",
        "Correct a match, edit details, and choose a poster, backdrop, or title logo.",
      ],
      [
        "Music libraries",
        "planned",
        "Artists, albums, and tracks with MusicBrainz metadata and gapless playback.",
        "horizon",
      ],
      ["Audiobooks", "planned", "Chapters, bookmarks, a sleep timer, and progress across devices.", "horizon"],
    ],
  },
  {
    id: "discovery",
    title: "Discovery and organization",
    features: [
      [
        "Search and filters",
        "implemented",
        "Find titles, cast, crew, and box sets. Filter libraries by genre, availability, or watch status.",
      ],
      [
        "Search everywhere",
        "implemented",
        "Look beyond your libraries for movies and shows you can request when your profile has access.",
      ],
      [
        "Suggestions on Home",
        "implemented",
        "Find movies and shows like ones you’ve finished and see when the next episode of a show you follow airs.",
      ],
      ["Continue Watching and Next up", "implemented", "Resume where you left off or go straight to the next episode."],
      [
        "More like this",
        "implemented",
        "Find similar movies and shows in your libraries and, when your profile allows it, titles you can request.",
      ],
      ["My List and ratings", "implemented", "Keep a watchlist and give titles a personal rating."],
      [
        "Collections and smart collections",
        "implemented",
        "Group titles by hand or have rules keep a collection up to date.",
      ],
      ["Playlists", "implemented", "Order titles for playback, shuffle them, or save the current queue as a playlist."],
    ],
  },
  {
    id: "playback",
    title: "Playback",
    features: [
      [
        "Direct play and remuxing",
        "implemented",
        "Use the original media when the device supports it, or change its container when needed.",
      ],
      ["Automatic and fixed quality", "implemented", "Let Bosh adjust streaming quality or choose a fixed setting."],
      ["Hardware transcoding", "implemented", "Use supported hardware to convert video when playback needs it."],
      [
        "Audio and subtitles",
        "implemented",
        "Choose audio and embedded or sidecar subtitle tracks. Adjust subtitle appearance and timing in the web player.",
      ],
      ["Seek previews and chapters", "implemented", "See preview frames and jump to a chapter in the player."],
      ["Skip intro and credits markers", "implemented", "Use detected or imported markers where they are available."],
      ["Playback queue", "implemented", "Reorder Up next and continue through episodes or a playlist."],
      [
        "Playback speed and picture-in-picture",
        "implemented",
        "Adjust playback speed or use a floating video window in a supported browser.",
      ],
      ["Watch together", "planned", "Synchronize playback across devices on the same account.", "later"],
      ["Where to watch", "planned", "Find streaming options for a title on its details page.", "later"],
      ["Online subtitle search", "planned", "Find subtitles through OpenSubtitles from the player.", "next"],
    ],
  },
  {
    id: "offline",
    title: "Offline downloads",
    features: [
      [
        "Movies, episodes, and seasons",
        "implemented",
        "Keep converted copies inside the installable Bosh web app over a secure connection. Playback works offline once collected.",
      ],
      [
        "Send to another device",
        "implemented",
        "Queue a title from one device and collect it on the destination when Bosh is open.",
      ],
      ["Download quality and tracks", "implemented", "Choose a size, audio track, and subtitles before queuing."],
      [
        "Download management",
        "implemented",
        "See progress and manage pending copies and downloaded titles across devices.",
      ],
      [
        "Offline watch progress",
        "implemented",
        "Send your offline playback progress back to the server when you reconnect.",
      ],
      [
        "Download queue and storage",
        "implemented",
        "Monitor conversions in Activity and set a storage budget for converted downloads.",
      ],
      ["Download notifications", "implemented", "Use web push to hear when a download is ready or stalls."],
    ],
  },
  {
    id: "live-tv",
    title: "Live TV and DVR",
    features: [
      [
        "IPTV, Xtream, and HDHomeRun",
        "implemented",
        "Combine channels from M3U playlists, Xtream providers, and HDHomeRun tuners.",
      ],
      [
        "Program guide",
        "implemented",
        "Browse current and upcoming shows using provider schedules, XMLTV, or Schedules Direct.",
      ],
      ["Channel groups and favorites", "implemented", "Browse groups and keep a personal list of favorite channels."],
      ["Live pause and rewind", "implemented", "Pause or rewind within the live buffer and jump back to live."],
      [
        "Single airings and series rules",
        "implemented",
        "Record one airing or schedule a series, with options for padding and retention.",
      ],
      [
        "Recordings in your library",
        "implemented",
        "Play completed recordings from the DVR or alongside other episodes in the library.",
      ],
      [
        "Recording calendar and alerts",
        "planned",
        "See upcoming recordings in the calendar and get recording notifications.",
        "next",
      ],
      ["Live TV across servers", "planned", "Share Live TV between your own paired Bosh servers.", "horizon"],
    ],
  },
  {
    id: "accounts",
    title: "Accounts and sign-in",
    features: [
      ["Accounts and invitations", "implemented", "Invite people to create their own accounts on your server."],
      ["OpenID Connect (OIDC)", "implemented", "Use single sign-on with a provider such as Authentik or Keycloak."],
      ["Tailscale sign-in", "implemented", "Sign in from a browser connected directly to Bosh over your tailnet."],
      [
        "Account linking",
        "implemented",
        "Link a provider or Tailscale to your existing account and keep your profiles.",
      ],
      [
        "Quick Connect and app passwords",
        "implemented",
        "Authorize a compatible app from Bosh or give an app its own password.",
      ],
      ["Signed-in devices", "implemented", "Review active sessions and sign out a device remotely."],
      ["Two-step sign-in", "planned", "Add a second step when signing in with a password.", "next"],
    ],
  },
  {
    id: "profiles",
    title: "Profiles and parental controls",
    features: [
      [
        "Multiple profiles",
        "implemented",
        "Switch profiles on one account to keep watch history and preferences separate.",
      ],
      ["Profile PINs", "implemented", "Protect access to a profile when someone switches to it."],
      ["Library access", "implemented", "Choose which libraries each profile can see and play."],
      [
        "Download permissions",
        "implemented",
        "Choose which devices a profile can download to and whether it can send downloads from another device.",
      ],
      [
        "Age limit by country rating",
        "implemented",
        "Choose a familiar rating such as PG-13 in the US or 12A in the UK.",
      ],
      ["Age limit by a fixed age", "implemented", "Set a maximum rated age, such as 12."],
      [
        "Age limit by birth month and year",
        "implemented",
        "Raise the limit on the first of each birthday month. It ends at age 21.",
      ],
      [
        "Unrated titles and label rules",
        "implemented",
        "Decide whether unrated titles appear and allow or hide particular titles with labels.",
      ],
      ["Check a title", "implemented", "See whether a profile can watch a particular title under its current limits."],
    ],
  },
  {
    id: "controls",
    title: "Navigation and controls",
    features: [
      ["TV mode", "implemented", "Switch to larger text and a prominent focus ring from the profile menu."],
      ["Keyboard navigation", "implemented", "Browse titles with the arrow keys and press Enter to open one."],
      [
        "TV remote navigation",
        "implemented",
        "Browse titles, navigate the TV guide, and change settings with the arrows and OK.",
      ],
      [
        "Game controller navigation",
        "implemented",
        "Browse with the D-pad or left stick and control playback with a supported controller.",
      ],
      ["Touch navigation", "implemented", "Swipe through shelves and new arrivals on a phone or tablet."],
      ["Control another device", "implemented", "Control playback on another device signed into your account."],
    ],
  },
  {
    id: "devices",
    title: "Devices, apps, and casting",
    features: [
      ["Web player", "implemented", "Watch in a supported browser on your computer, phone, tablet, or TV."],
      [
        "Jellyfin-compatible apps",
        "implemented",
        "Browse and play through apps such as Swiftfin. Controls and Live TV support vary by app.",
      ],
      [
        "Google Cast and AirPlay",
        "implemented",
        "Cast movies, episodes, or live channels from your browser to a compatible TV or receiver.",
      ],
      ["Bosh apps for Apple devices", "planned", "First-party apps for iPhone, iPad, and Apple TV.", "horizon"],
      [
        "Bosh apps for Android and TVs",
        "planned",
        "First-party apps for Android phones and TVs, Samsung TVs, and LG TVs.",
        "horizon",
      ],
    ],
  },
  {
    id: "plex",
    title: "Moving from Plex",
    features: [
      [
        "Libraries and Plex Home profiles",
        "implemented",
        "Bring over libraries Bosh can read, plus Plex Home users and their limits.",
      ],
      [
        "Watch history, resume points, and ratings",
        "implemented",
        "Keep what each member watched, where they stopped, and how they rated it.",
      ],
      [
        "Collections and playlists",
        "implemented",
        "Bring over playlists, collections, and smart collections with supported rules.",
      ],
      [
        "Library edits and chosen artwork",
        "implemented",
        "Keep supported metadata edits, labels, and selected artwork.",
      ],
      [
        "Dates added",
        "implemented",
        "Bosh keeps the date you added a movie or episode to Plex if it’s earlier than the date in Bosh.",
      ],
      ["Intro and credits markers", "implemented", "Bring over Plex markers for copies that have none of their own."],
      ["DVR recording rules", "implemented", "Bring recording rules after setting up the tuners and guides in Bosh."],
      [
        "Preview and repeat an import",
        "implemented",
        "Review what will move, back up Bosh first, and import again later.",
      ],
      ["Plex matches", "planned", "Keep the Plex match when Bosh identifies a movie or show differently.", "next"],
    ],
  },
  {
    id: "server",
    title: "Running Bosh",
    features: [
      ["Docker and Synology packages", "implemented", "Build and run Bosh with its packaging for Docker or Synology."],
      [
        "Local folders and mounted shares",
        "implemented",
        "Read media from local disks and shares mounted by the host system.",
      ],
      ["Backups and restore", "implemented", "Back up and restore Bosh library data and settings."],
      [
        "Server activity and logs",
        "implemented",
        "Administrators can open Activity from the sidebar to check sessions and tasks. Logs are in Settings.",
      ],
      [
        "Trusted reverse proxies",
        "implemented",
        "Choose which reverse proxies Bosh trusts to report client addresses.",
      ],
      [
        "Remote access setup guides",
        "planned",
        "Set up and check access away from home using Tailscale, Funnel, or a reverse proxy.",
        "next",
      ],
      [
        "Windows installer and Unraid template",
        "planned",
        "Provide dedicated installation options for Windows and Unraid.",
        "later",
      ],
      ["Pair your own servers", "planned", "Use another Bosh server you own as a library source.", "later"],
      [
        "Share with friends",
        "planned",
        "Invite another household to share selected media between Bosh servers.",
        "horizon",
      ],
      [
        "Object storage and WebDAV",
        "planned",
        "Read libraries from supported remote storage, including S3-compatible buckets.",
        "horizon",
      ],
    ],
  },
  {
    id: "automation",
    title: "Automation and requests",
    features: [
      [
        "Home Assistant",
        "implemented",
        "Browse libraries and control playback through Home Assistant’s Jellyfin integration. Live-app checks are planned.",
      ],
      [
        "Radarr and Sonarr",
        "implemented",
        "Connect Radarr for movies and Sonarr for shows. Choose which libraries accept requests.",
      ],
      [
        "Browse Requests",
        "implemented",
        "Browse trending titles and upcoming movies outside your libraries. Choose See all to open a longer list.",
      ],
      [
        "Title requests",
        "implemented",
        "Request a movie, a show, or a missing season and track its progress until it’s ready to watch.",
      ],
      [
        "Import requests from Seerr",
        "planned",
        "Bring existing requests from Seerr into Bosh, including who requested each title and its status.",
        "later",
      ],
      [
        "Plex-compatible tools",
        "planned",
        "Connect tools for collection management and activity monitoring through a Plex-compatible API.",
        "next",
      ],
      ["Follow shows and get alerts", "planned", "Follow a series and receive new-episode notifications.", "next"],
      ["Episode calendar", "planned", "See when upcoming episodes air.", "next"],
      ["Movie release calendar", "planned", "See upcoming movie releases alongside episodes.", "later"],
      [
        "Request approvals and limits",
        "planned",
        "Choose which requests need approval and set limits for each profile.",
        "next",
      ],
    ],
  },
];
