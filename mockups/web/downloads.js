// Offline downloads (specs/considered/web-offline.md; DESIGN.md → Downloads):
// the Download control on a film's page, a season and an episode, its menu,
// the Downloads page, and the app opened with no server, where Downloads is
// the whole app. Loaded after admin.js (its dialog) and player.js; everything
// is inside one function so its names can't clash with the other scripts'.
// The real client gets the queue from the server and the device's own
// storage; here a sample stands in for both.
//
// Mockup switches, in the address:
//   ?dl=<state>     Tenet's download, in one state (queued, converting,
//                   waiting, collecting, room, done, failed), or
//                   menu (its menu open), safari (this is an iPhone's Safari
//                   tab, which can't keep downloads), nokeep (a browser
//                   without the storage, file writing, hashes or service
//                   worker downloads need), empty (none at all), unkept (the
//                   browser didn't promise to keep them), cleared (a ready
//                   file went before its device came for it); with
//                   ?offline=1, limit (a profile with an offline limit, before
//                   it's reached) or locked (after: they wait for Bosh)
//   ?install=<how>  the app isn't installed in this browser: prompt (Chrome
//                   or Edge on a computer, which offers its own install
//                   prompt), android (Chrome on Android, the same), mac-safari
//                   (Safari on a Mac: File → Add to Dock)
//   ?offline=1      opened with no server: Downloads is the whole app
//   ?offline=back   the server answered again: the whole app, on the page left
//   ?http=1         a plain http:// address: no Download control, no page
//   ?whose=everyone a profile that manages the account's downloads, showing
//                   every profile's (Mine, unless chosen)
//   ?perm=<what>    the profile's download permissions, narrowed for the
//                   mockup: here (this device only, sending off), send (not
//                   this device, sending to the others)
//   ?dl=refuse-device, ?dl=refuse-send
//                   Tenet's menu sent for iPhone, refused by the server: the
//                   device was taken off the profile's list, or sending
//                   turned off, after the menu was drawn
//   ?dl=behind      another profile's download comes in first here
//   ?dl=several     Tenet coming to this device and on the iPad
//   ?dl=away        Tenet on another device only (the Mac; the iPhone on the Mac)
//   ?dl=loading     Download's menu before it's known where Tenet is
//   ?dl=removed     Tenet removed from another device, which hasn't opened
//                   Bosh since
//   ?dl=failed-there
//                   Tenet failed on another device that's still to remove
//                   what it has of it: cleared, it goes as ?dl=removed's does
//   ?dl=rows        Tenet here, on two devices of one name, coming to one
//                   more and failed on another: the menu's rows
//   ?dl=season-there
//                   Slow Horses season 5 on the iPad (the iPhone on an iPad)
//                   too: three episodes there, two on their way
//   ?copy=hevc      the film's video is HEVC: Original only for a device
//                   that says it plays it (not the iPad, in the sample)
//   ?copy=hdr       its video can't be copied: no Original for any
//   ?copy=small     its video is smaller than 1080p's: Original suggested,
//                   but on the iPhone, where 720p is smaller
//   ?dl=season-failed
//                   two of Slow Horses season 5 failed on the iPad (the
//                   iPhone on an iPad), with nothing else of it there
//   ?dl=refused     Tenet failed here and on another device, each one's Try
//                   again refused by the server: why shows in the
//                   failure's place on Downloads, and under the row in the
//                   menu once pressed
//   ?subs=unknown   the usual subtitles are pictures with no language named
(() => {
  const esc = escapeText;
  const H = window.boshHousehold;
  const params = new URLSearchParams(location.search);
  const dlParam = params.get("dl") || "";
  const offline = params.get("offline") === "1";
  const insecure = params.get("http") === "1";
  const isTV = () => document.documentElement.classList.contains("tv");
  // Notifications that downloads are ready (?push=on|off|blocked|refused;
  // unasked until the person answers the ask at their first download here).
  // ?refuse=full|unknown: the server refuses the subscription (10 devices
  // have one already, or it doesn't know this device), so turning it on
  // turns it back off with why.
  let push = params.get("push") || "unasked";
  const refuse = params.get("refuse") || (push === "refused" ? "full" : "");
  const refusedWhy = {
    full: "Turned off: 10 of your devices already get notifications.",
    unknown: "Turned off: Bosh didn’t recognize this device. Try again.",
  };
  const isPhone = () => matchMedia("(max-width: 680px)").matches;

  const P = {
    download: "M12 4v11 M7 10.5l5 5 5-5 M5 20h14",
    check: "M5 12.5l4.5 4.5L19 7.5",
    clock: "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18z M12 7.5V12l3 2",
    alert: "M12 3.8L2.8 19.5h18.4z M12 9.8v4.6M12 17v.1",
    again: "M20 11a8 8 0 1 0-2.3 5.7 M20 4v7h-7",
    back: "M14.5 6l-6 6 6 6",
    phone: "M8 3h8a1 1 0 0 1 1 1v16a1 1 0 0 1-1 1H8a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1z M11 18h2",
    // On a device: the phone with a check, never the plain check Watched uses.
    kept: "M8 3h8a1 1 0 0 1 1 1v16a1 1 0 0 1-1 1H8a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1z M9.5 11l2 2 3.5-4 M11 18h2",
    close: "M6.5 6.5l11 11M17.5 6.5l-11 11",
    more: "M5 12h.01M12 12h.01M19 12h.01",
    pencil: "M4 20h4L19 9l-4-4L4 16z M13.5 6.5l4 4",
    // Collections' trash can: removing what's on a device deletes its file.
    trash: "M4 7h16 M9 7V4h6v3 M6 7l1 13h10l1-13",
    play: "M8 5.5v13l10-6.5z",
    offline:
      "M2 8.5a15 15 0 0 1 4.2-2.6 M10 5.1A15 15 0 0 1 22 8.5 M5 12a10 10 0 0 1 3.2-2 M15.6 10.3A10 10 0 0 1 19 12 M8.5 15.5a5 5 0 0 1 6.2-.7 M12 19h.01 M3 3l18 18",
    online: "M2 8.5a15 15 0 0 1 20 0 M5 12a10 10 0 0 1 14 0 M8.5 15.5a5 5 0 0 1 7 0 M12 19h.01",
    room: "M4 5h16v6H4z M4 13h16v6H4z M7.5 8h.01 M7.5 16h.01",
    bell: "M6 16v-5a6 6 0 0 1 12 0v5l2 2H4z M10 20.5a2 2 0 0 0 4 0",
    // Safari's Share (a box with an arrow out of it) and Add to Home Screen
    // (a square with a plus), drawn as the browser draws them.
    share:
      "M12 3.5v11 M8.5 7L12 3.5 15.5 7 M8 10.5H6.5a1 1 0 0 0-1 1V20a1 1 0 0 0 1 1h11a1 1 0 0 0 1-1v-8.5a1 1 0 0 0-1-1H16",
    addsq: "M6 4h12a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2z M12 8.5v7 M8.5 12h7",
    tv: "M3.5 5.5h17a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1h-17a1 1 0 0 1-1-1v-10a1 1 0 0 1 1-1z M7 21l1.5-3.5 M17 21l-1.5-3.5",
    browser:
      "M4 4.5h16a1 1 0 0 1 1 1v13a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1v-13a1 1 0 0 1 1-1z M3 9h18 M6 6.8h.01 M8.5 6.8h.01",
  };
  const ic = (name, cls = "dl-icon") =>
    `<svg class="${cls}" viewBox="0 0 24 24" aria-hidden="true" focusable="false"><path d="${P[name]}"/></svg>`;
  // A ring for a step under way: the track, the part done, and the arrow
  // inside while it comes to this device.
  const ring = (pct, arrow) =>
    `<svg class="dl-icon dl-ring" viewBox="0 0 24 24" aria-hidden="true" focusable="false"><circle class="dl-ring-track" cx="12" cy="12" r="9"/><circle class="dl-ring-done" cx="12" cy="12" r="9" pathLength="100" stroke-dasharray="${pct} 100" transform="rotate(-90 12 12)"/>${arrow ? '<path d="M12 8v7M9 12.5l3 3 3-3"/>' : '<path d="M12 12h.01"/>'}</svg>`;
  const live = document.createElement("p");
  live.className = "sr-only";
  live.setAttribute("role", "status");
  document.body.append(live);
  const say = (text) => {
    live.textContent = "";
    setTimeout(() => (live.textContent = text), 60);
  };
  const plural = (n, one) => `${n} ${one}${n === 1 ? "" : "s"}`;
  // Whose a set of downloads is, this profile's first: "4 of yours and 6 of
  // Robin’s".
  function byWhom(list) {
    const counts = new Map();
    list.forEach((d) => counts.set(d.profile, (counts.get(d.profile) || 0) + 1));
    const parts = [...counts]
      .sort(([a], [b]) => (b === me()) - (a === me()))
      .map(([id, n]) => `${n} of ${id === me() ? "yours" : esc(possessive(profileName(id), "’"))}`);
    return H.listOf(parts);
  }
  const gb = (n) => (n >= 10 ? `${Math.round(n)} GB` : `${n.toFixed(1)} GB`);

  /* ---------- This device and the profile's others ---------- */
  // A device can keep downloads when it's the web client on a secure address
  // with its service worker, and on iPhone and iPad, opened from the Home
  // Screen. Only those are offered as targets; a TV never is.
  // Each with its default name (the device's own, which it sends at each
  // check-in), one the person chose instead (`named`), and when it last
  // checked in, which is when Bosh last opened there. ?twins=1 adds an old
  // iPhone with the same name, not yet renamed.
  // They're the account's (household.js), not a profile's: a device collects
  // every profile's downloads for it, so no one waits on a profile switch,
  // and shows each only to its own profile, and to those who manage.
  const account = H.profiles[mock.profile.id]?.account || "simon";
  const accountDevices = (H.devices[account] ||= []);
  if (params.get("twins") === "1" || params.get("dl") === "rows")
    accountDevices.push({ id: "iphone-old", name: "iPhone · Bosh app", free: 4, seen: "3 weeks ago" });
  // ?twins=old: one not opened for over a month, beside another in use: its removal is suggested.
  if (params.get("twins") === "old")
    accountDevices.push({
      id: "iphone-old",
      name: "iPhone · Bosh app",
      free: 4,
      seen: "last month",
      replaced: "iphone",
    });
  // ?twins=2: two more of one name that last opened Bosh at the same time.
  if (params.get("twins") === "2")
    accountDevices.push(
      { id: "pixel-a", name: "Android · Chrome", free: 20, seen: "this minute" },
      { id: "pixel-b", name: "Android · Chrome", free: 20, seen: "this minute" },
    );
  // ?twins=3: a second computer of the same name, opened at the same time.
  if (params.get("twins") === "3")
    accountDevices.push({ id: "mac-2", name: "Study computer · Chrome", free: 30, seen: "today" });
  // By id, kept in step with the account's list as devices go.
  const devices = Object.fromEntries(accountDevices.map((d) => [d.id, d]));
  // Those that keep Bosh's downloads: not Jellyfin apps, which keep their own.
  const boshIds = () => Object.keys(devices).filter((id) => !devices[id].app);

  /* ---------- Who's looking, and what they may do ---------- */
  // The profile in use, and its three download permissions (accounts.md →
  // Downloads): the device in use (off, any, or chosen devices), sending to
  // another, and managing every profile's downloads and the devices.
  const me = () => mock.profile.id;
  const perm = params.get("perm") || "";
  // What the server refused since the menu was drawn (?dl=refuse-…).
  const refused = { device: new Set(), send: false };
  // Worked out once for each profile and device, and again when a refusal
  // changes them. (The sample below is built for the profile the page
  // loaded as: the mockup's links reload to switch.)
  let rightsNow = null;
  let rightsFor = "";
  function rights() {
    const at = me() + " " + here();
    if (rightsNow && rightsFor === at) return rightsNow;
    rightsFor = at;
    const r = { ...H.downloadRights(me()) };
    // Only Jellyfin apps chosen: none of Bosh's downloads, as at Off.
    if (H.appsOnly(r.to, account)) r.to = "off";
    if (perm === "here") r.send = false;
    if (perm === "send") {
      r.to = boshIds().filter((id) => id !== here());
      r.send = true;
    }
    if (refused.send) r.send = false;
    return (rightsNow = r);
  }
  const allowed = (id) => {
    const r = rights();
    return r.to !== "off" && (r.to === "any" || r.to.includes(id)) && !refused.device.has(id);
  };
  const manager = () => rights().manage;
  // Mine or Everyone, for a manager: Mine unless chosen.
  let whose = params.get("whose") === "everyone" ? "everyone" : "mine";
  const everyone = () => manager() && whose === "everyone";
  const own = (d) => d.profile === me();
  const visible = (d) => own(d) || everyone();
  const profileName = (id) => H.profiles[id]?.name || id;
  const mainName = () => H.mainOf(H.accountOf(account)).name;
  const isMain = () => H.mainOf(H.accountOf(account)) === H.profiles[me()];
  const safari = dlParam === "safari";
  const noKeep = dlParam === "nokeep";
  // Not installed in this browser (?install=…): how it's installed here.
  // Safari on an iPhone or iPad must be, to keep anything; elsewhere it only
  // makes the browser less likely to clear what's kept, so it's a tip.
  const installHow = params.get("install") || "";
  const here = () => (isTV() ? "tv" : noKeep ? "nokeep" : isPhone() ? (safari ? "iphone-safari" : "iphone") : "mac");
  // At a plain http:// address (the one on this network) nothing is kept
  // here: browsers keep nothing for a page that isn't secure.
  const couldKeep = () => !["tv", "iphone-safari", "nokeep"].includes(here());
  const canKeep = () => !insecure && couldKeep();
  // Where this device could keep this profile's downloads at Bosh's address,
  // but is at the one on this network: it says so, with a link there. Not on
  // a TV, nor a browser that can't keep them anywhere.
  const needsAddress = () => insecure && !["tv", "nokeep"].includes(here()) && allowed(hereId());
  // This device keeps this profile's downloads: it can, and the profile may
  // download to it. Where it may not, the page is as where it can't.
  const keeps = () => canKeep() && allowed(here());
  // This device in the account's list: in Safari, the iPhone it's on.
  const hereId = () => (here() === "iphone-safari" ? "iphone" : here());
  // A device's name: the one chosen, else its own. Short, for a sentence:
  // "iPad"; a chosen name is short already. Two devices with the same name
  // are told apart by when each last opened Bosh, until one is renamed.
  const longOf = (id) => devices[id].named || devices[id].name;
  const shortOf = (id) =>
    devices[id].named || (devices[id].app ? devices[id].name.replace(" · ", " on ") : devices[id].name.split(" · ")[0]);
  // Where the times match too, numbered (the client by id, so each keeps its number): "2nd, opened this minute".
  const nth = (n) => n + ({ 1: "st", 2: "nd", 3: "rd" }[n % 100 > 10 && n % 100 < 14 ? 0 : n % 10] || "th");
  const twinNote = (id, of = longOf) => {
    if (!devices[id] || !Object.keys(devices).some((o) => o !== id && of(o) === of(id))) return "";
    const same = Object.keys(devices).filter((o) => of(o) === of(id) && devices[o].seen === devices[id].seen);
    return same.length > 1 ? `${nth(same.indexOf(id) + 1)}, opened ${devices[id].seen}` : `opened ${devices[id].seen}`;
  };
  const longName = (id) => (devices[id] ? longOf(id) + (twinNote(id) ? ` (${twinNote(id)})` : "") : id);
  const shortName = (id) =>
    devices[id] ? shortOf(id) + (twinNote(id, shortOf) ? ` (${twinNote(id, shortOf)})` : "") : id;
  const plainOf = (id) => (devices[id] ? shortOf(id) : id);
  const deviceName = (id) => (id === here() ? "this device" : shortName(id));
  // The devices this profile may download to, other than this one, in a
  // sentence: "iPad or Study computer"; where any device is allowed, the kinds.
  const elsewhere = () => {
    if (rights().to === "any") return "your phone, tablet or computer";
    const list = boshIds()
      .filter((id) => id !== here() && allowed(id))
      .map(shortName);
    return list.length ? H.listOf(list, "disjunction") : "";
  };
  // A nudge can reach this device: a browser that keeps downloads can take
  // web push (on iPhone and iPad, only the Home Screen app, iOS 16.4 on).
  const pushPossible = () => canKeep() && !offline;
  const subscriptions = new Map();
  function setPush(on) {
    if (push !== "blocked") push = on ? (refuse ? "refused" : "on") : "off";
  }
  window.boshPush = {
    switchProfile(from, to) {
      subscriptions.set(from, push);
      push = subscriptions.get(to) || params.get("push") || "unasked";
    },
    available: pushPossible,
    state: () => push,
    reason: () => refusedWhy[refuse],
    set: setPush,
  };
  // A profile with a rating limit or a PIN can have an offline limit, set
  // with its limits: past it, its downloads here play again once Bosh is
  // reached. Shown only offline (?offline=1&dl=limit|locked), for a profile
  // with one: the sample's Robin (rated 15, set to 7 days).
  const limited = () => offline && mock.profile.id === "robin";
  const limitShown = () => limited() && dlParam === "limit";
  const locked = () => limited() && dlParam === "locked";
  // Remove downloads once watched: this device's choice, off unless set.
  let removeWatched = params.get("watched") === "remove";
  const freeHere = () => (dlParam === "room" ? 1.1 : (devices[here()]?.free ?? 0));

  /* ---------- The ladder ---------- */
  // Sizes estimated from each step's bitrate and the copy's length.
  const LADDER = [
    ["1080p", 6.2],
    ["720p", 3.1],
    ["540p", 1.8],
    ["360p", 0.9],
  ];
  // The original: the copy's video as it is, its audio converted, offered
  // where the video can be copied and the device it's for plays it (H.264,
  // or HEVC where the device says so; SDR, one file, no picture subtitle
  // burned in). Its size from the copy's own bitrate.
  const ORIGINAL = ["Original", params.get("copy") === "small" ? 4.1 : 12.4];
  const playsCopy = () => params.get("copy") !== "hdr" && (params.get("copy") !== "hevc" || choice?.device !== "ipad");
  const canOriginal = () => playsCopy() && !["Español", "Unknown"].includes(subsShown());
  // The subtitles a download has with none picked, as the server says: with
  // English audio none, with another, English's.
  const usualSubs = () =>
    params.get("subs") === "unknown" ? "Unknown" : choice?.audio === "Français" ? "English" : "Off";
  // The menu shows those it will have: the ones picked, else the usual ones.
  const subsShown = () => choice?.subs ?? usualSubs();
  const sizeAt = (minutes, q) => ([ORIGINAL, ...LADDER].find((l) => l[0] === q)[1] * 1e6 * minutes * 60) / 8 / 1e9;
  // The largest that fits the screen and decodes smoothly: 1080p on a
  // computer, one step smaller on a phone with room for fewer than five.
  // For the device it's going to: an iPhone 720p, a computer or iPad 1080p.
  // The original instead, where it's offered and no larger.
  const suggested = (device) => {
    const step = LADDER.find(([q]) => q === (device.startsWith("iphone") ? "720p" : "1080p"));
    return canOriginal() && ORIGINAL[1] <= step[1] ? ORIGINAL[0] : step[0];
  };
  // The episodes a season's Download takes: those with a file of their own
  // (not the second half of a two-in-one), aired, in the library.
  const downloadable = (e) => !e[6]?.missing && !e[6]?.withPrev && e[3] <= today;

  /* ---------- The sample queue ---------- */
  const filmName = (id) => {
    const f = films.find((x) => x[0] === id);
    return f ? f[1].replace(/ \(\d{4}\)$/, "") : id;
  };
  const filmMinutes = (id) => filmCredits[id]?.minutes || 110;
  const showOf = (id) => shows.find((s) => s.id === id);
  const ep = (id, season, n) =>
    showOf(id)
      .seasons.find((s) => s.number === season)
      .episodes.find((e) => e[0] === n);
  const TENET = "film-1538251548";
  // The server's answer to a Try again it refuses.
  const TOO_MANY = "You have as many downloads waiting as you may. Remove one, or wait for one to reach its device.";
  const tenetState = {
    queued: { state: "queued" },
    converting: { state: "converting", pct: 42, left: "about 12 min" },
    original: { state: "converting", pct: 60, left: "about 1 min" },
    waiting: { state: "ready", device: isPhone() ? "ipad" : "iphone" },
    collecting: { state: "collecting", pct: 35 },
    room: { state: "room" },
    done: { state: "on_device" },
    failed: { state: "failed", reason: "The copy it was made from is no longer in the library." },
  }[dlParam];
  // Each download: the work (a film's id, or show/season/episode), its size,
  // who it's for, and where it is.
  const downloads = [];
  let lastId = 0;
  const byId = (id) => downloads.find((d) => d.id === id);
  // On a device or coming to it: not failed, nor to be removed from it as it next opens Bosh.
  const isThere = (d) => d.state !== "failed" && d.state !== "removing";
  // A new download of a key replaces its failed one for the same device, or the one that device is to remove.
  const add = (key, quality, state, extra = {}) => {
    const row = { key, quality, device: "here", profile: me(), id: String(++lastId), ...state, ...extra };
    // Where this device can't keep any, the sample's "here" rows went to a
    // device their profile downloads to: the iPhone, else the first allowed.
    // Where it could keep them but this profile may not download here, only
    // this profile's went elsewhere.
    if (row.device === "here" && (!canKeep() || (row.profile === me() && !keeps())))
      row.device =
        row.profile !== me()
          ? "mac"
          : allowed("iphone")
            ? "iphone"
            : boshIds().find(allowed) || boshIds().find((id) => id !== here());
    const old = downloads.findIndex(
      (d) => d.key === key && d.device === row.device && d.profile === row.profile && !isThere(d),
    );
    if (old >= 0) downloads.splice(old, 1);
    downloads.push(row);
  };
  // The account's other profiles with downloads of their own: Alex and Robin
  // when Simon looks (Simon and Robin for Alex, and so on).
  const [o1, o2] = H.accountOf(account).profiles.filter(
    (id) => id !== me() && H.downloadRights(id).to !== "off" && !H.appsOnly(H.downloadRights(id).to, account),
  );
  // One of this profile's on a device it may not download to is the first
  // other profile's, in the sample.
  const ownerOn = (device) => (device === "here" || allowed(device) ? me() : o1);
  if (dlParam !== "empty") {
    if (dlParam === "behind") add("film-1880810604", "1080p", { state: "collecting", pct: 60 }, { profile: o1 });
    if (tenetState)
      add(TENET, dlParam === "original" ? "Original" : "1080p", tenetState, { device: tenetState.device || "here" });
    if (dlParam === "several") {
      add(TENET, "720p", { state: "collecting", pct: 35 });
      add(TENET, "1080p", { state: "on_device" }, { device: "ipad" });
    }
    // ?dl=rows: Tenet here and on two devices of one name (the old iPhone
    // added), coming to one more, failed on another.
    if (dlParam === "rows") {
      const two = here() === "mac" ? ["iphone", "iphone-old"] : ["iphone-old", "mac"];
      add(TENET, "720p", { state: "on_device" });
      add(TENET, "720p", { state: "on_device" }, { device: two[0] });
      add(TENET, "1080p", { state: "converting", pct: 42, left: "about 12 min" }, { device: two[1] });
      add(
        TENET,
        "720p",
        { state: "failed", reason: "The copy it was made from is no longer in the library." },
        { device: "ipad" },
      );
    }
    if (dlParam === "refused")
      ["here", "ipad"].forEach((device) =>
        add(
          TENET,
          "1080p",
          { state: "failed", reason: "The server couldn’t convert it.", refused: TOO_MANY },
          { device },
        ),
      );
    if (dlParam === "away")
      add(TENET, "1080p", { state: "on_device" }, { device: here() === "mac" ? "iphone" : "mac" });
    if (dlParam === "removed") add(TENET, "1080p", { state: "removing" }, { device: "ipad" });
    if (dlParam === "failed-there")
      add(
        TENET,
        "1080p",
        { state: "failed", reason: "Downloads aren’t allowed for this profile any more.", there: true },
        { device: "ipad" },
      );
    add("show-slow-horses/5/1", "720p", { state: "on_device" });
    add("show-slow-horses/5/2", "720p", { state: "on_device" });
    add("show-slow-horses/5/3", "720p", { state: "on_device" });
    add(
      "show-slow-horses/5/4",
      "720p",
      // The episode fits. Only the larger film ahead of it needs room.
      dlParam === "room" || dlParam === "behind" ? { state: "ready" } : { state: "collecting", pct: 35 },
    );
    add("show-slow-horses/5/5", "720p", dlParam === "room" ? { state: "queued" } : { state: "ready" });
    add("show-slow-horses/5/6", "720p", { state: "queued" });
    add("film-6825120884", "720p", { state: "converting", pct: 42, left: "about 12 min" });
    // What the other devices hold, as of each one's last check-in.
    const at = (device) => ({ device, profile: ownerOn(device) });
    add("film-6808370288", "1080p", { state: "on_device" }, at("ipad"));
    const away = here() === "iphone" ? "mac" : "iphone";
    add("film-6793590242", "720p", { state: "on_device" }, at(away));
    add("film-6791110621", "720p", { state: "on_device" }, at(away));
    // Titles of their own, so a title's menu and a season's counts here
    // aren't another device's.
    add("film-6807575287", "1080p", { state: "on_device" }, at("ipad"));
    add("film-6817876384", "1080p", { state: "collecting", pct: 60 }, at("ipad"));
    add("film-6801608783", "1080p", { state: "on_device" }, at("ipad"));
    if (devices["iphone-old"]) {
      add("film-6805025142", "720p", { state: "on_device" }, at("iphone-old"));
      add("film-6817052242", "720p", { state: "ready" }, at("iphone-old"));
    }
    if (dlParam === "cleared") add("film-6808034868", "720p", { state: "waiting" }, at("ipad"));
    // The other profiles' own, here and on the others: each sees only its
    // own, and those who manage see them all.
    add("film-6824669312", "1080p", { state: "on_device" }, { profile: o1 });
    if (dlParam !== "behind") add("film-1880810604", "1080p", { state: "on_device" }, { profile: o1 });
    add("film-6786409023", "720p", { state: "on_device" }, { device: away === "mac" ? "ipad" : "iphone", profile: o1 });
    // Robin's are on the Study computer and the iPad, where Robin downloads.
    const o2here = { device: here() === "iphone" ? "mac" : "here", profile: o2 };
    add("film-1886871755", "720p", { state: "on_device" }, o2here);
    add("film-1817243265", "720p", { state: "ready" }, o2here);
    [
      ["film-1338530881", { state: "on_device" }],
      ["film-6779829484", { state: "on_device" }],
      ["film-521035514", { state: "on_device" }],
      ["film-1715087295", { state: "on_device" }],
      ["film-1592867461", { state: "converting", pct: 18, left: "about 30 min" }],
      ["film-6803706922", { state: "queued" }],
    ].forEach(([key, state]) => add(key, "720p", state, { device: "ipad", profile: o2 }));
    add("film-6800063149", "720p", {
      state: "failed",
      reason: "The copy it was made from is no longer in the library.",
    });
    if (dlParam === "season-there")
      [1, 2, 3, 4, 5].forEach((n) =>
        add(`show-slow-horses/5/${n}`, "720p", n < 4 ? { state: "on_device" } : { state: "queued" }, {
          device: here() === "ipad" ? "iphone" : "ipad",
        }),
      );
    if (dlParam === "season-failed")
      [1, 2].forEach((n) =>
        add(
          `show-slow-horses/5/${n}`,
          "720p",
          { state: "failed", reason: "The server couldn’t convert it." },
          { device: here() === "ipad" ? "iphone" : "ipad" },
        ),
      );
  }
  // One gone from the page. What another device has of it (a failed one's too, with `there`) stays until it's removed there.
  const drop = (d) => {
    if (d.there || (d.state === "on_device" && !forHere(d)))
      Object.assign(d, { state: "removing", there: false, reason: null });
    else downloads.splice(downloads.indexOf(d), 1);
  };
  const goesFrom = (d) => `goes from ${shortName(target(d))} the next time Bosh opens there.`;
  // "here" in the sample is this device.
  const target = (d) => (d.device === "here" ? here() : d.device);
  const forHere = (d) => canKeep() && target(d) === here();
  // This profile's on this device: what a title's control and its season
  // count, and what plays offline.
  const ownHere = (d) => own(d) && forHere(d) && keeps();
  // Still on its way: × cancels it. Otherwise × removes it from its device.
  const PENDING = ["queued", "converting", "ready", "collecting", "room", "waiting"];
  // A title's downloads, the profile's own (never another profile's), one
  // per device: this device's first. One removed on the Downloads page
  // (still drawn there, with Undo) is gone everywhere else.
  const entries = (key) => {
    const of = downloads.filter((d) => own(d) && !d.gone && d.key === key);
    return [...of.filter(forHere), ...of.filter((d) => !forHere(d))];
  };
  // What a download is: its title, its line, its picture, its length.
  function info(d) {
    const [id, season, n] = d.key.split("/");
    if (!season) {
      const f = films.find((x) => x[0] === id);
      return {
        title: filmName(id),
        line: String(f?.[2] || ""),
        art: `${id}.jpg`,
        poster: true,
        minutes: filmMinutes(id),
        play: `${id}/resume`,
      };
    }
    const e = ep(id, Number(season), Number(n));
    return {
      title: e[1],
      code: `S${season} E${n}`,
      show: showOf(id).title,
      line: `S${season} E${n} · ${e[1]}`,
      art: e[5],
      minutes: e[2],
      play: `${id}/${season}/${n}/${n === "1" ? "resume" : "start"}`,
    };
  }
  const sizeOf = (d) => sizeAt(info(d).minutes, d.quality);
  // A download by its whole name: "Tenet", "Slow Horses S5 E1".
  const fullName = (d) => {
    const s = info(d);
    return s.code ? `${s.show} ${s.code}` : s.title;
  };
  // Another profile's says whose: "Alex’s Heat".
  const whoseName = (d) => (own(d) ? fullName(d) : `${possessive(profileName(d.profile), "’")} ${fullName(d)}`);

  /* ---------- The control's words ---------- */
  // What the button says, and the line under the menu's title.
  function words(d) {
    const mine = forHere(d);
    // The control's words are few: the device's short name alone, its twins told apart in the menu.
    const who = shortOf(target(d));
    switch (d.state) {
      case "queued":
        return {
          icon: ic("clock"),
          label: mine ? "Queued" : `Queued for ${who}`,
          line: "Queued to be converted on the server.",
        };
      case "converting":
        return {
          icon: ring(d.pct, false),
          label: mine ? "Converting" : `Converting for ${who}`,
          pct: d.pct,
          line: `Converting on the server · ${d.pct}% · ${d.left}`,
        };
      case "ready":
        // Coming to this device, one at a time: the rest wait their turn.
        if (mine)
          return {
            icon: ic("clock"),
            label: "Waiting",
            line: "Waiting · it downloads once the one before it is done",
          };
        return {
          icon: ic("phone"),
          label: `Waiting for ${who}`,
          line: `Ready. It comes to ${esc(longName(target(d)))} the next time Bosh opens there.`,
        };
      case "collecting":
        return {
          icon: ring(d.pct, true),
          label: "Downloading",
          narrow: "Coming",
          pct: d.pct,
          line: `Downloading · ${gb((sizeOf(d) * d.pct) / 100)} of ${gb(sizeOf(d))}`,
        };
      case "room":
        return {
          icon: ic("room"),
          label: "Needs room",
          narrow: "No room",
          line: mine
            ? `Needs ${gb(sizeOf(d))}, and this device has ${gb(freeHere())} free. Remove a download to make room.`
            : `Needs ${gb(sizeOf(d))} of room on ${esc(longName(target(d)))}. It goes on once there’s room there.`,
        };
      // Its file was cleared before its device came for it (after 7 days, or
      // to make room for newer ones): made again when the device opens Bosh.
      case "waiting":
        // This device is the one opening Bosh: it's queued again at once.
        if (mine)
          return offline
            ? { icon: ic("clock"), label: "Cleared", line: "Made again when Bosh is reached." }
            : { icon: ic("clock"), label: "Queued", line: "Its file was cleared, so it’s being made again." };
        return {
          icon: ic("clock"),
          label: `Waiting for ${who}`,
          line: `Made again the next time Bosh opens on ${esc(longName(target(d)))}.`,
        };
      case "on_device":
        return mine
          ? {
              icon: ic("kept"),
              label: "Downloaded",
              narrow: "On device",
              line: `On this device · ${d.quality} · ${gb(sizeOf(d))}`,
              done: true,
            }
          : { icon: ic("kept"), label: `On ${who}`, line: `On ${esc(longName(target(d)))} · ${d.quality}` };
      // Until it next opens Bosh: then it's gone from there, and from here.
      case "removing":
        return { icon: ic("phone"), label: `Removed from ${who}`, short: "Removed", line: elsewhereWords(d) };
      case "failed":
        return { icon: ic("alert"), label: "Download failed", short: "Failed", line: esc(d.reason), failed: true };
    }
    return null;
  }

  // What the control says of a title's downloads, this device first: its
  // own under way or done; else one other device's ("On Mac"), or how many
  // ("On 2 devices", "For 2 devices" while some are still coming); else
  // the failed one's; else the one's its device is to remove.
  function summary(list) {
    if (!list.length) return null;
    const live = list.filter(isThere);
    const where = new Set(live.map(target));
    if (list.length > 1 && list.every((d) => d.state === "removing"))
      return {
        icon: ic("phone"),
        label: `Removed from ${list.length} devices`,
        short: "Removed",
        state: "removing",
      };
    const one =
      live.find(forHere) ||
      (where.size === 1 ? live[0] : null) ||
      (live.length ? null : list.find((d) => d.state === "failed") || list[0]);
    if (one) return { ...words(one), state: one.state };
    const all = live.every((d) => d.state === "on_device");
    return {
      icon: ic(all ? "kept" : "phone"),
      label: `${all ? "On" : "For"} ${where.size} devices`,
      state: all ? "on_device" : "several",
    };
  }

  /* ---------- The Download control on a work's page ---------- */
  // Shown where the profile may download and the copy is offered. At the
  // address on this network (plain http://) too: its menu says downloads
  // need Bosh's address, with a link to this page there.
  // The sample's children's profiles have downloads off in their limits.
  const limitsAllow = () => rights().to !== "off";
  const shown = () => !offline && limitsAllow();
  // A control's words, or on a phone (`short`), or only the narrowest (`narrow`), fewer where there are any: its name
  // has them in full.
  const labelled = (text, short, narrow) => {
    if (short) return `<span class="dl-full">${text}</span><span class="dl-short">${short}</span>`;
    return narrow ? `<span class="dl-wide">${text}</span><span class="dl-narrow">${narrow}</span>` : text;
  };
  function control(key, label) {
    if (!shown()) return "";
    const w = summary(entries(key));
    if (!w)
      return `<button type="button" class="sheet-secondary dl-control" data-dl-open="${esc(key)}" aria-haspopup="dialog" aria-label="Download ${esc(label)}">${ic("download")}<span>Download</span></button>`;
    const pct = w.pct != null ? ` <span class="dl-pct">${w.pct}%</span>` : "";
    // As on the narrowest phones, where they're what's read on it (downloads.css).
    const read = w.narrow && matchMedia("(max-width: 360px)").matches ? `${w.narrow}, ` : "";
    return `<button type="button" class="sheet-secondary dl-control is-${w.state}" data-dl-open="${esc(key)}" aria-haspopup="dialog" aria-label="${read}${esc(w.label)}${w.pct != null ? `, ${w.pct}%` : ""}: ${esc(label)}">${w.icon}<span>${labelled(esc(w.label), w.short, w.narrow)}${pct}</span></button>`;
  }
  window.downloadControl = (id, name) => control(id, name);
  // The offline player says the size it was downloaded at.
  window.boshDownloadQuality = (key) =>
    locked() ? undefined : downloads.find((d) => d.key === key && ownHere(d) && d.state === "on_device")?.quality;
  // Account's PIN note shows where downloads can be made.
  window.boshDownloadsAllowed = () => !insecure && limitsAllow();
  // Downloads, in the sidebar under My List and in the bottom bar after it:
  // like Live TV's entry, for a profile whose limits allow downloads (at the
  // address on this network, the page says they need Bosh's address). Where this device can't keep
  // them (a TV, Safari on an iPhone outside the Home Screen app), the page
  // follows the other devices' downloads, and says how to keep them here.
  const hasPage = () => limitsAllow();
  window.boshDownloadsNav = () =>
    hasPage()
      ? `<a href="#downloads" data-destination="downloads"><svg aria-hidden="true" viewBox="0 0 24 24"><path d="${P.download}"/></svg><span class="rail-name">Downloads</span></a>`
      : "";

  // Each device's share of a season: the profile's own, one per episode, this
  // device's first. Failed ones count only where every one did (`failed`),
  // and those a device is to remove only where it has nothing else.
  function shares(key) {
    const of = downloads.filter((d) => own(d) && !d.gone && d.key.startsWith(key + "/"));
    const by = new Map();
    const group = (d) => {
      const to = target(d);
      if (!by.has(to)) by.set(to, []);
      if (!by.get(to).some((x) => x.key === d.key)) by.get(to).push(d);
    };
    of.filter(isThere).forEach(group);
    for (const state of ["failed", "removing"]) {
      const had = new Set(by.keys());
      of.filter((d) => d.state === state && !had.has(target(d))).forEach(group);
    }
    const list = [...by].map(([device, ds]) => ({
      device,
      ds,
      failed: ds.every((d) => d.state === "failed"),
      removed: ds.every((d) => d.state === "removing"),
      mine: canKeep() && device === here(),
      done: ds.filter((d) => d.state === "on_device").length,
      coming: ds.filter((d) => d.state !== "on_device").length,
    }));
    return [...list.filter((x) => x.mine), ...list.filter((x) => !x.mine)];
  }
  // A season's: beside Mark as watched, saying how much of it is here.
  window.downloadSeason = (showObj, number) => {
    if (!shown() || number === 0) return "";
    const eps = showObj.seasons.find((s) => s.number === number).episodes.filter(downloadable);
    const keys = eps.map((e) => `${showObj.id}/${number}/${e[0]}`);
    if (!keys.length) return "";
    const key = `${showObj.id}/${number}`;
    const every = shares(key);
    const all_ = every.filter((x) => !x.failed && !x.removed);
    const name = `season ${number}`;
    // All asked for failed: said as a title's is.
    if (!all_.length && every.some((x) => x.failed))
      return `<button type="button" class="sheet-secondary dl-control dl-season is-failed" data-dl-open="${key}" aria-haspopup="dialog" aria-label="Download failed: ${name}">${ic("alert")}<span>${labelled("Download failed", "Failed")}</span></button>`;
    if (!all_.length && every.length) {
      const text = `Removed from ${every.length > 1 ? `${every.length} devices` : esc(shortOf(every[0].device))}`;
      return `<button type="button" class="sheet-secondary dl-control dl-season" data-dl-open="${key}" aria-haspopup="dialog" aria-label="${text}: ${name}">${ic("phone")}<span>${labelled(text, "Removed")}</span></button>`;
    }
    if (!all_.length)
      return `<button type="button" class="sheet-secondary dl-control dl-season" data-dl-open="${key}" aria-haspopup="dialog" aria-label="Download ${name}">${ic("download")}<span>Download ${name}</span></button>`;
    // This device's share where it has one; else one other device's, or how many.
    const one = all_[0].mine || all_.length === 1 ? all_[0] : null;
    if (!one) {
      const on = all_.every((x) => x.done === keys.length);
      const text = `${on ? "On" : "For"} ${all_.length} devices`;
      return `<button type="button" class="sheet-secondary dl-control dl-season${on ? " is-on_device" : ""}" data-dl-open="${key}" aria-haspopup="dialog" aria-label="${text}: ${name}">${ic(on ? "kept" : "phone")}<span>${text}</span></button>`;
    }
    const all = one.done === keys.length;
    const pct = Math.round((one.done / keys.length) * 100);
    const on = one.mine ? "" : shortOf(one.device);
    const text = all
      ? on
        ? `On ${esc(on)}`
        : `Season ${number} downloaded`
      : `${one.done} of ${keys.length} ${on ? `on ${esc(on)}` : "downloaded"}`;
    return `<button type="button" class="sheet-secondary dl-control dl-season${all ? " is-on_device" : ""}" data-dl-open="${key}" aria-haspopup="dialog" aria-label="${text}${one.coming ? `, ${one.coming} coming` : ""}: ${name}">${all ? ic("kept") : ring(pct, true)}<span>${text}</span></button>`;
  };

  // An episode's: a round button at the row's end, its state as its icon,
  // and in words in the row's line once it has one.
  window.downloadEpisode = (showObj, season, number, label) => {
    if (!shown()) return { button: "", line: "" };
    const key = `${showObj.id}/${season}/${number}`;
    const w = summary(entries(key));
    const button = `<button type="button" class="ep-dl${w ? ` is-${w.state}` : ""}" data-dl-open="${key}" aria-haspopup="dialog" aria-label="${w ? `${esc(w.label)}${w.pct != null ? `, ${w.pct}%` : ""}: ` : "Download "}${esc(label)}" title="${w ? esc(w.label) : "Download"}">${w ? w.icon : ic("download")}</button>`;
    const line = w
      ? `<span class="ep-dl-state is-${w.state}">${esc(w.label)}${w.pct != null ? ` ${w.pct}%` : ""}</span>`
      : "";
    return { button, line };
  };

  /* ---------- The Download menu ---------- */
  let trigger = null;
  function menu() {
    let m = document.getElementById("dl-menu");
    if (!m) {
      m = document.createElement("div");
      m.id = "dl-menu";
      m.className = "flyout more-menu dl-menu";
      m.popover = "auto";
      m.setAttribute("aria-labelledby", "dl-menu-title");
      document.body.append(m);
      m.addEventListener("toggle", (ev) => {
        trigger?.setAttribute("aria-expanded", String(ev.newState === "open"));
        // The ask closed without an answer: the download was still added, and
        // it's asked again at the next one.
        if (ev.newState === "closed" && m.dataset.asking) {
          delete m.dataset.asking;
          redraw(m.dataset.done, m.dataset.key);
          return;
        }
        if (ev.newState === "closed" && (!document.activeElement || document.activeElement === document.body))
          trigger?.focus();
      });
      addEventListener("resize", () => m.matches(":popover-open") && place());
    }
    return m;
  }
  // Under its button, kept inside the window; above it when there's more room
  // there. A sheet from the bottom on phones (.more-menu does that).
  function place() {
    const m = menu();
    // A phone's sheet and a TV's centered panel place themselves (CSS).
    if (isPhone() || isTV() || !trigger) {
      m.style.top = m.style.left = "";
      return;
    }
    const r = trigger.getBoundingClientRect(),
      edge = 12,
      gap = 6;
    const below = innerHeight - r.bottom - gap - edge;
    const top = below >= m.offsetHeight || below >= r.top ? r.bottom + gap : r.top - gap - m.offsetHeight;
    m.style.top = Math.max(edge, Math.min(top, innerHeight - edge - m.offsetHeight)) + "px";
    m.style.left = Math.max(edge, Math.min(r.left, innerWidth - edge - m.offsetWidth)) + "px";
  }
  // What a key is: a film, an episode, or a season (show/season).
  function subject(key) {
    const [id, season, n] = key.split("/");
    if (!season) return { kind: "film", title: filmName(id), minutes: filmMinutes(id), keys: [key] };
    const s = showOf(id).seasons.find((x) => x.number === Number(season));
    if (!n) {
      // The whole season: with some of it on a device, that device's entry offers the rest.
      const keys = s.episodes.filter(downloadable).map((e) => `${id}/${season}/${e[0]}`);
      const minutes = keys.reduce((sum, k) => sum + ep(id, Number(season), Number(k.split("/")[2]))[2], 0);
      return { kind: "season", title: `Season ${season}`, show: showOf(id).title, minutes, keys, season };
    }
    const e = ep(id, Number(season), Number(n));
    return { kind: "episode", title: `S${season} E${n} · ${e[1]}`, show: showOf(id).title, minutes: e[2], keys: [key] };
  }
  // The menu's foot: the Downloads page, where this device has one.
  const seeAll = () => (hasPage() ? `<a class="dl-all" href="#downloads" data-dl-close>See all downloads</a>` : "");
  // Where it can go: this device, where it keeps this profile's downloads,
  // then, with sending on, the others the profile may download to. Never
  // "any device": a download is always for one.
  const allTargets = () => [
    ...(keeps() ? [[here(), `This device (${longOf(here())})`]] : []),
    ...(rights().send
      ? boshIds()
          .filter((id) => id !== here() && allowed(id))
          .map((id) => [id, longName(id)])
      : []),
  ];
  // Download to another device leaves out the devices it's on or coming to.
  let skipping = [];
  // The chooser was opened from the menu's list.
  let fromList = false;
  const targets = () => allTargets().filter(([id]) => !skipping.includes(id));
  // A download can be asked for again only where one could be asked for now.
  const askableTo = (id) => allTargets().some(([x]) => x === id);
  const askable = (d) => askableTo(target(d));
  // Why this device isn't among them, in one line; where nowhere is, why not.
  function whyNotHere(none) {
    const where = elsewhere();
    const go = none && where ? ` Choose Download on ${esc(where)} instead.` : "";
    // Sending to another device still works from here; keeping one here doesn't.
    if (needsAddress()) return window.boshAddress.needs("Downloads to this device need") + go;
    if (here() === "tv")
      return `This TV’s browser can’t keep downloads.${none && !where ? " Choose Download on your phone, tablet or computer." : go}`;
    if (here() === "nokeep") return `This browser can’t keep downloads.${go}`;
    if (here() === "iphone-safari" && allowed(hereId()))
      return `To keep downloads on this iPhone, add Bosh to your Home Screen. <a href="#downloads" data-dl-close>How</a>`;
    // It could keep them, but not for this profile: the main profile chooses.
    const who = none || isMain() ? "" : `; ${esc(mainName())} can turn them on`;
    return `Downloads to this ${esc(shortOf(hereId()))} aren’t on for you${who}.${go}`;
  }
  // Refused by the server since the menu was drawn (a device taken off the
  // profile's list, or sending turned off): said at the menu's head, and
  // the menu redrawn with what's left.
  let refusal = "";
  // A choice of where it goes, among those allowed: the first, preselected;
  // one alone is said, not chosen.
  let choice = null;
  const chooserTitle = (s) =>
    `Download ${s.kind === "film" ? esc(s.title) : s.kind === "season" ? `season ${s.season}` : "episode"}`;
  function chooser(key) {
    const s = subject(key);
    const list = targets();
    // Opened from the menu's list, Back returns to it, and so does Escape.
    const back = fromList
      ? `<button type="button" class="dl-x dl-back" data-dl-back aria-label="Back" title="Back">${ic("back")}</button>`
      : "";
    // With nowhere to send it, there's nothing to cancel.
    const head = `<div class="menu-top">${back}<h2 id="dl-menu-title">${chooserTitle(s)}</h2><button type="button" class="menu-done" data-dl-close>${list.length ? "Cancel" : "Done"}</button></div>
      ${s.kind !== "film" ? `<p class="dl-subject">${esc(s.show)}${s.kind === "episode" ? ` · ${esc(s.title)}` : ""}</p>` : ""}
      ${refusal ? `<p class="dl-refused">${ic("alert")}<span>${refusal}</span></p>` : ""}`;
    // Nowhere this profile may download from here: why, and where it can.
    if (!list.length)
      return `${head}<div class="dl-nowhere">${ic(here() === "tv" ? "tv" : here() === "nokeep" || needsAddress() ? "browser" : "phone", "dl-icon")}<p>${whyNotHere(true)}</p></div>${seeAll()}`;
    if (!choice || !list.some(([id]) => id === choice.device))
      choice = { ...(choice || { audio: "English", subs: null }), device: list[0][0], picked: false };
    if (!choice.picked) choice.quality = suggested(choice.device);
    const why = keeps() ? "" : whyNotHere(false);
    const free =
      choice.device === here()
        ? `${gb(freeHere())} free on this device.`
        : `${esc(shortName(choice.device))} keeps them where it has room.`;
    if (choice.quality === "Original" && !canOriginal()) choice.quality = suggested(choice.device);
    const sizes = [...(canOriginal() ? [ORIGINAL] : []), ...LADDER]
      .map(
        ([q]) =>
          `<label class="dl-opt"><input type="radio" name="dl-size" value="${q}"${choice.quality === q ? " checked" : ""}><span class="dl-opt-mark">${ic("check")}</span><span class="dl-opt-name">${q === "Original" ? "Original · 1080p" : q}${q === suggested(choice.device) ? ' <span class="dl-suggest">Suggested</span>' : ""}</span><span class="dl-opt-size">${gb(sizeAt(s.minutes, q))}</span></label>`,
      )
      .join("");
    const select = (id, label, options, value) =>
      `<div class="dl-field"><label for="${id}">${label}</label><div class="dl-select"><select id="${id}">${options.map(([v, l]) => `<option value="${v}"${v === value ? " selected" : ""}>${esc(l)}</option>`).join("")}</select><svg viewBox="0 0 24 24" aria-hidden="true"><path d="M7 10l5 5 5-5"/></svg></div></div>`;
    return `${head}
      <form class="dl-form" data-dl-key="${esc(key)}">
        <fieldset class="dl-sizes"><legend>Size${s.kind === "season" ? `<span> · ${plural(s.keys.length, "episode")}</span>` : ""}</legend>${sizes}</fieldset>
        ${list.length === 1 ? `<div class="dl-field"><span class="dl-label" id="dl-for-l">For</span><p class="dl-for-one" aria-labelledby="dl-for-l">${esc(list[0][1])}</p></div>` : select("dl-for", "For", list, choice.device)}
        ${why ? `<p class="dl-why">${ic("phone")}<span>${why}</span></p>` : ""}
        <div class="dl-pair">${select(
          "dl-audio",
          "Audio",
          [
            ["English", "English"],
            ["Français", "Français"],
          ],
          choice.audio,
        )}${select(
          "dl-subs",
          "Subtitles",
          [
            ["Off", "Off"],
            ["English", "English"],
            ["English (SDH)", "English (SDH)"],
            ["Español", "Español"],
            ...(usualSubs() === "Unknown" ? [["Unknown", "Unknown"]] : []),
          ],
          subsShown(),
        )}</div>
        <p class="dl-free" id="dl-free">${free}</p>
        <button class="dl-go">${ic("download")}Download${s.kind === "season" ? ` ${plural(s.keys.length, "episode")}` : ""}</button>
      </form>${seeAll()}`;
  }
  // Download to another device, a secondary button under a rule, apart from
  // the devices' rows, where a device is left.
  // Where it's on none, only to be removed, it's Download again.
  const another = (taken) =>
    allTargets().some(([id]) => !taken.includes(id))
      ? `<div class="dl-another"><button type="button" class="dl-later" data-dl-another>${ic("download")}${taken.length ? "Download to another device" : "Download"}</button></div>`
      : "";
  // A menu's title, as the control words it: "Tenet · on 3 devices", "… for
  // 2 devices" while some are still coming; the title alone where all failed.
  const menuTitle = (title, live) => {
    if (!live.length) return title;
    const where = live.length > 1 ? `${live.length} devices` : live[0].mine ? "this device" : plainOf(live[0].device);
    return `${title} · ${live.every((x) => x.done) ? "on" : "for"} ${where}`;
  };
  // One device's row in a menu: the device in bold, its state in the muted
  // line under it, its actions as icon buttons at its end. Where another has
  // its name, a line of its own says when it last opened Bosh, with Rename
  // for one who manages. Each row a group named by its device.
  let named = 0;
  const whereRow = (device, mine, { state = "", line, bar = "", end = "", under = "" }) => {
    const id = `dl-where-${++named}`;
    const twin = !mine && twinNote(device);
    const told = twin ? ` ${id}-t` : "";
    const rename =
      twin && manager()
        ? `<button type="button" class="dl-rename-link" data-dl-rename="${device}" aria-label="Rename ${esc(longName(device))}">Rename</button>`
        : "";
    const note = twin
      ? `<p class="dl-where-twin"><span id="${id}-t">${esc(twin[0].toUpperCase() + twin.slice(1))}</span>${rename}</p>`
      : "";
    return `<div class="dl-where${state ? ` is-${state}` : ""}" role="group" aria-labelledby="${id}${told}"><div class="dl-where-main"><div class="dl-where-text"><h3 class="dl-where-name" id="${id}">${mine ? "This device" : esc(longOf(device))}</h3><p class="dl-where-line">${state === "failed" ? went(line) : line}</p>${note}</div>${end ? `<div class="dl-where-end">${end}</div>` : ""}</div>${bar}${under}</div>`;
  };
  // What went wrong, in a failed one's line, behind the alert icon.
  const went = (line) => `${ic("alert", "dl-icon dl-went")}${line}`;
  // One download in a title's menu: its device's row, where it is, and what can be done.
  function entry(d) {
    const w = words(d);
    const mine = forHere(d);
    const name = fullName(d);
    const where = mine ? "this device" : longName(target(d));
    const bar =
      w.pct != null
        ? `<progress class="dl-bar" max="100" value="${w.pct}" aria-label="${d.state === "converting" ? "Converted so far" : "Downloaded so far"}"></progress>`
        : "";
    const end = [];
    // The Downloads page's end buttons: the trash can or ×, by its state.
    if (d.state === "on_device") end.push(removeButton(d, "Remove", ` from ${where}`));
    else if (d.state === "failed") {
      if (askable(d))
        end.push(
          `<button type="button" class="dl-small-button" data-dl-again="${d.id}" aria-label="Try again: ${esc(name)} for ${esc(where)}">Try again</button>`,
        );
      end.push(removeButton(d, "Clear", ` for ${where}`));
    } else if (d.state !== "removing") end.push(removeButton(d, "Cancel", ` for ${where}`));
    // This device's in full; another's as Other devices says it, with its quality while it's on its way.
    const line =
      d.state === "on_device"
        ? `Downloaded · ${d.quality} · ${gb(sizeOf(d))}`
        : mine
          ? w.line
          : !isThere(d)
            ? esc(elsewhereWords(d))
            : `${esc(elsewhereWords(d))} · ${d.quality}`;
    return whereRow(target(d), mine, {
      state: d.state,
      line,
      bar,
      end: end.join(""),
      under: d.tried ? `<p class="dl-refused">${ic("alert")}<span>${d.refused}</span></p>` : "",
    });
  }
  // The devices a title or a season is on or coming to, failed ones' too: not those it's only to be removed from.
  const takenOf = (key) =>
    key.split("/").length === 2
      ? shares(key)
          .filter((x) => !x.removed)
          .map((x) => x.device)
      : entries(key)
          .filter((d) => d.state !== "removing")
          .map(target);
  // A title's menu once it has downloads: a row for each, this device's first, then Download to another device.
  function status(key, label) {
    const list = entries(key);
    const live = list
      .filter(isThere)
      .map((d) => ({ device: target(d), mine: forHere(d), done: d.state === "on_device" }));
    return `<div class="menu-top"><h2 id="dl-menu-title" tabindex="-1">${esc(menuTitle(label, live))}</h2><button type="button" class="menu-done" data-dl-close>Done</button></div>
      ${list.map(entry).join("")}${another(takenOf(key))}${seeAll()}`;
  }
  // A season with some of it asked for: each device's row, this device's
  // first, its Download the other N right under its line.
  function seasonStatus(key) {
    const s = subject(key);
    const total = s.keys.length;
    const list = shares(key);
    const rows = list
      .map((x) => {
        const size = x.ds.filter((d) => d.state === "on_device").reduce((n, d) => n + sizeOf(d), 0);
        const rest = s.keys.filter((k) => !x.ds.some((d) => d.key === k));
        const restMinutes = rest.reduce(
          (n, k) => n + ep(k.split("/")[0], Number(s.season), Number(k.split("/")[2]))[2],
          0,
        );
        const q = x.ds[0]?.quality || "720p";
        const here_ = x.mine && keeps();
        const restSize = `${q} · about ${gb(sizeAt(restMinutes, q))}`;
        const under =
          rest.length && askableTo(x.device)
            ? `<p class="dl-rest"><button type="button" class="dl-rest-button" data-dl-rest="${esc(key)}" data-dl-to="${esc(x.device)}" aria-label="Download the other ${rest.length}, ${restSize}, to ${x.device === here() ? "this device" : esc(longName(x.device))}">${ic("download")}Download the other ${rest.length}</button><span class="dl-rest-size">${restSize}</span></p>`
            : "";
        // Only to be removed from there: said, with nothing more to be done with it.
        if (x.removed) return whereRow(x.device, x.mine, { line: elsewhereWords(x.ds[0]) });
        const where = x.mine ? "this device" : esc(longName(x.device));
        // Every one failed there: how many, with Try again for them all and ×.
        if (x.failed) {
          const again = askableTo(x.device)
            ? `<button type="button" class="dl-small-button" data-dl-again-season="${esc(key)}" data-dl-to="${esc(x.device)}" aria-label="Try again: Season ${s.season} for ${where}">Try again</button>`
            : "";
          return whereRow(x.device, x.mine, {
            state: "failed",
            line: `${x.ds.length} failed`,
            end: `${again}<button type="button" class="dl-x" data-dl-clear-season="${esc(key)}" data-dl-to="${esc(x.device)}" aria-label="Clear Season ${s.season} for ${where}" title="Clear">${ic("close")}</button>`,
            under,
          });
        }
        // × for what's on its way there, at once, then the trash can for what's there, asked first.
        const button = (what, label, title, icon) =>
          `<button type="button" class="dl-x" data-dl-${what}="${esc(key)}" data-dl-to="${esc(x.device)}" aria-label="${label}" title="${title}">${ic(icon)}</button>`;
        const end =
          (x.coming
            ? button("cancel-season", `Cancel the ${plural(x.coming, "episode")} coming to ${where}`, "Cancel", "close")
            : "") +
          (x.done && (here_ || !x.mine)
            ? button(
                x.mine ? "remove-season" : "remove-season-from",
                `Remove season ${s.season} from ${where}`,
                "Remove",
                "trash",
              )
            : "");
        return whereRow(x.device, x.mine, {
          line: `${x.done} of ${plural(total, "episode")} downloaded${size ? ` · ${gb(size)}` : ""}${x.coming ? ` · <span class="dl-nowrap">${x.coming} more coming</span>` : ""}`,
          // While some are still to come: a share all there says so in its line.
          bar:
            x.done >= total
              ? ""
              : `<progress class="dl-bar" max="${total}" value="${x.done}" aria-label="Episodes on ${x.mine ? "this device" : esc(shortOf(x.device))}"></progress>`,
          end,
          under,
        });
      })
      .join("");
    const live = list
      .filter((x) => !x.failed && !x.removed)
      .map((x) => ({ device: x.device, mine: x.mine, done: x.done === total }));
    return `<div class="menu-top"><h2 id="dl-menu-title" tabindex="-1">${esc(menuTitle(`Season ${s.season}`, live))}</h2><button type="button" class="menu-done" data-dl-close>Done</button></div>
      ${rows}${another(takenOf(key))}${seeAll()}`;
  }
  // The menu's list, for the control that opened it.
  const listOf = (key) =>
    key.split("/").length === 2
      ? seasonStatus(key)
      : status(key, trigger.getAttribute("aria-label").replace(/^(.*?): /, ""));
  // Until it's known which devices it's on: then their list, or the chooser.
  const waiting = (key) =>
    `<div class="menu-top"><h2 id="dl-menu-title" tabindex="-1">${chooserTitle(subject(key))}</h2><button type="button" class="menu-done" data-dl-close>Cancel</button></div>
      <div class="dl-waiting" aria-busy="true"><i class="bone"></i><i class="bone"></i><i class="bone"></i></div>`;
  function openMenu(btn, mode) {
    const key = btn.dataset.dlOpen;
    trigger = btn;
    btn.setAttribute("aria-haspopup", "dialog");
    const m = menu();
    const parts = key.split("/");
    const isSeason = parts.length === 2;
    const any = isSeason ? shares(key).length : entries(key).length;
    choice = null;
    refusal = "";
    skipping = [];
    fromList = false;
    m.innerHTML = dlParam === "loading" ? waiting(key) : mode === "choose" || !any ? chooser(key) : listOf(key);
    m.dataset.key = key;
    m.showPopover();
    place();
    (
      m.querySelector(".dl-opt input:checked") ||
      // A menu with rows starts on its title, not on a trash can a second press would act on.
      m.querySelector("h2[tabindex]") ||
      m.querySelector(".dl-nowhere a") ||
      m.querySelector(".dl-all") ||
      m.querySelector("[data-dl-close]")
    )?.focus();
  }
  // From the chooser back to the menu's list, focus on what opened it.
  function backToList() {
    const m = menu();
    const key = m.dataset.key;
    skipping = [];
    fromList = false;
    refusal = "";
    m.innerHTML = listOf(key);
    place();
    m.querySelector("[data-dl-another]")?.focus();
  }
  // Escape, and a TV's Back, go back a step first, before they'd close the menu.
  document.addEventListener(
    "keydown",
    (e) => {
      if (e.key !== "Escape" || !document.querySelector("#dl-menu:popover-open [data-dl-back]")) return;
      e.preventDefault();
      e.stopPropagation();
      backToList();
    },
    true,
  );
  document.addEventListener("click", (e) => {
    const open = e.target.closest("[data-dl-open]");
    if (open) {
      openMenu(open);
      return;
    }
    if (e.target.closest("[data-dl-close]")) {
      menu().hidePopover();
      return;
    }
    const remove = e.target.closest("[data-dl-remove]");
    if (remove) {
      const d = byId(remove.dataset.dlRemove);
      const key = d.key;
      // Another device's, from a title's menu: asked first, as its file goes there.
      if (remove.closest("#dl-menu") && d.state === "on_device" && !forHere(d)) {
        menu().hidePopover();
        askRemoveFrom(d);
        return;
      }
      // Offline, a removed download can't come back until Bosh is reachable: ask first.
      if (offline && d.state === "on_device") {
        askRemove(key);
        return;
      }
      // Another device's, on Other devices (or where this one can't keep
      // any): the row stays until the page is left, saying so, with Undo (a
      // TV's remote presses OK easily, and the download can only be asked
      // for again).
      const word = PENDING.includes(d.state) ? "Canceled" : "Removed";
      if (
        location.hash.startsWith("#downloads") &&
        (!keeps() || (!offline && location.hash.startsWith("#downloads/other")))
      ) {
        d.gone = true;
        redraw(`${word} ${whoseName(d)}. Undo is beside it.`, key);
        document.querySelector(`[data-dl-undo="${d.id}"]`)?.focus();
        return;
      }
      drop(d);
      menu().hidePopover();
      redraw(d.state === "removing" ? `${whoseName(d)} ${goesFrom(d)}` : `${word} ${whoseName(d)}.`, key);
      return;
    }
    const undo = e.target.closest("[data-dl-undo]");
    if (undo) {
      const d = byId(undo.dataset.dlUndo);
      delete d.gone;
      redraw(`${whoseName(d)} is back.`, d.key);
      document.querySelector(`[data-dl-remove="${d.id}"]`)?.focus();
      return;
    }
    const again = e.target.closest("[data-dl-again]");
    if (again) {
      const d = byId(again.dataset.dlAgain);
      if (!askable(d)) return;
      if (dlParam === "refused") {
        // Refused: it stays as it was, and why is said, and shows: in its row on Downloads, under it in the menu.
        say(TOO_MANY);
        const m = again.closest("#dl-menu");
        if (!m) return;
        d.refused = TOO_MANY;
        d.tried = true;
        m.innerHTML = listOf(d.key);
        place();
        m.querySelector(`[data-dl-again="${d.id}"]`).focus();
        return;
      }
      Object.assign(d, { state: "queued", pct: null, reason: null });
      menu().hidePopover();
      redraw(`${fullName(d)} is queued again.`, d.key);
      return;
    }
    // A device's failed ones of a season: each asked for again, or cleared.
    const failedSeason = e.target.closest("[data-dl-again-season], [data-dl-clear-season]");
    if (failedSeason) {
      const retry = failedSeason.dataset.dlAgainSeason;
      const key = retry || failedSeason.dataset.dlClearSeason;
      const share = shares(key).find((x) => x.device === failedSeason.dataset.dlTo);
      if (!share?.failed || (retry && !askableTo(share.device))) return;
      for (const d of share.ds)
        if (retry) Object.assign(d, { state: "queued", pct: null, reason: null });
        else drop(d);
      menu().hidePopover();
      const going = share.ds.find((d) => d.state === "removing");
      redraw(`${subject(key).title} ${going ? goesFrom(going) : retry ? "is queued again." : "cleared."}`, key);
      return;
    }
    if (e.target.closest("[data-dl-back]")) {
      backToList();
      return;
    }
    const anotherRow = e.target.closest("[data-dl-another]");
    if (anotherRow) {
      const m = menu();
      const key = m.dataset.key;
      // The usual chooser, in the menu's place, without the devices it's on or coming to. What was picked before Back
      // is still picked.
      skipping = takenOf(key);
      fromList = true;
      m.innerHTML = chooser(key);
      place();
      m.querySelector(".dl-opt input:checked")?.focus();
      return;
    }
    const rest = e.target.closest("[data-dl-rest]");
    if (rest) {
      const key = rest.dataset.dlRest;
      // The rest of the season, to the device whose share it is.
      const to = rest.dataset.dlTo;
      if (!askableTo(to)) return;
      const share = shares(key).find((x) => x.device === to);
      const device = to === here() ? "here" : to;
      subject(key)
        .keys.filter((k) => !share?.ds.some((d) => d.key === k))
        .forEach((k) => add(k, share?.ds[0]?.quality || "720p", { state: "queued" }, { device }));
      menu().hidePopover();
      redraw(`The rest of the season is queued for ${deviceName(target({ device }))}.`, key);
      return;
    }
    const cancelSeason = e.target.closest("[data-dl-cancel-season]");
    if (cancelSeason) {
      const key = cancelSeason.dataset.dlCancelSeason;
      const to = cancelSeason.dataset.dlTo;
      const list = shares(key)
        .find((x) => x.device === to)
        .ds.filter((d) => d.state !== "on_device");
      list.forEach(drop);
      menu().hidePopover();
      redraw(`Canceled ${plural(list.length, "episode")} for ${deviceName(to)}.`, key);
      return;
    }
    const seasonFrom = e.target.closest("[data-dl-remove-season-from]");
    if (seasonFrom) {
      menu().hidePopover();
      askRemoveSeasonFrom(seasonFrom.dataset.dlRemoveSeasonFrom, seasonFrom.dataset.dlTo);
      return;
    }
    const removeSeason = e.target.closest("[data-dl-remove-season]");
    if (removeSeason) {
      menu().hidePopover();
      askRemove(removeSeason.dataset.dlRemoveSeason);
    }
  });
  document.addEventListener("change", (e) => {
    const form = e.target.closest?.(".dl-form");
    if (!form) return;
    choice[
      { "dl-size": "quality", "dl-for": "device", "dl-audio": "audio", "dl-subs": "subs" }[e.target.name || e.target.id]
    ] = e.target.value;
    if (e.target.name === "dl-size") choice.picked = true;
    // Picture subtitles are burned in: the original goes from Size, and comes back.
    // The usual subtitles follow the audio.
    if (["dl-for", "dl-audio", "dl-subs"].includes(e.target.id)) {
      const m = menu(),
        key = m.dataset.key,
        keep = choice;
      m.innerHTML = chooser(key);
      choice = keep;
      place();
      m.querySelector(`#${e.target.id}`).focus();
    }
  });
  document.addEventListener("submit", (e) => {
    const form = e.target.closest(".dl-form");
    if (!form) return;
    e.preventDefault();
    const s = subject(form.dataset.dlKey);
    // A menu drawn before the profile's permissions changed: the server
    // refuses a device no longer allowed, or sending now off, and the menu
    // says so at its head, redrawn with what's left (?dl=refuse-…).
    if (dlParam.startsWith("refuse-") && !refusal && choice.device !== here()) {
      if (dlParam === "refuse-device") {
        refused.device.add(choice.device);
        refusal = `${esc(longName(choice.device))} isn’t one of your download devices any more.`;
      } else {
        refused.send = true;
        refusal = "Starting downloads from another device is off for you now.";
      }
      // What happened, and what's left to do.
      rightsNow = null;
      refusal += targets().length ? " Nothing was queued; choose again below." : " Nothing was queued.";
      menu().innerHTML = chooser(form.dataset.dlKey);
      place();
      const m = menu();
      (
        m.querySelector("#dl-for") ||
        m.querySelector(".dl-opt input:checked") ||
        m.querySelector("[data-dl-close]")
      )?.focus();
      say(refusal);
      return;
    }
    const device = choice.device === here() ? "here" : choice.device;
    s.keys.forEach((k, i) =>
      add(k, choice.quality, i === 0 ? { state: "converting", pct: 0, left: "about 20 min" } : { state: "queued" }, {
        device,
      }),
    );
    const done = `${s.kind === "season" ? plural(s.keys.length, "episode") : s.title} queued for ${deviceName(device === "here" ? here() : device)}.`;
    // The first download for this device asks, in the menu, whether to be told
    // when downloads are ready; the browser's own prompt follows only Allow.
    if (device === "here" && pushPossible() && push === "unasked") {
      menu().innerHTML = pushAsk(done);
      Object.assign(menu().dataset, { asking: "1", done });
      menu().querySelector("[data-push=allow]").focus();
      say(done);
      return;
    }
    menu().hidePopover();
    redraw(done, form.dataset.dlKey);
  });
  function pushAsk(done) {
    return `<div class="menu-top"><h2 id="dl-menu-title">${esc(done)}</h2></div>
      <div class="dl-ask">${ic("bell", "dl-icon dl-ask-icon")}<p id="dl-ask-q">Get a notification when downloads are ready to collect?</p></div>
      <div class="dl-ask-actions" role="group" aria-labelledby="dl-ask-q"><button type="button" class="dl-go" data-push="allow">Allow</button><button type="button" class="dl-later" data-push="later">Not now</button></div>`;
  }
  document.addEventListener("click", (e) => {
    const b = e.target.closest("[data-push]");
    if (!b) return;
    setPush(b.dataset.push === "allow");
    if (push === "on") window.boshNotifications.setDownloads(true);
    delete menu().dataset.asking;
    const key = menu().dataset.key;
    menu().hidePopover();
    redraw(
      push === "on"
        ? "Notifications on."
        : push === "refused"
          ? "Notifications couldn’t be turned on. Downloads says why."
          : "No notifications. Turn them on in Downloads.",
      key,
    );
  });
  // Removing a season, or everything, asks first: the files go from this device.
  // On the Downloads page, what it shows (everyone's, for a manager who
  // chose Everyone); on a title, this profile's own.
  const removable = (d) =>
    forHere(d) && d.state === "on_device" && (location.hash.startsWith("#downloads") ? visible(d) : own(d));
  const inScope = (d, key) => key === "all" || d.key === key || d.key.startsWith(key + "/");
  function askRemove(key) {
    const all = key === "all";
    const list = downloads.filter((d) => removable(d) && inScope(d, key));
    const one = list.length === 1 && list[0].key === key;
    if (!list.length) return;
    const size = list.reduce((n, d) => n + sizeOf(d), 0);
    const what = all ? `all ${list.length} downloads` : one ? whoseName(list[0]) : `season ${key.split("/")[1]}`;
    // In Everyone, more than one profile's: whose they are.
    const mixed = new Set(list.map((d) => d.profile)).size > 1 ? `: ${byWhom(list)}` : "";
    window.boshAdmin.openDialog(
      `<h2 id="adm-dialog-title">Remove ${esc(what)} from this device?</h2><div class="dialog-lede"><p>That frees ${gb(size)}${mixed}. ${all ? "They" : one ? "It" : "Its episodes"} can be downloaded again ${offline ? "once Bosh is reachable" : "while Bosh is reachable"}.</p></div><div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button><button type="button" class="btn danger-fill" data-dl-confirm="${esc(key)}">Remove ${all ? `${list.length} downloads` : one ? "it" : plural(list.length, "episode")}</button></div>`,
      false,
    );
  }
  // Another device's copy, from a title's menu.
  function askRemoveFrom(d) {
    window.boshAdmin.openDialog(
      `<h2 id="adm-dialog-title">Remove ${esc(fullName(d))} from ${esc(longName(target(d)))}?</h2><div class="dialog-lede"><p>The file on ${esc(plainOf(target(d)))} goes the next time Bosh opens there. It can be downloaded again while Bosh is reachable.</p></div><div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button><button type="button" class="btn danger-fill" data-dl-confirm-from="${d.id}">Remove</button></div>`,
      false,
    );
  }
  // What another device has of a season, from its menu.
  function askRemoveSeasonFrom(key, to) {
    const { done, coming } = shares(key).find((x) => x.device === to);
    const files = done === 1 ? "The file" : `The ${done} files`;
    const [go, they] = done === 1 ? ["goes", "It"] : ["go", "They"];
    const left = coming
      ? ` The ${coming} still on ${coming === 1 ? "its way isn’t" : "their way aren’t"} canceled.`
      : "";
    window.boshAdmin.openDialog(
      `<h2 id="adm-dialog-title">Remove season ${key.split("/")[1]} from ${esc(longName(to))}?</h2><div class="dialog-lede"><p>${files} on ${esc(plainOf(to))} ${go} the next time Bosh opens there. ${they} can be downloaded again while Bosh is reachable.${left}</p></div><div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button><button type="button" class="btn danger-fill" data-dl-confirm-season-from="${esc(key)}" data-dl-to="${esc(to)}">Remove${done === 1 ? "" : ` ${done} downloads`}</button></div>`,
      false,
    );
  }
  document.addEventListener("click", (e) => {
    const from = e.target.closest("[data-dl-confirm-season-from]");
    if (!from) return;
    const { dlConfirmSeasonFrom: key, dlTo: to } = from.dataset;
    const list = shares(key)
      .find((x) => x.device === to)
      .ds.filter((d) => d.state === "on_device");
    list.forEach((d) => (d.state = "removing"));
    from.closest("dialog").close();
    setTimeout(() =>
      redraw(
        `${plural(list.length, "download")} ${list.length === 1 ? "goes" : "go"} from ${shortName(to)} the next time Bosh opens there.`,
        key,
      ),
    );
  });
  document.addEventListener("click", (e) => {
    const from = e.target.closest("[data-dl-confirm-from]");
    if (!from) return;
    const d = byId(from.dataset.dlConfirmFrom);
    d.state = "removing";
    from.closest("dialog").close();
    setTimeout(() => redraw(`${fullName(d)} ${goesFrom(d)}`, d.key));
  });
  document.addEventListener("click", (e) => {
    const yes = e.target.closest("[data-dl-confirm]");
    if (!yes) return;
    const key = yes.dataset.dlConfirm;
    const gone = downloads.filter((d) => removable(d) && inScope(d, key));
    gone.forEach((d) => downloads.splice(downloads.indexOf(d), 1));
    yes.closest("dialog").close();
    // After the dialog hands focus back, which it does as it closes.
    setTimeout(() => redraw(`Removed ${plural(gone.length, "download")}.`, key));
  });
  // Draws the page again in place, keeping the scroll, and says what changed.
  function redraw(message, key) {
    const y = scrollY;
    if (location.hash.startsWith("#downloads")) renderPage();
    else if (typeof rerenderWork === "function") rerenderWork("", `[data-dl-open="${CSS.escape(key)}"]`);
    scrollTo(0, y);
    (document.querySelector(`[data-dl-open="${CSS.escape(key)}"]`) || document.querySelector("#view h1"))?.focus({
      preventScroll: true,
    });
    say(message);
  }

  /* ---------- The Downloads page ---------- */
  const row = (d, opts = {}) => {
    const s = info(d);
    const w = words(d);
    // Past a profile's offline limit, what's here waits for Bosh to play.
    // Only the profile's own play: another's may be a title it doesn't see.
    const playable = d.state === "on_device" && ownHere(d) && !locked();
    const art = `<span class="dl-art${s.poster ? " is-poster" : ""}"><img src="${s.art}" alt="" loading="lazy" onerror="this.remove()">${playable ? '<i class="play-mark" aria-hidden="true"></i>' : ""}</span>`;
    // In its show's group an episode is its code and name; elsewhere it
    // names its show first, as the code alone doesn't say what it is.
    const title = s.code
      ? `<strong>${opts.withShow ? `${esc(s.show)} · ${esc(s.code)}` : `${esc(s.code)} · ${esc(s.title)}`}</strong>`
      : `<strong>${esc(s.title)}</strong>`;
    // In Everyone, each row says whose it is, first: "Alex · 720p · 1.0 GB".
    const who = everyone()
      ? `<span class="dl-who"><span class="hh-avatar tone-${H.profiles[d.profile]?.tone || 1}" aria-hidden="true">${boshInitial(profileName(d.profile))}</span>${own(d) ? "You" : esc(profileName(d.profile))}</span>`
      : "";
    const facts = [who, opts.withShow && s.code ? esc(s.title) : "", `${d.quality} · ${gb(sizeOf(d))}`]
      .filter(Boolean)
      .join(" · ");
    // As Play does: the download offline, out of reach or away from home (states.js).
    const kept = offline || !!window.boshServerLost?.() || !!window.boshAway?.();
    const play = kept ? `${s.play.replace(/\/(resume|start)$/, "")}/resume/state-offline` : s.play;
    // Gone from the page, it's drawn as one that's going, however it ended: no failure any more.
    const state = d.gone ? "removing" : d.state;
    const lead = playable
      ? `<a class="dl-main" href="#play/${play}" aria-label="Play ${esc(s.code ? `${s.show} ${s.code}, ${s.title}` : s.title)}">${art}<span class="dl-text">${title}<small>${facts}</small></span></a>`
      : `<${opts.opens ? `button type="button" data-dl-open="${esc(d.key)}" aria-label="${esc(w.label)}: ${esc(s.code ? `${s.show} ${s.code}` : s.title)}"` : "div"} class="dl-main">${art}<span class="dl-text">${title}<small>${opts.state ? `${who ? `${who} · ` : ""}${opts.withShow && s.code ? `${esc(s.title)} · ` : ""}<span class="dl-row-state is-${state}">${opts.state}</span>` : facts}</small>${w.pct != null && !offline && !d.gone ? `<progress class="dl-bar" max="100" value="${w.pct}" aria-label="${esc(w.label)}"></progress>` : ""}</span></${opts.opens ? "button" : "div"}>`;
    const end = opts.end ?? "";
    return `<li class="dl-row is-${state}${d.gone ? " is-gone" : ""}${locked() && d.state === "on_device" ? " is-locked" : ""}">${lead}${end}</li>`;
  };
  // A trash can where it deletes a download that's on a device; × where it
  // cancels one not there yet, or clears a failed one. Named in full:
  // "Remove Heat from this device", "Cancel Heat for iPad".
  const removeButton = (d, label, where = "") =>
    `<button type="button" class="dl-x" data-dl-remove="${d.id}" aria-label="${label} ${esc(whoseName(d))}${esc(where)}" title="${label}">${ic(d.state === "on_device" ? "trash" : "close")}</button>`;

  // A failed one's Try again: the profile's own, where it could be asked for now.
  const againButton = (d, where = "") =>
    offline || !own(d) || !askable(d)
      ? ""
      : `<button type="button" class="btn secondary small" data-dl-again="${d.id}"${where ? ` aria-label="Try again: ${esc(fullName(d))}${esc(where)}"` : ""}>Try again</button>`;

  /* ---------- Installing, and where this device can't keep downloads ---------- */
  // The app icon, as it will sit on the Home Screen or in the Dock.
  const appIcon = `<img class="dl-app-icon" src="brand/app-icon-any-192.png" alt="" width="48" height="48">`;
  const step = (n, html) => `<li><span class="dl-step-n" aria-hidden="true">${n}</span><span>${html}</span></li>`;
  // Where keeping downloads works without installing (Chrome, Edge, Safari on
  // a Mac, Android), a tip that can be put away: installed, the browser is
  // less likely to clear them. The browser's own prompt where it offers one.
  let tipGone = false;
  function installTip() {
    if (tipGone || !["prompt", "android", "mac-safari"].includes(installHow)) return "";
    const title = {
      prompt: "Install Bosh as an app",
      android: "Add Bosh to your Home screen",
      "mac-safari": "Add Bosh to your Dock",
    }[installHow];
    const how =
      installHow === "mac-safari"
        ? `<p class="dl-tip-how">In Safari’s menu bar, choose <b>File</b> › <b>Add to Dock</b>.</p>`
        : `<button type="button" class="btn secondary small" data-dl-install>Install</button>`;
    return `<aside class="dl-tip" aria-labelledby="dl-tip-h">${appIcon}<div class="dl-tip-body"><h2 id="dl-tip-h">${title}</h2><p>${
      installHow === "mac-safari"
        ? "Safari clears what a site keeps after a week away; the Dock app keeps its own downloads, made again there."
        : "Once it’s installed, this browser is less likely to clear your downloads."
    }</p>${how}</div><button type="button" class="dl-x" data-dl-tip-off aria-label="Not now: ${title}" title="Not now">${ic("close")}</button></aside>`;
  }
  document.addEventListener("click", (e) => {
    const off = e.target.closest("[data-dl-tip-off]");
    const install = e.target.closest("[data-dl-install]");
    if (!off && !install) return;
    // Install: the browser's own prompt (beforeinstallprompt) answers, then
    // the tip goes. Not now: it goes, and isn't shown in this browser again.
    tipGone = true;
    redraw(install ? "Bosh is installed. Open it from your apps to keep downloads there." : "Tip put away.", "");
  });

  // Where this device can't keep downloads: what this browser can do about it
  // in the panel the storage takes elsewhere, then each device's downloads.
  function herePanel() {
    if (needsAddress())
      return `<section class="dl-here is-cant" aria-labelledby="dl-here-h">${ic("browser", "dl-empty-icon")}<div class="dl-here-body"><h2 id="dl-here-h">Downloads to this device need Bosh’s address</h2><p>Installing Bosh as an app does too. ${window.boshAddress.openAt()}</p></div></section>`;
    // It could keep them, but this profile may not download here: where it
    // may, and whether Download here sends there.
    if (couldKeep() || (here() === "iphone-safari" && !allowed(hereId()))) {
      const where = elsewhere();
      return `<section class="dl-here is-cant" aria-labelledby="dl-here-h">${ic("phone", "dl-empty-icon")}<div class="dl-here-body"><h2 id="dl-here-h">Downloads to this device aren’t on for you</h2><p>${
        !where
          ? isMain()
            ? "Choose Download on a film or an episode to send it to another of your devices."
            : `${esc(mainName())} chooses the devices you download to.`
          : rights().send
            ? `Choose Download on a film or an episode to send it to ${esc(where)}.`
            : `You download on ${esc(where)}. Choose Download there.`
      }</p></div></section>`;
    }
    if (here() === "iphone-safari")
      return `<section class="dl-here" aria-labelledby="dl-here-h">${appIcon}<div class="dl-here-body"><h2 id="dl-here-h">Keep downloads on this iPhone</h2><p>Safari keeps them only in Bosh’s Home Screen app.</p>
        <ol class="dl-steps">${step(1, `Tap <b>Share</b> ${ic("share", "dl-icon dl-glyph")} in Safari’s toolbar.`)}${step(2, `Choose <b>Add to Home Screen</b> ${ic("addsq", "dl-icon dl-glyph")}.`)}${step(3, "Open Bosh from your Home Screen.")}</ol></div></section>`;
    const tv = here() === "tv";
    return `<section class="dl-here is-cant" aria-labelledby="dl-here-h">${ic(tv ? "tv" : "browser", "dl-empty-icon")}<div class="dl-here-body"><h2 id="dl-here-h">${tv ? "This TV’s browser can’t keep downloads" : "This browser can’t keep downloads"}</h2><p>${
      tv
        ? rights().send
          ? `Choose Download on a film or an episode to send it to ${esc(elsewhere() || "your phone, tablet or computer")}.`
          : `Choose Download on ${esc(elsewhere() || "your phone, tablet or computer")} instead.`
        : `Open Bosh in a current Chrome, Edge, Firefox or Safari to keep them here.${rights().send ? " Download on a title still sends one to your other devices." : ""}`
    }</p></div></section>`;
  }
  // A row's words where its device has its own heading.
  function elsewhereWords(d) {
    switch (d.state) {
      case "queued":
        return "Queued on the server";
      case "converting":
        return `Converting ${d.pct}% · ${d.left}`;
      case "ready":
        return "Ready · it comes when Bosh opens there";
      case "collecting":
        return `Downloading ${d.pct}%`;
      case "room":
        return `Needs ${gb(sizeOf(d))} of room there`;
      case "waiting":
        return "Cleared before it came · made again when Bosh opens there";
      case "on_device":
        return `Downloaded · ${d.quality} · ${gb(sizeOf(d))}`;
      case "removing":
        return "Removed · it goes when Bosh opens there";
      default:
        return d.reason;
    }
  }
  // In a device's ⋯ menu; This device's own Rename is a quiet button.
  const rename = (id) =>
    `<button type="button" data-dl-rename="${id}" aria-label="Rename ${esc(longName(id))}">${ic("pencil")}<span>Rename</span></button>`;
  const renameHere = () =>
    `<button type="button" class="btn quiet small" data-dl-rename="${here()}" aria-label="Rename ${esc(longName(here()))}">Rename</button>`;
  // A menu's item gives focus to its ⋯ first, so the dialog it opens hands focus back there.
  const toMore = (el) =>
    el.closest(".dl-dev-menu") && document.querySelector(`[popovertarget="${el.closest(".dl-dev-menu").id}"]`)?.focus();
  const forget = (id) =>
    `<button type="button" class="dl-danger" data-dl-forget="${id}" aria-label="Remove ${esc(longName(id))}">${ic("trash")}<span>Remove</span></button>`;
  // Rename and Remove behind ⋯ at the end of a device's heading: lighter than its downloads.
  const deviceMenu = (id) =>
    `<span class="dl-dev-acts"><button type="button" class="dl-x dl-dev-more" popovertarget="dl-more-${id}" aria-label="More for ${esc(longName(id))}" title="More">${ic("more")}</button><div class="flyout more-menu dl-dev-menu" id="dl-more-${id}" popover aria-label="More for ${esc(longName(id))}">${rename(id)}${forget(id)}</div></span>`;
  // Removing a device forgets it and ends its downloads, asked first: they
  // go from it the next time Bosh opens there, and it comes back as a new
  // device then. One unseen for a year with nothing waiting goes by itself.
  // Only those who manage remove a device, and it ends every profile's
  // downloads there, so the dialog says whose: "4 of yours and 6 of Robin’s".
  function askForget(id) {
    const list = downloads.filter((d) => target(d) === id && !d.gone && d.state !== "failed");
    const n = list.length;
    const profs = new Set(list.map((d) => d.profile));
    const ends = !n
      ? ""
      : profs.size > 1
        ? `Its ${plural(n, "download")} end: ${byWhom(list)}. They go from it the next time Bosh opens there. `
        : profs.has(me())
          ? `Its ${plural(n, "download")} end, and go from it the next time Bosh opens there. `
          : `Its ${plural(n, "download")} end, all ${esc(possessive(profileName(list[0].profile), "’"))}, and go from it the next time Bosh opens there. `;
    // A profile that downloads only on chosen devices loses this one from
    // its list, and it comes back as a new device, not on it.
    const narrowed = H.accountOf(account)
      .profiles.filter((pid) => {
        const to = H.downloadRights(pid).to;
        return Array.isArray(to) && to.includes(id);
      })
      .map((pid) => {
        const left = H.rightsDevices(pid)
          .filter((x) => x.id !== id)
          .map((x) => shortName(x.id));
        return `${esc(profileName(pid))} then downloads ${left.length ? `only on ${esc(H.listOf(left))}` : `nowhere, until ${esc(mainName())} chooses a device`}.`;
      })
      .join(" ");
    // A Jellyfin app is signed out: it's known only from its sign-in.
    const again = devices[id].app
      ? `${esc(shortOf(id))} is signed out. If it signs in again, it’s added as a new device.`
      : "If Bosh opens there again, it’s added as a new device.";
    window.boshAdmin.openDialog(
      `<h2 id="adm-dialog-title">Remove ${esc(longName(id))}?</h2><div class="dialog-lede"><p>${ends}${again}${narrowed ? ` ${narrowed}` : ""}</p></div><div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button><button type="button" class="btn danger-fill" data-dl-forget-yes="${id}">Remove device</button></div>`,
      false,
    );
  }
  document.addEventListener("click", (e) => {
    const b = e.target.closest("[data-dl-forget]");
    if (b) {
      toMore(b);
      return askForget(b.dataset.dlForget);
    }
    const yes = e.target.closest("[data-dl-forget-yes]");
    if (!yes) return;
    const id = yes.dataset.dlForgetYes;
    const name = longName(id);
    for (let i = downloads.length - 1; i >= 0; i--) if (target(downloads[i]) === id) downloads.splice(i, 1);
    delete devices[id];
    H.removeDevice(account, id);
    yes.closest("dialog").close();
    setTimeout(() => redraw(`Removed ${name}.`, ""));
  });
  // Other devices: the account's, for one who manages; else those this
  // profile may download to, and any holding its downloads. Each one's
  // downloads in every state, as of its last check-in (when Bosh last opened
  // there; nothing checks in in the background on an iPhone or iPad), its
  // line saying when, which tells two devices with one name apart there.
  function otherDevices() {
    // Offline, what other devices have is the server's to say: none of it shows.
    if (offline)
      return `<p class="dl-none">Simon’s server can’t be reached, so your devices’ downloads can’t be shown.</p>`;
    const order = ["collecting", "room", "ready", "converting", "queued", "waiting", "on_device", "removing", "failed"];
    const ids = boshIds().filter(
      (id) =>
        (!keeps() || id !== here()) && (manager() || allowed(id) || downloads.some((d) => own(d) && target(d) === id)),
    );
    const groups = ids.map((id) => ({
      id,
      list: downloads
        .filter((d) => target(d) === id && visible(d))
        .sort((x, y) => order.indexOf(x.state) - order.indexOf(y.state)),
    }));
    if (!groups.some((g) => g.list.length))
      return `<p class="dl-none">${everyone() ? "None of the account’s devices has downloads yet." : "None of your devices has downloads yet."}</p>${appsGroup()}`;
    return `${groups
      .map((g) => {
        const live = g.list.filter((d) => !d.gone).length;
        // Renaming and removing a device are for those who manage.
        // The count kept with the heading's last word, so it never wraps alone.
        const name = longName(g.id);
        const cut = name.lastIndexOf(" ") + 1;
        const head = `<div class="dl-dev-head"><h2 id="dl-dev-${g.id}-h">${esc(name.slice(0, cut))}<span class="dl-nowrap">${esc(name.slice(cut))}${live ? ` <span class="dl-count">${live}</span>` : ""}</span></h2>${manager() ? deviceMenu(g.id) : ""}</div>`;
        // The heading says when already, beside another of its name: once.
        const line = twinNote(g.id)
          ? "As it was when Bosh last opened there."
          : `As it was when Bosh last opened there, ${devices[g.id].seen}.`;
        // Not opened for a month, with another of its name in use: that it can go. Only said, to those who manage.
        const newer = manager() && devices[g.id].replaced;
        const older = newer
          ? `<p class="dl-older"><span>Another ${esc(shortOf(newer))} opened Bosh ${esc(devices[newer].seen)}. If this one isn’t used any more, remove it.</span><button type="button" class="btn secondary small" data-dl-forget="${g.id}" aria-label="Remove ${esc(longName(g.id))}">Remove</button></p>`
          : "";
        const where = (d) => ` ${PENDING.includes(d.state) ? "for" : "from"} ${shortName(g.id)}`;
        const rows = g.list
          .map((d) => {
            const under = PENDING.includes(d.state);
            return d.gone
              ? row(d, {
                  withShow: true,
                  state: under
                    ? "Canceled"
                    : d.state === "on_device" || d.there
                      ? "Removed · it goes when Bosh opens there"
                      : "Removed",
                  end: `<button type="button" class="btn quiet small" data-dl-undo="${d.id}" aria-label="Undo ${under ? "canceling" : "removing"} ${esc(whoseName(d))}">Undo</button>`,
                })
              : row(d, {
                  withShow: true,
                  state: d.state === "failed" ? went(esc(d.refused || d.reason)) : esc(elsewhereWords(d)),
                  end:
                    d.state === "failed"
                      ? againButton(d, ` for ${longName(g.id)}`) + removeButton(d, "Clear")
                      : d.state === "removing"
                        ? ""
                        : removeButton(d, under ? "Cancel" : "Remove", where(d)),
                });
          })
          .join("");
        return `<section class="dl-section dl-dev" aria-labelledby="dl-dev-${g.id}-h">${head}<p class="dl-section-line">${line}</p>${older}${rows ? `<ul class="dl-list">${rows}</ul>` : '<p class="dl-none is-small">No downloads.</p>'}</section>`;
      })
      .join("")}${appsGroup()}`;
  }
  // Jellyfin apps the account signs in to, last and quiet, for those who
  // manage: chosen in a profile's limits like any device, renamed and
  // removed here, but holding none of Bosh's downloads.
  function appsGroup() {
    const ids = Object.keys(devices).filter((id) => devices[id].app);
    if (!manager() || !ids.length) return "";
    return `<section class="dl-section dl-dev dl-apps" aria-labelledby="dl-apps-h"><div class="dl-dev-head"><h2 id="dl-apps-h">Jellyfin apps <span class="dl-count">${ids.length}</span></h2></div><p class="dl-section-line">They keep downloads of their own, so none show here.</p><ul class="dl-app-list">${ids
      .map(
        (id) =>
          `<li>${ic(/TV/.test(devices[id].name) ? "tv" : "phone", "dl-icon")}<span class="dl-app-text"><strong>${esc(longOf(id))}</strong><small>Last used ${esc(devices[id].seen)}</small></span>${deviceMenu(id)}</li>`,
      )
      .join("")}</ul></section>`;
  }
  // Renaming a device: the name chosen is kept by the server, so the device's
  // own, sent at each check-in, doesn't replace it. Empty, it goes back to
  // the device's own.
  function askRename(id) {
    const d = devices[id];
    const self = canKeep() && id === here();
    window.boshAdmin.openDialog(
      `<h2 id="adm-dialog-title">Rename ${self ? "this device" : esc(longName(id))}</h2><form class="dl-rename" data-dl-rename-form="${id}" novalidate><div class="field"><label for="dl-rename-name">Name</label><input id="dl-rename-name" type="text" maxlength="40" autocomplete="off" value="${esc(longOf(id))}" placeholder="${esc(d.name)}"></div>${d.named ? `<p><button type="button" class="btn quiet small" data-dl-rename-default="${id}">Use its own name, ${esc(d.name)}</button></p>` : ""}<div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button><button type="submit" class="btn primary">Save</button></div></form>`,
      false,
    );
    window.boshAdmin.editing();
    document.getElementById("dl-rename-name").select();
  }
  // Back to where Rename was: ⋯, the page's Rename, or the Download menu's button (the menu closed for the dialog).
  const backFromRename = (id) =>
    (
      document.querySelector(`[popovertarget="dl-more-${id}"]`) ??
      [...document.querySelectorAll(`[data-dl-rename="${id}"]`)].find((el) => el.checkVisibility()) ??
      trigger
    )?.focus();
  const renamed = (id, name, dialog) => {
    const d = devices[id];
    const before = longName(id);
    const next = name && name !== d.name ? name : undefined;
    dialog.close();
    if (next === d.named) {
      setTimeout(() => backFromRename(id));
      return;
    }
    if (next) d.named = next;
    else delete d.named;
    setTimeout(() => {
      redraw(d.named ? `${before} is now ${d.named}.` : `${before} has its own name again.`, "");
      backFromRename(id);
    });
  };
  document.addEventListener("click", (e) => {
    const b = e.target.closest("[data-dl-rename]");
    if (b) {
      toMore(b);
      // From a Download menu's row: the menu closes for the dialog.
      if (b.closest("#dl-menu")) menu().hidePopover();
      askRename(b.dataset.dlRename);
    }
    const def = e.target.closest("[data-dl-rename-default]");
    if (def) renamed(def.dataset.dlRenameDefault, "", def.closest("dialog"));
  });
  document.addEventListener("submit", (e) => {
    const f = e.target.closest("[data-dl-rename-form]");
    if (!f) return;
    e.preventDefault();
    renamed(f.dataset.dlRenameForm, f.querySelector("input").value.trim().replace(/\s+/g, " "), f.closest("dialog"));
  });
  // Two tabs where this device keeps downloads and the server is reached;
  // elsewhere the page is one or the other, with no tabs.
  const tabs = (other) =>
    `<nav class="section-links dl-tabs" aria-label="Downloads"><a href="#downloads"${other ? "" : ' aria-current="page"'}>This device</a><a href="#downloads/other"${other ? ' aria-current="page"' : ""}>Other devices</a></nav>`;

  // Mine or Everyone, for one who manages, at the title's end: on both tabs,
  // and where this device can't keep downloads.
  const whoseSeg = () =>
    manager() && !offline
      ? `<fieldset data-nav-segments class="seg dl-whose"><legend class="adm-sr">Whose downloads</legend><div class="seg-track">${[
          ["mine", "Mine"],
          ["everyone", "Everyone"],
        ]
          .map(
            ([v, t]) =>
              `<label><input type="radio" name="dl-whose" value="${v}"${whose === v ? " checked" : ""}><span>${t}</span></label>`,
          )
          .join("")}</div></fieldset>`
      : "";
  const pageHead = () => `<div class="dl-head"><h1 tabindex="-1">Downloads</h1>${whoseSeg()}</div>`;
  document.addEventListener("change", (e) => {
    if (e.target.name !== "dl-whose") return;
    whose = e.target.value;
    renderPage();
    document.querySelector(`[name=dl-whose][value=${whose}]`)?.focus();
    say(whose === "everyone" ? "Showing every profile’s downloads." : "Showing your downloads.");
  });
  // What each profile's downloads take on this device: the meter's parts,
  // this profile's first. One who manages sees each profile's; anyone else
  // their own and one figure for the rest. Offline the page is one profile's: no one else's.
  function splitHere() {
    const by = new Map([[me(), 0]]);
    downloads
      .filter((d) => forHere(d) && !d.gone)
      .forEach((d) => {
        const n = d.state === "on_device" ? sizeOf(d) : d.state === "collecting" ? (sizeOf(d) * d.pct) / 100 : 0;
        if (n) by.set(d.profile, (by.get(d.profile) || 0) + n);
      });
    // Each part's tone: this profile's 0, the others' the chart steps after
    // it; other profiles together, the lightest.
    const parts = [{ who: "Yours", label: "yours", n: by.get(me()), tone: 0 }];
    const rest = offline ? [] : [...by].filter(([id]) => id !== me());
    if (manager())
      rest.forEach(([id, n], i) =>
        parts.push({ who: profileName(id), label: profileName(id), n, tone: Math.min(2, i + 1) }),
      );
    else if (rest.length)
      parts.push({ who: "Other profiles", label: "other profiles", n: rest.reduce((a, [, n]) => a + n, 0), tone: 2 });
    return parts;
  }

  function renderPage() {
    const view = document.getElementById("view");
    // No Downloads for a profile whose limits have them off: the address says why.
    if (!hasPage()) {
      view.innerHTML = `<div class="adm dl-page"><div class="dl-head"><h1 tabindex="-1">Downloads</h1></div><div class="dl-empty">${ic("download", "dl-empty-icon")}<p>Downloads are off for ${esc(mock.profile.name)}. <a href="#home">Go to Home</a></p></div></div>`;
      return;
    }
    // Safari outside the Home Screen app, where the profile may download
    // here: both tabs, This device saying how to install.
    if (here() === "iphone-safari" && allowed(hereId()) && !offline) {
      const other = location.hash.startsWith("#downloads/other");
      view.innerHTML = other
        ? `<div class="adm dl-page is-elsewhere">${pageHead()}${tabs(true)}${otherDevices()}</div>`
        : `<div class="adm dl-page">${pageHead()}${tabs(false)}${herePanel()}</div>`;
      return;
    }
    // This device can never keep downloads (a TV, no storage), or the profile
    // may not download here: why, then the other devices' downloads to follow
    // and remove, with no tabs.
    if (!keeps()) {
      view.innerHTML = `<div class="adm dl-page is-elsewhere">${pageHead()}${herePanel()}${otherDevices()}</div>`;
      return;
    }
    if (!offline && location.hash.startsWith("#downloads/other")) {
      view.innerHTML = `<div class="adm dl-page is-elsewhere">${pageHead()}${tabs(true)}${otherDevices()}</div>`;
      return;
    }
    const mine = downloads.filter((d) => forHere(d) && visible(d));
    const onDevice = mine.filter((d) => d.state === "on_device");
    // By stage: the one coming in, those ready behind it, then the server's.
    const stage = ["collecting", "room", "ready", "converting", "queued", "waiting"];
    const coming = mine
      .filter((d) => stage.includes(d.state))
      .sort((a, b) => stage.indexOf(a.state) - stage.indexOf(b.state));
    const ended = mine.filter((d) => d.state === "failed");
    // Every profile's downloads here take room, whoever's looking (but offline, when it's one profile's page).
    const parts = splitHere();
    const used = parts.reduce((n, x) => n + x.n, 0);
    const free = freeHere();
    const split = parts.length > 1;
    const usedBy = offline ? "used by your downloads" : "used by Bosh";
    const meter = `<div class="dl-meter${split ? " is-split" : ""}" role="img" aria-label="${gb(used)} ${usedBy}${split ? ` (${parts.map((x) => `${x.label} ${gb(x.n)}`).join(", ")})` : ""}, ${gb(free)} free">${parts
      .filter((x) => x.n)
      .map(
        (x) =>
          `<span class="dl-part is-${x.tone}" style="width:${Math.max(split ? 1 : 2, (x.n / (used + free)) * 100)}%"></span>`,
      )
      .join("")}</div>${
      split
        ? `<ul class="dl-split" aria-hidden="true">${parts.map((x) => `<li><i class="dl-key is-${x.tone}"></i>${esc(x.who)} <strong>${gb(x.n)}</strong></li>`).join("")}</ul>`
        : ""
    }`;
    // Waiting behind another profile's download, which this one doesn't see.
    const behind =
      !offline &&
      !coming.some((d) => d.state === "collecting") &&
      downloads.find((d) => forHere(d) && !visible(d) && d.state === "collecting");
    const firstReady = behind && coming.find((d) => d.state === "ready");

    // On this device: films, then each show by season, newest asked first.
    const groups = [];
    onDevice.forEach((d) => {
      const [id, season] = d.key.split("/");
      const gkey = season ? `${id}/${season}` : "films";
      let g = groups.find((x) => x.key === gkey);
      if (!g) groups.push((g = { key: gkey, season, items: [] }));
      g.items.push(d);
    });
    const groupHtml = groups
      .map((g) => {
        const size = g.items.reduce((n, d) => n + sizeOf(d), 0);
        const items = `<ul class="dl-list">${g.items.map((d) => row(d, { end: removeButton(d, "Remove", " from this device") })).join("")}</ul>`;
        if (!g.season) return items;
        return `<div class="dl-show"><div class="dl-show-head"><img class="dl-show-poster" src="${showOf(g.key.split("/")[0]).poster}" alt="" onerror="this.remove()"><div><h3>${esc(showOf(g.key.split("/")[0]).title)}</h3><p>Season ${g.season} · ${plural(g.items.length, "episode")} · ${gb(size)}</p></div><button type="button" class="btn quiet small" data-dl-remove-season="${g.key}">Remove season</button></div>${items}</div>`;
      })
      .join("");

    // Offline, nothing moves: each row says where it stopped, and one line
    // under the heading says when it goes on.
    const comingWords = (d) =>
      offline
        ? d.state === "collecting"
          ? `Downloaded ${d.pct}%`
          : d.state === "converting"
            ? `Converting ${d.pct}%`
            : words(d).label
        : d === firstReady
          ? `Waiting · it downloads once ${manager() ? `${esc(possessive(profileName(behind.profile), "’"))} download` : "another profile’s download"} is done`
          : words(d).line;
    const pushHint =
      push === "blocked" ? "Blocked in this browser’s settings." : push === "refused" ? refusedWhy[refuse] || "" : "";
    const expanded =
      view.querySelector(".dl-storage")?.open ??
      (free < 2 || dlParam === "unkept" || (!manager() && removeWatched && !offline));
    const storage = `<details class="dl-storage"${expanded ? " open" : ""}>
          <summary><strong>${esc(longOf(here()))}</strong>
          <span class="dl-free-here${free < 2 ? " is-low" : ""}">${gb(free)} free</span></summary>
          <div class="dl-device"><p class="dl-storage-line"><strong>${gb(used)}</strong> ${usedBy}</p>${offline ? "" : renameHere()}</div>
          ${meter}
          ${dlParam === "unkept" ? `<p class="dl-unkept">This browser may remove downloads when the device is short of space.</p>` : ""}${
            pushPossible()
              ? `<div class="dl-push switch-row"><label class="switch" for="dl-push"><input type="checkbox" role="switch" id="dl-push"${push === "on" && window.boshNotifications?.downloads() !== false ? " checked" : ""}${push === "blocked" ? ' aria-disabled="true"' : ""}${pushHint ? ' aria-describedby="dl-push-hint"' : ""}><span class="track" aria-hidden="true"></span><span class="switch-label">Notify me when downloads are ready</span></label>${pushHint ? `<p class="hint${push === "refused" ? " is-caution" : ""}" id="dl-push-hint">${pushHint}</p>` : ""}</div>`
              : ""
          }${
            offline
              ? ""
              : manager()
                ? `<div class="dl-push switch-row"><label class="switch" for="dl-watched"><input type="checkbox" role="switch" id="dl-watched"${removeWatched ? " checked" : ""}><span class="track" aria-hidden="true"></span><span class="switch-label">Remove downloads once watched</span></label></div>`
                : removeWatched
                  ? `<p class="dl-unkept">Downloads watched to the end are removed from this device.</p>`
                  : ""
          }</details>`;
    const offlineLine = offline
      ? `<p class="dl-offline-line" role="status">${ic("offline")}Simon’s server can’t be reached.</p>`
      : "";
    const empty =
      !onDevice.length && !coming.length && !ended.length
        ? `<div class="dl-empty">${ic("download", "dl-empty-icon")}<p><strong>Nothing downloaded yet.</strong> Choose Download on a film or an episode to watch it without Bosh.</p></div>`
        : "";
    const section = (id, title, count, body) =>
      body
        ? `<section class="dl-section" aria-labelledby="dl-${id}-h"><h2 id="dl-${id}-h">${title}${count != null ? ` <span class="dl-count">${count}</span>` : ""}</h2>${body}</section>`
        : "";

    view.innerHTML = `<div class="adm dl-page">
      ${pageHead()}
      ${offline ? "" : tabs(false)}${offlineLine}${storage}${offline ? "" : installTip()}${empty}
      ${section("here", "On this device", onDevice.length, groupHtml && (limitShown() ? '<p class="dl-section-line">These play without Bosh until Friday, 6:40 PM.</p>' : locked() ? '<p class="dl-section-line is-locked">These play again once Bosh is reached. Without it, they play for 7 days at a time.</p>' : "") + groupHtml)}
      ${section("coming", "Coming to this device", coming.length, coming.length ? `${offline ? '<p class="dl-section-line">These go on when Bosh is reachable.</p>' : ""}<ul class="dl-list">${coming.map((d) => row(d, { withShow: true, state: comingWords(d), end: offline ? "" : removeButton(d, "Cancel", " for this device") })).join("")}</ul>` : "")}
      ${section(
        "ended",
        "Failed",
        null,
        ended.length
          ? `<ul class="dl-list">${ended
              .map((d) =>
                row(d, {
                  withShow: true,
                  // Asking again is the profile's own: another's can only be cleared.
                  opens: !offline && own(d),
                  // Why it failed; or, its Try again refused, why that was.
                  state: went(esc(d.refused || d.reason)),
                  end: againButton(d) + removeButton(d, "Clear"),
                }),
              )
              .join("")}</ul>`
          : "",
      )}
      ${onDevice.length > 1 ? `<p class="dl-foot"><button type="button" class="btn quiet danger" data-dl-remove-all>${!offline && !everyone() && downloads.some((d) => forHere(d) && !own(d) && d.state === "on_device") ? "Remove all of yours from this device" : "Remove all from this device"}</button></p>` : ""}
    </div>`;
  }
  document.addEventListener("click", (e) => {
    if (e.target.closest("[data-dl-remove-all]")) askRemove("all");
  });
  // Kept by the server for this device; the device acts on it when a play
  // reaches the end (the end credits), the next one up still here.
  document.addEventListener("change", (e) => {
    if (e.target.id !== "dl-watched") return;
    removeWatched = e.target.checked;
    say(removeWatched ? "Downloads watched to the end are removed from this device." : "Downloads stay once watched.");
  });
  // Turning it on asks the browser first; blocked there, it can't be.
  document.addEventListener("change", (e) => {
    if (e.target.id !== "dl-push") return;
    if (push === "blocked") {
      e.target.checked = false;
      return;
    }
    // Refused by the server, it turns back off and says why under it.
    if (e.target.checked) setPush(true);
    if (e.target.checked && push === "refused") {
      redraw(refusedWhy[refuse]);
      document.getElementById("dl-push")?.focus();
      return;
    }
    window.boshNotifications.setDownloads(e.target.checked);
    redraw(e.target.checked ? "Download notifications on." : "Download notifications off.");
    document.getElementById("dl-push")?.focus();
  });

  /* ---------- Nudges, as the phone draws them (mockup only) ---------- */
  // ?nudge=ready|stalled|android: the server's push, at most one a device
  // every few hours, none while notifications are paused; tapping it opens Downloads, which
  // collects. The push only shows the notification, Android too: there,
  // Downloads' check-in hands the files to Background Fetch, so Bosh can be
  // closed at once and the browser shows its own progress.
  const nudge = params.get("nudge");
  if (nudge) {
    const text = {
      ready: ["Bosh", "3 downloads are ready for iPhone. Open Bosh to download them."],
      stalled: ["Bosh", "Downloads paused on iPhone. Open Bosh to finish."],
      android: ["Bosh", "3 downloads are ready for Pixel. Open Bosh to download them."],
    }[nudge];
    if (text) {
      const notice = (top, when, body, bar) =>
        `<div class="dl-nudge-card"><img src="brand/app-icon-any-192.png" alt="" width="38" height="38"><div><p class="dl-nudge-top"><strong>${esc(top)}</strong><span>${when}</span></p><p>${esc(body)}</p>${bar ? '<span class="dl-nudge-bar"><span style="width:35%"></span></span>' : ""}</div></div>`;
      const card = document.createElement("div");
      card.className = `dl-nudge is-${nudge}`;
      card.innerHTML =
        nudge === "android"
          ? `${notice(text[0], "Chrome · now", text[1])}<p class="dl-nudge-cap">Tapped, it opens Downloads, which hands the files to the browser. Bosh can be closed then:</p>${notice("Downloading 3 episodes", "Chrome", "1.2 GB of 3.4 GB", true)}<p class="dl-nudge-cap">The phone’s own notifications, drawn for the mockup.</p>`
          : `${notice(text[0], "now", text[1])}<p class="dl-nudge-cap">The phone’s own notification, drawn for the mockup.</p>`;
      document.body.append(card);
    }
  }
  extraPages.downloads = { title: () => "Downloads", active: "downloads", render: renderPage };
  // Leaving Downloads carries out what was removed there (popstate comes before the next page is drawn).
  addEventListener("popstate", () => {
    if (location.hash.startsWith("#downloads")) return;
    for (let i = downloads.length - 1; i >= 0; i--)
      if (downloads[i].gone) {
        delete downloads[i].gone;
        drop(downloads[i]);
      }
  });

  /* ---------- The navigation, and the app opened offline ---------- */
  // The shell drew its destinations before this script ran: again, with Downloads.
  if (mock.state !== "empty") paintDestinations();
  // Offline, the app opens on Downloads for the profile last in use, and
  // nothing else is in the navigation: no search, casting, profiles or
  // Settings. Downloads keeps its place in the sidebar, first under the logo.
  if (offline) {
    document.documentElement.classList.add("dl-offline");
    const nav = () => {
      const dest = document.getElementById("destinations");
      if (dest)
        dest.innerHTML = `<a href="#downloads" data-destination="downloads" aria-current="page">${ic("download", "")}<span class="rail-name">Downloads</span></a>`;
      document.querySelector(".rail .brand")?.setAttribute("href", "#downloads");
    };
    // The stored episode at or after this one in its show, skipping what isn't
    // here yet; a film only itself.
    const nextStored = (key) => {
      if (window.boshDownloadQuality(key)) return key;
      const [id, season, n] = key.split("/");
      if (!season) return null;
      const at = Number(season) * 1000 + Number(n);
      return downloads
        .filter((d) => ownHere(d) && d.state === "on_device" && d.key.startsWith(id + "/"))
        .map((d) => [d.key, Number(d.key.split("/")[1]) * 1000 + Number(d.key.split("/")[2])])
        .filter(([, o]) => o > at)
        .sort((a, b) => a[1] - b[1])[0]?.[0];
    };
    // Offline, only what's on this device plays, from the stored file: Next
    // and Up next (the server's queue) land here, and go to the stored copy
    // when there is one, else back to Downloads.
    renderHooks.push((parts) => {
      // Past the offline limit, nothing here plays: back to Downloads, which says why.
      if (parts[0] === "play" && locked()) {
        location.replace("#downloads");
        return;
      }
      if (parts[0] === "play" && !parts.some((p) => p.startsWith("state-offline"))) {
        const key = parts
          .slice(1)
          .filter((p) => !/^(resume|start)$/.test(p))
          .join("/");
        location.replace(`#${nextStored(key) ? `play/${nextStored(key)}/start/state-offline` : "downloads"}`);
        return;
      }
      if (!["downloads", "play"].includes(parts[0])) location.replace("#downloads");
      nav();
    });
    if (!/^#(downloads|play\/)/.test(location.hash)) location.replace("#downloads");
    nav();
  }

  /* ---------- The mockup's controls ---------- */
  // Every state runs as a profile: Simon, the main profile, unless named.
  const link = (href, label, as = "simon") => `<a href="${href}" data-dl-as="${as}">${label}</a>`;
  const t = `#title/${TENET}`;
  addMock(
    "Downloads",
    [
      link(`?#title/${TENET}`, "Film: Download"),
      link(`?dl=menu#title/${TENET}`, "Film: Download’s menu"),
      link(`?dl=menu&copy=hevc#title/${TENET}`, "Film: Download’s menu, in HEVC (no Original for the iPad)"),
      link(`?dl=menu&copy=hdr#title/${TENET}`, "Film: Download’s menu, its video can’t be copied"),
      link(`?dl=menu&copy=small#title/${TENET}`, "Film: Download’s menu, its video smaller than 1080p’s"),
      link(`?dl=menu&subs=unknown#title/${TENET}`, "Film: Download’s menu, subtitles with no language"),
      link(`?dl=loading#title/${TENET}`, "Film: Download’s menu, before it’s known where it is"),
      link(`?dl=queued${t}`, "Film: queued"),
      link(`?dl=converting${t}`, "Film: converting"),
      link(`?dl=waiting${t}`, "Film: waiting for iPhone"),
      link(`?dl=collecting${t}`, "Film: downloading"),
      link(`?dl=room${t}`, "Film: needs room"),
      link(`?dl=done${t}`, "Film: on this device"),
      link(`?dl=failed${t}`, "Film: failed"),
      link(`?dl=several${t}`, "Film: here and on the iPad"),
      link(`?dl=away${t}`, "Film: on another device only"),
      link(`?dl=removed${t}`, "Film: removed from another device"),
      link(`?dl=failed-there${t}`, "Film: failed, and still on another device"),
      link(`?dl=rows${t}`, "Film: here, on two of one name, coming, failed"),
      link(`?dl=away&twins=3${t}`, "Film: on one of two Macs of one name"),
      link(`?dl=safari#title/${TENET}`, "iPhone in Safari (phone width)"),
      link(`?http=1#title/${TENET}`, "At a plain http:// address"),
      "<hr>",
      link("?#show/show-slow-horses/season-5", "A season and its episodes"),
      link("?dl=season-there#show/show-slow-horses/season-5", "A season: here and on another device"),
      link("?dl=season-failed#show/show-slow-horses/season-5", "A season: failed on another device"),
      "<hr>",
      link(`?dl=ask${t}`, "Film: the notifications ask, at a first download"),
      "<hr>",
      link("?nudge=ready#downloads", "Nudge: downloads ready (iPhone)"),
      link("?nudge=stalled#downloads", "Nudge: downloads paused (iPhone)"),
      link("?nudge=android#downloads", "Nudge: tapped, then Background Fetch (Android)"),
      link("?push=on#downloads", "Downloads: notifications on"),
      link("?push=blocked#downloads", "Downloads: notifications blocked"),
      link("?push=refused&refuse=full#downloads", "Downloads: notifications refused, 10 devices"),
      link("?push=off&refuse=unknown#downloads", "Downloads: turning notifications on is refused"),
      "<hr>",
      link("?#downloads", "Downloads"),
      link("?dl=room#downloads", "Downloads: short of room"),
      link("?dl=unkept#downloads", "Downloads: browser may remove them"),
      link("?dl=empty#downloads", "Downloads: none yet"),
      link("?dl=cleared#downloads", "Downloads: one cleared before iPad came for it"),
      link("?dl=refused#downloads", "Downloads: Try again refused"),
      link("?dl=refused#downloads/other", "Downloads: Try again refused, other devices"),
      link("?install=prompt#downloads", "Not installed: Chrome or Edge (a tip)"),
      link("?install=android#downloads", "Not installed: Android (a tip, at phone width)"),
      link("?install=mac-safari#downloads", "Not installed: Safari on a Mac (a tip)"),
      link("?dl=safari#downloads", "Not installed: iPhone in Safari, This device (phone width)"),
      link("?dl=safari#downloads/other", "Not installed: iPhone in Safari, Other devices (phone width)"),
      link("?tv#downloads", "Can’t keep: a TV’s browser"),
      link("?dl=nokeep#downloads", "Can’t keep: a browser without the storage"),
      link("?tv&dl=empty#downloads", "Can’t keep, and nothing for other devices"),
      link("?offline=1#downloads", "Opened offline"),
      link("?offline=back#home", "Offline, then connected again"),
      link("?offline=1&dl=limit#downloads", "Offline, with an offline limit (as Robin)", "robin"),
      link("?offline=1&dl=locked#downloads", "Offline, past the offline limit (as Robin)", "robin"),
      link("?watched=remove#downloads", "Downloads: removing them once watched"),
      link("?twins=1#downloads/other", "Other devices: two of one name"),
      link("?twins=old#downloads/other", "Other devices: an older one of a name another has"),
      link("?twins=2#downloads/other", "Other devices: two of one name, opened at the same time"),
      link("?offline=1#play/show-slow-horses/5/2/resume/state-offline", "Playing offline"),
      link("?offline=1#play/show-slow-horses/5/2/resume/state-offline-settings", "Playing offline: Settings"),
      link("?offline=1#play/show-slow-horses/5/2/resume/state-offline-tracks", "Playing offline: audio and subtitles"),
      link("?#account/profile", "Account → Profile, with a PIN (as Alex)", "alex"),
    ].join(""),
  );
  // Who may download where (accounts.md → Downloads): the three permissions
  // in a profile's limits, and what each profile sees for them.
  addMock(
    "Download permissions",
    [
      link("?#account/profiles/robin/can-do", "Limits: Robin (chosen devices, age limit)", "simon"),
      link("?#account/profiles/alex/can-do", "Limits: Alex (sends, manages)", "simon"),
      link("?#account/profiles/kids/can-do", "Limits: Kids (off)", "simon"),
      link("?dlapps=1#account/profiles/robin/can-do", "Limits: Robin, only Jellyfin apps", "simon"),
      link("?dlapps=1#downloads", "Downloads: Robin, only Jellyfin apps (none in Bosh)", "robin"),
      link(
        "?#settings/users/a/priya/priya/can-do",
        "Limits: Priya, a main profile under its own limits (not managing)",
        "simon",
      ),
      link("?dlaccount=off#settings/users/a/priya/priya/can-do", "Limits: Priya’s account, downloads off", "simon"),
      "<hr>",
      link(`?dl=menu${t}`, "Menu: every device (Simon)", "simon"),
      link(`?perm=here&dl=menu${t}`, "Menu: this device alone, said not chosen", "simon"),
      link(`?perm=send&dl=menu${t}`, "Menu: not this device, sending on (Alex)", "alex"),
      link(`?dl=menu${t}`, "Menu: nowhere from here (Robin at phone width)", "robin"),
      link(`?tv&dl=menu${t}`, "Menu: a TV, sending off (Robin)", "robin"),
      link(`?dl=refuse-device${t}`, "Menu: refused, the device taken off (Alex)", "alex"),
      link(`?dl=refuse-send${t}`, "Menu: refused, sending turned off (Alex)", "alex"),
      "<hr>",
      link("?#downloads", "Downloads: Mine (Simon, who manages)", "simon"),
      link("?whose=everyone#downloads", "Downloads: Everyone (Simon)", "simon"),
      link("?whose=everyone#downloads/other", "Other devices: Everyone (Simon)", "simon"),
      link("?whose=everyone#downloads", "Downloads: Everyone (Alex, given managing)", "alex"),
      link("?#downloads", "Downloads: own, others as one figure (Robin)", "robin"),
      link("?dl=behind#downloads", "Downloads: behind another profile’s (Robin)", "robin"),
      link("?watched=remove#downloads", "Downloads: removed once watched, not Robin’s to change", "robin"),
      link("?#downloads/other", "Other devices: own, no Rename or Remove (Robin)", "robin"),
      link("?#downloads", "Downloads: not on this iPhone (Robin at phone width)", "robin"),
      link("?#downloads", "Downloads: off (Kids)", "kids"),
    ].join(""),
  );
  document.addEventListener("click", (e) => {
    const as = e.target.closest("[data-dl-as]");
    if (!as) return;
    try {
      sessionStorage.setItem("bosh-profile", as.dataset.dlAs);
    } catch {}
    // A new profile is a new load, even where only the hash differs; a
    // new tab loads anyway.
    if (e.metaKey || e.ctrlKey || e.shiftKey || e.button) return;
    e.preventDefault();
    history.pushState(null, "", as.getAttribute("href"));
    location.reload();
  });
  // ?dl=menu opens the film's Download menu once the page is drawn.
  // ?dl=ask goes on to Download, for the ask.
  // ?dl=refuse-… chooses another device, then Download, for the refusal.
  if (["menu", "loading", "safari", "ask", "refuse-device", "refuse-send"].includes(dlParam))
    setTimeout(() => {
      const b = document.querySelector(".sheet-actions [data-dl-open]");
      if (!b) return;
      openMenu(b, "choose");
      if (dlParam === "ask") menu().querySelector(".dl-form")?.requestSubmit();
      if (dlParam.startsWith("refuse-")) {
        const other = targets().find(([id]) => id !== here());
        if (!other) return;
        choice.device = other[0];
        menu().innerHTML = chooser(menu().dataset.key);
        menu().querySelector(".dl-form")?.requestSubmit();
      }
    }, 300);
})();
