//! The released controls, grouped only where they accept identical values.
//! See docs/moonfin-settings.md. The inventory is test evidence, never an
//! input to the server's allowlist.

use super::{BAD, Layer, StatusCode, Value, layout, references};
use std::ops::RangeInclusive;

const TRACKS: &[&str] = &[
    "afr", "ara", "bel", "ben", "bul", "cat", "ces", "cym", "dan", "deu", "ell", "eng", "est", "fas", "fin", "fra",
    "glg", "heb", "hin", "hrv", "hun", "ind", "ita", "jpn", "kan", "kaz", "kor", "lav", "lit", "mal", "mkd", "mon",
    "nld", "nob", "pan", "pol", "por", "ron", "rus", "sin", "slk", "slv", "spa", "sqi", "srp", "swa", "swe", "tam",
    "tel", "tgl", "tha", "tur", "uig", "ukr", "vie", "zho",
];

pub(super) fn project(source: &Layer) -> Result<Layer, StatusCode> {
    let mut output = Layer::new();
    for (key, v) in source {
        let name = key.as_str();
        let value = match name {
            "allGenresImageType" | "homeImageTypeContinueWatching" | "homeRowsImageType" => {
                choice(v, &["poster", "thumb", "banner"])?
            }
            "assDirectPlay"
            | "audioNightMode"
            | "autoplayNextEpisode"
            | "bookFoldersAsSeries"
            | "calendarIncludeUnmonitored"
            | "calendarRequestButton"
            | "calendarRowSeeAll"
            | "calendarShowBadges"
            | "calendarShowEpisodes"
            | "calendarShowMovies"
            | "calendarShowSpecials"
            | "calendarSpoilerSafe"
            | "cardFocusExpansion"
            | "cinemaModeEnabled"
            | "cinemaModeEpisodesEnabled"
            | "cinemaModeSkipEnabled"
            | "collectionsRowShowEpisodes"
            | "confirmExit"
            | "detailExpandedTabs"
            | "detailShowFullDate"
            | "detailShowTechnicalDetails"
            | "detailTrailersExternal"
            | "detailUseSeriesThumbnails"
            | "detailsBackdropEnabled"
            | "detailsBackdropShuffle"
            | "displayAudioAlbumArtists"
            | "displayAudioAlbums"
            | "displayAudioArtists"
            | "displayAudioFavorites"
            | "displayAudioLastPlayed"
            | "displayAudioLatest"
            | "displayAudioPlaylists"
            | "displayAudioRows"
            | "displayCollectionsRows"
            | "displayFavoritesRows"
            | "displayGenresRows"
            | "displayPlaylistsRows"
            | "displayRewatchRow"
            | "displaySinceYouWatchedRows"
            | "displayStudiosRows"
            | "enableRadarrCalendar"
            | "enableSonarrCalendar"
            | "episodePreviewEnabled"
            | "fullScreenRows"
            | "groupItemsIntoCollections"
            | "hideBackdropsInLibraries"
            | "hideDetailsMediaDescription"
            | "hideDetailsMediaDescriptionBoxSet"
            | "hideDetailsMediaDescriptionEpisode"
            | "hideDetailsMediaDescriptionMovie"
            | "hideDetailsMediaDescriptionSeason"
            | "hideDetailsMediaDescriptionShow"
            | "hideHomeMediaDescription"
            | "hideHomeUnwatchedCount"
            | "hideHomeWatchProgress"
            | "hideLibraryUnwatchedCount"
            | "hideLibraryWatchProgress"
            | "hideWatchedInRecentRows"
            | "homeBackdropEnabled"
            | "homeImageUseSeriesImage"
            | "homeRowInfoOverlay"
            | "homeRowsImageTypeOverride"
            | "homeRowsMdblistEnabled"
            | "homeRowsMdblistShowRatingBadges"
            | "homeRowsMdblistShowRatingNames"
            | "homeRowsTmdbEpisodeRatingsEnabled"
            | "imdbLowestRatedMoviesEnabled"
            | "imdbMostPopularMoviesEnabled"
            | "imdbMostPopularTvShowsEnabled"
            | "imdbTop250MoviesEnabled"
            | "imdbTop250TvShowsEnabled"
            | "libraryCardTitles"
            | "liveTvDirectPlayEnabled"
            | "mdblistEnabled"
            | "mdblistShowRatingBadges"
            | "mdblistShowRatingNames"
            | "mdblistWatchingNowEnabled"
            | "mediaBarAutoAdvance"
            | "mediaBarEnabled"
            | "mediaBarFollowedFirst"
            | "mediaBarMdblistEnabled"
            | "mediaBarMdblistShowRatingBadges"
            | "mediaBarMdblistShowRatingNames"
            | "mediaBarNewMovieDetail"
            | "mediaBarNewReleaseBanner"
            | "mediaBarRowPeek"
            | "mediaBarTrailerAudio"
            | "mediaBarTrailerCaptions"
            | "mediaBarTrailerPreview"
            | "mediaQueuingEnabled"
            | "mergeContinueWatchingNextUp"
            | "mergeRadarrSonarrCalendars"
            | "mergeRecentRowsByType"
            | "minimalistEpisodeDetails"
            | "modernCardsOnMyMediaRow"
            | "navbarAlwaysExpanded"
            | "osdLockEnabled"
            | "personPageGroupItems"
            | "pgsDirectPlay"
            | "playerSwipeGestures"
            | "playlistsGroupByType"
            | "playlistsRowShowEpisodes"
            | "preferAudioDescription"
            | "preferDefaultAudioTrack"
            | "preferExternalSubtitles"
            | "preferSdhSubtitles"
            | "preferTextSubtitles"
            | "previewAudioEnabled"
            | "quickSubtitleToggle"
            | "quickSubtitleToggleToast"
            | "radarrCalendarHideDownloaded"
            | "radarrCalendarShowCinema"
            | "radarrCalendarShowDate"
            | "radarrCalendarShowDigital"
            | "radarrCalendarShowPhysical"
            | "replaceSkipOutroWithNextUp"
            | "resumeLastQueueOnPlay"
            | "rewatchIncludeCollections"
            | "rewatchIncludeMovies"
            | "rewatchIncludeShows"
            | "screensaverDuringAudio"
            | "screensaverEnabled"
            | "screensaverRequireRating"
            | "seasonalFollower"
            | "seasonalRowAllYear"
            | "seasonalRowEnabled"
            | "seerrShowMissingCollectionItems"
            | "showBookDiscoverTab"
            | "showCalendarButton"
            | "showChapterMarkers"
            | "showDescriptionOnPause"
            | "showDownloadsButton"
            | "showFavoritesButton"
            | "showFriendsButton"
            | "showGenresButton"
            | "showLibrariesInToolbar"
            | "showLibrariesIndividually"
            | "showLiveTvButton"
            | "showLoadingAnimationText"
            | "showMediaDetailsOnLibraryPage"
            | "showNextAirDate"
            | "showPosterLabels"
            | "showSeerrAvailabilityBadges"
            | "showSeerrButton"
            | "showServerMessagesButton"
            | "showShuffleButton"
            | "showSyncPlayButton"
            | "sinceYouWatched1Enabled"
            | "sinceYouWatched2Enabled"
            | "sinceYouWatched3Enabled"
            | "sinceYouWatched4Enabled"
            | "sinceYouWatched5Enabled"
            | "sinceYouWatchedIncludeWatched"
            | "sonarrCalendarHideDownloaded"
            | "sonarrCalendarShowDate"
            | "sonarrCalendarShowEpisodeInfo"
            | "subtitlesHdrSeparate"
            | "subtitlesShadow"
            | "subtitlesUseEmbeddedFontSizes"
            | "subtitlesUseEmbeddedStyles"
            | "syncPlayAdvancedCorrectionEnabled"
            | "syncPlayEnableSyncCorrection"
            | "syncPlayEnabled"
            | "syncPlayUseSkipToSync"
            | "syncPlayUseSpeedToSync"
            | "themeMusicEnabled"
            | "themeMusicLoop"
            | "themeMusicOnHomeRows"
            | "tmdbAiringTodayTvEnabled"
            | "tmdbEpisodeRatingsEnabled"
            | "tmdbNowPlayingMoviesEnabled"
            | "tmdbOnTheAirTvEnabled"
            | "tmdbPopularMoviesEnabled"
            | "tmdbPopularTvEnabled"
            | "tmdbTopRatedMoviesEnabled"
            | "tmdbTopRatedTvEnabled"
            | "tmdbTrendingAllWeeklyEnabled"
            | "tmdbTrendingMovieDailyEnabled"
            | "tmdbTrendingMovieWeeklyEnabled"
            | "tmdbTrendingTvDailyEnabled"
            | "tmdbTrendingTvWeeklyEnabled"
            | "tmdbUpcomingMoviesEnabled"
            | "use24HourClock"
            | "useDetailedSubHeadings"
            | "watchPartyChatOverlay" => Value::Bool(v.as_bool().ok_or(BAD)?),
            "audioRowsSortBy"
            | "collectionsRowSortBy"
            | "favoritesRowSortBy"
            | "genresRowSortBy"
            | "playlistsRowSortBy"
            | "studiosRowSortBy" => choice(
                v,
                &[
                    "playlistOrder",
                    "name",
                    "dateAdded",
                    "dateEpisodeAdded",
                    "premiereDate",
                    "rating",
                    "runtime",
                    "random",
                    "criticRating",
                    "communityRating",
                    "myRating",
                    "datePlayed",
                    "playCount",
                    "albumArtist",
                    "album",
                    "artist",
                    "trackNumber",
                    "genre",
                    "foldersFirst",
                ],
            )?,
            "audioRowsSortOrder"
            | "collectionsRowSortOrder"
            | "favoritesRowSortOrder"
            | "genresRowSortOrder"
            | "imdbRowsSortOrder"
            | "playlistsRowSortOrder"
            | "seerrRowsSortOrder"
            | "studiosRowSortOrder"
            | "tmdbRowsSortOrder" => choice(v, &["ascending", "descending"])?,
            "audioSortOption" => choice(v, &["name", "release_year", "date_added"])?,
            "bookLibraryStyle" => choice(v, &["classic", "readingRoom", "bookstore"])?,
            "bottomNavbarStyle" => choice(v, &["dock", "split", "strip"])?,
            "bottomNavbarTabs" => {
                list(v, 128, &["search", "libraries", "favorites", "genres", "liveTv", "discover", "calendar"])?
            }
            "browsingBlur" | "detailsScreenBlur" => blur(v)?,
            "calendarColorBy" => choice(v, &["type", "status"])?,
            "calendarImageType" => choice(v, &["poster", "thumb"])?,
            "calendarLibraryIds"
            | "mediaBarCollectionIds"
            | "mediaBarExcludedGenres"
            | "mediaBarLibraryIds"
            | "screensaverCollectionIds"
            | "screensaverExcludedGenres"
            | "screensaverLibraryIds"
            | "studiosRowSelectedIds" => references::parse(name, v)?,
            "calendarScope" => choice(v, &["everything", "myShows"])?,
            "calendarSelectAction" | "continueWatchingDefaultAction" => choice(v, &["details", "play"])?,
            "calendarStyle" => choice(v, &["agenda", "countdown"])?,
            "calendarWeekStart" => choice(v, &["locale", "sunday", "monday"])?,
            "classicHomeRowsPadding" => integer(v, 10..=130)?,
            "clockBehavior" => choice(v, &["always", "inMenus", "never"])?,
            "controlsHideDelay" => one_of(v, &[1000, 3000, 5000])?,
            "customThemeId" | "defaultFavoritesFilter" => choice(v, &[""])?,
            "dateFormat" => choice(v, &["system", "monthDay", "dayMonth"])?,
            "defaultAudioLanguage" => track(v, true)?,
            "defaultDownloadQuality" => choice(v, &["original", "high1080p", "medium720p", "low480p", "mobile360p"])?,
            "defaultSubtitleLanguage" | "fallbackAudioLanguage" | "fallbackSubtitleLanguage" => track(v, false)?,
            "desktopScrollSensitivity" => integer(v, 50..=300)?,
            "desktopUiScale" => {
                choice(v, &["small", "medium", "large", "extraLarge", "grandparents", "greatGrandparents"])?
            }
            "detailButtonOrderDesktop"
            | "detailButtonOrderMobile"
            | "detailButtonOrderTv"
            | "hiddenDetailButtonsDesktop"
            | "hiddenDetailButtonsMobile"
            | "hiddenDetailButtonsTv" => list(
                v,
                128,
                &[
                    "seerrRequest",
                    "seerrRequest4k",
                    "shuffle",
                    "restart",
                    "audio",
                    "subtitles",
                    "version",
                    "server",
                    "cast",
                    "trailer",
                    "watchWithGroup",
                    "watched",
                    "favorite",
                    "personalRating",
                    "playlist",
                    "download",
                    "deleteFiles",
                    "goToSeries",
                    "seerrWatchlist",
                    "seerrReportIssue",
                    "seerrManage",
                    "keepAsComplete",
                    "addToMyRecordings",
                    "admin",
                ],
            )?,
            "detailButtonsMaxVisible" => integer(v, -1..=10)?,
            "detailMetadataOrderDesktop"
            | "detailMetadataOrderMobile"
            | "detailMetadataOrderTv"
            | "hiddenDetailMetadataDesktop"
            | "hiddenDetailMetadataMobile"
            | "hiddenDetailMetadataTv" => list(
                v,
                128,
                &[
                    "year",
                    "parentalRating",
                    "runtimeAndSeasons",
                    "status",
                    "genres",
                    "seerrAvailability",
                    "upcomingEpisodeDate",
                ],
            )?,
            "detailOriginalTitleMode" | "libraryOriginalTitleMode" => {
                choice(v, &["off", "replace", "subtitle", "parentheses"])?
            }
            "detailScreenStyle" => choice(
                v,
                &[
                    "classic",
                    "modern",
                    "spotlight",
                    "nouveau",
                    "minimalist",
                    "stage",
                    "premiere",
                    "quickLook",
                    "frost",
                    "marquee",
                ],
            )?,
            "detailsBackdropIntervalMs" | "mediaBarIntervalMs" => one_of(v, &[5000, 10000, 15000, 30000])?,
            "detailsBackdropSize" => choice(v, &["fullScreen", "fit"])?,
            "epgMobileView" => choice(v, &["list", "grid"])?,
            "favoritesViewStyle" => choice(v, &["home", "library"])?,
            "focusColor" => choice(
                v,
                &[
                    "themeDefault",
                    "white",
                    "black",
                    "gray",
                    "darkBlue",
                    "purple",
                    "teal",
                    "navy",
                    "charcoal",
                    "brown",
                    "darkRed",
                    "darkGreen",
                    "slate",
                    "indigo",
                    "moonfinCyan",
                    "neonPulseMagenta",
                    "eightBitGold",
                    "",
                ],
            )?,
            "genresRowItemFilter" => choice(v, &["movies", "series", "both"])?,
            "glassQuality" => choice(v, &["auto", "full", "reduced"])?,
            "hdrControlsDimming" => integer(v, 0..=70)?,
            "hiddenDetailSectionsDesktop" | "hiddenDetailSectionsMobile" | "hiddenDetailSectionsTv" => list(
                v,
                128,
                &[
                    "logo",
                    "tagline",
                    "poster",
                    "versionBadge",
                    "upNext",
                    "lyrics",
                    "cast",
                    "crew",
                    "studios",
                    "chapters",
                    "extras",
                    "collections",
                    "moreLikeThis",
                    "reviews",
                    "moreEpisodes",
                    "mediaInfo",
                    "seerrGenresTags",
                    "seerrStats",
                    "seerrStreaming",
                    "seerrRecommendations",
                    "seerrSimilar",
                    "seerrCollection",
                    "seerrPersonAppearances",
                    "seerrPersonCrew",
                    "biography",
                    "birthplace",
                    "personLinks",
                    "guestAppearances",
                    "musicVideos",
                    "playlistOrder",
                    "bookGenres",
                    "photoExif",
                ],
            )?,
            "hiddenOsdButtonsDesktop"
            | "hiddenOsdButtonsMobile"
            | "hiddenOsdButtonsTv"
            | "osdButtonOrderDesktop"
            | "osdButtonOrderMobile"
            | "osdButtonOrderTv" => list(
                v,
                128,
                &[
                    "syncPlay",
                    "favorite",
                    "speed",
                    "chapters",
                    "episodes",
                    "queue",
                    "subtitles",
                    "audio",
                    "castAndCrew",
                    "cast",
                    "castControls",
                    "volume",
                    "quality",
                    "zoom",
                    "orientation",
                    "info",
                    "pictureInPicture",
                    "fullscreen",
                    "floatOnTop",
                ],
            )?,
            "homeBackdropStyle" => choice(v, &["off", "fullScreen", "corner", "top"])?,
            "homeRowImageTypes" => layout::images(v)?,
            "homeRowOrder" => match layout::order(v)? {
                Some(value) => value,
                None => continue,
            },
            "homeRowTypes" => layout::styles(v)?,
            "homeRowsMdblistRatingSources" | "mdblistRatingSources" | "mediaBarMdblistRatingSources" => list(
                v,
                32,
                &[
                    "personal",
                    "tomatoes",
                    "tomatoes_audience",
                    "imdb",
                    "tmdb",
                    "metacritic",
                    "metacriticUser",
                    "trakt",
                    "letterboxd",
                    "myAnimeList",
                    "rogerEbert",
                    "stars",
                    "aniList",
                ],
            )?,
            "homeRowsStyle" => choice(v, &["v1", "v2", "carousel"])?,
            "homeSections" => match layout::sections(v)? {
                Some(value) => value,
                None => continue,
            },
            "imdbRowsSortBy" | "seerrRowsSortBy" | "tmdbRowsSortBy" => {
                choice(v, &["none", "name", "releaseDate", "rating", "popularity", "shuffle"])?
            }
            "interfaceStyle" => choice(v, &["automatic", "apple", "material"])?,
            "keyboardStyle" => choice(v, &["native", "classic", "glass", "docked"])?,
            "languageOverride" => choice(
                v,
                &[
                    "system", "af", "ar", "be", "bg", "bn", "ca", "cs", "cy", "da", "de", "el", "en", "en-GB", "eo",
                    "es", "es-419", "es-AR", "es-DO", "es-MX", "et", "fa", "fi", "fr", "gl", "he", "hi", "hr", "hu",
                    "id", "it", "ja", "kk", "kn", "ko", "lt", "lv", "mk", "ml", "mn", "nb", "nl", "pa", "pl", "pt",
                    "pt-BR", "pt-PT", "ro", "ru", "si", "sk", "sl", "sq", "sr", "sv", "sw", "ta", "te", "th", "tl",
                    "tr", "ug", "uk", "vi", "yue", "yue-CN", "yue-HK", "zh", "zh-Hant",
                ],
            )?,
            "libraryPosterSize" | "playlistPosterSize" => choice(v, &["small", "medium", "large", "extraLarge"])?,
            "libraryStyle" => choice(v, &["classic", "modern", "docked"])?,
            "liveTvChannelSortBy" => choice(v, &["number", "name", "favoritesFirst"])?,
            "loadingAnimationImage" => choice(
                v,
                &["none", "moonfinLogo", "spinner", "runner", "moonPhases", "moonfinPhases", "neonfinPhases"],
            )?,
            "loadingAnimationPosition" => choice(
                v,
                &[
                    "topLeft",
                    "topCenter",
                    "topRight",
                    "middleLeft",
                    "middle",
                    "middleRight",
                    "bottomLeft",
                    "bottomCenter",
                    "bottomRight",
                    "bouncing",
                ],
            )?,
            "loadingAnimationSize" | "screensaverSize" => choice(v, &["thumbnail", "small", "medium", "large"])?,
            "loadingAnimationSpeed" => choice(v, &["slow", "moderate", "fast", "ultra"])?,
            "maxBitrate" => choice(v, &["auto", "200", "120", "80", "40", "20", "10", "5", "2", "1"])?,
            "maxVideoResolution" => choice(v, &["auto", "res480p", "res720p", "res1080p", "res2160p"])?,
            "mediaBarContentType" | "screensaverContentType" | "shuffleContentType" => {
                choice(v, &["both", "movies", "tvshows"])?
            }
            "mediaBarExternalLists" => match layout::charts(v)? {
                Some(value) => value,
                None => continue,
            },
            "mediaBarItemCount" => one_of(v, &[5, 10, 15, 20, 25, 30])?,
            "mediaBarMode" => choice(v, &["moonfin", "makd", "bookshelf", "gallery", "banner", "aya", "off"])?,
            "mediaBarNewMovieDays" => one_of(v, &[30, 60, 90, 120, 180, 365])?,
            "mediaBarNewReleaseDays" => one_of(v, &[7, 14, 30, 60, 90])?,
            "mediaBarNewReleaseKinds" => layout::kinds(v)?,
            "mediaBarOpacity" | "navbarOpacity" | "previewVolume" | "themeMusicVolume" | "trailerVolume" => {
                integer(v, 0..=100)?
            }
            "mediaBarOverlayColor" | "navbarColor" => choice(
                v,
                &[
                    "gray",
                    "black",
                    "dark_blue",
                    "purple",
                    "teal",
                    "navy",
                    "charcoal",
                    "brown",
                    "dark_red",
                    "dark_green",
                    "slate",
                    "indigo",
                    "moonfinCyan",
                    "neonPulseMagenta",
                ],
            )?,
            "mediaBarSortOrder" => {
                choice(v, &["default", "random", "dateAddedDesc", "dateAddedAsc", "releaseDateDesc", "releaseDateAsc"])?
            }
            "mediaBarSourceType" => choice(v, &["random", "recentlyAdded", "recentlyReleased", "newReleases"])?,
            "mediaPreviewMode" => choice(v, &["off", "media", "trailer"])?,
            "mediaSegmentActions" => layout::actions(v)?,
            "mediaSegmentAutoHide" => choice(v, &["s5", "s10", "off"])?,
            "mediaSegmentCountdown" => choice(v, &["progressBar", "timer", "both", "none"])?,
            "mediaTypeBadgeBehavior" => choice(v, &["always", "mixedRowsOnly", "never"])?,
            "modernHomeRowsPadding" => integer(v, 360..=560)?,
            "musicLibraryStyle" => choice(v, &["classic", "quickAccess", "immersive"])?,
            "musicPlaybackTimeDisplay" => choice(v, &["totalDuration", "timeRemaining", "endsAt"])?,
            "navbarPosition" => choice(v, &["top", "left", "bottom"])?,
            "nextUpBehavior" => choice(v, &["extended", "minimal", "disabled"])?,
            "nextUpMaxDays" => one_of(v, &[0, 30, 90, 180, 365, 730])?,
            "nextUpTimeout" => integer(v, 0..=30000)?,
            "oledMode" => choice(v, &["off", "subtle", "vivid"])?,
            "personPageSortOption" => choice(v, &["alphabetical", "releaseDateAsc", "releaseDateDesc"])?,
            "personalRatingIntervals" => one_of(v, &[6, 11, 21, 41])?,
            "personalRatingStyle" => choice(v, &["thumbs", "stars", "numeric"])?,
            "playbackTimeAboveCenter"
            | "playbackTimeAboveLeft"
            | "playbackTimeAboveRight"
            | "playbackTimeBelowCenter"
            | "playbackTimeBelowLeft"
            | "playbackTimeBelowRight" => {
                choice(v, &["none", "elapsed", "totalDuration", "timeRemaining", "endsAt", "time"])?
            }
            "playerZoomMode" => choice(v, &["fit", "autoCrop", "stretch"])?,
            "posterSize" => choice(v, &["small", "medium", "large", "extraLarge", "grandparents"])?,
            "recentlyReleasedSeriesType" => choice(v, &["series", "season", "episode"])?,
            "recommendationSystemSource" => choice(v, &["local", "server", "online", "hybrid"])?,
            "resumeSubtractDuration" => choice(v, &["0", "5", "10", "15", "30"])?,
            "rewatchSortBy" => choice(v, &["recentlyWatched", "random"])?,
            "screensaverBackdrop" => choice(v, &["library", "black", "moonfin", "calm", "neonPulse", "aurora"])?,
            "screensaverClockMode" => choice(v, &["off", "staticCorner", "bouncing"])?,
            "screensaverComponent" => choice(v, &["none", "moonfinLogo", "clock", "runner"])?,
            "screensaverDimming" => integer(v, 0..=90)?,
            "screensaverMaxAgeRating" => choice(v, &["any", "0", "6", "12", "16", "18"])?,
            "screensaverMode" => choice(v, &["library", "logo"])?,
            "screensaverMovement" => choice(v, &["staticCorner", "slow", "moderate", "fast", "ultra"])?,
            "screensaverPosition" => choice(
                v,
                &[
                    "topLeft",
                    "topCenter",
                    "topRight",
                    "middleLeft",
                    "middle",
                    "middleRight",
                    "bottomLeft",
                    "bottomCenter",
                    "bottomRight",
                ],
            )?,
            "screensaverTimeout" => choice(v, &["m1", "m2", "m3", "m5", "m10", "m15", "m30"])?,
            "seasonalDensity" => choice(v, &["light", "normal", "heavy"])?,
            "seasonalRowCountry" => choice(v, &["auto", "US", "CA", "other"])?,
            "seasonalRowHiddenHolidays" => list(
                v,
                128,
                &[
                    "newYear",
                    "valentines",
                    "easter",
                    "pride",
                    "halloween",
                    "thanksgiving",
                    "christmas",
                    "lunarNewYear",
                    "diwali",
                ],
            )?,
            "seasonalSurprise" => choice(
                v,
                &[
                    "none",
                    "snow",
                    "fireworks",
                    "confetti",
                    "leaves",
                    "christmas",
                    "petals",
                    "fireflies",
                    "halloween",
                    "valentines",
                    "easter",
                    "pride",
                    "lunar",
                    "diwali",
                ],
            )?,
            "seerrBadgeStyle" => choice(v, &["badge", "banner"])?,
            "seerrRows" => match layout::seerr(v)? {
                Some(value) => value,
                None => continue,
            },
            "sidebarStyle" => choice(v, &["classic", "reel", "mosaic"])?,
            "sinceYouWatchedNumRows" => integer(v, 1..=5)?,
            "sinceYouWatchedSource" => choice(v, &["local", "server", "online"])?,
            "sinceYouWatchedSourceItem" => choice(v, &["recentlyWatched", "favorites", "random"])?,
            "sinceYouWatchedSourceType" => choice(v, &["movies", "shows", "both"])?,
            "skipBackLength" | "skipForwardLength" => {
                one_of(v, &[1000, 3000, 5000, 10000, 15000, 30000, 45000, 60000])?
            }
            "sleepAfterIdle" => one_of(v, &[0, 15, 30, 60, 120])?,
            "stillWatchingBehavior" => choice(v, &["short_", "medium", "long_", "veryLong", "disabled"])?,
            "subtitleMode" => choice(v, &["flagged", "always", "foreign", "forced", "none"])?,
            "subtitleTextStrokeColor"
            | "subtitlesBackgroundColor"
            | "subtitlesHdrBackgroundColor"
            | "subtitlesHdrTextColor"
            | "subtitlesHdrTextStrokeColor"
            | "subtitlesTextColor" => color(v)?,
            "subtitlesFont" => choice(
                v,
                &[
                    "",
                    "Arimo",
                    "Atkinson Hyperlegible",
                    "Fira Sans",
                    "Inter",
                    "Lato",
                    "Noto Sans",
                    "Open Sans",
                    "Roboto",
                    "Source Sans 3",
                    "Ubuntu",
                ],
            )?,
            "subtitlesHdrOffsetPosition" | "subtitlesOffsetPosition" => decimal(v, 0.0..=0.36)?,
            "subtitlesHdrTextSize" | "subtitlesTextSize" => decimal(v, 12.0..=48.0)?,
            "subtitlesHdrTextWeight" | "subtitlesTextWeight" => one_of(v, &[400, 700])?,
            "subtitlesShadowBlur" | "subtitlesShadowOffset" => integer(v, 0..=8)?,
            "subtitlesShadowIntensity" => integer(v, 10..=100)?,
            "subtitlesStrokeWidth" => one_of(v, &[100, 150, 200])?,
            "syncPlayExtraTimeOffset" => decimal(v, -2000.0..=2000.0)?,
            "syncPlayMaxDelaySpeedToSync" | "syncPlayMinDelaySkipToSync" => decimal(v, 0.0..=15000.0)?,
            "syncPlayMinDelaySpeedToSync" => decimal(v, 0.0..=5000.0)?,
            "syncPlaySpeedToSyncDuration" => decimal(v, 100.0..=5000.0)?,
            "topNavbarStyle" => choice(v, &["classic", "tabline", "atlas"])?,
            "unpauseRewindDuration" => one_of(v, &[0, 5000, 10000, 15000, 30000])?,
            "videoStartDelay" => integer(v, 0..=5000)?,
            "visualTheme" => choice(v, &["moonfin", "neonPulse", "glass", "eightbitHero", "neon_pulse", "8bit_hero"])?,
            "watchPartyService" => choice(v, &["moonbase", "syncplay"])?,
            "watchedIndicator" => choice(v, &["always", "hideUnwatched", "episodesOnly", "never"])?,
            _ => continue,
        };
        output.insert(key.clone(), value);
    }
    layout::reconcile(&mut output, source);
    Ok(output)
}

