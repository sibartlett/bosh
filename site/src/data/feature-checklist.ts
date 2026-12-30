export const priorities = {
  next: "Next",
  later: "Later",
  horizon: "On the horizon",
} as const;

type Feature =
  | readonly [name: string, status: "implemented", detail: string, guide?: string]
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
        "Find titles, cast, crew, collections, playlists, and box sets. Filter libraries by genre, availability, or watch status.",
      ],
      [
        "Beyond your libraries",
        "implemented",
        "Profiles with permission can search for titles to request or browse trending movies, shows, and upcoming releases.",
      ],
      [
        "Personalized recommendations",
        "implemented",
        "Find movies and shows similar to a favorite or get suggestions based on what you’ve watched.",
      ],
      ["Continue Watching and Next up", "implemented", "Resume where you left off or go straight to the next episode."],
      [
        "Library sorting",
        "implemented",
        "Browse alphabetically or see recent additions first. Reverse the order or jump to a letter or year.",
        "/docs/using-bosh/find-something-to-watch/#browse-a-library",
      ],
      ["Upcoming episodes", "implemented", "See when the next episode of each show you follow will air."],
      [
        "New episode alerts",
        "implemented",
        "Follow a show and check the bell when a new episode arrives in your library.",
        "/docs/using-bosh/lists-and-playlists/#hear-about-new-episodes",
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
        "Play the original file when possible or switch containers without re-encoding the video.",
      ],
      ["Automatic and fixed quality", "implemented", "Let Bosh adjust streaming quality or choose a fixed setting."],
      ["Hardware transcoding", "implemented", "Use supported hardware to convert video when playback needs it."],
      [
        "Surround sound conversion",
        "implemented",
        "Stream movies and episodes with a soundtrack your device can’t play, such as DTS. Bosh converts it to stereo or, for Safari and some apps and TV devices, up to 5.1 channels.",
        "/docs/reference/playback-and-transcoding/#what-can-stay-the-same",
      ],
      [
        "HDR tone mapping",
        "implemented",
        "Adjust the brightness and colors of most HDR video for standard screens and the web player, on supported graphics hardware or the processor.",
        "/docs/reference/playback-and-transcoding/#why-did-the-picture-change",
      ],
      [
        "Subtitle burn-in",
        "implemented",
        "Add picture subtitles, such as those from Blu-ray discs, to the video for players that can’t display them. Supported graphics hardware can do this too.",
        "/docs/reference/playback-and-transcoding/#why-did-the-picture-change",
      ],
      [
        "Audio and subtitles",
        "implemented",
        "Choose audio and embedded or sidecar subtitle tracks. Adjust subtitle appearance and timing in the web player.",
      ],
      [
        "Seek previews and chapters",
        "implemented",
        "Preview scenes as you move through a video or jump straight to a chapter.",
      ],
      [
        "Intros and credits",
        "implemented",
        "Use detected or imported markers to skip intros and start the next episode as the credits roll.",
      ],
      ["Playback queue", "implemented", "Choose what plays next and rearrange episodes or other titles as you watch."],
      [
        "Playback speed and picture-in-picture",
        "implemented",
        "Adjust playback speed or use a floating video window in a supported browser.",
      ],
      [
        "Synchronized playback",
        "implemented",
        "Play a movie or episode in sync across browsers and compatible Apple TVs on one account. Save a group or choose the devices each time.",
      ],
      ["Where to watch", "planned", "Find out which streaming services carry a movie or show.", "later"],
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
        "Download over HTTPS in a supported browser or the web app. On iPhone and iPad, install the app first.",
      ],
      [
        "Send to another device",
        "implemented",
        "Queue a season from your laptop and open Bosh on your phone to download it there.",
      ],
      [
        "Download quality and tracks",
        "implemented",
        "Choose the video size, audio track, and subtitles for each download.",
      ],
      [
        "Download status and alerts",
        "implemented",
        "Track downloads across your devices and get notified when a download is ready or stalls.",
      ],
      [
        "Automatic offline mode",
        "implemented",
        "Bosh opens Downloads when the server is unreachable. Reconnect while watching and Bosh returns to your page when you close the player.",
        "/docs/using-bosh/watch-offline/",
      ],
      [
        "Offline watch progress",
        "implemented",
        "Bosh syncs your watch progress when you reconnect so you can resume on another device.",
      ],
      [
        "Server storage for downloads",
        "implemented",
        "Track conversions and set a server storage limit for downloads.",
      ],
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
        "Browse current and upcoming shows using your provider’s schedule or an XMLTV guide.",
      ],
      ["Channel groups and favorites", "implemented", "Browse groups and keep a personal list of favorite channels."],
      [
        "Live pause and rewind",
        "implemented",
        "Pause a live channel, replay a moment you missed, or catch up to the live broadcast.",
      ],
      [
        "Single and series recordings",
        "implemented",
        "Record one airing or a whole series. Add extra time before or after a show and choose how long to keep recordings.",
      ],
      [
        "Recordings in your library",
        "implemented",
        "Play completed recordings from the DVR or alongside other episodes in the library.",
      ],
      [
        "Recording calendar and alerts",
        "planned",
        "Check your recording schedule and get alerts about recordings.",
        "next",
      ],
      ["Live TV across servers", "planned", "Share Live TV between your own paired Bosh servers.", "horizon"],
    ],
  },
  {
    id: "accounts",
    title: "Accounts and sign-in",
    features: [
      [
        "Accounts and invitations",
        "implemented",
        "Send a private link to create an account, or invite people by email once you connect a mail server.",
      ],
      ["OpenID Connect (OIDC)", "implemented", "Use single sign-on with a provider such as Authentik or Keycloak."],
      ["Tailscale sign-in", "implemented", "Sign in from a browser connected directly to Bosh over your tailnet."],
      [
        "Account linking",
        "implemented",
        "Keep your profiles when you connect an existing account to a sign-in provider or Tailscale.",
      ],
      [
        "Quick Connect and app passwords",
        "implemented",
        "Authorize a compatible app from Bosh or give an app its own password.",
      ],
      [
        "Notification settings",
        "implemented",
        "Choose which alerts appear in Bosh or on your device. Servers can also offer email, ntfy, and Discord.",
        "/docs/using-bosh/lists-and-playlists/#hear-about-new-episodes",
      ],
      ["Signed-in devices", "implemented", "Review active sessions and sign out a device remotely."],
      ["Two-step sign-in", "implemented", "After your password, use an authenticator code or a passkey."],
      ["Passkeys", "implemented", "Sign in with your fingerprint, face, or screen lock without typing a password."],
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
      ["Profile PINs", "implemented", "Require a PIN to switch to a protected profile."],
      ["Library access", "implemented", "Choose which libraries each profile can see and play."],
      [
        "Download permissions",
        "implemented",
        "Choose which devices a profile can download to and whether it can send downloads from another device.",
      ],
      [
        "Age and rating limits",
        "implemented",
        "Set a maximum age or choose a local rating such as PG-13 in the US or 12A in the UK.",
      ],
      ["Birthday-based limits", "implemented", "Let viewing limits rise automatically as your child gets older."],
      [
        "Unrated titles and label rules",
        "implemented",
        "Choose whether to show unrated titles. Label movies and shows, then choose which labels to hide or allow for each profile.",
      ],
      ["Viewing limit checks", "implemented", "Check whether a child’s profile can watch a specific movie or show."],
    ],
  },
  {
    id: "controls",
    title: "Navigation and controls",
    features: [
      ["TV mode", "implemented", "Browse from the sofa with larger text and a clear highlight on the selected item."],
      [
        "Keyboard, remote, and controller",
        "implemented",
        "Browse and control playback with a keyboard, TV remote, or game controller.",
      ],
      [
        "Remote playback control",
        "implemented",
        "Control playback in another browser using the same account and profile.",
      ],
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
        "Profiles on the server owner’s account, and on accounts marked as living there, can cast movies, episodes, or live channels to a compatible TV or receiver.",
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
        "Keep each Plex Home member’s watch history, progress, and ratings.",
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
        "Original library dates",
        "implemented",
        "Keep the dates you added movies and episodes to Plex when they’re earlier than the dates in Bosh.",
      ],
      ["Intro and credits markers", "implemented", "Bring over Plex markers for copies that have none of their own."],
      ["DVR recording rules", "implemented", "Bring recording rules after setting up the tuners and guides in Bosh."],
      [
        "Preview, review, and repeat an import",
        "implemented",
        "Preview the move, check the report for missing titles or changed limits, and import again to catch up.",
      ],
      ["Plex matches", "planned", "Keep the Plex match when Bosh identifies a movie or show differently.", "next"],
    ],
  },
  {
    id: "server",
    title: "Running Bosh",
    features: [
      ["Docker and Synology packages", "implemented", "Build and run Bosh in Docker or on a Synology NAS."],
      [
        "Local folders and mounted shares",
        "implemented",
        "Read media from local disks and shares mounted by the host system.",
      ],
      ["Backups and restore", "implemented", "Back up and restore Bosh library data and settings."],
      [
        "Server activity and logs",
        "implemented",
        "See who’s watching, monitor background tasks, and use logs to troubleshoot problems.",
      ],
      [
        "Trusted reverse proxies",
        "implemented",
        "Choose which reverse proxies Bosh trusts to report client addresses.",
      ],
      [
        "Remote access setup guides",
        "implemented",
        "Set up Tailscale, Funnel, or a reverse proxy and check that Bosh works at home and away.",
        "/docs/managing-your-server/away-from-home/",
      ],
      ["Windows and Unraid", "planned", "Set up Bosh with a Windows installer or an Unraid template.", "later"],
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
        "Browse libraries and control playback through Home Assistant’s Jellyfin integration.",
      ],
      [
        "Radarr and Sonarr",
        "implemented",
        "Connect Radarr for movies and Sonarr for shows. Choose which profiles can make requests and which libraries accept them.",
      ],
      [
        "Title requests",
        "implemented",
        "Request a movie, a show, or a missing season and track it until it’s ready to watch.",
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
      ["Episode calendar", "planned", "See upcoming episodes across your shows in one calendar.", "next"],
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
