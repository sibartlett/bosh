// The player: controls, quality, tracks and subtitles, the details panel, markers, resume, its states and errors, the small player and keyboard help.
// Loaded after index.html's script and sample.js; uses their globals.
//
// Routes: #play/<film-id>[/resume|/start][/pl-<playlist-id>]
//         #play/<show-id>/<season>/<episode>[/resume|/start]
//         #play/<show-id>/extra-<n>
// With neither resume nor start, a work with a saved place asks first.
// A trailing state-<name> holds a sample state for the mockup (see the
// "Player" group in the Mockup states panel).

(() => {
  // Drawn icons, 24×24, stroked like the rest of the mockup.
  const P_ICONS = {
    offline:
      "M2 8.5a15 15 0 0 1 4.2-2.6 M10 5.1A15 15 0 0 1 22 8.5 M5 12a10 10 0 0 1 3.2-2 M15.6 10.3A10 10 0 0 1 19 12 M8.5 15.5a5 5 0 0 1 6.2-.7 M12 19h.01 M3 3l18 18",
    play: "M8 5.6v12.8a.6.6 0 0 0 .9.5l10.2-6.4a.6.6 0 0 0 0-1L8.9 5.1a.6.6 0 0 0-.9.5z",
    pause: "M7.5 5h2.5v14H7.5zM14 5h2.5v14H14z",
    back10:
      "M12 4a8 8 0 1 1-8 8M12 4l2.6-2.4M12 4l2.6 2.4M9.4 10.3l1.5-1v6M15.2 9.3c.9 0 1.5 1.3 1.5 2.9s-.6 2.9-1.5 2.9-1.5-1.3-1.5-2.9.6-2.9 1.5-2.9z",
    fwd10:
      "M12 4a8 8 0 1 0 8 8M12 4L9.4 1.6M12 4L9.4 6.4M9.4 10.3l1.5-1v6M15.2 9.3c.9 0 1.5 1.3 1.5 2.9s-.6 2.9-1.5 2.9-1.5-1.3-1.5-2.9.6-2.9 1.5-2.9z",
    prev: "M6 5v14M18 5.8v12.4L8.5 12z",
    next: "M18 5v14M6 5.8v12.4L15.5 12z",
    volume: "M4 9.5h3.5L12 5.5v13l-4.5-4H4z M15.5 9a4 4 0 0 1 0 6 M18 6.5a7.5 7.5 0 0 1 0 11",
    muted: "M4 9.5h3.5L12 5.5v13l-4.5-4H4z M16 9.5l5 5M21 9.5l-5 5",
    full: "M4 9V4h5M15 4h5v5M20 15v5h-5M9 20H4v-5",
    unfull: "M9 4v5H4M20 9h-5V4M15 20v-5h5M4 15h5v5",
    pip: "M3 5h18v14H3z M12.5 12h6v5h-6z",
    subtitles: "M3.5 5.5h17v13h-17z M7 11h4M13.5 11h3.5M7 14.5h7M16.5 14.5h.5",
    gear: "M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z M12 9a3 3 0 1 0 0 6a3 3 0 0 0 0-6z",
    close: "M6 6l12 12M18 6L6 18",
    minimize: "M6 9l6 6 6-6",
    expand: "M14 4h6v6M20 4l-7 7M10 20H4v-6M4 20l7-7",
    keyboard: "M3 6.5h18v11H3z M7 10h.5M10.5 10h.5M14 10h.5M17 10h.5M7 13.5h.5M17 13.5h.5M9.5 13.5h5",
    info: "M12 3.5a8.5 8.5 0 1 0 0 17a8.5 8.5 0 0 0 0-17z M12 11v5.5M12 7.8v.2",
    right: "M9.5 6l6 6-6 6",
    left: "M14.5 6l-6 6 6 6",
    check: "M5 12.5l4.5 4.5L19 7.5",
    tv: "M3 7h18v13H3z M8 2l4 5 4-5",
    computer: "M4 4h16v12H4z M4 16l-2 4h20l-2-4",
    skip: "M4.5 6.5v11l7-5.5zM12.5 6.5v11l7-5.5z",
    alert: "M12 3.8L2.8 19.5h18.4z M12 9.8v4.6M12 17v.1",
    cast: "M3 9V5h18v14h-7M3 13a8 8 0 0 1 8 8M3 17a4 4 0 0 1 4 4M3 21h.1",
    retry: "M20 12a8 8 0 1 1-2.4-5.7M20 4v5h-5",
    restart: "M4 12a8 8 0 1 0 2.4-5.7M4 4v5h5",
    chapters: "M9 6h11M9 12h11M9 18h11M4.5 6h.5M4.5 12h.5M4.5 18h.5",
    search: "M15.5 15.5 20 20 M17 10.5a6.5 6.5 0 1 1-13 0 6.5 6.5 0 0 1 13 0",
    minus: "M6 12h12",
    plus: "M12 6v12M6 12h12",
    queue: "M4 6h12M4 11h12M4 16h6M14 13.5v7l6-3.5z",
  };
  const filled = new Set(["play", "pause"]);
  const pIcon = (name, cls = "") =>
    `<svg class="p-icon ${filled.has(name) ? "p-filled" : ""} ${cls}" viewBox="0 0 24 24" aria-hidden="true" focusable="false"><path d="${P_ICONS[name]}"/></svg>`;
  // The work's page uses these too.
  iconPaths.restart = P_ICONS.restart;
  iconPaths.play = P_ICONS.play;

  // The quality menu, from playback.md → Quality.
  const QUALITIES = [
    ["original", "Original", "The file as it is"],
    ["auto", "Automatic", "Adjusts to conditions"],
    ["30m", "30 Mbps 4K", 30, 2160],
    ["15m", "15 Mbps 4K", 15, 2160],
    ["20m", "20 Mbps 1080p", 20, 1080],
    ["12m", "12 Mbps 1080p", 12, 1080],
    ["8m", "8 Mbps 1080p", 8, 1080],
    ["4m", "4 Mbps 720p", 4, 720],
    ["2m", "2 Mbps 480p", 2, 480],
  ];
  const qLabel = (id) => QUALITIES.find((q) => q[0] === id)[1];
  const SPEEDS = [0.5, 0.75, 1, 1.25, 1.5, 1.75, 2];
  const speedLabel = (r) => (r === 1 ? "Normal" : `${r}×`);
  const SUB_SIZES = ["Small", "Medium", "Large", "Extra large"];
  const SUB_COLORS = [
    ["White", "var(--color-on-night)"],
    ["Yellow", "var(--color-sub-yellow)"],
    ["Spring", "var(--color-spring)"],
  ];
  const SUB_BACKS = ["None", "Shadow", "Box"];
  const CUES = [
    "Where were you when it started?",
    "I was here. I never left.",
    "Then you know what happens next.",
    "Not yet. Not until we hear from them.",
    "Keep your voice down.",
    "It’s already moving.",
  ];

  const fmt = (seconds) => {
    const s = Math.max(0, Math.round(seconds)),
      h = Math.floor(s / 3600),
      m = Math.floor((s % 3600) / 60),
      x = String(s % 60).padStart(2, "0");
    return h ? `${h}:${String(m).padStart(2, "0")}:${x}` : `${m}:${x}`;
  };
  const spoken = (seconds) => {
    const s = Math.max(0, Math.round(seconds)),
      h = Math.floor(s / 3600),
      m = Math.floor((s % 3600) / 60),
      x = s % 60;
    return [
      h && `${h} hour${h > 1 ? "s" : ""}`,
      m && `${m} minute${m > 1 ? "s" : ""}`,
      (x || (!h && !m)) && `${x} second${x !== 1 ? "s" : ""}`,
    ]
      .filter(Boolean)
      .join(" ");
  };
  const reduceMotion = () => matchMedia("(prefers-reduced-motion: reduce)").matches;

  // ---- What plays ----------------------------------------------------------
  function copyFor(resolution, range = "SDR") {
    if (resolution === "4K")
      return {
        resolution: "4K",
        lines: 2160,
        range,
        mbps: 52,
        video: `HEVC Main 10 · 3840×2160 · ${range}`,
        audioCodec: "Dolby TrueHD Atmos",
        audioTrack: "English · 7.1 · Dolby TrueHD Atmos",
        size: "58.2 GB",
        convertsVideo: range !== "SDR",
        convertsAudio: true,
      };
    if (range !== "SDR")
      return {
        resolution: "1080p",
        lines: 1080,
        range,
        mbps: 18,
        video: `HEVC Main 10 · 1920×1080 · ${range}`,
        audioCodec: "Dolby Digital Plus",
        audioTrack: "English · 5.1 · Dolby Digital Plus",
        size: "14.1 GB",
        convertsVideo: true,
        convertsAudio: true,
      };
    return {
      resolution: "1080p",
      lines: 1080,
      range: "SDR",
      mbps: 11,
      video: "H.264 High · 1920×1080 · SDR",
      audioTrack: "English · 5.1",
      size: "9.4 GB",
      convertsVideo: false,
      convertsAudio: false,
    };
  }
  // Works the server hasn't fetched details for yet have no picture.
  const rawIds = () => new Set([...serverSample.needsMatch, ...serverSample.noMetadata].map((x) => x.id));
  const rawPath = (id) => [...serverSample.needsMatch, ...serverSample.noMetadata].find((x) => x.id === id)?.path;
  function itemFor(parts) {
    const [, id, ...rest] = parts;
    const flags = rest.filter((p) => !/^\d+$/.test(p));
    const nums = rest.filter((p) => /^\d+$/.test(p)).map(Number);
    const mode = flags.find((f) => f === "resume" || f === "start") || "";
    const sample = (flags.find((f) => f.startsWith("state-")) || "").slice(6);
    const playlist = playlists.find((p) => "pl-" + p.id === flags.find((f) => f.startsWith("pl-")));
    const film = films.find((f) => f[0] === id);
    if (film) {
      const raw = rawIds().has(id);
      const minutes = filmCredits[id]?.minutes || 110;
      const duration = minutes * 60;
      const [status, resolution, range] = formats[id] || ["Unwatched", "1080p", "SDR"];
      const num = id.replace("film-", "");
      const at = playlist ? playlist.items.indexOf(id) : -1;
      const neighbour = (step) => {
        const other = playlist && playlist.items[at + step];
        if (!other) return null;
        const f = films.find((x) => x[0] === other);
        return {
          route: `#play/${other}/start/pl-${playlist.id}`,
          label: f[1],
          line: `In ${playlist.name}`,
          frame: `stills/${other.replace("film-", "")}.jpg`,
        };
      };
      const chapterCount = Math.max(8, Math.round(minutes / 12));
      return {
        kind: "film",
        id,
        key: id + (playlist ? `/start/pl-${playlist.id}` : ""),
        mode,
        sample,
        playlist,
        title: film[1],
        line: playlist ? `${playlist.name} · ${at + 1} of ${playlist.items.length}` : "",
        back: `#title/${id}`,
        backLabel: film[1],
        active: "library",
        duration,
        frame: raw ? null : id === featured[0] ? "tenet-still.jpg" : `stills/${num}.jpg`,
        fallback: raw ? null : providerBackdrops[id]?.src || "tenet-still.jpg",
        resumeAt: status === "In progress" ? Math.round((duration * resumePoint.percent) / 100) : 0,
        chapters: Array.from({ length: chapterCount }, (_, i) => ({
          at: Math.round(i === 0 ? 0 : duration * (i / chapterCount) + ((i % 3) - 1) * 70),
          name: `Chapter ${i + 1}`,
        })),
        intro: null,
        credits: Math.round(duration - Math.max(240, duration * 0.05)),
        next: neighbour(1),
        prev: neighbour(-1),
        copy: {
          ...copyFor(resolution, range),
          path:
            rawPath(id) ||
            `/volume1/media/Movies/${film[1].replace(/[:/]/g, "")} (${film[2]})/${film[1].replace(/[:/]/g, "")} (${film[2]}) - ${resolution === "4K" ? "2160p" : "1080p"}.mkv`,
        },
      };
    }
    const show = shows.find((s) => s.id === id);
    if (!show) return null;
    const extra = flags.find((f) => f.startsWith("extra-"));
    if (extra) {
      const [name, seconds, image] = show.extras[Number(extra.slice(6))] || show.extras[0];
      return {
        kind: "extra",
        id,
        key: `${id}/${extra}`,
        mode: "start",
        sample,
        title: show.title,
        line: name,
        back: `#show/${id}`,
        backLabel: show.title,
        active: "shows",
        duration: seconds,
        frame: image,
        fallback: show.backdrop.src,
        resumeAt: 0,
        chapters: [{ at: 0, name: name }],
        intro: null,
        credits: seconds,
        next: null,
        prev: null,
        copy: { ...copyFor("1080p", "SDR"), path: `/volume1/media/TV/${show.title}/Extras/${name}.mkv` },
      };
    }
    const season = nums[0] ?? showSummary(show).next?.season ?? 1;
    // A special plays on into the next special; the show's own run skips them.
    // Two episodes in one file are one entry, and an episode with no file is skipped.
    const order = (
      season === 0
        ? (show.seasons.find((s) => s.number === 0)?.episodes || []).map((ep) => ({
            season: 0,
            ep,
            state: episodeState(show, 0, ep),
          }))
        : showEpisodes(show)
    ).filter((e) => !e.ep[6]?.withPrev && !e.ep[6]?.missing && e.state.kind !== "upcoming");
    if (!order.length) return null;
    // A season alone starts at its first episode; the second of a pair plays the pair.
    const next = showSummary(show).next;
    let number = nums[1] ?? (nums[0] === undefined ? next?.ep[0] : undefined);
    if (
      number !== undefined &&
      show.seasons.find((s) => s.number === season)?.episodes.find((e) => e[0] === number)?.[6]?.withPrev
    )
      number -= 1;
    let index = order.findIndex((e) => e.season === season && e.ep[0] === number);
    // An episode that can't play here: the season's first that can, else the show's first.
    if (index < 0)
      index = Math.max(
        0,
        order.findIndex((e) => e.season === season),
      );
    const entry = order[index];
    const raw = rawIds().has(id) || show.raw;
    const [, name, minutes, , , still] = entry.ep;
    const duration = ((minutes || 45) + (pairedWith(show, entry.season, entry.ep)?.[2] || 0)) * 60;
    const backdrop = raw ? null : show.backdrop?.src || null;
    const neighbour = (step) => {
      const other = order[index + step];
      if (!other || other.state.kind === "upcoming") return null;
      return {
        route: `#play/${id}/${other.season}/${other.ep[0]}/start`,
        label: `${epCode(show, other.season, other.ep)} · ${titleOfEpisode(show, other.season, other.ep)}`,
        line: show.title,
        frame: other.ep[5] || backdrop,
      };
    };
    const [copyRes, copyRange] = (showCopies[id] || "1080p · SDR").split(" · ");
    const intro = [52, 52 + 78];
    return {
      kind: "episode",
      id,
      key: `${id}/${entry.season}/${entry.ep[0]}`,
      mode,
      sample,
      title: show.title,
      line: `${epCode(show, entry.season, entry.ep)} · ${name}${pairedWith(show, entry.season, entry.ep) ? " / " + pairedWith(show, entry.season, entry.ep)[1] : ""}`,
      back: `#show/${id}`,
      backLabel: show.title,
      active: "shows",
      duration,
      frame: still || backdrop,
      fallback: backdrop,
      resumeAt: entry.state.kind === "playing" ? Math.round((duration * entry.state.percent) / 100) : 0,
      chapters: [
        { at: 0, name: "Opening" },
        { at: intro[0], name: "Intro" },
        { at: intro[1], name: "Part one" },
        { at: Math.round(duration * 0.38), name: "Part two" },
        { at: Math.round(duration * 0.7), name: "Part three" },
        { at: duration - 95, name: "Credits" },
      ],
      intro,
      credits: duration - 95,
      next: neighbour(1),
      prev: neighbour(-1),
      copy: {
        ...copyFor(copyRes === "4K" ? "4K" : "1080p", copyRange || "SDR"),
        path:
          (rawPath(id) &&
            `${rawPath(id)}/${rawPath(id).split("/").pop()}.S01E${String(entry.ep[0]).padStart(2, "0")}.mkv`) ||
          `/volume1/media/TV/${show.title}/Season ${String(entry.season).padStart(2, "0")}/${show.title} - S${String(entry.season).padStart(2, "0")}E${String(entry.ep[0]).padStart(2, "0")}${pairedWith(show, entry.season, entry.ep) ? "-E" + String(pairedWith(show, entry.season, entry.ep)[0]).padStart(2, "0") : ""}.mkv`,
      },
    };
  }
  function offered(copy) {
    return QUALITIES.filter(
      ([id, , mbps, lines]) => id === "original" || id === "auto" || lines < copy.lines || mbps <= copy.mbps * 0.8,
    );
  }

  // ---- State ---------------------------------------------------------------
  const P = {
    item: null,
    open: false,
    mini: false,
    time: 0,
    playing: false,
    rate: 1,
    volume: 70,
    muted: false,
    quality: "auto",
    autoAt: "original",
    lastStep: null,
    steppedTo: new Set(),
    audio: 0,
    sub: 0,
    lastSub: 1,
    subSize: "Medium",
    subColor: "White",
    subBack: "Shadow",
    subOffset: 0,
    state: "idle",
    error: null,
    pip: false,
    upNext: null,
    stayed: false,
    hideTimer: 0,
    idle: false,
    panel: null,
    returnTo: "#home",
    hold: false,
  };
  let lastPage = null;
  const root = document.createElement("section");
  root.id = "player";
  root.className = "player";
  root.hidden = true;
  root.setAttribute("aria-label", "Player");
  document.body.append(root);

  function audioTracks(item) {
    return item.copy.convertsAudio
      ? [item.copy.audioTrack, "English · Stereo · Commentary", "French · 5.1", "Spanish · 5.1"]
      : [item.copy.audioTrack, "English · Stereo · Audio description", "Spanish · Stereo"];
  }
  const SUB_TRACKS = ["Off", "English", "English · SDH", "English · Forced", "Spanish", "French"];

  // ---- Markup --------------------------------------------------------------
  // The picture, or for a work without one yet, its parsed title on night.
  function frameArt(it) {
    if (it.frame)
      return `<img alt="" src="${it.frame}" onerror="this.onerror=null;${it.fallback ? `this.src='${it.fallback}'` : `this.remove()`}">`;
    return `<span class="p-noframe" aria-hidden="true"><svg class="p-icon" viewBox="0 0 24 24"><path d="${movieIcon}"/></svg><span>${escapeText(it.kind === "episode" ? it.line : it.title)}</span></span>`;
  }
  function build() {
    const it = P.item;
    // Played from a download, with no server (downloads.js): the stored file
    // as it is. Quality, How it plays and the queue are the server's, so
    // they're not here; audio and subtitles are those downloaded with it.
    const off = /^offline/.test(it.sample);
    const offQ = (off && window.boshDownloadQuality?.(it.key)) || "720p";
    // A download's audio is always stereo AAC, in the language chosen.
    const tracks = off ? [audioTracks(it)[0].split(" · ")[0] + " · Stereo"] : audioTracks(it);
    const subTracks = off ? SUB_TRACKS.slice(0, 2) : SUB_TRACKS;
    // Only what was downloaded can be chosen, C included.
    if (off) {
      P.audio = 0;
      P.sub = Math.min(P.sub, 1);
      P.lastSub = 1;
    }
    const quality = offered(it.copy);
    const radios = (name, list, current, label = (x) => x, hint = () => "") =>
      list
        .map(
          (value, i) =>
            `<label class="p-option"><input type="radio" name="${name}" value="${i}" ${i === current ? "checked" : ""}><span class="p-option-mark">${pIcon("check")}</span><span>${label(value)}${hint(value) ? `<small>${hint(value)}</small>` : ""}</span></label>`,
        )
        .join("");
    root.innerHTML = `
  <div class="p-frame">${frameArt(it)}
    <p class="p-cue" aria-hidden="true"></p>
    <p class="p-pip-note" hidden>${pIcon("pip")}Playing in picture in picture</p>
  </div>
  <div class="p-scrim" aria-hidden="true"></div>
  <div class="p-spinner" aria-hidden="true" hidden><svg viewBox="0 0 48 48"><circle cx="24" cy="24" r="20"/></svg></div>
  <div class="p-top">
    <button class="p-button" data-p="leave" aria-label="Leave the player (it keeps playing)" title="Leave the player">${pIcon("minimize")}</button>
    <div class="p-titles"><h1 id="p-title"${titleLangOf(it.id)}>${titleText(it.id, escapeText(it.title))}</h1>${it.line ? `<p>${escapeText(it.line)}</p>` : ""}</div>
    ${off ? "" : `<button class="p-button p-castbtn" data-p="panel-cast" aria-label="Watch on another device" title="Watch on another device" aria-expanded="false" aria-controls="p-cast">${pIcon("cast")}</button>`}
    <button class="p-button" data-p="help" aria-label="Keyboard shortcuts" title="Keyboard shortcuts (?)">${pIcon("keyboard")}</button>
    <button class="p-button" data-p="close" aria-label="Stop and close the player" title="Stop and close">${pIcon("close")}</button>
  </div>
  <div class="p-center">
    <button class="p-button p-skip-step" data-p="back10" aria-label="Back 10 seconds" title="Back 10 seconds (J)">${pIcon("back10")}</button>
    <button class="p-button p-big" data-p="toggle" aria-label="Play">${pIcon("play")}</button>
    <button class="p-button p-skip-step" data-p="fwd10" aria-label="Forward 10 seconds" title="Forward 10 seconds (L)">${pIcon("fwd10")}</button>
  </div>
  <div class="p-cornered">
    <div class="p-notice" hidden></div>
    <div class="p-notice p-kept" role="status" hidden><p>${pIcon("queue")}<span>Your queue from earlier is still here: <strong class="p-kept-count"></strong>.</span></p><span class="p-kept-actions"><button class="p-link" data-p="kept-open">Show it</button><button class="p-link" data-p="kept-clear">Clear it</button></span></div>
    <button class="p-pill" data-p="skip-intro" hidden>${pIcon("skip")}Skip intro</button>
    <button class="p-pill" data-p="next-now" hidden>${pIcon("next")}Next episode</button>
    <section class="p-upnext" aria-labelledby="p-upnext-title" hidden>
      <img alt="" src="">
      <div class="p-upnext-text"><h2 id="p-upnext-title"></h2><p class="p-upnext-count"></p></div>
      <div class="p-upnext-actions">
        <button class="p-action" data-p="next-now"><span class="p-ring" aria-hidden="true"><svg viewBox="0 0 36 36"><circle class="p-ring-track" cx="18" cy="18" r="16"/><circle cx="18" cy="18" r="16"/></svg>${pIcon("play")}</span>Play now</button>
        <button class="p-quiet" data-p="stay">Stay</button>
        ${off ? "" : `<button class="p-quiet" data-p="queue-from-card">${pIcon("queue")}Queue</button>`}
      </div>
    </section>
  </div>
  <div class="p-bottom">
    <div class="p-seek">
      <span class="p-time p-elapsed">0:00</span>
      <div class="p-bar" role="slider" tabindex="0" aria-label="Seek" aria-valuemin="0" aria-valuemax="${it.duration}" aria-valuenow="0">
        <div class="p-track"><span class="p-buffered"></span><span class="p-played"></span>
          ${it.intro ? `<span class="p-range" style="left:${(it.intro[0] / it.duration) * 100}%;width:${((it.intro[1] - it.intro[0]) / it.duration) * 100}%"></span>` : ""}
          ${it.credits < it.duration ? `<span class="p-range p-range-credits" style="left:${(it.credits / it.duration) * 100}%;width:${((it.duration - it.credits) / it.duration) * 100}%"></span>` : ""}
          ${it.chapters
            .slice(1)
            .map((c) => `<span class="p-tick" style="left:${(c.at / it.duration) * 100}%"></span>`)
            .join("")}
        </div>
        <span class="p-thumb"></span>
      </div>
      <span class="p-time p-total">${fmt(it.duration)}</span>
      <div class="p-preview" aria-hidden="true" hidden><span class="p-preview-art">${it.frame ? `<img alt="" src="${it.frame}" onerror="this.onerror=null;this.src='${it.fallback || ""}'">` : ""}</span><strong></strong><small></small></div>
    </div>
    <div class="p-controls">
      <div class="p-group">
        ${it.prev ? `<button class="p-button" data-p="prev" aria-label="Previous: ${escapeText(it.prev.label)}" title="Previous (Shift+N)">${pIcon("prev")}</button>` : ""}
        <button class="p-button p-play" data-p="toggle" aria-label="Play" title="Play (K)">${pIcon("play")}</button>
        <button class="p-button p-step" data-p="back10" aria-label="Back 10 seconds" title="Back 10 seconds (J)">${pIcon("back10")}</button>
        <button class="p-button p-step" data-p="fwd10" aria-label="Forward 10 seconds" title="Forward 10 seconds (L)">${pIcon("fwd10")}</button>
        <button class="p-button" data-p="next" aria-label="Next" title="Next (N)" hidden>${pIcon("next")}</button>
        <div class="p-volume">
          <button class="p-button" data-p="mute" aria-label="Mute" title="Mute (M)">${pIcon("volume")}</button>
          <input type="range" min="0" max="100" step="5" value="${P.volume}" aria-label="Volume">
        </div>
        <p class="p-time-inline"><span class="p-elapsed">0:00</span> / <span>${fmt(it.duration)}</span></p>
      </div>
      <div class="p-group">
        ${off ? `<p class="p-mode is-offline"><span>Downloaded · ${offQ}</span></p>` : '<button class="p-mode" data-p="mode" aria-label="How it plays" title="How it plays" aria-expanded="false" aria-controls="p-details"><span></span></button>'}
        <button class="p-button" data-p="panel-tracks" aria-label="Audio and subtitles" title="Audio and subtitles" aria-expanded="false" aria-controls="p-tracks">${pIcon("subtitles")}</button>
        <button class="p-button" data-p="panel-settings" aria-label="${off ? "Settings: speed and chapters" : "Settings: quality, speed, chapters and details"}" title="Settings" aria-expanded="false" aria-controls="p-settings">${pIcon("gear")}</button>
        <button class="p-button p-qbtn" data-p="queue"${off ? " hidden" : ""} aria-label="Queue" title="Queue (Q)" aria-expanded="false" aria-controls="p-queue">${pIcon("queue")}<span class="p-qcount" aria-hidden="true" hidden></span></button>
        <button class="p-button p-pip" data-p="pip" aria-label="Picture in picture" aria-pressed="false" title="Picture in picture">${pIcon("pip")}</button>
        <button class="p-button" data-p="full" aria-label="Full screen" title="Full screen (F)">${pIcon("full")}</button>
      </div>
    </div>
  </div>

  <div class="p-panel" id="p-tracks" role="dialog" aria-label="Audio and subtitles" hidden>
    <div class="p-view" data-view="main">
      <div class="p-view-head p-sheet-head"><h2>Audio and subtitles</h2><button class="p-quiet p-done" data-p="panel-close">Done</button></div>
      <div class="p-columns">
        <fieldset class="p-list"><legend>Audio</legend>${radios("p-audio", tracks, P.audio)}</fieldset>
        <fieldset class="p-list"><legend>Subtitles</legend>${radios("p-sub", subTracks, P.sub)}</fieldset>
      </div>${off ? '<p class="p-hint">Only the audio and subtitles downloaded with it.</p>' : ""}
      <div class="p-rows">
        <button class="p-row" data-goto="style">Subtitle style<span class="p-value" data-value="style"></span>${pIcon("right")}</button>
        <button class="p-row" data-goto="timing">Subtitle timing<span class="p-value" data-value="timing"></span>${pIcon("right")}</button>
      </div>
    </div>
    <div class="p-view" data-view="style" hidden>
      <div class="p-view-head"><button class="p-button" data-goto="main" aria-label="Back to audio and subtitles">${pIcon("left")}</button><h2>Subtitle style</h2></div>
      <p class="p-sample"><span>The quick brown fox, as subtitles will look.</span></p>
      <fieldset class="p-list p-inline"><legend>Size</legend>${radios("p-sub-size", SUB_SIZES, SUB_SIZES.indexOf(P.subSize))}</fieldset>
      <fieldset class="p-list p-inline"><legend>Color</legend>${radios(
        "p-sub-color",
        SUB_COLORS.map((c) => c[0]),
        SUB_COLORS.findIndex((c) => c[0] === P.subColor),
        (name) => `<i class="p-swatch" style="background:${SUB_COLORS.find((c) => c[0] === name)[1]}"></i>${name}`,
      )}</fieldset>
      <fieldset class="p-list p-inline"><legend>Background</legend>${radios("p-sub-back", SUB_BACKS, SUB_BACKS.indexOf(P.subBack))}</fieldset>
    </div>
    <div class="p-view" data-view="timing" hidden>
      <div class="p-view-head"><button class="p-button" data-goto="main" aria-label="Back to audio and subtitles">${pIcon("left")}</button><h2>Subtitle timing</h2></div>
      <p class="p-hint">If subtitles show before the line is spoken, make them later; if after, earlier.</p>
      <div class="p-stepper">
        <button class="p-button" data-p="sub-earlier" aria-label="Subtitles 0.5 seconds earlier">${pIcon("minus")}</button>
        <output class="p-offset" aria-live="polite"></output>
        <button class="p-button" data-p="sub-later" aria-label="Subtitles 0.5 seconds later">${pIcon("plus")}</button>
      </div>
      <button class="p-quiet p-reset" data-p="sub-reset">Reset to the file’s timing</button>
    </div>
  </div>

  <div class="p-panel" id="p-settings" role="dialog" aria-label="Settings" hidden>
    <div class="p-view" data-view="main">
      <div class="p-view-head p-sheet-head"><h2>Settings</h2><button class="p-quiet p-done" data-p="panel-close">Done</button></div>
      <div class="p-rows">
        ${off ? `<p class="p-row is-fixed">Quality<span class="p-value">${offQ}, as downloaded</span></p>` : `<button class="p-row" data-goto="quality">Quality<span class="p-value" data-value="quality"></span>${pIcon("right")}</button>`}
        <button class="p-row" data-goto="speed">Playback speed<span class="p-value" data-value="speed"></span>${pIcon("right")}</button>
        <button class="p-row" data-goto="chapters">Chapters<span class="p-value" data-value="chapter"></span>${pIcon("right")}</button>
        ${off ? "" : `<button class="p-row" data-p="details">${pIcon("info")}How it plays<span class="p-value">Details</span></button>`}
        ${off && !new URLSearchParams(location.search).has("offline") && !window.boshServerLost?.() ? `<button class="p-row" data-p="stream-instead">Stream instead</button>` : ""}
      </div>
    </div>
    <div class="p-view" data-view="quality" hidden>
      <div class="p-view-head"><button class="p-button" data-goto="main" aria-label="Back to settings">${pIcon("left")}</button><h2>Quality</h2></div>
      <fieldset class="p-list"><legend class="p-sr">Quality</legend>${quality.map(([id, label, note]) => `<label class="p-option"><input type="radio" name="p-quality" value="${id}" ${id === P.quality ? "checked" : ""}><span class="p-option-mark">${pIcon("check")}</span><span><span class="p-qlabel" data-q="${id}">${label}</span>${typeof note === "string" ? `<small>${note}${id === "original" ? ` · ${it.copy.mbps} Mbps ${it.copy.resolution}` : ""}</small>` : ""}</span></label>`).join("")}</fieldset>
      <p class="p-hint">Only the qualities that make this copy smaller are offered.</p>
    </div>
    <div class="p-view" data-view="speed" hidden>
      <div class="p-view-head"><button class="p-button" data-goto="main" aria-label="Back to settings">${pIcon("left")}</button><h2>Playback speed</h2></div>
      <fieldset class="p-list"><legend class="p-sr">Playback speed</legend>${radios("p-speed", SPEEDS, SPEEDS.indexOf(P.rate), speedLabel)}</fieldset>
    </div>
    <div class="p-view" data-view="chapters" hidden>
      <div class="p-view-head"><button class="p-button" data-goto="main" aria-label="Back to settings">${pIcon("left")}</button><h2>Chapters</h2></div>
      <ol class="p-chapters">${it.chapters.map((c, i) => `<li><button class="p-chapter" data-chapter="${i}"><span class="p-chapter-art">${it.frame ? `<img alt="" src="${it.frame}" style="object-position:${(i * 37) % 100}% 50%" onerror="this.onerror=null;this.src='${it.fallback || ""}'">` : ""}</span><span><strong>${escapeText(c.name)}</strong><small>${fmt(c.at)}</small></span></button></li>`).join("")}</ol>
    </div>
  </div>

  ${off ? "" : '<div class="p-panel p-castpanel" id="p-cast" role="dialog" aria-labelledby="p-cast-h" hidden></div>'}

  <aside class="p-queue" id="p-queue" aria-labelledby="p-queue-title" data-q-target="here" hidden></aside>

  <aside class="p-details" id="p-details" aria-labelledby="p-details-title" hidden>
    <div class="p-view-head"><h2 id="p-details-title">How it plays</h2><button class="p-button" data-p="details-close" aria-label="Close details">${pIcon("close")}</button></div>
    <div class="p-details-body"></div>
  </aside>

  <div class="p-help" role="dialog" aria-modal="true" aria-labelledby="p-help-title" hidden>
    <div class="p-help-card">
      <div class="p-view-head"><h2 id="p-help-title">Keyboard shortcuts</h2><button class="p-button" data-p="help-close" aria-label="Close keyboard shortcuts">${pIcon("close")}</button></div>
      <dl class="p-keys">
        ${[
          ["<kbd>Space</kbd> or <kbd>K</kbd>", "Play or pause"],
          ["<kbd>J</kbd> and <kbd>L</kbd>", "Back or forward 10 seconds"],
          ["<kbd>Left</kbd> and <kbd>Right</kbd> arrows", "Back or forward 5 seconds"],
          ["<kbd>Up</kbd> and <kbd>Down</kbd> arrows", "Volume up or down"],
          ["<kbd>F</kbd>", "Full screen"],
          ["<kbd>M</kbd>", "Mute"],
          ["<kbd>C</kbd>", "Subtitles on or off"],
          ["<kbd>Q</kbd>", "The queue"],
          ["<kbd>N</kbd>", "Next"],
          ["<kbd>Shift</kbd>+<kbd>N</kbd>", "Previous"],
          ["<kbd>&lt;</kbd> and <kbd>&gt;</kbd>", "Slower or faster"],
          ["<kbd>0</kbd> to <kbd>9</kbd>", "Jump to a tenth of the way: 3 is 30%"],
          ["<kbd>?</kbd>", "These shortcuts"],
          ["<kbd>Esc</kbd>", "Close a menu, or leave the player"],
        ]
          .map(([k, d]) => `<div><dt>${k}</dt><dd>${d}</dd></div>`)
          .join("")}
      </dl>
    </div>
  </div>

  <div class="p-overlay" hidden></div>

  <div class="p-mini-bar">
    <button class="p-mini-open" data-p="expand"><span class="p-sr">Open the player: </span><strong${titleLangOf(it.id)}>${titleText(it.id, escapeText(it.title))}</strong>${it.line ? `<small>${escapeText(it.line)}</small>` : ""}<small class="p-mini-said" hidden></small></button>
    <button class="p-button" data-p="toggle" aria-label="Play">${pIcon("play")}</button>
    <button class="p-button p-mini-expand" data-p="expand" aria-label="Open the player" title="Open the player">${pIcon("expand")}</button>
    <button class="p-button" data-p="close" aria-label="Stop and close the player" title="Stop and close">${pIcon("close")}</button>
    <span class="p-mini-progress" aria-hidden="true"><span></span></span>
  </div>

  <p class="p-sr" aria-live="polite" data-live></p>
  <p class="p-sr" role="alert" data-alert></p>`;
    const q = root.querySelector("#p-queue");
    q.addEventListener("queue-said", (e) => {
      P.qNote = e.detail.note ? e.detail : null;
      drawQueue(e.detail.focus);
      const say = e.detail.note || e.detail.say;
      if (say) announce(say);
    });
    q.addEventListener("queue-play", (e) => {
      const entry = BQ.list("here").find((x) => x.id === e.detail.id);
      if (!entry) return;
      BQ.remove("here", entry.id);
      BQ.fromQueue = true;
      BQ.autoRun = 0;
      playNext(BQ.info(entry.spec).route);
    });
    root.querySelector(".p-volume input").oninput = (e) => {
      P.volume = Number(e.target.value);
      P.muted = P.volume === 0;
      sync();
    };
  }

  // ---- Updating ------------------------------------------------------------
  const $ = (s) => root.querySelector(s);
  const $$ = (s) => root.querySelectorAll(s);
  function announce(text) {
    const live = $("[data-live]");
    if (!live) return;
    live.textContent = "";
    setTimeout(() => {
      live.textContent = text;
    }, 60);
  }
  function chapterAt(t) {
    const cs = P.item.chapters;
    let c = cs[0];
    for (const x of cs) if (x.at <= t) c = x;
    return c;
  }
  // What's at a time on the seek bar: "Intro", "Credits", the chapter by
  // its name or its place, or the intro and a chapter the file names that
  // isn't the marker's own: one starting within 10 s of it, or named for it
  // ("Intro", "End Credits"). One chapter only numbered: none.
  function placeName(t, join) {
    const it = P.item;
    const intro = it.intro && t >= it.intro[0] && t < it.intro[1];
    const credits = !intro && it.credits < it.duration && t >= it.credits;
    const start = intro ? it.intro[0] : credits ? it.credits : null;
    const c = chapterAt(t);
    const numbered = /^(chapter\s*)?\d+$/i.test(c.name.trim());
    let chapter = numbered && it.chapters.length < 2 ? null : c.name;
    const own = intro ? /intro/i : /credits/i;
    if (start !== null && (numbered || Math.abs(c.at - start) <= 10 || own.test(c.name))) chapter = null;
    return [intro ? "Intro" : credits ? "Credits" : null, chapter].filter(Boolean).join(join) || null;
  }
  function playingQuality() {
    if (P.quality === "auto") return P.autoAt;
    return P.quality;
  }
  function qualityValue() {
    return P.quality === "auto" ? `Automatic · ${qLabel(P.autoAt)}` : qLabel(P.quality);
  }

  function sync() {
    if (!P.item || !root.firstElementChild) return;
    const it = P.item,
      pct = it.duration ? (P.time / it.duration) * 100 : 0;
    root.classList.toggle("mini", P.mini);
    if (P.mini) root.removeAttribute("role");
    else root.setAttribute("role", "main");
    root.classList.toggle("is-paused", !P.playing);
    root.classList.toggle(
      "is-blocked",
      ["ask", "error", "starting", "converting", "moving", "ended"].includes(P.state),
    );
    root.classList.toggle("p-idle", P.idle && !P.mini);
    // Play and pause
    $$('[data-p="toggle"]').forEach((b) => {
      const going = P.playing || P.state === "converting";
      const label = going ? "Pause" : "Play";
      b.setAttribute("aria-label", label);
      if (b.classList.contains("p-play")) b.title = `${label} (K)`;
      b.innerHTML = pIcon(going ? "pause" : "play");
    });
    // The small player's does nothing until it starts.
    $('.p-mini-bar [data-p="toggle"]').setAttribute("aria-disabled", String(P.state === "starting"));
    // Seek bar
    const bar = $(".p-bar");
    bar.setAttribute("aria-valuenow", Math.round(P.time));
    const place = placeName(P.time, ", ");
    bar.setAttribute("aria-valuetext", `${spoken(P.time)} of ${spoken(it.duration)}${place ? `, ${place}` : ""}`);
    $(".p-played").style.width = pct + "%";
    $(".p-buffered").style.width =
      Math.min(100, pct + (P.state === "buffering" ? 0.2 : (100 * 40) / it.duration)) + "%";
    $(".p-thumb").style.left = pct + "%";
    $$(".p-elapsed").forEach((e) => {
      e.textContent = fmt(P.time);
    });
    $(".p-mini-progress span").style.width = pct + "%";
    // Volume
    const mute = $('[data-p="mute"]'),
      quiet = P.muted || P.volume === 0;
    mute.innerHTML = pIcon(quiet ? "muted" : "volume");
    mute.setAttribute("aria-label", quiet ? "Unmute" : "Mute");
    const range = $(".p-volume input");
    range.value = quiet ? 0 : P.volume;
    range.setAttribute("aria-valuetext", quiet ? "Muted" : `${P.volume}%`);
    // Full screen and PiP
    const full = $('[data-p="full"]'),
      isFull = Boolean(document.fullscreenElement);
    full.innerHTML = pIcon(isFull ? "unfull" : "full");
    full.setAttribute("aria-label", isFull ? "Exit full screen" : "Full screen");
    $('[data-p="pip"]').setAttribute("aria-pressed", String(P.pip));
    $(".p-pip-note").hidden = !P.pip;
    // Spinner
    $(".p-spinner").hidden = !(P.state === "buffering");
    // Subtitles on the frame
    const cue = $(".p-cue");
    cue.hidden = P.sub === 0 || P.pip || (P.state !== "playing" && P.state !== "buffering");
    cue.textContent = P.sub === 3 ? "" : CUES[Math.floor(P.time / 4) % CUES.length];
    if (P.sub === 3) cue.hidden = true;
    cue.dataset.size = P.subSize;
    cue.dataset.back = P.subBack;
    cue.style.color = SUB_COLORS.find((c) => c[0] === P.subColor)[1];
    const sample = $(".p-sample span");
    sample.dataset.size = P.subSize;
    sample.dataset.back = P.subBack;
    sample.style.color = SUB_COLORS.find((c) => c[0] === P.subColor)[1];
    $(".p-sample").dataset.back = P.subBack;
    cue.parentElement.dataset.back = P.subBack;
    // Menu values
    const values = {
      quality: qualityValue(),
      speed: speedLabel(P.rate),
      chapter: chapterAt(P.time).name,
      style: `${P.subSize}, ${P.subColor.toLowerCase()}`,
      timing: P.subOffset ? `${P.subOffset > 0 ? "+" : "−"}${Math.abs(P.subOffset).toFixed(1)} s` : "As in the file",
    };
    $$("[data-value]").forEach((v) => {
      v.textContent = values[v.dataset.value];
    });
    const autoLabel = $('.p-qlabel[data-q="auto"]');
    if (autoLabel) autoLabel.textContent = P.quality === "auto" ? `Automatic · ${qLabel(P.autoAt)}` : "Automatic";
    $(".p-offset").value = P.subOffset
      ? `${P.subOffset > 0 ? "+" : "−"}${Math.abs(P.subOffset).toFixed(1)} s`
      : "0.0 s";
    // Markers
    const live = P.state === "playing" || P.state === "buffering";
    $('[data-p="skip-intro"]').hidden = !(live && it.intro && P.time >= it.intro[0] && P.time < it.intro[1] - 1);
    // What comes next is the queue's: Up next's first, else the show's or playlist's next.
    const nx = nextUp(),
      counting = BQ.autoplay && !stillAsk();
    const nextBtn = $('[data-p="next"]');
    nextBtn.hidden = !nx;
    if (nx) nextBtn.setAttribute("aria-label", `Next: ${nextLabel(nx)}`);
    const count = BQ.list("here").length,
      qb = $(".p-qcount");
    qb.hidden = !count;
    qb.textContent = count;
    $('[data-p="queue"]').setAttribute("aria-label", count ? `Queue, ${count} up next` : "Queue");
    const inCredits = live && nx && P.time >= it.credits;
    $(".p-upnext").hidden = !(inCredits && !P.stayed);
    const pill = $('.p-cornered [data-p="next-now"].p-pill');
    pill.hidden = !(inCredits && P.stayed);
    if (nx) pill.lastChild.textContent = nx.kind === "episode" && !nx.entry ? "Next episode" : "Next";
    if (inCredits && !P.stayed) {
      const left = Math.max(0, Math.ceil(P.upNext ?? 10));
      const art = $(".p-upnext img");
      if (nx.frame) {
        art.hidden = false;
        if (art.getAttribute("src") !== nx.frame) {
          art.onerror = () => {
            art.onerror = null;
            if (nx.fallback) art.src = nx.fallback;
          };
          art.src = nx.frame;
        }
      } else art.hidden = true;
      $(".p-upnext").classList.toggle("is-waiting", !counting);
      $(".p-upnext").classList.toggle("is-asking", stillAsk());
      $("#p-upnext-title").textContent = stillAsk() ? "Still watching?" : nextLabel(nx);
      $(".p-upnext-count").textContent = stillAsk()
        ? `Next: ${nextLabel(nx)}`
        : !counting
          ? `${nx.from}. Autoplay is off.`
          : P.playing
            ? `${nx.from} · in ${left} s`
            : `${nx.from} · paused`;
      $('.p-upnext [data-p="next-now"]').lastChild.textContent = stillAsk()
        ? "Keep watching"
        : counting
          ? "Play now"
          : "Play";
      $('.p-upnext [data-p="stay"]').textContent = counting ? "Stay" : "Not now";
      $(".p-ring").style.setProperty("--left", String((P.upNext ?? 10) / 10));
    }
    if (!$(".p-details").hidden) details();
    modeBadge();
    const bar2 = $(".p-bar");
    if (document.activeElement === bar2 && !bar2.classList.contains("dragging")) {
      const r = bar2.getBoundingClientRect();
      if (r.width) previewAt(r.left + (r.width * P.time) / it.duration);
    }
  }

  // The overlay: the resume question, starting, errors, the end.
  function overlay() {
    const o = $(".p-overlay"),
      it = P.item;
    const back = `<button class="p-quiet" data-p="leave-to-work"><span>Back to <bdi${titleLangOf(it.id)}>${escapeText(it.backLabel)}</bdi></span></button>`;
    let html = "";
    if (P.state === "ask") {
      html = `<div class="p-card"><h2 id="p-overlay-title">Resume ${escapeText(it.kind === "episode" ? it.line : it.title)}?</h2>
      <p>You stopped at ${fmt(it.resumeAt)}, with ${spoken(it.duration - it.resumeAt).replace(/ \d+ seconds?$/, "")} left.</p>
      <div class="p-card-actions"><button class="p-action" data-p="resume">${pIcon("play")}Resume from ${fmt(it.resumeAt)}</button><button class="p-quiet" data-p="start-over">${pIcon("restart")}Start over</button></div></div>`;
    } else if (P.state === "starting" || P.state === "converting") {
      html = `<div class="p-card p-starting" role="status"><svg class="p-card-spinner" viewBox="0 0 48 48" aria-hidden="true"><circle cx="24" cy="24" r="20"/></svg>
      <h2 id="p-overlay-title">Starting <bdi${titleLangOf(it.id)}>${escapeText(it.kind === "episode" ? it.line : it.title)}</bdi></h2>
      <p>${P.state === "converting" ? "Converting the video for this browser. This takes a few seconds." : "Asking the server how this plays here…"}</p>
      <div class="p-card-actions">${P.state === "converting" ? `<button class="p-action" data-p="pause-start">${pIcon("pause")}Pause</button>` : ""}${back.replace("Back to", "Cancel and go back to")}</div></div>`;
    } else if (P.state === "moving") {
      html = `<div class="p-card p-starting" role="status"><svg class="p-card-spinner" viewBox="0 0 48 48" aria-hidden="true"><circle cx="24" cy="24" r="20"/></svg>
      <h2 id="p-overlay-title">Starting <bdi${titleLangOf(it.id)}>${escapeText(it.title)}</bdi> on ${escapeText(destinationName(P.movingTo))}</h2>
      <p>It goes on from ${fmt(P.time)} there. It’s paused here until then.</p>
      <div class="p-card-actions"><button class="p-action" data-p="keep-here">${pIcon("play")}Keep watching here</button></div></div>`;
    } else if (P.state === "error") {
      const e = P.error;
      html = `<div class="p-card p-error"><span class="p-error-mark${P.errorKind === "unavailable" ? " is-trouble" : ""}">${pIcon(P.errorKind === "unavailable" ? "offline" : "alert")}</span><h2 id="p-overlay-title">${e.title}</h2><p>${e.message}</p>
      ${e.who ? `<p class="p-who">${e.who}</p>` : ""}
      <div class="p-card-actions">${e.actions || ""}${e.retry ? `<button class="p-action" data-p="retry">${pIcon("retry")}${e.retry}</button>` : ""}${back}</div></div>`;
    } else if (P.state === "ended") {
      html = `<div class="p-card"><h2 id="p-overlay-title">You’ve finished ${escapeText(it.kind === "episode" ? it.line : it.title)}</h2><p>It’s marked as watched.</p>
      <div class="p-card-actions">${nextUp() ? `<button class="p-action" data-p="next-now">${pIcon("play")}Play ${escapeText(nextLabel(nextUp()))}</button><button class="p-quiet" data-p="start-over">${pIcon("restart")}Play again</button>` : `<button class="p-action" data-p="start-over">${pIcon("restart")}Play again</button>`}${back}</div></div>`;
    }
    o.hidden = !html;
    o.innerHTML = html;
    // Small, it has no room for the card: a line under the title says so.
    miniSaid(P.state === "moving" ? `Starting on ${destinationName(P.movingTo)}` : "");
    const castBtn = $(".p-castbtn");
    if (castBtn) castBtn.hidden = !["playing", "buffering"].includes(P.state);
    if (html) o.setAttribute("aria-labelledby", "p-overlay-title");
    else o.removeAttribute("aria-labelledby");
  }

  function miniSaid(text) {
    const said = $(".p-mini-said");
    said.textContent = text;
    said.hidden = !text;
    const line = $(".p-mini-open small:not(.p-mini-said)");
    if (line) line.hidden = !!text;
  }

  // ---- Playing on a device ---------------------------------------------------
  // The cast button's panel: This browser, then each device, in the cast menu's
  // order, without the browsers it folds under More.
  function drawCast() {
    $("#p-cast").innerHTML = `<div class="p-view" data-view="main">
      <div class="p-view-head p-sheet-head"><h2 id="p-cast-h">Watch ${escapeText(P.item.title)} on</h2><button class="p-quiet p-done" data-p="panel-close">Done</button></div>
      <p class="p-hint">It goes on from the same place there, with the same audio and subtitles.</p>
      <div class="p-rows">
        <button class="p-row" data-cast-to="here" aria-pressed="true">${pIcon("computer")}<span>This browser<small>Playing here</small></span>${pIcon("check", "p-castcheck")}</button>
        ${window.playGroups.shortcuts()}
        ${castMenuOrder()
          .map((i) => {
            const [name, kind, type] = devices[i];
            return `<button class="p-row" data-cast-to="${i}" aria-pressed="false">${pIcon(type === "TV" ? "tv" : "computer")}<span>${escapeText(name)}<small>${kind}${castMenuPlaying(i)}</small></span></button>`;
          })
          .join("")}
      </div></div>`;
  }
  // What plays goes on there from where it is, paused here until the device
  // plays it. A film moved shows its page, which says where it plays.
  let moveTimer = null;
  function moveTo(i, hold) {
    closePanels(false);
    closeQueue(false);
    closeDetails();
    selectedDevice = i;
    P.movingTo = i;
    P.state = "moving";
    P.playing = false;
    updateDevices();
    overlay();
    sync();
    if (P.open) focusPlayer();
    clearTimeout(moveTimer);
    if (hold) return;
    moveTimer = setTimeout(() => {
      if (P.state !== "moving") return;
      const spec = P.item.key;
      window.boshStopHere();
      castPlay(spec, i, false);
      BQ.moveTo("here", i);
    }, 1600);
  }
  // It stays here: the device didn't play it, or Keep watching here.
  function stayHere(why) {
    clearTimeout(moveTimer);
    P.state = "playing";
    P.playing = true;
    if (selectedDevice !== null) {
      selectedDevice = null;
      updateDevices();
    }
    overlay();
    sync();
    if (P.open) focusPlayer();
    if (!why) return;
    miniSaid(why);
    notice(why);
  }
  window.boshMoveTo = moveTo;
  // This browser chosen again while it moves, or the group it was moving to deleted: it stays here.
  window.boshPlaceChanged = () => {
    if (P.state === "moving" && selectedDevice === null) stayHere();
  };

  function details() {
    const it = P.item,
      c = it.copy,
      q = playingQuality();
    const qInfo = QUALITIES.find((x) => x[0] === q);
    const reduced = q !== "original";
    const convertsVideo = c.convertsVideo || reduced;
    const outLines = reduced ? Math.min(qInfo[3], c.lines) : c.lines;
    const why = [];
    if (c.convertsVideo) why.push(`Converting video: HEVC with ${c.range} isn’t played by this browser.`);
    else if (reduced)
      why.push(
        `Converting video: ${qLabel(q)} was ${P.quality === "auto" ? "chosen by Automatic" : "chosen"}, smaller than the file.`,
      );
    if (c.convertsAudio) why.push(`Converting audio: ${c.audioCodec} isn’t played by this browser.`);
    if (!why.length) why.push("Direct play: this browser plays the file as it is.");
    const rows = [
      [
        "Video",
        c.video + ` · ${c.mbps} Mbps`,
        convertsVideo
          ? `H.264 · ${outLines === 2160 ? "4K" : outLines + "p"} · ${reduced ? qInfo[2] - 0.2 : Math.round(c.mbps * 0.8)} Mbps${c.range !== "SDR" ? " · HDR to SDR" : ""}`
          : c.convertsAudio
            ? "Copied"
            : "Direct Play",
      ],
      ["Audio", audioTracks(it)[P.audio], c.convertsAudio ? "AAC · 5.1" : convertsVideo ? "Copied" : "Direct Play"],
      [
        "Subtitles",
        SUB_TRACKS[P.sub] === "Off" ? "Off" : `${SUB_TRACKS[P.sub]} · SubRip`,
        SUB_TRACKS[P.sub] === "Off" ? "" : "WebVTT, beside the stream, drawn by the player",
      ],
      [
        "Container",
        "Matroska (MKV)",
        convertsVideo || c.convertsAudio ? "HLS, fMP4 segments" : "Direct Play, by byte ranges",
      ],
    ];
    const step = P.lastStep;
    $(".p-details-body").innerHTML = `
    <section><h3>Why</h3><ul class="p-why">${why.map((w) => `<li>${w}</li>`).join("")}</ul></section>
    <section><h3>What goes in and comes out</h3>
      <table class="p-io"><thead><tr><th scope="col"><span class="p-sr">Stream</span></th><th scope="col">In</th><th scope="col">Out</th></tr></thead>
      <tbody>${rows.map(([k, a, b]) => `<tr><th scope="row">${k}</th><td>${a}</td><td>${b || "—"}</td></tr>`).join("")}</tbody></table>
      ${convertsVideo || c.convertsAudio ? '<p class="p-hint">Converted by the transcoder on this server, with Intel Quick Sync. 1 of 4 video conversions in use.</p>' : ""}</section>
    <section><h3>The copy</h3><dl class="p-facts">
      <div><dt>Copy</dt><dd>${c.resolution} · ${c.range} · ${c.size}</dd></div>
      <div><dt>From</dt><dd>This server</dd></div>
      <div><dt>File</dt><dd class="p-path">${escapeText(it.copy.path)}</dd></div></dl></section>
    <section><h3>Quality</h3><dl class="p-facts">
      <div><dt>Chosen</dt><dd>${P.quality === "auto" ? "Automatic" : qLabel(P.quality)}</dd></div>
      <div><dt>Playing</dt><dd>${qLabel(q)}${reduced ? ", sound included" : ""}</dd></div>
      ${P.quality === "auto" ? `<div><dt>Last step</dt><dd>${step ? `Down to ${qLabel(step.to)} at ${fmt(step.at)}: ${step.reason}` : P.remembered ? `Started at ${qLabel(q)}, what this network carried last time.` : "None yet. Automatic plays the original while it plays well."}</dd></div>` : ""}</dl></section>
    <section><h3>Right now</h3><dl class="p-facts">
      <div><dt>Buffered</dt><dd>${P.state === "buffering" ? "Under 1 s, waiting for data" : `${Math.min(40, Math.round(it.duration - P.time))} s ahead`}</dd></div>
      <div><dt>Download speed</dt><dd>${step ? "6.1" : "38.4"} Mbps</dd></div>
      <div><dt>Dropped frames</dt><dd>0 of ${Math.round(P.time * 24).toLocaleString("en")}</dd></div></dl></section>`;
  }

  // ---- Errors, from the server's messages ------------------------------------
  function errorFor(kind) {
    const it = P.item,
      name = escapeText(it.kind === "episode" ? `${it.title}, ${it.line}` : it.title);
    const offline = serverSample.libraries.flatMap((l) => l.locations).find((l) => !l.online);
    return {
      "not-playable": notPlayable(it, name, "server", "1080p"),
      "not-playable-profile": notPlayable(it, name, "profile", null),
      unavailable: {
        title: `${name} is unavailable`,
        message: mock.admin
          ? `Every copy is in a folder that’s offline: ${escapeText(offline?.path || "/mnt/nas/Movies 4K")}. It plays again when the folder is back.`
          : `Its folder can’t be reached right now. It plays again when the folder is back: ${escapeText((Object.values(sampleProfiles).find((p) => p.role === "Owner") || { name: "whoever runs this server" }).name)}, who runs this server, can bring it back.`,
        retry: "Try again",
      },
      "no-transcoder": {
        title: `${name} can’t start right now`,
        message: "This copy needs converting for this browser, and the transcoder isn’t answering.",
        retry: "Try again",
      },
      limit: {
        title: "Too many streams",
        message: "This server is playing 4 streams, as many as it allows at once. Try again when one ends.",
        retry: "Try again",
      },
      ended: {
        title: "Playback stopped",
        message: "This playback session ended on the server. It may have restarted.",
        retry: `Play again from ${fmt(P.time)}`,
      },
    }[kind];
  }
  // A copy this browser can't play, with nothing to convert it: the server
  // converts no video (playback.md → Quality), or the profile may not be
  // converted (accounts.md → Limits). The card offers what still plays, and
  // says who can change the rule; an administrator gets the setting itself.
  function notPlayable(it, name, cause, other) {
    const c = it.copy,
      video = `HEVC video with ${c.range}`;
    const owner = Object.values(sampleProfiles).find((p) => p.role === "Owner");
    const because = cause === "server" ? "this server doesn’t convert video" : "video isn’t converted for your profile";
    const who = mock.admin
      ? cause === "server"
        ? '<button class="p-link" data-p="to-settings" data-to="#settings/playback">Turn on video conversion in Settings → Playback</button>'
        : '<button class="p-link" data-p="to-settings" data-to="#settings/users">Change your profile’s limits in Settings → Users</button>'
      : cause === "server"
        ? `${escapeText(owner.name)}, who runs this server, can turn video conversion on.`
        : `${escapeText(owner.name)}, who runs this server, can turn video conversion on for your profile.`;
    const playOn = (primary) =>
      `<button class="${primary ? "p-action" : "p-quiet"}" data-p="play-on">${pIcon("cast")}Play on…</button>`;
    return other
      ? {
          title: `The ${c.resolution} copy can’t play in this browser`,
          message: `This browser can’t play its video${mock.admin ? ` (${video.replace(" video", "")})` : ""}, and ${because}. The ${other} copy plays here as it is.`,
          who,
          actions: `<button class="p-action" data-p="other-copy" data-copy="${other}">${pIcon("play")}Play the ${other} copy</button>${playOn(false)}`,
        }
      : {
          title: "This can’t play in this browser",
          message: `${name} has one copy, and this browser can’t play its video${mock.admin ? ` (${video})` : ""}; ${because}. Another device, such as a TV, may.`,
          who,
          actions: playOn(true),
        };
  }
  function fail(kind) {
    P.state = "error";
    P.playing = false;
    P.error = errorFor(kind);
    P.errorKind = kind;
    overlay();
    sync();
    const alert = $("[data-alert]");
    alert.textContent = "";
    setTimeout(() => {
      alert.textContent = `${P.error.title}. ${P.error.message.replace(/<[^>]+>/g, "")}`;
    }, 60);
    setTimeout(() => root.querySelector(".p-error .p-card-actions button")?.focus(), 80);
  }

  // ---- Playing ---------------------------------------------------------------
  let startTimer = 0;
  function start(at) {
    clearTimeout(startTimer);
    P.time = at;
    P.playing = false;
    P.upNext = null;
    P.stayed = false;
    // A copy the server already knows it can't reach fails at once: no "Starting" or "Converting" first.
    if (serverSample.unavailable.includes(P.item.id) && !P.hold) return fail("unavailable");
    window.playGroups.leaveHere();
    P.state = P.item.copy.convertsVideo ? "converting" : "starting";
    overlay();
    sync();
    if (P.hold) return;
    startTimer = setTimeout(
      () => {
        if (serverSample.unavailable.includes(P.item.id)) return fail("unavailable");
        P.state = "playing";
        P.playing = true;
        overlay();
        sync();
        poke();
        focusPlayer();
      },
      P.state === "converting" ? 2600 : 900,
    );
  }
  function seek(t, announceIt) {
    const it = P.item;
    const target = Math.max(0, Math.min(it.duration - 1, t));
    const far = Math.abs(target - P.time) > 40;
    P.time = target;
    if (P.time < it.credits) {
      P.upNext = null;
      P.stayed = false;
    }
    if (far && P.state === "playing") buffer(500);
    sync();
    if (announceIt) announce(`${fmt(P.time)}, ${chapterAt(P.time).name}`);
  }
  let bufferTimer = 0;
  function buffer(ms) {
    if (P.state !== "playing" && P.state !== "buffering") return;
    P.state = "buffering";
    sync();
    clearTimeout(bufferTimer);
    if (ms === Infinity) {
      announce("Buffering. Waiting for data from the server.");
      return;
    }
    bufferTimer = setTimeout(() => {
      if (P.state === "buffering") {
        P.state = "playing";
        sync();
      }
    }, ms);
  }
  function toggle() {
    if (P.state === "ended") return startOver();
    if (P.state === "moving") return stayHere();
    if (P.state === "converting") return pauseStart();
    if (!["playing", "buffering"].includes(P.state)) return;
    P.playing = !P.playing;
    sync();
    poke();
  }
  // From the starting card, which covers the controls: they show, paused.
  function pauseStart() {
    clearTimeout(startTimer);
    P.state = "playing";
    P.playing = false;
    overlay();
    sync();
    poke();
    focusPlayer();
  }
  function notice(text) {
    const n = $(".p-notice");
    n.textContent = text;
    n.hidden = false;
    announce(text);
    clearTimeout(notice.timer);
    notice.timer = setTimeout(() => {
      n.hidden = true;
    }, 6000);
  }
  function stepDown(to, reason) {
    P.autoAt = to;
    P.remembered = false;
    P.lastStep = { at: P.time, to, reason };
    if (!P.steppedTo.has(to)) {
      P.steppedTo.add(to);
      notice(`Quality lowered to ${qLabel(to)}`);
    }
    buffer(400);
  }
  // The same route again (an entry for what's playing) opens it again: there's no hashchange.
  function playNext(route) {
    if (!route) return;
    if (location.hash === route) open(route.slice(1).split("/"));
    // Next, previous and queue items share the original player history entry.
    else if (P.open) location.replace(route);
    else location.hash = route;
  }
  // ---- The queue (queue.js keeps it; specs/playback.md → The queue) ----------
  const BQ = window.boshQueue;
  BQ.autoRun = 0;
  // Extras play on their own: nothing follows them.
  const nextUp = () => (P.item?.kind === "extra" ? null : BQ.upcoming("here"));
  const nextLabel = (n) =>
    n.kind === "episode" ? (n.entry && n.title !== P.item?.title ? `${n.title} · ${n.line}` : n.line) : n.title;
  // After three in a row played on their own with nothing touched, the next waits.
  const stillAsk = () => BQ.autoRun >= 3;
  function goNext(auto = false) {
    const n = nextUp();
    if (!n) {
      announce("Nothing comes next");
      return;
    }
    BQ.autoRun = auto ? BQ.autoRun + 1 : 0;
    if (n.entry) {
      BQ.take("here");
      BQ.fromQueue = true;
    }
    playNext(n.route);
  }
  let qTrigger = null;
  function drawQueue(focus) {
    const q = $("#p-queue");
    if (!q || q.hidden) return;
    const it = P.item,
      left = `${Math.max(1, Math.round((it.duration - P.time) / 60))} min left`;
    const note = P.qNote
      ? `<p class="q-note" role="status">${escapeText(P.qNote.note)}${P.qNote.undo ? ` <button type="button" class="q-link" data-q="undo">Undo</button>` : ""}</p>`
      : "";
    q.innerHTML = `<div class="p-view-head"><h2 id="p-queue-title">Queue</h2><button class="p-button" data-p="queue-close" aria-label="Close the queue">${pIcon("close")}</button></div>
    ${note}<div class="p-queue-body">${BQ.body("here", { spec: it.key, left, alone: it.kind === "extra" }, "pq")}</div>${BQ.autoplaySwitch("pq")}`;
    if (focus) (q.querySelector(focus) || q.querySelector('[data-p="queue-close"]')).focus();
  }
  function openQueue(from) {
    closePanels(false);
    closeDetails();
    qTrigger = from || $('[data-p="queue"]');
    P.qNote = null;
    const q = $("#p-queue");
    q.hidden = false;
    $('[data-p="queue"]').setAttribute("aria-expanded", "true");
    drawQueue(BQ.list("here").length ? ".q-main" : '[data-p="queue-close"]');
  }
  function closeQueue(returnFocus) {
    const q = $("#p-queue");
    if (!q || q.hidden) return;
    q.hidden = true;
    $('[data-p="queue"]').setAttribute("aria-expanded", "false");
    if (returnFocus)
      (qTrigger && root.contains(qTrigger) && !qTrigger.closest("[hidden]") ? qTrigger : $('[data-p="queue"]')).focus();
  }
  // A change from anywhere (another device, the More menu) redraws what shows, keeping focus where it was.
  BQ.listeners.add((t) => {
    if (t !== "here" || !P.item || !root.firstElementChild) return;
    sync();
    const q = $("#p-queue");
    if (!q || q.hidden) return;
    const a = document.activeElement,
      row = q.contains(a) ? a.closest("[data-entry]") : null;
    drawQueue(
      row
        ? `[data-entry="${row.dataset.entry}"] ${a.dataset.q ? `[data-q="${a.dataset.q}"]` : ".q-main"}`
        : q.contains(a) && a.id
          ? `#${a.id}`
          : null,
    );
  });

  setInterval(() => {
    if (!P.item || P.state !== "playing" || !P.playing) return;
    const it = P.item;
    P.time = Math.min(it.duration, P.time + 0.25 * P.rate);
    const nx = nextUp(),
      counting = nx && BQ.autoplay && !stillAsk();
    if (counting && P.time >= it.credits && !P.stayed) {
      P.upNext = (P.upNext ?? 10) - 0.25;
      if (P.upNext === 9.75) announce(`Up next: ${nextLabel(nx)}. Playing in 10 seconds.`);
      if (P.upNext <= 0) return goNext(true);
    }
    if (P.time >= it.duration) {
      if (counting && !P.stayed) return goNext(true);
      P.state = "ended";
      P.playing = false;
      overlay();
      sync();
      setTimeout(() => root.querySelector(".p-overlay .p-action")?.focus(), 60);
      return;
    }
    sync();
  }, 250);

  // ---- Opening, leaving and the small player -------------------------------------
  function focusPlayer() {
    if (P.mini) return;
    setTimeout(() => {
      if (root.querySelector(".p-queue:not([hidden])")) return;
      const target =
        root.querySelector(".p-overlay:not([hidden]) .p-action, .p-overlay:not([hidden]) .p-quiet") ||
        root.querySelector(".p-play");
      target?.focus({ preventScroll: true });
    }, 0);
  }
  function setInert(on) {
    document.querySelectorAll(".rail, .workspace").forEach((el) => {
      el.inert = on;
    });
    document.body.classList.toggle("player-full", on);
  }
  function open(parts) {
    // Taken from the queue: it plays from the start even if it's what plays now.
    const fromQ = BQ.fromQueue;
    BQ.fromQueue = false;
    const item = itemFor(parts);
    if (!item) return; // kids.js answers it: Nothing here
    const same = P.item && P.item.key === item.key && P.state !== "idle" && !fromQ;
    P.open = true;
    P.mini = false;
    setInert(true);
    root.hidden = false;
    if (same && !item.sample) {
      closePanels();
      sync();
      overlay();
      focusPlayer();
      return;
    }
    if (P.item && (P.item.key !== item.key || fromQ)) {
      P.upNext = null;
      P.stayed = false;
      P.qNote = null;
    }
    BQ.started("here", item.key, fromQ);
    P.item = item;
    P.hold = false;
    P.noPreviews = false;
    P.idle = false;
    P.panel = null;
    P.lastStep = null;
    P.steppedTo = new Set();
    P.autoAt = "original";
    P.remembered = false;
    P.pip = false;
    build();
    mediaSession();
    const s = item.sample;
    if (s) return sampleState(s);
    if (item.resumeAt && !item.mode) {
      P.time = item.resumeAt;
      P.state = "ask";
      P.playing = false;
      overlay();
      sync();
      focusPlayer();
      return;
    }
    start(item.mode === "resume" ? item.resumeAt : 0);
    focusPlayer();
  }
  function sampleState(s) {
    const it = P.item;
    const at = it.resumeAt || Math.round(it.duration * 0.3);
    const play = (t) => {
      window.playGroups.leaveHere();
      P.time = t;
      P.state = "playing";
      P.playing = true;
      overlay();
      sync();
      focusPlayer();
    };
    if (s.startsWith("offline")) {
      play(at);
      if (s === "offline-settings") openPanel("settings");
      if (s === "offline-tracks") openPanel("tracks");
      return;
    }
    if (s === "starting" || s === "converting") {
      P.hold = true;
      start(at);
      P.state = s;
      overlay();
      sync();
      focusPlayer();
      return;
    }
    if (s === "buffering") {
      play(at);
      P.state = "playing";
      buffer(Infinity);
      return;
    }
    if (s === "lowered") {
      play(at);
      setTimeout(() => stepDown("8m", "the network delivered 0.6 seconds of video a second for 20 seconds."), 1800);
      return;
    }
    if (s === "paused") {
      play(at);
      P.playing = false;
      sync();
      return;
    }
    if (s === "intro") {
      play(it.intro ? it.intro[0] + 4 : at);
      return;
    }
    if (s === "credits") {
      play(it.credits + 1);
      return;
    }
    // The queue's states (queue.js holds the sample entries).
    if (s.startsWith("queue") || s === "autoplay-off" || s === "still-watching" || s.startsWith("browse-")) {
      BQ.autoplay = s !== "autoplay-off";
      BQ.autoRun = s === "still-watching" ? 3 : 0;
      if (["queue", "queue-credits", "queue-kept"].includes(s) || s.startsWith("browse-")) BQ.sample();
      else BQ.lists.here = [];
      BQ.changed("here");
      if (s === "queue" || s === "queue-empty" || s === "queue-source") {
        play(at);
        P.playing = false;
        sync();
        openQueue();
        return;
      }
      if (s === "browse-film") {
        play(at);
        location.replace("#title/film-6825120884");
        setTimeout(() => {
          const m = document.querySelector(".sheet-more");
          m?.click();
          document.querySelector("#more-menu [data-queue-add]")?.focus();
        }, 250);
        return;
      }
      // A queue left on this device by a session that ended (a reload, a closed tab) within 15 minutes.
      if (s === "queue-kept") {
        BQ.sample();
        BQ.changed("here");
        play(at);
        const k = $(".p-kept");
        k.querySelector(".p-kept-count").textContent = `${BQ.list("here").length} up next`;
        k.hidden = false;
        return;
      }
      if (s === "browse-show") {
        play(at);
        location.replace("#show/show-ted-lasso");
        return;
      }
      play(it.credits + 1);
      return;
    }
    if (s === "details") {
      play(at);
      openDetails();
      return;
    }
    // Away from home, Automatic starts where this network's memory puts it.
    if (s === "remembered") {
      P.autoAt = "8m";
      P.remembered = true;
      play(at);
      openDetails();
      return;
    }
    // Moving to a device: the panel, the device starting, and one that didn't.
    if (s.startsWith("cast")) {
      play(at);
      if (s === "cast") openPanel("cast");
      if (s === "cast-starting") moveTo(1, true);
      if (s === "cast-failed") {
        stayHere("Can’t play on Kitchen TV: the device didn’t start it.");
        P.playing = false;
        sync();
      }
      return;
    }
    if (s === "tracks") {
      play(at);
      P.playing = false;
      openPanel("tracks");
      return;
    }
    if (s === "style") {
      play(at);
      P.playing = false;
      P.sub = 1;
      openPanel("tracks", "style");
      return;
    }
    if (s === "quality") {
      play(at);
      P.playing = false;
      openPanel("settings", "quality");
      return;
    }
    if (s === "chapters") {
      play(at);
      P.playing = false;
      openPanel("settings", "chapters");
      return;
    }
    if (s === "help") {
      play(at);
      P.playing = false;
      openHelp();
      return;
    }
    // The seek bar's preview held over a point, as a pointer or the keyboard
    // leaves it: with the file's seek previews, or before they're made (the
    // time and chapter alone, no picture and no empty box).
    if (s === "seeking" || s === "seeking-unmade") {
      P.noPreviews = s === "seeking-unmade";
      play(at);
      P.playing = false;
      sync();
      setTimeout(() => {
        const r = $(".p-bar").getBoundingClientRect();
        const tv = document.documentElement.classList.contains("tv");
        previewAt(r.left + r.width * (tv ? P.time / P.item.duration : 0.42));
        if (!tv) $(".p-bar").classList.add("hovering");
      }, 60);
      return;
    }
    if (s === "idle") {
      play(at);
      P.idle = true;
      sync();
      return;
    }
    if (s === "mini") {
      play(at);
      location.replace(it.back);
      return;
    }
    if (s === "ask") {
      P.time = it.resumeAt || at;
      it.resumeAt = P.time;
      P.state = "ask";
      overlay();
      sync();
      focusPlayer();
      return;
    }
    if (s === "ended-title") {
      play(it.duration - 3);
      return;
    }
    // The copy that can't play here: HEVC with Dolby Vision.
    if (s.startsWith("not-playable"))
      it.copy = { ...copyFor("4K", "Dolby Vision"), path: it.copy.path.replace("1080p", "2160p") };
    P.time = at;
    fail(s);
  }
  // Keep the current corner until it covers keyboard or remote focus.
  // Scrolling can move a focused control under the player after focusin.
  function clearFocus() {
    const target = document.activeElement;
    if (
      !document.body.classList.contains("has-mini") ||
      !target?.matches(":focus-visible, .entry, .resume-card, .person-card, .pl-row") ||
      target.matches("body, main")
    )
      return;
    const mini = document.querySelector(".player.mini:not([hidden])");
    if (!mini || mini.contains(target)) return;
    const box = target.getBoundingClientRect();
    const player = mini.getBoundingClientRect();
    if (
      box.right + 12 < player.left ||
      box.left - 12 > player.right ||
      box.bottom + 12 < player.top ||
      box.top - 12 > player.bottom
    )
      return;
    // Prefer the opposite side for a poster. Phone players span both sides.
    const left = box.left + box.right > innerWidth;
    const clearance = Math.min(player.left, innerWidth - player.right) + player.width + 12;
    if (left ? box.left > clearance : box.right < innerWidth - clearance) mini.classList.toggle("mini-left", left);
    else mini.classList.toggle("mini-top", box.top + box.bottom > innerHeight);
  }
  document.addEventListener("focusin", clearFocus);
  document.addEventListener("scroll", clearFocus, true);
  window.addEventListener("resize", clearFocus);
  function minimize() {
    if (!P.open) return;
    closePanels();
    closeHelp();
    closeDetails();
    closeQueue(false);
    const keep = ["playing", "buffering", "starting", "converting", "moving"].includes(P.state);
    setInert(false);
    if (document.fullscreenElement) document.exitFullscreen?.();
    P.open = false;
    // After the route that's drawing now, which still saw something playing.
    if (!keep) {
      stop();
      setTimeout(dropQueueActions, 0);
      return;
    }
    P.mini = true;
    P.idle = false;
    document.body.classList.add("has-mini");
    root.classList.remove("mini-top", "mini-left");
    sync();
    clearFocus();
  }
  function stop() {
    clearTimeout(startTimer);
    clearTimeout(bufferTimer);
    clearTimeout(moveTimer);
    P.item = null;
    P.state = "idle";
    P.playing = false;
    P.open = false;
    P.mini = false;
    root.hidden = true;
    root.innerHTML = "";
    root.className = "player";
    setInert(false);
    document.body.classList.remove("has-mini");
  }
  // Closing the small player: a page showing Play next and Add to queue loses
  // them, with nothing playing now.
  function dropQueueActions() {
    if (document.querySelector(".workspace [data-queue-add], .workspace [data-ep-queue]"))
      rerenderWork("", "[data-none]");
  }
  function leave(to) {
    // Pop the player so another Back continues through the browsing history.
    // A direct player link has no originating page in this tab.
    if (P.returnTo && (!to || to === P.returnTo)) history.back();
    else location.replace(to || P.item?.back || "#home");
  }
  function mediaSession() {
    if (!("mediaSession" in navigator) || !window.MediaMetadata) return;
    const it = P.item;
    try {
      navigator.mediaSession.metadata = new MediaMetadata({
        title: it.kind === "episode" ? it.line : it.title,
        artist: it.kind === "episode" ? it.title : "",
        artwork: it.frame ? [{ src: new URL(it.frame, location.href).href }] : [],
      });
    } catch {}
    const handlers = {
      play: () => {
        if (!P.playing) toggle();
      },
      pause: () => {
        if (P.playing) toggle();
      },
      seekbackward: () => seek(P.time - 10),
      seekforward: () => seek(P.time + 10),
      nexttrack: () => goNext(),
      previoustrack: () => playNext(P.item?.prev?.route),
    };
    // Media keys can arrive after the player has closed: nothing to act on then.
    for (const [k, f] of Object.entries(handlers)) {
      try {
        navigator.mediaSession.setActionHandler(k, () => {
          if (P.item) f();
        });
      } catch {}
    }
  }

  // ---- Panels ----------------------------------------------------------------
  let panelTrigger = null;
  function openPanel(name, view = "main") {
    closeDetails();
    closeQueue(false);
    const panel = $(`#p-${name}`);
    const was = P.panel;
    closePanels(false);
    if (was === name && view === "main" && panel.dataset.view === "main") return;
    if (name === "cast") drawCast();
    P.panel = name;
    panelTrigger = $(`[data-p="panel-${name}"]`);
    panelTrigger.setAttribute("aria-expanded", "true");
    panel.hidden = false;
    showView(panel, view);
    sync();
  }
  function showView(panel, view) {
    panel.dataset.view = view;
    panel.querySelectorAll(".p-view").forEach((v) => {
      v.hidden = v.dataset.view !== view;
    });
    const shown = panel.querySelector(`.p-view[data-view="${view}"]`);
    setTimeout(
      () =>
        (
          shown.querySelector('input:checked, [aria-pressed="true"]') ||
          shown.querySelector("button:not([aria-disabled]), input")
        )?.focus(),
      0,
    );
  }
  function closePanels(returnFocus = true) {
    const had = P.panel;
    $$(".p-panel").forEach((p) => {
      p.hidden = true;
    });
    $$('[aria-controls^="p-"]').forEach((b) => b.setAttribute("aria-expanded", "false"));
    P.panel = null;
    if (had && returnFocus) panelTrigger?.focus();
  }
  // The play-mode badge: how it plays in a few words, opening How it plays.
  function modeBadge() {
    const b = $(".p-mode");
    if (!b || !P.item || b.classList.contains("is-offline")) return;
    const c = P.item.copy,
      video = c.convertsVideo || playingQuality() !== "original";
    const words = video
      ? c.convertsAudio
        ? "Video and Audio Transcoding"
        : "Video Transcoding"
      : c.convertsAudio
        ? "Direct Stream · Audio Transcoding"
        : "Direct Play";
    if (b.firstElementChild.textContent !== words) {
      b.firstElementChild.textContent = words;
      $('[data-p="details"] .p-value').textContent = words;
      b.setAttribute("aria-label", `How it plays: ${words}`);
    }
    b.setAttribute("aria-expanded", String(!$(".p-details").hidden));
  }
  let detailsTrigger = null;
  function openDetails(from) {
    detailsTrigger = from || $('[data-p="panel-settings"]');
    closePanels(false);
    closeQueue(false);
    $(".p-details").hidden = false;
    details();
    setTimeout(() => $('[data-p="details-close"]').focus(), 0);
  }
  function closeDetails(returnFocus) {
    const d = $(".p-details");
    if (!d || d.hidden) return;
    d.hidden = true;
    modeBadge();
    if (returnFocus) detailsTrigger?.focus();
  }
  let helpTrigger = null;
  function openHelp() {
    helpTrigger = document.activeElement;
    closePanels(false);
    $(".p-help").hidden = false;
    setTimeout(() => $('[data-p="help-close"]').focus(), 0);
  }
  function closeHelp() {
    const h = $(".p-help");
    if (!h || h.hidden) return;
    h.hidden = true;
    (helpTrigger && root.contains(helpTrigger) ? helpTrigger : $('[data-p="help"]')).focus();
  }

  // ---- Controls hide while playing -----------------------------------------------
  function poke() {
    const was = P.idle;
    P.idle = false;
    if (was) sync();
    clearTimeout(P.hideTimer);
    P.hideTimer = setTimeout(() => {
      const hovering = root.querySelector(".p-bottom:hover, .p-top:hover");
      if (
        P.open &&
        P.playing &&
        P.state === "playing" &&
        !P.panel &&
        $(".p-details")?.hidden &&
        $(".p-help")?.hidden &&
        $(".p-queue")?.hidden &&
        !hovering &&
        !root.querySelector(".p-bar.dragging")
      ) {
        P.idle = true;
        sync();
      } else if (P.open && P.playing) poke();
    }, 3000);
  }
  root.addEventListener("pointermove", () => {
    if (P.open) poke();
  });
  root.addEventListener("pointerdown", (e) => {
    if (P.idle) {
      poke();
      if (e.target.closest(".p-frame,.p-scrim")) e.preventDefault();
    }
  });

  // ---- Seek bar: pointer and keys ------------------------------------------------
  function previewAt(clientX) {
    const bar = $(".p-bar"),
      r = bar.getBoundingClientRect();
    const f = Math.min(1, Math.max(0, (clientX - r.left) / r.width));
    const t = f * P.item.duration;
    const pv = $(".p-preview");
    pv.hidden = false;
    pv.querySelector("strong").textContent = fmt(t);
    // What's there: the intro, the credits, or the chapter (by its place where it's only numbered).
    const place = placeName(t, " · ");
    pv.querySelector("small").textContent = place || "";
    pv.querySelector("small").hidden = !place;
    // Where the pointer is on the bar (set by pointermove alone: the thumb needs no mark).
    bar.style.setProperty("--hover", `${f * 100}%`);
    pv.querySelector(".p-preview-art").hidden = Boolean(P.noPreviews);
    const previewImg = pv.querySelector("img");
    if (previewImg) previewImg.style.objectPosition = `${Math.round(f * 100)}% 50%`;
    const w = pv.offsetWidth,
      seekBox = $(".p-seek").getBoundingClientRect();
    // A TV's page is zoomed (tv.css): measured boxes are in screen pixels, style in the page's.
    const zoom = parseFloat(getComputedStyle(document.documentElement).zoom) || 1;
    pv.style.left = Math.min(seekBox.width / zoom - w / 2, Math.max(w / 2, (clientX - seekBox.left) / zoom)) + "px";
    return t;
  }
  root.addEventListener("pointermove", (e) => {
    const bar = e.target.closest?.(".p-bar");
    if (bar && !P.mini) {
      previewAt(e.clientX);
      bar.classList.toggle("hovering", !bar.classList.contains("dragging"));
    }
  });
  root.addEventListener(
    "pointerleave",
    (e) => {
      if (e.target === root) {
        const pv = $(".p-preview");
        if (pv && !$(".p-bar.dragging")) pv.hidden = true;
      }
    },
    true,
  );
  root.addEventListener("pointerout", (e) => {
    if (e.target.closest?.(".p-bar") && !e.relatedTarget?.closest?.(".p-bar") && !$(".p-bar.dragging")) {
      $(".p-preview").hidden = true;
      $(".p-bar").classList.remove("hovering");
    }
  });
  root.addEventListener("pointerdown", (e) => {
    const bar = e.target.closest(".p-bar");
    if (!bar || P.mini || !["playing", "buffering"].includes(P.state)) return;
    bar.setPointerCapture(e.pointerId);
    bar.classList.add("dragging");
    bar.focus({ preventScroll: true });
    P.time = previewAt(e.clientX);
    sync();
    const move = (ev) => {
      P.time = previewAt(ev.clientX);
      sync();
    };
    const up = (ev) => {
      bar.classList.remove("dragging", "hovering");
      bar.removeEventListener("pointermove", move);
      bar.removeEventListener("pointerup", up);
      bar.removeEventListener("pointercancel", up);
      seek(previewAt(ev.clientX));
      $(".p-preview").hidden = true;
      poke();
    };
    bar.addEventListener("pointermove", move);
    bar.addEventListener("pointerup", up);
    bar.addEventListener("pointercancel", up);
  });
  root.addEventListener("focusin", (e) => {
    if (e.target.matches?.(".p-bar")) {
      const r = e.target.getBoundingClientRect();
      previewAt(r.left + (r.width * P.time) / P.item.duration);
    }
  });
  root.addEventListener("focusout", (e) => {
    if (e.target.matches?.(".p-bar")) $(".p-preview").hidden = true;
  });

  // ---- Clicks ----------------------------------------------------------------
  root.addEventListener("click", (e) => {
    const goto = e.target.closest("[data-goto]");
    if (goto) {
      showView(goto.closest(".p-panel"), goto.dataset.goto);
      return;
    }
    const castTo = e.target.closest("[data-cast-to]");
    if (castTo) {
      if (castTo.dataset.castTo === "here") closePanels();
      else moveTo(Number(castTo.dataset.castTo));
      return;
    }
    const chapter = e.target.closest("[data-chapter]");
    if (chapter) {
      seek(P.item.chapters[Number(chapter.dataset.chapter)].at + 0.5, true);
      closePanels();
      return;
    }
    if (e.target.closest(".p-frame") && P.mini) {
      location.hash = "#play/" + P.item.key;
      return;
    }
    // A tap on the picture while a menu is open closes the menu, and only that.
    if (P.panel && e.target.closest(".p-frame, .p-scrim")) {
      closePanels();
      return;
    }
    if (e.target.closest(".p-frame, .p-scrim") && !P.mini) {
      if (window.matchMedia("(pointer: coarse)").matches) {
        P.idle ? poke() : ((P.idle = true), sync());
      } else toggle();
      return;
    }
    const b = e.target.closest("[data-p]");
    if (!b || b.getAttribute("aria-disabled") === "true") return;
    if (e.isTrusted) BQ.autoRun = 0;
    const it = P.item;
    ({
      toggle,
      back10: () => seek(P.time - 10, true),
      fwd10: () => seek(P.time + 10, true),
      prev: () => playNext(it.prev?.route),
      next: () => goNext(),
      queue: () => ($(".p-queue").hidden ? openQueue(b) : closeQueue(true)),
      "queue-close": () => closeQueue(true),
      "queue-from-card": () => !$(".p-mode.is-offline") && openQueue(b),
      "kept-open": () => {
        $(".p-kept").hidden = true;
        openQueue();
      },
      "kept-clear": () => {
        $(".p-kept").hidden = true;
        const was = BQ.clear("here");
        P.qNote = null;
        notice(`Cleared ${was.length} from the queue.`);
        $(".p-play").focus();
      },
      mute: () => {
        P.muted = !P.muted;
        if (!P.muted && P.volume === 0) P.volume = 50;
        sync();
      },
      full: () => {
        document.fullscreenElement ? document.exitFullscreen() : root.requestFullscreen?.().catch(() => {});
      },
      pip: () => {
        P.pip = !P.pip;
        sync();
        announce(P.pip ? "Playing in picture in picture" : "Back in the player");
      },
      "panel-close": () => closePanels(),
      // A download played in the online app: its stream, from where it is.
      "stream-instead": () => {
        closePanels();
        location.replace(`#play/${P.item.key}/resume`);
      },
      "panel-cast": () => (P.panel === "cast" ? closePanels() : openPanel("cast")),
      "keep-here": () => stayHere(),
      "panel-tracks": () => (P.panel === "tracks" ? closePanels() : openPanel("tracks")),
      "panel-settings": () => (P.panel === "settings" ? closePanels() : openPanel("settings")),
      details: () => openDetails(),
      mode: () => ($(".p-details").hidden ? openDetails(b) : closeDetails(true)),
      "details-close": () => closeDetails(true),
      help: openHelp,
      "help-close": closeHelp,
      "sub-earlier": () => {
        P.subOffset = Math.max(-600, +(P.subOffset - 0.5).toFixed(1));
        sync();
      },
      "sub-later": () => {
        P.subOffset = Math.min(600, +(P.subOffset + 0.5).toFixed(1));
        sync();
      },
      "sub-reset": () => {
        P.subOffset = 0;
        sync();
        announce("Subtitles back to the file’s timing");
      },
      "skip-intro": () => {
        seek(it.intro[1]);
        announce("Intro skipped");
        $(".p-play").focus();
      },
      "next-now": () => goNext(),
      stay: () => {
        P.stayed = true;
        P.upNext = null;
        sync();
        announce("Staying for the credits");
        $('.p-pill[data-p="next-now"]').focus();
      },
      resume: () => {
        root.querySelector(".p-overlay").hidden = true;
        start(it.resumeAt);
      },
      "start-over": startOver,
      "pause-start": pauseStart,
      // Try again looks for the folder again, so it shows a moment's Starting before saying.
      retry: () => {
        P.hold = false;
        P.item.sample = "";
        const t = P.time;
        if (P.errorKind === "unavailable") {
          P.state = "starting";
          overlay();
          clearTimeout(startTimer);
          startTimer = setTimeout(() => fail("unavailable"), 900);
          return;
        }
        start(t);
      },
      leave: () => leave(),
      "leave-to-work": () => {
        stop();
        leave(it.back);
      },
      "other-copy": () => {
        const q = b.dataset.copy;
        it.copy = { ...copyFor(q, "SDR"), path: it.copy.path.replace("2160p", "1080p") };
        it.sample = "";
        P.hold = false;
        announce(`Playing the ${q} copy`);
        start(P.time);
      },
      // Casting picks its device on the work's page, from its Play button's ▾.
      "play-on": () => {
        stop();
        leave(it.back);
        setTimeout(() => document.querySelector("#view .play-where")?.click(), 120);
      },
      "to-settings": () => {
        const to = b.dataset.to;
        stop();
        location.replace(to);
      },
      close: () => {
        const full = P.open;
        const back = it.back;
        stop();
        if (!full) {
          dropQueueActions();
          return;
        }
        leave(P.returnTo || back);
      },
      expand: () => {
        location.hash = "#play/" + P.item.key;
      },
    })[b.dataset.p]?.();
  });
  function startOver() {
    P.item.mode = "start";
    start(0);
  }
  root.addEventListener("change", (e) => {
    const t = e.target,
      v = t.value;
    if (t.name === "p-quality") {
      P.quality = v;
      if (v !== "auto") P.lastStep = null;
      buffer(700);
      sync();
      announce(`Quality: ${qualityValue()}`);
    }
    if (t.name === "p-speed") {
      P.rate = SPEEDS[Number(v)];
      sync();
      announce(`Speed: ${speedLabel(P.rate)}`);
    }
    if (t.name === "p-audio") {
      P.audio = Number(v);
      if (P.item.copy.convertsAudio) buffer(600);
      sync();
      // The choice's own words: offline lists only the stereo download.
      announce(`Audio: ${t.closest("label")?.textContent.trim() || audioTracks(P.item)[P.audio]}`);
    }
    if (t.name === "p-sub") {
      P.sub = Number(v);
      if (P.sub) P.lastSub = P.sub;
      sync();
      announce(`Subtitles: ${SUB_TRACKS[P.sub]}`);
    }
    if (t.name === "p-sub-size") {
      P.subSize = SUB_SIZES[Number(v)];
      sync();
    }
    if (t.name === "p-sub-color") {
      P.subColor = SUB_COLORS[Number(v)][0];
      sync();
    }
    if (t.name === "p-sub-back") {
      P.subBack = SUB_BACKS[Number(v)];
      sync();
    }
  });

  // ---- Keys ------------------------------------------------------------------
  document.addEventListener("keydown", (e) => {
    if (!P.item || P.mini || !P.open || e.ctrlKey || e.metaKey || e.altKey) return;
    if (e.target.closest?.(".mock")) return;
    // Typing a name (the playlist picker, a dialog) isn't a shortcut, and Escape closes that first.
    if (
      e.target.closest?.("#pl-pick, dialog") ||
      e.target.matches?.("input:not([type]), input[type=text], input[type=search], input[type=number], textarea")
    )
      return;
    const it = P.item,
      k = e.key;
    if (k === "Escape") {
      if (!$(".p-help").hidden) {
        closeHelp();
        e.preventDefault();
        return;
      }
      if (P.panel) {
        const panel = $(`#p-${P.panel}`);
        if (panel.dataset.view !== "main") showView(panel, "main");
        else closePanels();
        e.preventDefault();
        return;
      }
      if (!$(".p-queue").hidden) {
        closeQueue(true);
        e.preventDefault();
        return;
      }
      if (!$(".p-details").hidden) {
        closeDetails(true);
        e.preventDefault();
        return;
      }
      if (document.fullscreenElement) return;
      leave();
      e.preventDefault();
      return;
    }
    if (!$(".p-help").hidden) {
      if (k === "?") {
        closeHelp();
        e.preventDefault();
      }
      if (k === "Tab") {
        e.preventDefault();
        $('[data-p="help-close"]').focus();
      }
      return;
    }
    poke();
    // Any key but Q counts against Still watching?
    if (!["q", "Q", "Shift", "CapsLock"].includes(k)) BQ.autoRun = 0;
    if (k === "?") {
      openHelp();
      e.preventDefault();
      return;
    }
    const inField = e.target.matches?.("input, select, textarea");
    const onSlider = e.target.matches?.(".p-bar");
    const onButton = e.target.matches?.("button, a, input");
    if (onSlider) {
      const steps = { ArrowLeft: -5, ArrowRight: 5, ArrowDown: -5, ArrowUp: 5, PageDown: -60, PageUp: 60 };
      if (k in steps) {
        seek(P.time + steps[k], true);
        e.preventDefault();
        return;
      }
      if (k === "Home") {
        seek(0, true);
        e.preventDefault();
        return;
      }
      if (k === "End") {
        seek(it.duration - 1, true);
        e.preventDefault();
        return;
      }
    }
    if (inField && !["k", "j", "l", "f", "m", "c", "n", "N", "q", "Q", "<", ">"].includes(k)) return;
    if (inField && e.target.type === "range" && !["k", "j", "l", "f", "m", "c", "n", "N", "q", "Q"].includes(k)) return;
    const blocked = !["playing", "buffering"].includes(P.state);
    const act = {
      " ": () => {
        if (onButton) return false;
        toggle();
      },
      k: toggle,
      K: toggle,
      j: () => seek(P.time - 10, true),
      l: () => seek(P.time + 10, true),
      ArrowLeft: () => {
        if (inField) return false;
        seek(P.time - 5, true);
      },
      ArrowRight: () => {
        if (inField) return false;
        seek(P.time + 5, true);
      },
      ArrowUp: () => {
        if (inField || P.panel) return false;
        P.muted = false;
        P.volume = Math.min(100, P.volume + 5);
        sync();
        announce(`Volume ${P.volume}%`);
      },
      ArrowDown: () => {
        if (inField || P.panel) return false;
        P.volume = Math.max(0, P.volume - 5);
        sync();
        announce(P.volume ? `Volume ${P.volume}%` : "Muted");
      },
      f: () => $('[data-p="full"]').click(),
      F: () => $('[data-p="full"]').click(),
      m: () => {
        P.muted = !P.muted;
        sync();
        announce(P.muted ? "Muted" : "Sound on");
      },
      c: () => {
        P.sub = P.sub ? 0 : P.lastSub;
        sync();
        announce(`Subtitles: ${SUB_TRACKS[P.sub]}`);
        const r = root.querySelector(`input[name="p-sub"][value="${P.sub}"]`);
        if (r) r.checked = true;
      },
      n: () => goNext(),
      // Offline there's no queue: it's the server's.
      q: () => !$(".p-mode.is-offline") && ($(".p-queue").hidden ? openQueue() : closeQueue(true)),
      Q: () => !$(".p-mode.is-offline") && ($(".p-queue").hidden ? openQueue() : closeQueue(true)),
      N: () => (it.prev ? playNext(it.prev.route) : announce("Nothing comes before this")),
      "<": () => {
        const i = SPEEDS.indexOf(P.rate);
        P.rate = SPEEDS[Math.max(0, i - 1)];
        sync();
        announce(`Speed: ${speedLabel(P.rate)}`);
      },
      ">": () => {
        const i = SPEEDS.indexOf(P.rate);
        P.rate = SPEEDS[Math.min(SPEEDS.length - 1, i + 1)];
        sync();
        announce(`Speed: ${speedLabel(P.rate)}`);
      },
    };
    if (/^[0-9]$/.test(k) && !inField) {
      if (!blocked) seek((it.duration * Number(k)) / 10, true);
      e.preventDefault();
      return;
    }
    const f = act[k];
    if (!f) return;
    if (blocked && !["f", "F", "q", "Q"].includes(k)) return;
    if (f() !== false) e.preventDefault();
  });
  document.addEventListener("fullscreenchange", sync);

  // ---- Routes ----------------------------------------------------------------
  extraPages.play = {
    title: (parts) => {
      const it = itemFor(parts);
      return it ? (it.kind === "episode" ? `${it.title} · ${it.line}` : it.title) : "Player";
    },
    get active() {
      return itemFor(location.hash.slice(1).split("/"))?.active || "home";
    },
    render: (parts) => {
      if (!location.hash.startsWith("#play/")) return;
      P.returnTo = lastPage;
      open(parts);
    },
  };
  renderHooks.push((parts) => {
    if (parts[0] === "play") return;
    lastPage = "#" + parts.join("/");
    if (P.open) minimize();
    else if (P.mini) sync();
  });
  // What plays in this browser now (its play address), and stopping it: the cast
  // menu moves it to a device when one is chosen there.
  window.boshPlayingHere = () => ((P.open || P.mini) && P.item ? P.item.key : null);
  window.boshStopHere = () => {
    const full = P.open,
      back = P.item?.back;
    stop();
    if (full && back) leave(back);
  };
  // The play triggers: data-play="<id>[/<season>/<episode>][/resume|/start]".
  window.openPlayer = (value) => {
    if (!value) {
      const [route, id] = location.hash.slice(1).split("/");
      value = (route === "title" || route === "show") && id ? id : `${featured[0]}/resume`;
    }
    location.hash = "#play/" + value;
  };
  document.addEventListener(
    "click",
    (e) => {
      const t = e.target.closest("[data-play]");
      if (!t || root.contains(t)) return;
      e.preventDefault();
      e.stopImmediatePropagation();
      // Already playing there: Play pauses or continues it, never starts it over.
      if (t.dataset.castToggle !== undefined && typeof castToggle === "function") {
        castToggle(Number(t.dataset.castToggle));
        return;
      }
      // A download kept here, while the server can't be reached (index.html's paintWhere).
      if (t.dataset.playDownloaded) return openPlayer(t.dataset.playDownloaded);
      // Connected to a device in the top bar: it plays there, not here.
      if (typeof castPlay === "function" && castPlay(t.dataset.play)) return;
      openPlayer(t.dataset.play);
    },
    true,
  );

  // ---- The mockup's controls ---------------------------------------------------
  const film = featured[0],
    ep = "show-slow-horses/5/4";
  const links = [
    ["Asks to resume", `#play/${film}`],
    ["Playing", `#play/${film}/resume`],
    ["Controls hidden", `#play/${film}/resume/state-idle`],
    ["Starting", `#play/${film}/resume/state-starting`],
    ["Starting a conversion", `#play/${film}/resume/state-converting`],
    ["Buffering", `#play/${film}/resume/state-buffering`],
    ["Automatic steps down", `#play/${film}/resume/state-lowered`],
    ["Audio and subtitles", `#play/${film}/resume/state-tracks`],
    ["Subtitle style", `#play/${film}/resume/state-style`],
    ["Quality menu", `#play/${film}/resume/state-quality`],
    ["Chapters", `#play/${film}/resume/state-chapters`],
    ["How it plays (details)", `#play/${film}/resume/state-details`],
    ["Started from the network’s memory", `#play/${film}/resume/state-remembered`],
    ["Direct play details", `#play/film-6808370288/start/state-details`],
    ["Keyboard shortcuts", `#play/${film}/resume/state-help`],
    ["Small player", `#play/${film}/resume/state-mini`],
    ["Watch on another device", `#play/${film}/resume/state-cast`],
    ["Starting on a device", `#play/${film}/resume/state-cast-starting`],
    ["A device didn’t play it", `#play/${film}/resume/state-cast-failed`],
  ];
  const markers = [
    ["Seek preview, with its picture", `#play/${ep}/resume/state-seeking`],
    ["Seek preview, before previews are made", `#play/${ep}/resume/state-seeking-unmade`],
    ["Episode, Skip intro", `#play/${ep}/resume/state-intro`],
    ["Episode, Up next", `#play/${ep}/resume/state-credits`],
    ["Playlist, Up next", `#play/film-344796733/start/pl-family-night/state-credits`],
    ["Finished", `#play/${film}/resume/state-ended-title`],
  ];
  const errors = [
    ["Can’t play here, another copy can", `#play/${film}/resume/state-not-playable`],
    ["Can’t play here, profile not converted", `#play/${film}/resume/state-not-playable-profile`],
    ["Unavailable: folder offline", `#play/film-6830390267/start`],
    ["Unavailable: no transcoder", `#play/${film}/resume/state-no-transcoder`],
    ["Stream limit reached", `#play/${film}/resume/state-limit`],
    ["Session ended", `#play/${film}/resume/state-ended`],
  ];
  const list = (rows) => rows.map(([l, h]) => `<a href="${h}">${l}</a>`).join("");
  addMock("Player", list(links) + "<hr>" + list(markers) + "<hr>" + list(errors));
})();
