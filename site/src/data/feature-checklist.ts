export const milestones = {
  plex: "Plex migration and tools",
  release: "First public release",
  extras: "Playback and integrations",
  servers: "Your own servers",
  tv: "Live TV and DVR",
  friends: "Sharing with friends",
  v1: "Version 1.0",
  audio: "Music and audiobooks",
  apps: "Native apps",
  automation: "Radarr and Sonarr",
  requests: "Requests and approvals",
  storage: "More storage options",
} as const;

type Feature =
  | readonly [name: string, status: "implemented", detail: string]
  | readonly [name: string, status: "planned", detail: string, milestone: keyof typeof milestones];
type Topic = { id: string; title: string; features: readonly Feature[] };

// Check implemented rows against the current code and the specs' build notes.
// Planned rows describe committed work in PLAN.md.
export const topics: readonly Topic[] = [
  {
    id: "library",
    title: "Library and discovery",
    features: [
      ["Movie libraries", "implemented", "Scan movie folders, including multipart files and different editions."],
      ["TV show libraries", "implemented", "Organize shows into seasons and episodes, with specials and artwork."],
      ["Automatic library scans", "implemented", "Watch local folders for changes and run scheduled scans."],
      ["Metadata and artwork", "implemented", "Match titles on TMDB and read local NFO files and artwork."],
      ["Match and edit titles", "implemented", "Correct a match, edit details, and choose a poster or backdrop."],
      [
        "Search and filters",
        "implemented",
        "Find titles, cast, crew, and box sets. Filter libraries by genre, availability, or watch status.",
      ],
      ["Continue Watching and Next up", "implemented", "Resume where you left off or go straight to the next episode."],
      ["My List and ratings", "implemented", "Keep a watchlist and give titles a personal rating."],
      [
        "Collections and smart collections",
        "implemented",
        "Group titles by hand or have rules keep a collection up to date.",
      ],
      ["Playlists", "implemented", "Order titles for playback, shuffle them, or save the current queue as a playlist."],
      [
        "Music libraries",
        "planned",
        "Artists, albums, and tracks with MusicBrainz metadata and gapless playback.",
        "audio",
      ],
      ["Audiobooks", "planned", "Chapters, bookmarks, a sleep timer, and progress across devices.", "audio"],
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
      ["Watch together", "planned", "Synchronize playback across devices on the same account.", "extras"],
      ["Where to watch", "planned", "Find streaming options for a title on its details page.", "extras"],
      ["Online subtitle search", "planned", "Find subtitles through OpenSubtitles from the player.", "extras"],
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
        "tv",
      ],
      ["Live TV across servers", "planned", "Share Live TV between your own paired Bosh servers.", "tv"],
    ],
  },
  {
    id: "profiles",
    title: "Profiles and age limits",
    features: [
      [
        "Accounts, profiles, and invitations",
        "implemented",
        "Invite people to the server and let an account switch among its profiles.",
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
      ["Two-step sign-in", "planned", "Add a second step when signing in with a password.", "release"],
      ["OpenID Connect", "planned", "Sign in through a self-hosted identity provider.", "release"],
    ],
  },
  {
    id: "devices",
    title: "Devices, apps, and casting",
    features: [
      [
        "Web player and TV layout",
        "implemented",
        "Watch in a supported browser, with a layout for navigating by TV remote or controller.",
      ],
      [
        "Jellyfin-compatible apps",
        "implemented",
        "Browse and play through apps such as Swiftfin. Controls and Live TV support vary by app.",
      ],
      [
        "Quick Connect and app passwords",
        "implemented",
        "Authorize a compatible app from Bosh or give an app its own password.",
      ],
      [
        "Google Cast and AirPlay",
        "implemented",
        "Send movies, episodes, or live channels from Bosh to a compatible receiver.",
      ],
      ["Signed-in devices", "implemented", "Review active sessions and sign out a device remotely."],
      ["Remote control", "implemented", "Control playback on another device signed into your account."],
      ["Bosh apps for Apple devices", "planned", "First-party apps for iPhone, iPad, and Apple TV.", "apps"],
      [
        "Bosh apps for Android and TVs",
        "planned",
        "First-party apps for Android phones and TVs, Samsung TVs, and LG TVs.",
        "apps",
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
      ["Intro and credits markers", "implemented", "Bring over Plex markers for copies that have none of their own."],
      ["DVR recording rules", "implemented", "Bring recording rules after setting up the tuners and guides in Bosh."],
      [
        "Preview and repeat an import",
        "implemented",
        "Review what will move, back up Bosh first, and import again later.",
      ],
      [
        "Plex matches and earlier dates added",
        "planned",
        "Carry over matches that differ in Bosh and keep earlier library dates from Plex.",
        "plex",
      ],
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
      ["Server activity and logs", "implemented", "See current sessions, tasks, recent activity, and server health."],
      [
        "Trusted reverse proxies",
        "implemented",
        "Choose which reverse proxies Bosh trusts to report client addresses.",
      ],
      [
        "Remote access setup guides",
        "planned",
        "Set up and check access away from home using Tailscale, Funnel, or a reverse proxy.",
        "release",
      ],
      [
        "Windows installer and Unraid template",
        "planned",
        "Provide dedicated installation options for Windows and Unraid.",
        "v1",
      ],
      ["Pair your own servers", "planned", "Use another Bosh server you own as a library source.", "servers"],
      [
        "Share with friends",
        "planned",
        "Invite another household to share selected media between Bosh servers.",
        "friends",
      ],
      [
        "Object storage and WebDAV",
        "planned",
        "Read libraries from supported remote storage, including S3-compatible buckets.",
        "storage",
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
      ["Seerr integration", "planned", "Use Bosh as a library source for Seerr requests.", "extras"],
      [
        "Plex-compatible tools",
        "planned",
        "Connect tools for collection management and activity monitoring through a Plex-compatible API.",
        "plex",
      ],
      ["Follow shows and get alerts", "planned", "Follow a series and receive new-episode notifications.", "release"],
      ["Episode calendar", "planned", "See when upcoming episodes air.", "extras"],
      ["Movie release calendar", "planned", "See upcoming movie releases alongside episodes.", "automation"],
      [
        "Radarr and Sonarr",
        "planned",
        "Send wanted titles to connected services and see their progress in Bosh.",
        "automation",
      ],
      [
        "Requests and approvals",
        "planned",
        "Let household members ask for movies or seasons, with approval rules and profile limits.",
        "requests",
      ],
    ],
  },
];