fn integer(v: &Value, range: RangeInclusive<i64>) -> Result<Value, StatusCode> {
    v.as_i64().filter(|n| range.contains(n)).map(Value::from).ok_or(BAD)
}

fn one_of(v: &Value, choices: &[i64]) -> Result<Value, StatusCode> {
    v.as_i64().filter(|n| choices.contains(n)).map(Value::from).ok_or(BAD)
}

fn decimal(v: &Value, range: RangeInclusive<f64>) -> Result<Value, StatusCode> {
    v.as_f64().filter(|n| range.contains(n)).map(Value::from).ok_or(BAD)
}

fn color(v: &Value) -> Result<Value, StatusCode> {
    let hex = v.as_str().and_then(|s| s.strip_prefix('#')).ok_or(BAD)?;
    if hex.len() != 8 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(BAD);
    }
    Ok(Value::String(format!("#{}", hex.to_ascii_uppercase())))
}

fn blur(v: &Value) -> Result<Value, StatusCode> {
    let s = v.as_str().ok_or(BAD)?;
    let n = s.parse::<u8>().map_err(|_| BAD)?;
    if n > 100 || s != n.to_string() {
        return Err(BAD);
    }
    Ok(Value::from(s))
}

fn track(v: &Value, audio: bool) -> Result<Value, StatusCode> {
    match v.as_str() {
        Some("auto" | "originallanguage") if audio => Ok(v.clone()),
        Some("" | "anyLanguage") if !audio => Ok(Value::from("")),
        _ => choice(v, TRACKS),
    }
}

pub(super) fn choice(v: &Value, choices: &[&str]) -> Result<Value, StatusCode> {
    let s = v.as_str().ok_or(BAD)?;
    choices.contains(&s).then(|| Value::from(s)).ok_or(BAD)
}

pub(super) fn array(v: &Value, max: usize) -> Result<&[Value], StatusCode> {
    v.as_array().filter(|a| a.len() <= max).map(Vec::as_slice).ok_or(BAD)
}

pub(super) fn list(v: &Value, max: usize, choices: &[&str]) -> Result<Value, StatusCode> {
    let mut out = Vec::new();
    for entry in array(v, max)? {
        let item = choice(entry, choices)?;
        if out.contains(&item) {
            return Err(BAD);
        }
        out.push(item);
    }
    Ok(Value::Array(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_ordinary_field_accepts_null_or_an_opaque_payload() {
        let inventory = include_str!("../../../../../tools/jellyfin/moonfin_settings.jsonl");
        let mut count = 0;
        for line in inventory.lines() {
            let entry: Value = serde_json::from_str(line).unwrap();
            if entry["scope"] != "ordinary" {
                continue;
            }
            count += 1;
            let key = entry["name"].as_str().unwrap();
            for invalid in [Value::Null, Value::from("https://synthetic.invalid/?token=synthetic")] {
                let source = Layer::from_iter([(key.to_owned(), invalid)]);
                assert_eq!(project(&source), Err(BAD), "{key}");
            }
        }
        assert_eq!(count, 396);
    }
}
