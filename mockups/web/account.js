// Account (phase 1b): the person's own pages, under the user menu's top
// row. Profile and Quick Connect for every profile; the account's profiles,
// sign-in, email, sessions and apps for its main profile.
// Notifications are personal to each profile.
// Loaded after household.js and users.js.
(() => {
  const A = window.boshAdmin,
    H = window.boshHousehold;
  const { svg } = A,
    esc = escapeText;
  const { profiles, accountOf, mainOf } = H;
  const view = document.querySelector("main");
  const me = () => H.profiles[mock.profile.id] || H.profiles.simon;
  const myAccount = () => accountOf(me().account);
  const isMain = () => !!me().main;
  const isAdmin = () => ["owner", "admin"].includes(me().role);
  // Places for addresses (places.js): "Portugal · 203.0.113.42".
  const PL = () => window.boshPlaces;

  const S = {
    prefs: {}, // per profile: language, audio, subtitles…
    order: null,
    pw: { stage: "" },
    sessions: [
      {
        id: "s1",
        dev: "Chrome on a Mac",
        kind: "computer",
        addr: "192.168.1.34",
        first: "2026-10-02T09:12",
        last: "now",
        here: true,
      },
      {
        id: "s2",
        dev: "Safari on an iPhone",
        kind: "phone",
        addr: "203.0.113.42",
        first: "2026-10-04T18:30",
        last: "2026-11-24T07:55",
      },
      {
        id: "s3",
        dev: "Samsung TV browser",
        kind: "tv",
        addr: "192.168.1.51",
        first: "2026-10-12T20:05",
        last: "2026-11-22T21:40",
      },
      {
        id: "s4",
        dev: "Firefox on Windows",
        kind: "computer",
        addr: "198.51.100.23",
        first: "2026-11-03T13:00",
        last: "2026-11-03T13:20",
      },
      {
        id: "s5",
        dev: "Edge on Windows",
        kind: "computer",
        addr: "10.8.0.6",
        first: "2026-11-18T08:40",
        last: "2026-11-21T17:05",
      },
    ],
    apps: [
      {
        id: "a1",
        kind: "grant",
        name: "Couch Remote",
        by: "An app by another developer",
        profile: "simon",
        scopes: "See libraries, play, control players",
        approved: "Simon",
        first: "2026-11-10T19:00",
        last: "2026-11-24T20:15",
      },
      {
        id: "a2",
        kind: "jellyfin",
        name: "Infuse",
        by: "Living Room Apple TV",
        profile: "simon",
        scopes: "A Jellyfin app",
        approved: "Approved by Simon with Quick Connect",
        addr: "192.168.1.51",
        first: "2026-10-14T20:00",
        last: "2026-11-23T21:10",
      },
      {
        id: "a3",
        kind: "jellyfin",
        name: "Swiftfin",
        by: "Alex's iPad",
        profile: "alex",
        scopes: "A Jellyfin app",
        approved: "Approved by Simon with Quick Connect",
        addr: "81.2.69.160",
        first: "2026-10-22T08:00",
        last: "2026-11-20T16:45",
      },
      {
        id: "a4",
        kind: "password",
        name: "Home Assistant",
        by: "App password",
        profile: "simon",
        scopes: "Signs in to Jellyfin apps",
        approved: "Simon",
        addr: "192.168.1.20",
        first: "2026-11-02T11:30",
        last: "2026-11-24T06:00",
      },
      {
        id: "a5",
        kind: "tool",
        name: "Library sync",
        by: "Tool token · the Plex-compatible API",
        profile: "simon",
        scopes: "See libraries, manage metadata",
        approved: "Simon",
        first: "2026-10-30T22:00",
        last: "2026-11-24T03:00",
        recent: false,
      },
    ],
    newPassword: null,
    flash: "",
  };
  // An account made a moment ago has only this browser.
  if (sampleProfiles.joined) {
    S.sessions = [{ ...S.sessions[0], first: "2026-11-24T10:00" }];
    S.apps = [];
  }
  const prefsOf = (id) =>
    (S.prefs[id] ||= {
      keySync: new Set(),
      language: "The server’s (English)",
      // Kept as which it is ("yours"), so its words follow Your language.
      audio: "yours",
      subs: id === "kids" ? "always" : "foreign",
      subLang: "yours",
      shownIn: "This browser’s (English)",
      pic: false,
    });
  const libOrder = () => (S.order ||= serverSample.libraries.map((l) => ({ id: l.id, shown: true })));

  // Apps and devices is every profile's: the main profile's lists the
  // account's, another profile's its own, in its You group.
  const appsItem = ["apps", "Apps and devices", "This browser's name, Jellyfin apps and app passwords."];
  const sections = [
    [
      "You",
      [
        ["profile", "Profile", "Name, picture, languages and PIN."],
        ["profile/appearance", "Appearance", "Light or dark, theme, fonts and text size."],
        ["notifications", "Notifications", "What reaches you and when."],
        ["quick-connect", "Quick Connect", "Sign a Jellyfin app in with a code."],
        [...appsItem, "others"],
      ],
    ],
    [
      "Your account",
      [
        ["profiles", "Profiles", "Everyone watching on this account.", "main"],
        ["sign-in", "Sign-in", "Password, two-step and passkeys.", "main"],
        ["email", "Email", "Manage and verify your email address.", "main"],
        ["sessions", "Sessions", "Browsers signed in.", "main"],
        [...appsItem, "main"],
      ],
    ],
  ];
  // A profile that isn't the main one has only its own pages.
  const allowed = (s) =>
    s[3] === "others"
      ? !isMain()
      : isMain() || ["profile", "profile/appearance", "notifications", "quick-connect"].includes(s[0]);
  function nav(current) {
    return `<nav class="settings-nav" aria-label="Account">${sections
      .map(([g, items], i) => {
        const shown = items.filter(allowed);
        return shown.length
          ? `<p class="nav-group" id="acc-group-${i}">${g}</p><ul aria-labelledby="acc-group-${i}">${shown.map(([id, name, line]) => `<li><a href="#account/${id}"${id === current ? ' aria-current="page"' : ""}><span class="nav-name">${name}</span><span class="nav-line">${line}</span>${svg("right", "nav-go")}</a></li>`).join("")}</ul>`
          : "";
      })
      .join(
        "",
      )}${isMain() ? "" : `<p class="acc-owned">${esc(possessive(mainOf(myAccount()).name))} profile looks after the account's sign-in, email and sessions, and every profile's apps.</p>`}</nav>`;
  }
  const head = (title, line, back = ["#account", "Account"], extra = "") =>
    `<header class="area-head"><a class="area-back phone-only" href="${back[0]}">${svg("left")}${back[1]}</a><div class="area-title"><h1 tabindex="-1">${esc(title)}</h1>${extra}</div>${line ? `<p class="area-line">${line}</p>` : ""}</header>${S.flash ? `<p class="notice done flash" role="status">${svg("check")}<span>${S.flash}</span></p>` : ""}`;
  const saved = (key) => `<span class="saved-note" id="saved-acc-${key}" hidden>${svg("check")}Saved</span>`;
  // `apart`: how many options lead, set apart from the rest by a line.
  const select = (id, label, options, value, hint, apart) =>
    `<div class="field"><label for="${id}">${label}</label><div class="control"><select id="${id}"${hint ? ` aria-describedby="${id}-hint"` : ""}>${options.map((o, i) => `${i > 0 && i === apart ? "<hr>" : ""}<option${o === value ? " selected" : ""}>${esc(o)}</option>`).join("")}</select>${svg("down", "chev")}</div>${hint ? `<p class="hint" id="${id}-hint">${hint}</p>` : ""}</div>`;
  // What plays when a copy hasn't the audio's language (playback.md#audio).
  const audioHint = (audio) =>
    audio === "The original language" ? "Else your language, then the file’s own." : "Else the file’s own.";
  // The languages Bosh's own words come in (web.md#languages): English
  // alone today, so where Bosh isn't in Your language it says so, with
  // nothing to choose. With more, it's "Show Bosh in", a select of them.
  const shippedLanguages = ["English"];
  // Where Bosh isn't in Your language: which it's shown in.
  const shownIn = (pr) => {
    const missing = namedHere[inEffect(pr)] ?? inEffect(pr);
    return shippedLanguages.length === 1
      ? `<div class="field" role="group" aria-labelledby="ap-shown-in-l" aria-describedby="ap-shown-in-hint"><label id="ap-shown-in-l">Bosh is shown in</label><p class="ap-only">${shippedLanguages[0]}</p><p class="hint" id="ap-shown-in-hint">Bosh isn’t in ${missing} yet.</p></div>`
      : select(
          "ap-shown-in",
          "Show Bosh in",
          ["This browser’s (English)", ...shippedLanguages],
          pr.shownIn,
          `Bosh isn’t in ${missing} yet.`,
          1,
        );
  };
  // Your language's choices, each in itself, and the one in effect.
  const ownLanguages = ["Deutsch", "English", "Español", "Français", "Nederlands", "日本語"];
  const inEffect = (pr) => (pr.language.startsWith("The server") ? "English" : pr.language);
  // Dutch, Japanese…: the language named in the one Bosh is shown in.
  const namedHere = {
    Deutsch: "German",
    Nederlands: "Dutch",
    日本語: "Japanese",
    Español: "Spanish",
    Français: "French",
  };
  // A choice that follows Your language, named as it is now.
  const yours = (pr) => `Your language (${inEffect(pr)})`;
  const asShown = (pr, value) => (value === "yours" ? yours(pr) : value);
  const avatarBig = (p) =>
    `<span class="hh-avatar big tone-${p.tone}" aria-hidden="true">${boshInitial(p.name)}</span>`;

  /* ---------- Profile ---------- */

  // The profile's theme and font set (accounts.md → Appearance). Each is
  // drawn in itself: data-palette and data-fonts work on any element.
  const palettes = [
    ["bosh", "Bosh", "Deep greens"],
    ["tide", "Tide", "Sea blues"],
    ["plum", "Plum", "Dusky purples"],
    ["cocoa", "Cocoa", "Warm browns"],
    ["slate", "Slate", "Quiet grays"],
  ];
  const fontSets = [
    ["bosh", "Bosh", "Bookish titles, rounded text"],
    ["plain", "Plain", "One rounded face throughout"],
    ["clear", "Clear", "Easiest to read: letters that look alike drawn apart"],
    ["marquee", "Marquee", "Tall titles, like a cinema sign"],
  ];
  // A name the client doesn't know (from a newer server) is drawn, and named, as Bosh's.
  function named(list, value) {
    return (list.find((x) => x[0] === value) || list[0])[1];
  }
  // A little page in the theme: the sidebar, a title, two lines, a button and where you are.
  const swatchPage = `<span class="lk-rail"><i></i><i class="on"></i><i></i></span><span class="lk-body"><i class="lk-title"></i><i class="lk-text"></i><i class="lk-text short"></i><span class="lk-row"><i class="lk-btn"></i><i class="lk-chip"></i></span></span>`;
  // As the client's (web/src/account/AppearancePart.tsx).
  /** Before its full stop, a word that's cut short, not a sentence's last: "Dr", "Mrs", "J", "U.S", "vs", or German's "3". */
  const CUT_SHORT =
    /(?:^|[^\p{L}\p{N}])(?:\p{Lu}|Mrs?|Ms|Drs?|Dra|St|Lt|Sgt|Cpl|Maj|Col|Gen|Adm|Capt|Cmdr|Insp|Supt|Brig|Gov|Sen|Rep|Rev|Prof|Hr|Fr|Sra?|Srta|Jr|Mt|Bros|No|Sept|vs|\p{N}{1,2}|[^\s.]+\.\S*)$/u;
  /** After a stop, what doesn't start a sentence: a small letter, past any number. Georgian has no other kind. */
  const GOES_ON = /^[\s\p{N}\p{P}]*(?!\p{Script=Georgian})\p{Ll}/u;

  /**
   * A summary's first sentence. Our own rule in every browser: older TVs have no
   * `Intl.Segmenter`, and the others' ends one at "Dr." too. Unsure, it reads on:
   * three lines show at most.
   */
  function firstSentence(summary) {
    const [text] = summary.trim().split("\n", 1);
    const stops = /([.!?…؟۔।]+)(?:["'“”‘’»)\]]|\s»)*(?=\s)|[。！？]+[」』”’）]*/gu;
    for (let stop = stops.exec(text); stop; stop = stops.exec(text)) {
      const [whole, mark] = stop;
      const after = text.slice(stop.index + whole.length);
      if (mark && GOES_ON.test(after)) continue;
      if (mark === "." && CUT_SHORT.test(text.slice(0, stop.index))) continue;
      return text.slice(0, stop.index + whole.length);
    }
    return text;
  }
  function appearance(p) {
    // A name this client doesn't know is drawn, named and checked as Bosh's.
    const stored = window.boshTheme.look(mock.profile.id),
      known = (list, v) => (list.some((x) => x[0] === v) ? v : "bosh");
    const look = { ...stored, palette: known(palettes, stored.palette), fonts: known(fontSets, stored.fonts) };
    // The profile's own hero film: a limited profile's comes from what it may see.
    const f = featured,
      credit = filmCredits[f[0]] || {},
      mins = credit.minutes;
    const meta = [f[2], mins && `${Math.floor(mins / 60)} h ${String(mins % 60).padStart(2, "0")} min`, credit.rating]
      .filter(Boolean)
      .join(" · ");
    return `<section class="pb-section look" id="appearance" aria-labelledby="ap-look-h">
        <div class="pb-head"><h2 id="ap-look-h">Appearance</h2>${saved("look")}</div>
        <p class="area-sub">${esc(possessive(p.name))} theme, fonts and text size, wherever ${esc(p.name)} watches: other browsers, phones and the TV. Light or dark is up to each screen.</p>
        <div class="look-layout">
          <div class="look-choices">
            <fieldset class="look-set"><legend>Theme</legend>
              <div class="look-themes">${palettes.map(([v, name, line]) => `<label class="look-theme"><input type="radio" name="ap-palette" value="${v}"${look.palette === v ? " checked" : ""}><span class="look-swatch" data-palette="${v}" aria-hidden="true"><span class="look-half is-light">${swatchPage}</span><span class="look-half is-dark">${swatchPage}</span></span><span class="look-check">${svg("check")}</span><span class="look-name">${name}</span><span class="look-line">${line}</span></label>`).join("")}</div>
            </fieldset>
            <fieldset class="seg look-size"><legend>Text size</legend><div class="seg-track">${[
              ["standard", "Standard"],
              ["larger", "Larger"],
            ]
              .map(
                ([v, t]) =>
                  `<label><input type="radio" name="ap-size" value="${v}"${(look.size === "larger" ? "larger" : "standard") === v ? " checked" : ""}><span>${t}</span></label>`,
              )
              .join("")}</div>
              <p class="hint">Larger steps up the text everywhere, with any font set. Titles stay as they are.</p></fieldset>
            <fieldset class="look-set"><legend>Fonts</legend>
              <div class="look-fonts">${fontSets.map(([v, name, line]) => `<label class="look-font"><input type="radio" name="ap-fonts" value="${v}"${look.fonts === v ? " checked" : ""}><span class="look-font-sample" data-fonts="${v}" aria-hidden="true"><span class="look-font-title">${esc(f[1])}</span><span class="look-font-text">${esc(meta)}</span></span><span class="look-font-name"><strong>${name}</strong> ${line}</span><span class="look-check">${svg("check")}</span></label>`).join("")}</div>
            </fieldset>
            <fieldset class="seg look-mode"><legend>Light or dark, on this browser</legend><div class="seg-track">${[
              ["system", "System"],
              ["light", "Light"],
              ["dark", "Dark"],
            ]
              .map(
                ([v, t]) =>
                  `<label><input type="radio" name="ap-theme" data-theme-choice value="${v}"><span>${t}</span></label>`,
              )
              .join("")}</div>
</fieldset>
          </div>
          <div class="look-preview" aria-hidden="true">
            <div class="look-prev-art" style="background-image:url('backdrops/${f[0].slice(5)}.webp')"><span class="look-prev-art-title">${esc(f[1])}</span><span class="look-prev-bar"><i></i></span></div>
            <div class="look-prev-body">
              <p class="look-prev-title">${esc(f[1])}</p>
              <p class="look-prev-meta">${esc(meta)}</p>
              <p class="look-prev-text">${esc(firstSentence(f[4] || ""))}</p>
              <span class="look-prev-actions"><span class="look-prev-btn primary"><svg class="adm-icon" viewBox="0 0 24 24"><path d="M8 5.5v13l10.5-6.5z"/></svg>Resume</span><span class="look-prev-btn">My List</span></span>
              ${credit.director ? `<span class="look-prev-link">${esc(credit.director)}</span>` : ""}
            </div>
            <p class="look-prev-cap">As ${esc(possessive(p.name))} film pages look</p>
          </div>
        </div>
      </section>`;
  }

  function profilePage() {
    const p = me(),
      pr = prefsOf(mock.profile.id),
      order = libOrder();
    // Only the libraries this profile sees: the others aren't there for it at all.
    const reach = H.effective(mock.profile.id).libraries;
    const mine = reach === "all" ? order : order.filter((o) => reach.includes(o.id));
    return `${head("Profile", "How Bosh looks and sounds for you. Only this profile changes.")}
      <section class="pb-section" aria-labelledby="ap-who-h">
        <div class="pb-head"><h2 id="ap-who-h">Name and picture</h2>${saved("who")}</div>
        <div class="who-row">${avatarBig(p)}<div class="who-fields">
          <div class="field"><label for="ap-name">Name</label><input id="ap-name" value="${esc(p.name)}" autocomplete="nickname"></div>
          <div class="who-pic"><label class="btn secondary" for="ap-pic">${svg("image")}Choose a picture…</label><input id="ap-pic" type="file" accept="image/*" class="adm-sr"><span class="hint">Square works best. It shows on “Who's watching?” and the user menu.</span></div>
        </div></div>
      </section>
      ${appearance(p)}
      <section class="pb-section" aria-labelledby="ap-lang-h">
        <div class="pb-head"><h2 id="ap-lang-h">Languages</h2>${saved("lang")}</div>
        <div class="row ap-langs">
          ${select("ap-language", "Your language", ["The server’s (English)", ...ownLanguages], pr.language, "Bosh uses it wherever you don’t choose otherwise.", 1)}
          ${shippedLanguages.includes(inEffect(pr)) ? "" : shownIn(pr)}
          ${select("ap-audio", "Audio", [yours(pr), "The original language", ...ownLanguages], asShown(pr, pr.audio), audioHint(pr.audio), 2)}
        </div>
        <fieldset class="seg ap-subs"><legend>Subtitles</legend><div class="seg-track">${[
          ["off", "Off"],
          ["foreign", "When it isn’t my language"],
          ["always", "Always"],
        ]
          .map(
            ([v, t]) =>
              `<label><input type="radio" name="ap-subs" value="${v}"${pr.subs === v ? " checked" : ""}><span>${t}</span></label>`,
          )
          .join("")}</div></fieldset>
        ${pr.subs !== "off" ? select("ap-sublang", "Subtitle language", [yours(pr), ...ownLanguages], asShown(pr, pr.subLang), undefined, 1) : ""}
        <p class="hint">A film remembers the subtitles you choose in How it plays, for that film.</p>
      </section>
      <section class="pb-section" aria-labelledby="ap-play-h">
        <div class="pb-head"><h2 id="ap-play-h">Playing</h2>${saved("play")}</div>
        <div class="switch-row"><label class="switch" for="ap-autoplay"><input type="checkbox" role="switch" id="ap-autoplay" data-q-autoplay${window.boshQueue?.autoplay === false ? "" : " checked"} aria-describedby="ap-autoplay-hint"><span class="track" aria-hidden="true"></span><span class="switch-label">Autoplay</span></label>
          <p class="hint" id="ap-autoplay-hint">${window.boshQueue?.autoplay === false ? "Off: when one ends, the next waits for you. For your profile, on every device." : "The next one plays after a 10-second count. For your profile, on every device."}</p></div>
      </section>
      <section class="pb-section" aria-labelledby="ap-pin-h">
        <div class="pb-head"><h2 id="ap-pin-h">PIN</h2>${saved("pin")}</div>
        <p class="area-sub">${p.main ? (p.pin ? `Asked when someone switches to ${esc(p.name)} from a profile on this account that sees less.` : `Without one, anyone on this account can switch to ${esc(p.name)}.`) : `${p.pin ? `Asked when someone switches to ${esc(p.name)} from a profile on this account that sees less.` : `Without one, anyone on this account can switch to ${esc(p.name)}.`} ${esc(mainOf(myAccount()).name)}, the account's main profile, is never asked, and can change or remove it.`}</p>
        ${p.pin && window.boshDownloadsAllowed?.() ? `<p class="area-sub dl-pin-note"><svg class="dl-icon" viewBox="0 0 24 24" aria-hidden="true"><path d="M12 4v11 M7 10.5l5 5 5-5 M5 20h14"/></svg><span>Your downloads play without the PIN when Bosh can’t be reached, so you may want them on a device of your own.</span></p>` : ""}
        <div class="row-actions">${p.pin ? `<button type="button" class="btn secondary" data-pin-set>Change the PIN…</button><button type="button" class="btn quiet" data-pin-remove>Remove it</button>` : `<button type="button" class="btn secondary" data-pin-set>Set a PIN…</button>`}</div>
      </section>
      <section class="pb-section" aria-labelledby="ap-libs-h">
        <div class="pb-head"><h2 id="ap-libs-h">Your libraries</h2>${saved("libs")}</div>
        <p class="area-sub">Their order in the sidebar and on Home, just for you. Hiding one keeps it out of the way; it's still in search.</p>
        <ol class="my-libs">${mine
          .map((o, i) => {
            const lib = serverSample.libraries.find((l) => l.id === o.id);
            return `<li class="my-lib${o.shown ? "" : " is-hidden"}" data-my-lib="${o.id}">
          <span class="grip" aria-hidden="true">${svg("grip")}</span><span class="my-lib-name">${svg(lib.kind === "shows" ? "tv" : "film")}${esc(lib.name)}</span>
          <span class="my-lib-move"><button type="button" class="icon-btn" data-my-move="-1" aria-label="Move ${esc(lib.name)} up"${i === 0 ? ' aria-disabled="true"' : ""}>${svg("up")}</button><button type="button" class="icon-btn" data-my-move="1" aria-label="Move ${esc(lib.name)} down"${i === mine.length - 1 ? ' aria-disabled="true"' : ""}>${svg("down")}</button></span>
          <label class="switch" for="my-show-${o.id}"><input type="checkbox" role="switch" id="my-show-${o.id}" data-my-show="${o.id}"${o.shown ? " checked" : ""}><span class="track" aria-hidden="true"></span><span class="switch-label">Show<span class="adm-sr"> ${esc(lib.name)}</span></span></label></li>`;
          })
          .join("")}</ol>
      </section>`;
  }

  /* ---------- Profiles of the account (main profile) ---------- */

  function profilesPage(sub, slug) {
    const a = myAccount(),
      mine = me();
    if (sub) return profileEdit(sub, slug);
    const others = a.profiles.filter((id) => id !== mock.profile.id);
    return `${head("Profiles", `Everyone watching on ${mine.role === "owner" ? "your" : "this"} account. Each has its own progress, lists and limits.`)}
      <ul class="prof-list">${a.profiles
        .map((id) => {
          const p = profiles[id];
          const line = p.main
            ? "You · the main profile"
            : `${p.role === "admin" ? "Administrator" : "Member"}${p.pin ? " · PIN" : ""} · ${H.short(id)}`;
          return `<li>${p.main ? `<div class="prof-row is-me">` : `<a class="prof-row" href="#account/profiles/${id}">`}<span class="hh-avatar mid tone-${p.tone}" aria-hidden="true">${boshInitial(p.name)}</span><span class="prof-text"><strong>${esc(p.name)}</strong><small>${esc(line)}</small></span>${p.main ? "</div>" : `${svg("right", "nav-go")}</a>`}</li>`;
        })
        .join("")}</ul>
      <button type="button" class="btn secondary" data-add-own>${svg("plus")}Add a profile</button>
      <p class="hint ap-room">${others.length + 1} of 50. ${mine.role === "member" ? `Each one's limits stay within yours.` : "Limits you set here narrow what each one sees."}</p>`;
  }
  function profileEdit(id, slug) {
    const p = profiles[id];
    if (!p || p.account !== me().account || p.main)
      return `${head("Nobody by that name", "", ["#account/profiles", "Profiles"])}<p class="area-sub">That profile isn't on your account.</p>`;
    const nameBlock = `<section class="pb-section" aria-labelledby="pe-h"><div class="pb-head"><h2 id="pe-h">Name</h2></div><div class="field ap-pname"><label for="pe-name">Profile name</label><input id="pe-name" value="${esc(p.name)}"></div>
            <p class="hint">${esc(p.name)} sets a picture and languages in their own Account.</p></section>`;
    const pinBlock = `<section class="pb-section" aria-labelledby="pe-pin-h"><div class="pb-head"><h2 id="pe-pin-h">PIN</h2></div>
            <p class="area-sub">${p.pin ? `${esc(p.name)} has a PIN, asked when someone switches to ${esc(p.name)} from a profile that sees less. You're never asked for it.` : `No PIN. ${esc(p.name)} or you can set one; you're never asked for it.`}</p>
            <div class="row-actions">${p.pin ? `<button type="button" class="btn secondary" data-pin-set="${id}">Change the PIN…</button><button type="button" class="btn quiet" data-pin-remove="${id}">Remove it</button>` : `<button type="button" class="btn secondary" data-pin-set="${id}">Set a PIN…</button>`}</div></section>`;
    const removing = `<section class="danger-zone" aria-labelledby="pez-h"><h2 id="pez-h">Removing</h2><p>Removing ${esc(p.name)} deletes its progress, ratings, My List, history and playlists.</p><button type="button" class="btn danger" data-remove-own="${id}">Remove ${esc(p.name)}…</button></section>`;
    // An administrator has no limits, so one page and no tabs.
    if (p.role === "admin")
      return `${head(p.name, "", ["#account/profiles", "Profiles"])}${nameBlock}${pinBlock}<div class="notice trouble">${svg("alert")}<p>${esc(p.name)} is an administrator, so limits don't apply. Only the owner changes that, in Settings → Users.</p></div>${removing}`;
    const tab = H.use(id, slug, `#account/profiles/${id}`);
    return `${head(p.name, "", ["#account/profiles", "Profiles"])}
      ${H.tabsNav(id)}
      <div class="limits-page" data-tab="${tab || "sees"}">
        <div class="limits-main">${tab === "profile" ? `${nameBlock}${pinBlock}${removing}` : `<div id="lim-host">${H.editor(id)}</div>`}</div>
        <div class="limits-side" id="seen-panel-host">${H.seenPanel(id)}</div>
      </div>`;
  }

  /* ---------- Sign-in ---------- */

  function signInPage() {
    const a = myAccount();
    const tools = isAdmin() ? S.apps.filter((x) => x.kind === "tool") : [];
    // Single sign-on and Tailscale (sign-on.js): the links, and an account with no password.
    const SO = window.boshSignOn,
      X = window.boshSafety,
      hasPw = SO.hasPassword(a);
    return `${head("Sign-in", `Signed in as <span class="mono">${esc(a.sign)}</span>`)}
      ${
        hasPw
          ? `<section class="pb-section" aria-labelledby="si-pw-h">
        <div class="pb-head"><h2 id="si-pw-h">Password</h2></div>
        ${X.passwordNote()}
        <form class="pw-form" id="pw-form" novalidate>
          <div class="field"><label for="pw-now">Current password</label><div class="control"><input id="pw-now" type="password" class="has-toggle" autocomplete="current-password"><button type="button" class="reveal" aria-pressed="false" aria-controls="pw-now">Show</button></div></div>
          <div class="field"><label for="pw-new">New password</label><div class="control"><input id="pw-new" type="password" class="has-toggle" autocomplete="new-password" aria-describedby="pw-rules"><button type="button" class="reveal" aria-pressed="false" aria-controls="pw-new">Show</button></div>
            <ul class="rules" id="pw-rules" aria-label="Password rules"><li>${svg("minus")}At least 8 characters</li><li>${svg("minus")}Not your sign-in name</li><li>${svg("minus")}Not a common password</li></ul></div>
          ${X.secondStep("pw")}
          <label class="check-row"><input type="checkbox" id="pw-out" checked aria-describedby="pw-out-hint"><span><strong>Sign out everywhere else</strong><small id="pw-out-hint">If someone else might know your old password, sign them out: other browsers, apps and app passwords. This browser stays signed in.</small></span></label>
          ${tools.length ? `<div class="notice trouble pw-tools">${svg("chip")}<div><p><strong>Tool tokens stay signed in either way</strong>, so the tools holding them keep working:</p><ul>${tools.map((t) => `<li>${esc(t.name)}, made ${A.when(t.first)}, last used ${A.when(t.last)}</li>`).join("")}</ul><p>End one you don't recognize in <a href="#account/apps">Apps and devices</a>.</p></div></div>` : ""}
          <div class="pw-said" id="pw-said" role="status"></div>
          <div class="form-actions"><button class="btn primary">Change password</button></div>
        </form>
      </section>`
          : SO.accountSections(a)
      }
      ${
        // Two-step follows a password; without one, the provider's own second step counts. Passkeys
        // (sign-in-safety.js) sign in by themselves, so they're offered either way.
        hasPw ? X.twoStepSection(a) : SO.noPassword()
      }
      ${X.passkeysSection(a)}
      ${hasPw ? SO.accountSections(a) : ""}`;
  }

  function emailPage() {
    const a = myAccount();
    const heading =
      location.hash === "#account/email/verify"
        ? head("Verify email", `Signed in as <strong>${esc(a.sign)}</strong>`, ["#account/email", "Email"])
        : head("Email");
    return heading + window.boshEmail.section(a);
  }

  /* ---------- Sessions ---------- */

  const kindIcon = { computer: "computer", phone: "phone", tv: "tv" };
  function sessionsPage() {
    return `${head("Sessions", "Browsers signed in to your account, with where and when. Each lasts 30 days from its last use.")}
      <ul class="sess-list big">${S.sessions.map((s) => `<li id="sess-${s.id}">${svg(kindIcon[s.kind])}<span class="sess-text"><strong>${esc(s.dev)}${s.here ? '<span class="pill ok">This browser</span>' : ""}</strong><small>${PL().line(s.addr)}</small><small>First ${A.when(s.first)} · ${s.last === "now" ? "in use now" : "last used " + A.when(s.last)}</small></span>${s.here ? "" : `<button type="button" class="btn secondary small" data-sess-end="${s.id}" aria-label="Sign out ${esc(s.dev)}, last used ${A.when(s.last)}">Sign out</button>`}</li>`).join("")}</ul>
      ${S.sessions.length > 1 ? `<div class="sess-all"><button type="button" class="btn secondary" data-sess-all>Sign out everywhere else…</button><p class="hint">Other browsers, apps and app passwords. Tool tokens are kept.</p></div>` : '<p class="empty-line">Only this browser is signed in.</p>'}
      ${PL().credit(S.sessions.map((s) => s.addr))}`;
  }

  /* ---------- Apps and devices ---------- */

  const keyExample = new URLSearchParams(location.search).get("keySync");
  let refuseChange = keyExample === "error";

  function personalKeys() {
    const sync = prefsOf(mock.profile.id).keySync;
    const row = (provider) => {
      const on = sync.has(provider);
      const action = on ? "Turn off" : "Turn on";
      return `<li><span class="app-icon">${svg("key")}</span>
        <span class="sess-text"><strong>${provider}</strong><small id="sync-${provider}">Sync ${on ? "on" : "off"}</small></span>
        <button type="button" class="btn ${on ? "danger" : "secondary"} small" data-key-sync="${provider}" aria-label="${action} ${provider} key sync" aria-describedby="sync-${provider}"${!on && keyExample === "http" ? ' disabled aria-disabled="true"' : ""}>${action}…</button></li>`;
    };
    return `<section class="pb-section" aria-labelledby="ad-keys-h">
      <div class="pb-head"><h2 id="ad-keys-h">Personal key sync</h2></div>
      <p class="area-sub">Sync personal keys for the <strong>${esc(me().name)}</strong> profile across devices. Even with sync off, Moonfin may send keys to Bosh, which discards them.</p>
      ${keyExample === "http" ? `<div class="notice trouble">${svg("lock")}<p>Open Bosh over a trusted HTTPS connection to turn on sync.</p></div>` : ""}
      <ul class="sess-list">${row("TMDB")}${row("MDBList")}</ul></section>`;
  }

  function changeKeySync(button) {
    const profile = mock.profile.id;
    const sync = prefsOf(profile).keySync;
    const provider = button.dataset.keySync;
    const removing = sync.has(provider);
    const name = esc(me().name);
    const dialog = A.dialogEl();
    // Browser Back also dismisses the sign-in prompt or question it leaves behind.
    function closeOnLeave() {
      const leave = () => {
        if (!dialog.querySelector("[data-change-sync][aria-busy]")) dialog.close();
      };
      addEventListener("hashchange", leave);
      dialog.addEventListener("close", () => removeEventListener("hashchange", leave), { once: true });
    }
    button.focus();
    if (!removing && keyExample === "signin") {
      window.boshSignOn.confirmAccount(
        myAccount(),
        "Confirm it's you",
        `Sign in again before turning on ${provider} key sync for ${name}.`,
        "Continue",
        () => {
          // Let the sign-in dialog return focus before opening the question.
          dialog.addEventListener("close", ask, { once: true });
        },
      );
      closeOnLeave();
    } else ask();

    function ask() {
      if (!button.isConnected || profile !== mock.profile.id) return;
      const title = removing ? `Turn off ${provider} key sync?` : `Sync your ${provider} key?`;
      const body = removing
        ? `<p>Bosh will stop syncing and delete all saved ${provider} keys for <strong>${name}</strong>, including copies saved for individual devices. This won’t revoke your key at ${provider}.</p>
           <p>Older backups may still contain encrypted keys. Remove local copies from each device, or Moonfin could upload them again if you turn sync back on.</p>`
        : `<p><strong>Any app authorized for the ${name} profile can read your key</strong>, even on another device.</p>
           <p>Bosh encrypts keys when it saves them and can read them again. Use trusted HTTPS. A proxy that handles HTTPS for Bosh can read keys in transit.</p>
           <p>Moonfin may send keys automatically, even with sync off. Turning it on can save keys from old devices in Bosh and its backups.</p>`;
      const label = removing ? "Turn off and delete" : "Turn on sync";
      A.openDialog(
        `<h2 id="adm-dialog-title">${title}</h2><div class="dialog-lede" id="key-details">${body}</div>
        <div class="notice problem dialog-lede" role="alert"></div>
        <div class="dialog-foot end dialog-save"><button type="button" class="btn quiet" data-close aria-describedby="key-details">Cancel</button>
        <button type="button" class="btn ${removing ? "danger-fill" : "primary"}" data-change-sync aria-live="polite">${label}</button></div>`,
        false,
      );
      closeOnLeave();
      const cancel = dialog.querySelector("[data-close]");
      const apply = dialog.querySelector("[data-change-sync]");
      const error = dialog.querySelector("[role=alert]");
      cancel.focus();
      apply.onclick = () => {
        if (cancel.disabled) return;
        cancel.disabled = true;
        cancel.setAttribute("aria-disabled", "true");
        apply.setAttribute("aria-busy", "true");
        apply.setAttribute("aria-disabled", "true");
        apply.innerHTML = `${svg("busy", "spin")}Saving…`;
        error.replaceChildren();
        // Chrome can force a second Escape through a canceled dialog event.
        const wait = (e) => {
          if (e.type === "cancel" || e.key === "Escape") e.preventDefault();
        };
        dialog.addEventListener("keydown", wait);
        dialog.addEventListener("cancel", wait);
        setTimeout(() => {
          dialog.removeEventListener("keydown", wait);
          dialog.removeEventListener("cancel", wait);
          if (!dialog.open || !dialog.contains(apply)) return;
          if (profile !== mock.profile.id) return A.closeDialog();
          if (refuseChange) {
            refuseChange = false;
            cancel.disabled = false;
            cancel.removeAttribute("aria-disabled");
            apply.removeAttribute("aria-busy");
            apply.removeAttribute("aria-disabled");
            apply.textContent = label;
            error.innerHTML = `${svg("alert")}<p>Bosh couldn't save this change. ${provider} key sync is still off. Try again.</p>`;
            return;
          }
          if (removing) sync.delete(provider);
          else sync.add(provider);
          A.closeDialog();
          const row = `[data-key-sync="${provider}"]`;
          if (view.querySelector(row)) rerender(row);
          A.say(`${provider} key sync ${removing ? "off. Saved keys deleted." : "on."}`);
        }, 1000);
      };
    }
  }

  function appsPage() {
    const groups = [
      ["grant", "Apps", "Apps that asked to use your account, and you approved."],
      [
        "jellyfin",
        "Jellyfin apps",
        "Signed in with Quick Connect or a password. Each profile is its own Jellyfin user.",
      ],
      ["password", "App passwords", "For apps that ask only for a name and password, each signing in as one profile."],
      ...(isAdmin()
        ? [
            [
              "tool",
              "Tool tokens",
              "For tools that manage your libraries. Only administrators make them; a password change leaves them signed in.",
            ],
          ]
        : []),
    ];
    const row = (x) =>
      `<li id="app-${x.id}"><span class="app-icon">${svg(x.kind === "tool" ? "chip" : x.kind === "password" ? "key" : x.kind === "jellyfin" ? "tv" : "phone")}</span><span class="sess-text"><strong>${esc(x.name)}</strong><small>${esc(x.by)} · as ${esc(profiles[x.profile]?.name || "Simon")} · ${esc(x.scopes)}</small><small>${x.kind === "jellyfin" ? esc(x.approved) : `Approved by ${esc(x.approved)}`} · first ${A.when(x.first)} · last used ${A.when(x.last)}</small>${x.addr ? `<small>${PL().line(x.addr)}</small>` : ""}</span><button type="button" class="btn secondary small" data-app-end="${x.id}" aria-label="End ${esc(x.name)}">End</button></li>`;
    // This browser's name, as the account's other devices list it when casting: empty for its own.
    const browser = `<section class="pb-section" aria-labelledby="ad-browser-h"><div class="pb-head"><h2 id="ad-browser-h">This browser</h2></div><p class="area-sub">What Bosh calls it when you cast and in Downloads.</p>
        <div class="field"><label for="ad-browser-name">Name</label><input id="ad-browser-name" value="${esc(S.browserName || "")}" placeholder="Safari on Mac" maxlength="40" autocomplete="off"></div></section>`;
    return `${head("Apps and devices", isMain() ? "The devices signed in to your account." : "The devices signed in as you.")}
      ${S.newPassword ? newPasswordShown() : ""}
      ${browser}
      ${groups
        .map(([k, t, line]) => {
          const items = S.apps.filter((x) => x.kind === k && (isMain() || x.profile === mock.profile.id));
          return `<section class="pb-section" aria-labelledby="ad-${k}-h"><div class="pb-head"><h2 id="ad-${k}-h">${t}</h2><small class="head-count">${items.length}</small></div><p class="area-sub">${line}</p>
        ${items.length ? `<ul class="sess-list">${items.map(row).join("")}</ul>` : '<p class="empty-line">None.</p>'}
        ${k === "password" ? `<button type="button" class="btn secondary" data-app-new>${svg("plus")}New app password…</button>` : ""}</section>
        ${k === "jellyfin" ? personalKeys() : ""}`;
        })
        .join("")}
      ${PL().credit(S.apps.filter((x) => isMain() || x.profile === mock.profile.id).map((x) => x.addr))}`;
  }
  function newPasswordShown() {
    const n = S.newPassword;
    return `<div class="np-shown" role="region" aria-labelledby="np-h"><h2 id="np-h">${svg("key")}App password for ${esc(n.name)}</h2>
      <div class="copy-row"><input id="np-value" class="mono np-value" readonly value="${n.value}" aria-label="The app password"><button type="button" class="btn secondary" data-copy-np>${svg("copy")}Copy</button></div>
      <p class="copy-said" id="np-said" role="status"></p>
      <p>In ${esc(n.name)}, sign in to Bosh as a Jellyfin server with the name <span class="mono">${esc(myAccount().sign)}</span> and this as the password. It signs in as ${esc(me().name)}.</p>
      <p class="np-once"><strong>You won't see it again.</strong> If it's lost, end it below and make another.</p>
      <button type="button" class="btn primary" data-np-done>Done</button></div>`;
  }

  /* ---------- Quick Connect ---------- */

  // A Jellyfin app shows a code; the person types it here, checks which app
  // and device asked and from where, and approves it as a profile. Codes in
  // the mock: 482913 asks from home, 731052 from Portugal, 590317 from a
  // private network that isn't the home's (a VPN); anything else is wrong.
  A.P.shield ||= "M12 3l7.5 3v5.5c0 4.5-3.2 8.2-7.5 9.5-4.3-1.3-7.5-5-7.5-9.5V6z";
  const waitingCodes = {
    482913: {
      app: "Swiftfin",
      version: "1.3.0",
      device: "Living Room Apple TV",
      home: true,
      address: "192.168.1.51",
      asked: "just now",
      ends: 9,
    },
    731052: {
      app: "Infuse",
      version: "8.1",
      device: "iPhone",
      home: false,
      address: "203.0.113.42",
      asked: "2 minutes ago",
      ends: 7,
    },
    590317: {
      app: "Streamyfin",
      version: "0.28",
      device: "Pixel 9",
      home: false,
      address: "10.8.0.6",
      asked: "just now",
      ends: 10,
    },
  };
  const qc = (S.qc = { stage: "enter", code: "", error: "", wrong: 0, req: null, as: null, pinError: "", done: null });
  // Switching's rules: never from the main profile; to the main profile, or a profile that sees more, its PIN.
  const pinAsked = (p) => !isMain() && p !== me() && !!p.pin && (p.main || p.role === "admin" || p.role === "owner");
  const spaced = (c) => (c.length === 6 ? `${c.slice(0, 3)} ${c.slice(3)}` : c);
  const warning = `<div class="notice caution qc-warn">${svg("shield")}<p><strong>Only for an app in front of you.</strong> Approving a code signs that app in to your account. If someone sent you a code, or asked you to type one in, don't.</p></div>`;
  // Its address with the code filled in (#account/quick-connect/482913) fills the field
  // only: looking it up stays a step the person takes. A fourth part jumps to a stage
  // for review: /check, /done, /locked, or /off.
  function quickConnectPage(code, jump) {
    if (/^\d{6}$/.test(code || "") && qc.stage === "enter" && !qc.code) {
      qc.code = code;
      if (jump === "check" || jump === "done")
        Object.assign(qc, {
          stage: "check",
          req: waitingCodes[code] || waitingCodes[482913],
          as: Object.keys(profiles).find((k) => profiles[k] === me()),
        });
      if (jump === "done")
        Object.assign(qc, { stage: "done", done: { app: qc.req.app, device: qc.req.device, as: me().name } });
      if (jump === "locked") qc.wrong = 10;
    }
    if (jump === "off")
      return `${head("Quick Connect", "Sign a Jellyfin app in without typing a password.")}<div class="notice trouble">${svg("lock")}<p><strong>Quick Connect is off on this server.</strong> ${isAdmin() ? 'Turn it on in <a href="#settings/other-apps">Settings → Other apps</a>.' : "An administrator can turn it on."} Until then, sign Jellyfin apps in with a password.</p></div>`;
    const h = head("Quick Connect", "Sign a Jellyfin app in without typing a password.");
    if (qc.stage === "done") {
      const d = qc.done;
      return `${h}<div class="notice done qc-done" role="status">${svg("check")}<div><p><strong>${esc(d.app)} on ${esc(d.device)} is signing in as ${esc(d.as)}.</strong></p><p>It shows in Apps and devices${isMain() ? "" : ` on ${esc(possessive(mainOf(myAccount()).name))} Account`}, where it can be ended.</p><div class="qc-done-actions"><button type="button" class="btn secondary" data-qc-again>Enter another code</button><button type="button" class="btn quiet" data-qc-undo>Undo</button></div></div></div>`;
    }
    if (qc.stage === "undone") {
      const d = qc.done;
      return `${h}<div class="notice trouble qc-done" role="status">${svg("undo")}<div><p><strong>Undone: ${esc(d.app)} on ${esc(d.device)} isn't signed in.</strong></p><button type="button" class="btn secondary" data-qc-again>Enter another code</button></div></div>`;
    }
    if (qc.stage === "check") {
      const r = qc.req,
        mine = myAccount().profiles.map((id) => profiles[id]);
      const as = profiles[qc.as],
        asks = pinAsked(as);
      return `${h}
        <section class="qc-check" aria-labelledby="qc-req-h">
          <div class="qc-req">
            <span class="app-icon">${svg(/iphone|phone|pixel|android/i.test(r.device) ? "phone" : /mac|pc|windows|laptop|computer/i.test(r.device) ? "computer" : "tv")}</span>
            <div class="qc-req-text">
              <h2 id="qc-req-h">${esc(r.app)} <span class="qc-ver">${esc(r.version)}</span></h2>
              <p class="qc-device">Says it's on ${esc(r.device)}</p>
            </div>
          </div>
          <dl class="qc-facts">
            <div><dt>From</dt><dd>${r.home ? `${svg("home")}${PL().line(r.address, { home: "Your home network" })}` : `${svg("away")}${PL().line(r.address, { strong: true })}`}</dd></div>
            <div><dt>Asked</dt><dd>${r.asked}</dd></div>
            <div><dt>Code</dt><dd><span class="mono qc-code-shown">${spaced(qc.code)}</span> · ends in ${r.ends} minutes</dd></div>
          </dl>
          ${r.home ? "" : `<div class="notice caution">${svg("alert")}<p><strong>This app asked from outside your home.</strong> Approve it only if it's yours, wherever you are now.</p></div>`}
          <form id="qc-approve" class="qc-approve" novalidate>
            <fieldset class="qc-as"><legend>Sign it in as</legend>
              ${mine
                .map((p) => {
                  const id = Object.keys(profiles).find((k) => profiles[k] === p);
                  return `<label class="qc-as-row"><input type="radio" name="qc-as" value="${id}"${id === qc.as ? " checked" : ""}><span class="hh-avatar mid tone-${p.tone}" aria-hidden="true">${boshInitial(p.name)}</span><span class="qc-as-text"><strong>${esc(p.name)}</strong>${p === me() ? "<small>You</small>" : pinAsked(p) ? `<small>${svg("lock")}Asks for ${esc(possessive(p.name))} PIN</small>` : ""}</span></label>`;
                })
                .join("")}
            </fieldset>
            ${asks ? `<div class="field qc-pin"><label for="qc-pin">${esc(possessive(as.name))} PIN</label><input id="qc-pin" class="otp mono" type="password" inputmode="numeric" maxlength="6" autocomplete="off"${qc.pinError ? ' aria-invalid="true" aria-describedby="qc-pin-error"' : ""}>${qc.pinError ? `<p class="field-error" id="qc-pin-error" role="alert">${svg("alert")}${qc.pinError}</p>` : ""}</div>` : ""}
            <div class="notice caution qc-final">${svg("shield")}<p><strong>Is this code on a screen in front of you right now?</strong> If not, don't approve it: whoever has that screen would be signed in as ${esc(as.name)}.</p></div>
            <div class="actions"><button class="btn primary">Approve as ${esc(as.name)}</button><button type="button" class="btn quiet" data-qc-back>Don't approve</button></div>
          </form>
          ${PL().credit([r.address])}
        </section>`;
    }
    const locked = qc.wrong >= 10;
    return `${h}
      ${locked ? `<div class="notice problem" role="alert">${svg("alert")}<p><strong>Too many wrong codes.</strong> Try again in 10 minutes. Only type a code from an app in front of you.</p></div>` : warning}
      <form id="qc-form" class="qc-form" novalidate>
        <div class="field"><label for="qc-code">Code from the app</label>
          <input id="qc-code" class="otp mono qc-code" inputmode="numeric" autocomplete="one-time-code" maxlength="7" placeholder="000 000" value="${locked ? "" : esc(spaced(qc.code))}" aria-describedby="${qc.error ? "qc-code-error" : "qc-code-hint"}"${qc.error ? ' aria-invalid="true"' : ""}${locked ? " readonly" : ""}>
          ${qc.error ? `<p class="field-error" id="qc-code-error" role="alert">${svg("alert")}${qc.error}</p>` : `<p class="hint" id="qc-code-hint">In the app, choose Quick Connect. It shows 6 digits, which last 10 minutes.</p>`}
        </div>
        ${locked ? "" : '<button class="btn primary">Continue</button>'}
      </form>
      <section class="qc-where" aria-labelledby="qc-where-h"><h2 id="qc-where-h">Adding Bosh to an app</h2>
        <p class="hint">In the app, add a server at</p>
        ${window.boshAddress.addresses()}</section>`;
  }

  // Appearance's own address scrolls to it once, when it's arrived at.
  let arrivedAt = "";
  const toAppearance = () => view.querySelector("#appearance")?.scrollIntoView({ block: "start" });
  addEventListener("hashchange", () => {
    if (!location.hash.startsWith("#account/")) arrivedAt = "";
  });
  function render(parts) {
    view.classList.add("adm");
    const [, sec = "", sub] = parts;
    const isPhone = matchMedia("(max-width: 680px)").matches;
    if (!sec && !isPhone) {
      history.replaceState(null, "", "#account/profile");
      return render(["account", "profile"]);
    }
    const all = sections.flatMap((g) => g[1]),
      s = all.find((x) => x[0] === sec && allowed(x)) || all.find((x) => x[0] === sec); // Apps and devices is in both groups
    let body;
    if (!sec)
      body = `<header class="area-head"><h1 tabindex="-1">Account</h1><p class="area-line">${esc(me().name)} · ${me().role === "owner" ? "Owner" : me().role === "admin" ? "Administrator" : "Member"}</p></header>`;
    else if (sec === "email" && sub === "verify" && !isMain())
      body = emptyState(
        A.P.lock,
        "Verify email",
        `${possessive(mainOf(myAccount()).name)} profile looks after this account’s email. Switch to it to verify this address.`,
        '<a class="empty-action" href="signin.html#profiles">Switch profile</a>',
        "h1",
      );
    else if (!s || !allowed(s))
      body = emptyState(
        "search",
        "Nothing here",
        "This address doesn't lead to anything in your Account.",
        '<a class="empty-action" href="#account/profile">Go to your Profile</a>',
        "h1",
      );
    else
      body = {
        profile: profilePage,
        profiles: () => profilesPage(sub, parts[3]),
        "sign-in": signInPage,
        email: emailPage,
        sessions: sessionsPage,
        apps: appsPage,
        notifications: () => head("Notifications") + (window.boshNotifications?.account() || ""),
        "quick-connect": () => quickConnectPage(sub, parts[3]),
      }[sec]();
    view.innerHTML = `<div class="settings-page account-page${sec ? "" : " at-index"}">${nav(sec === "profile" && sub === "appearance" ? "profile/appearance" : sec)}<div class="settings-body">${body}</div></div>`;
    window.boshTheme.show();
    // On arriving at the address only, not on every redraw of the page,
    // and after the route's own scroll to the top.
    if (sec === "profile" && sub === "appearance" && location.hash !== arrivedAt) requestAnimationFrame(toAppearance);
    arrivedAt = location.hash;
    S.flash = "";
  }
  extraPages.account = {
    title: (parts) => {
      if (parts[1] === "email" && parts[2] === "verify") return "Verify email · Account";
      const s = sections.flatMap((g) => g[1]).find((x) => x[0] === parts[1]);
      return parts[2] && profiles[parts[2]]
        ? profiles[parts[2]].name + " · Account"
        : s
          ? s[1] + " · Account"
          : "Account";
    },
    active: "account",
    render,
  };
  matchMedia("(max-width: 680px)").addEventListener("change", () => {
    if (location.hash === "#account") route();
  });

  /* ---------- Events ---------- */

  const rerender = (focus) => {
    route();
    if (focus) view.querySelector(focus)?.focus();
  };
  const mark = (key) => {
    const m = document.getElementById("saved-acc-" + key);
    if (m) m.hidden = false;
  };
  document.addEventListener("change", (e) => {
    const t = e.target;
    if (!t.closest(".account-page")) return;
    if (t.id === "ad-browser-name") {
      S.browserName = t.value.trim();
      A.say(S.browserName ? `This browser is now ${S.browserName}.` : "This browser has its own name again.");
      return;
    }
    const pr = prefsOf(mock.profile.id);
    if (t.id === "ap-name") {
      if (!t.value.trim()) {
        t.value = me().name;
        A.say("A profile needs a name. Kept the old one.");
        return;
      }
      me().name = mock.profile.name = t.value.trim();
      syncProfile();
      mark("who");
      A.say("Name saved.");
      return;
    }
    if (t.id === "ap-pic" && t.files?.length) {
      mark("who");
      A.say("Picture saved.");
      return;
    }
    if (t.name === "ap-size") {
      window.boshTheme.save(mock.profile.id, { size: t.value });
      mark("look");
      A.say(`${t.value === "larger" ? "Larger" : "Standard"} text. Saved for ${me().name}.`);
      return;
    }
    if (t.name === "ap-palette" || t.name === "ap-fonts") {
      const which = t.name === "ap-palette" ? "palette" : "fonts",
        list = which === "palette" ? palettes : fontSets;
      window.boshTheme.save(mock.profile.id, { [which]: t.value });
      mark("look");
      A.say(`${named(list, t.value)} ${which === "palette" ? "theme" : "fonts"}. Saved for ${me().name}.`);
      return;
    }
    if (t.id === "ap-autoplay") {
      mark("play");
      A.say(t.checked ? "Autoplay on. Saved." : "Autoplay off. Saved.");
      return;
    }
    if (t.id === "ap-language") {
      pr.language = t.value;
      // Audio's and subtitles' own follow it, and "Show Bosh in" comes or goes.
      rerender("#ap-language");
      mark("lang");
      A.say("Saved.");
      return;
    }
    if (t.id === "ap-shown-in") {
      pr.shownIn = t.value;
      mark("lang");
      A.say("Saved.");
      return;
    }
    if (t.id === "ap-audio") {
      pr.audio = t.value.startsWith("Your language") ? "yours" : t.value;
      document.getElementById("ap-audio-hint").textContent = audioHint(t.value);
      mark("lang");
      A.say("Saved.");
      return;
    }
    if (t.name === "ap-subs") {
      pr.subs = t.value;
      rerender(`[name=ap-subs][value=${t.value}]`);
      mark("lang");
      A.say("Saved.");
      return;
    }
    if (t.id === "ap-sublang") {
      pr.subLang = t.value.startsWith("Your language") ? "yours" : t.value;
      mark("lang");
      A.say("Saved.");
      return;
    }
    if (t.dataset.myShow) {
      libOrder().find((o) => o.id === t.dataset.myShow).shown = t.checked;
      t.closest(".my-lib").classList.toggle("is-hidden", !t.checked);
      mark("libs");
      A.say(
        `${serverSample.libraries.find((l) => l.id === t.dataset.myShow).name} ${t.checked ? "shows" : "is hidden from Home and the sidebar"}. Saved.`,
      );
      return;
    }
    if (t.name === "qc-as") {
      qc.as = t.value;
      qc.pinError = "";
      return rerender(`[name=qc-as][value=${t.value}]`);
    }
    if (t.id === "pe-name") {
      const id = location.hash.split("/")[2];
      profiles[id].name = t.value.trim() || profiles[id].name;
      A.say("Saved.");
      return;
    }
  });
  document.addEventListener("submit", (e) => {
    if (e.target.id === "qc-form") {
      e.preventDefault();
      if (qc.wrong >= 10) return;
      qc.code = view.querySelector("#qc-code").value.replace(/\D/g, "");
      const r = waitingCodes[qc.code];
      if (!r) {
        qc.wrong += 1;
        qc.error =
          qc.code.length === 6
            ? "No app is waiting with that code. Check it against the app, or get a new one there: a code lasts 10 minutes and is used once."
            : "Type the 6 digits the app shows.";
        return rerender(qc.wrong >= 10 ? "#qc-form .btn" : "#qc-code");
      }
      Object.assign(qc, {
        stage: "check",
        req: r,
        error: "",
        as: Object.keys(profiles).find((k) => profiles[k] === me()),
        pinError: "",
      });
      return rerender("#qc-req-h");
    }
    if (e.target.id === "qc-approve") {
      e.preventDefault();
      const as = profiles[qc.as],
        pin = view.querySelector("#qc-pin");
      if (pin && pin.value !== "1234") {
        qc.pinError = pin.value ? `That isn't ${possessive(as.name)} PIN.` : `Type ${possessive(as.name)} PIN.`;
        return rerender("#qc-pin");
      }
      const appId = "a" + Date.now();
      qc.done = { app: qc.req.app, device: qc.req.device, as: as.name, appId };
      S.apps.push({
        id: appId,
        kind: "jellyfin",
        name: qc.req.app,
        by: qc.req.device,
        profile: qc.as,
        scopes: "A Jellyfin app",
        approved: `Quick Connect, as ${as.name}`,
        first: "2026-11-24T10:00",
        last: "2026-11-24T10:00",
      });
      qc.stage = "done";
      A.say(`${qc.req.app} approved.`);
      return rerender(".qc-done .btn");
    }
    if (e.target.id !== "pw-form") return;
    e.preventDefault();
    const f = e.target,
      now = f.querySelector("#pw-now"),
      nu = f.querySelector("#pw-new");
    f.querySelectorAll(".field-error").forEach((x) => x.remove());
    f.querySelectorAll("[aria-invalid]").forEach((x) => x.removeAttribute("aria-invalid"));
    const err = (input, text) => {
      input.setAttribute("aria-invalid", "true");
      input
        .closest(".field")
        .insertAdjacentHTML(
          "beforeend",
          `<p class="field-error" id="${input.id}-error" role="alert">${svg("alert")}${text}</p>`,
        );
      input.setAttribute("aria-describedby", input.id + "-error");
    };
    if (!now.value) err(now, "Enter your current password.");
    if (nu.value.length < 8) err(nu, "Use at least 8 characters.");
    const code = f.querySelector("#pw-code");
    if (code && !f.dataset.passkey && !code.value.trim())
      err(
        code,
        code.classList.contains("sx-code")
          ? "Type the 6 digits the app shows, or a recovery code."
          : "Enter a recovery code, or use a passkey.",
      );
    const first = f.querySelector("[aria-invalid]");
    if (first) {
      first.focus();
      return;
    }
    const out = f.querySelector("#pw-out").checked;
    if (out) ((S.sessions = S.sessions.filter((s) => s.here)), (S.apps = S.apps.filter((x) => x.kind === "tool")));
    S.flash = out
      ? "Password changed. Everything else is signed out; this browser and tool tokens stay."
      : "Password changed. Everything stays signed in.";
    rerender("h1");
  });
  document.addEventListener("click", (e) => {
    const t = e.target;
    if (!t.closest(".account-page") && !t.closest(".adm-dialog")) return;
    if (t.closest("[data-qc-undo]")) {
      // Before the app signs in it never does; after, the app it signed in ends.
      S.apps = S.apps.filter((x) => x.id !== qc.done.appId);
      qc.stage = "undone";
      A.say(`Undone: ${qc.done.app} isn't signed in.`);
      return rerender(".qc-done .btn");
    }
    if (t.closest("[data-qc-back]") || t.closest("[data-qc-again]")) {
      Object.assign(qc, { stage: "enter", code: "", error: "", req: null, done: null });
      return rerender("#qc-code");
    }
    const mv = t.closest("[data-my-move]");
    if (mv && mv.getAttribute("aria-disabled") !== "true") {
      // Moves among the libraries this profile sees, past any it doesn't.
      const id = mv.closest("[data-my-lib]").dataset.myLib,
        o = libOrder(),
        ids = [...view.querySelectorAll("[data-my-lib]")].map((x) => x.dataset.myLib);
      const k = ids.indexOf(id),
        i = o.findIndex((x) => x.id === id),
        j = o.findIndex((x) => x.id === ids[k + Number(mv.dataset.myMove)]);
      [o[i], o[j]] = [o[j], o[i]];
      rerender(`[data-my-lib="${id}"] [data-my-move="${mv.dataset.myMove}"]:not([aria-disabled=true])`);
      view.querySelector(`[data-my-lib="${id}"] .icon-btn:not([aria-disabled=true])`)?.focus?.();
      mark("libs");
      A.say(
        `${serverSample.libraries.find((l) => l.id === id).name} moved to ${k + Number(mv.dataset.myMove) + 1} of ${ids.length}. Saved.`,
      );
      return;
    }
    if (t.closest("[data-pin-set]")) {
      const who = profiles[t.closest("[data-pin-set]").dataset.pinSet] || me();
      A.openDialog(
        `<h2 id="adm-dialog-title">${who.pin ? "Change" : "Set"} ${esc(possessive(who.name))} PIN</h2><div class="dialog-lede"><p>4 to 6 digits. ${who === me() ? "Pick one others on the account don't know." : `Tell ${esc(who.name)}; you won't be asked for it.`}</p></div>
        <form id="pin-form" class="dialog-form" novalidate><div class="row"><div class="field"><label for="pin-a">New PIN</label><input id="pin-a" class="otp mono" type="password" inputmode="numeric" maxlength="6" autocomplete="off"></div><div class="field"><label for="pin-b">Again</label><input id="pin-b" class="otp mono" type="password" inputmode="numeric" maxlength="6" autocomplete="off"></div></div>
        <div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button><button class="btn primary">Save the PIN</button></div></form>`,
        false,
      );
      const D = A.dialogEl();
      A.editing();
      D.querySelector("#pin-a").focus();
      D.querySelector("#pin-form").onsubmit = (ev) => {
        ev.preventDefault();
        const a = D.querySelector("#pin-a"),
          b = D.querySelector("#pin-b");
        D.querySelectorAll(".field-error").forEach((x) => x.remove());
        const bad = (i, m) => {
          i.setAttribute("aria-invalid", "true");
          i.closest(".field").insertAdjacentHTML(
            "beforeend",
            `<p class="field-error" role="alert">${svg("alert")}${m}</p>`,
          );
          i.focus();
        };
        if (!/^\d{4,6}$/.test(a.value)) return bad(a, "Use 4 to 6 digits.");
        if (a.value !== b.value) return bad(b, "The two don't match.");
        A.closeDialog();
        who.pin = true;
        S.flash = "PIN saved.";
        rerender("h1");
      };
      return;
    }
    if (t.closest("[data-pin-remove]")) {
      window.boshHousehold.pinRemoved(profiles[t.closest("[data-pin-remove]").dataset.pinRemove] || me());
      S.flash = "PIN removed.";
      return rerender("h1");
    }
    if (t.closest("[data-add-own]")) {
      A.openDialog(
        `<h2 id="adm-dialog-title">Add a profile</h2><div class="dialog-lede"><p>Someone else watching on your account, with their own progress, lists and limits. ${me().role === "member" ? "Its limits start as yours, and can only narrow." : "Its limits start as yours (every library and rating), so narrow them on the next page."}</p></div>
        <form id="own-form" class="dialog-form" novalidate><div class="field"><label for="own-name">Name</label><input id="own-name" autocomplete="off"></div><div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button><button class="btn primary">Add, then set limits</button></div></form>`,
        false,
      );
      const D = A.dialogEl();
      A.editing();
      D.querySelector("#own-name").focus();
      D.querySelector("#own-form").onsubmit = (ev) => {
        ev.preventDefault();
        const n = D.querySelector("#own-name").value.trim();
        if (!n) {
          D.querySelector("#own-name").setAttribute("aria-invalid", "true");
          return;
        }
        const a = myAccount(),
          id = H.freshId(n);
        profiles[id] = {
          name: n,
          role: "member",
          tone: 3,
          account: a.id,
          limits: me().limits ? { ...structuredClone(me().limits), record: false } : H.limits({}),
        };
        a.profiles.push(id);
        A.closeDialog();
        S.flash = `Added ${esc(n)}. Its limits save as you change them.`;
        location.hash = "#account/profiles/" + id;
      };
      return;
    }
    const rm = t.closest("[data-remove-own]");
    if (rm) {
      const p = profiles[rm.dataset.removeOwn];
      return A.askFirst({
        title: `Remove ${esc(p.name)}?`,
        confirm: `Remove ${esc(p.name)}`,
        body: `<p>${esc(possessive(p.name))} progress, ratings, My List, history and playlists go, for good, with any app signed in as ${esc(p.name)}.</p><p>This can't be undone.</p>`,
        onConfirm: () => {
          const a = myAccount();
          a.profiles = a.profiles.filter((x) => x !== rm.dataset.removeOwn);
          S.flash = `Removed ${esc(p.name)}.`;
          location.hash = "#account/profiles";
        },
      });
    }
    const se = t.closest("[data-sess-end]");
    if (se) {
      const s = S.sessions.find((x) => x.id === se.dataset.sessEnd);
      S.sessions = S.sessions.filter((x) => x !== s);
      rerender(".sess-list button, h1");
      A.say(`Signed out ${s.dev}.`);
      return;
    }
    if (t.closest("[data-sess-all]"))
      return A.askFirst({
        title: "Sign out everywhere else?",
        danger: false,
        confirm: "Sign out everywhere else",
        body: `<p>${S.sessions.length - 1} other ${S.sessions.length === 2 ? "browser" : "browsers"}, and every app and app password, stop at once. This browser stays signed in, and so do tool tokens.</p>`,
        onConfirm: () => {
          S.sessions = S.sessions.filter((s) => s.here);
          S.apps = S.apps.filter((x) => x.kind === "tool");
          S.flash = "Signed out everywhere else.";
          rerender("h1");
        },
      });
    const keySync = t.closest("[data-key-sync]");
    if (keySync) return changeKeySync(keySync);
    const ae = t.closest("[data-app-end]");
    if (ae) {
      const x = S.apps.find((a) => a.id === ae.dataset.appEnd);
      return A.askFirst({
        title: `End ${esc(x.name)}?`,
        confirm: `End ${esc(x.name)}`,
        danger: x.kind === "tool",
        body: `<p>${esc(x.name)} is signed out at once${x.kind === "password" ? ", with every Jellyfin app this password signed in" : ""}. ${x.kind === "tool" ? "The tool stops working until it has a new token." : "Signing it in again makes a new one."}</p>`,
        onConfirm: () => {
          S.apps = S.apps.filter((a) => a !== x);
          S.flash = `${esc(x.name)} is signed out.`;
          rerender("h1");
        },
      });
    }
    if (t.closest("[data-app-new]")) {
      A.openDialog(
        `<h2 id="adm-dialog-title">New app password</h2><div class="dialog-lede"><p>For an app that asks only for a name and password: it signs in as ${esc(me().name)}, in place of your password and two-step code.</p></div>
        <form id="np-form" class="dialog-form" novalidate><div class="field"><label for="np-name">What's it for?</label><input id="np-name" autocomplete="off" aria-describedby="np-name-hint"><p class="hint" id="np-name-hint">So you know which to end later.</p></div>
        <div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button><button class="btn primary">Make the password</button></div></form>`,
        false,
      );
      const D = A.dialogEl();
      A.editing();
      D.querySelector("#np-name").focus();
      D.querySelector("#np-form").onsubmit = (ev) => {
        ev.preventDefault();
        const n = D.querySelector("#np-name");
        if (!n.value.trim()) {
          n.setAttribute("aria-invalid", "true");
          n.closest(".field").insertAdjacentHTML(
            "beforeend",
            `<p class="field-error" role="alert">${svg("alert")}Name it for the app it's for.</p>`,
          );
          n.focus();
          return;
        }
        A.closeDialog();
        S.newPassword = { name: n.value.trim(), value: "h7qk-m2xp-9wtd-r4nb-c8fz-j3vs" };
        S.npAt = location.hash;
        S.apps.push({
          id: "a" + Date.now(),
          kind: "password",
          name: n.value.trim(),
          by: "App password",
          profile: mock.profile.id,
          scopes: "Signs in to Jellyfin apps",
          approved: me().name,
          first: "2026-11-24T10:00",
          last: "2026-11-24T10:00",
        });
        rerender("#np-value");
        view.querySelector("#np-value")?.select();
        A.say("App password made. It is shown only now.");
      };
      return;
    }
    if (t.closest("[data-copy-np]")) {
      const i = document.getElementById("np-value");
      i.select();
      navigator.clipboard?.writeText(i.value).catch(() => {});
      document.getElementById("np-said").textContent = "Copied.";
      return;
    }
    if (t.closest("[data-np-done]")) {
      S.newPassword = null;
      return rerender("h1");
    }
    // Two-step sign-in's buttons are sign-in-safety.js's.
  });

  // For sign-on.js: a note at the top, and setting a first password.
  window.boshAccount = {
    flash: (text) => {
      S.flash = text;
    },
    newPassword() {
      A.redrawDialog(
        `<h2 id="adm-dialog-title">Set a password</h2>
        <form id="np-form" class="dialog-form" novalidate><div class="field"><label for="np-pw">New password</label><div class="control"><input id="np-pw" type="password" class="has-toggle" autocomplete="new-password" aria-describedby="np-rules"><button type="button" class="reveal" aria-pressed="false" aria-controls="np-pw">Show</button></div>
          <ul class="rules" id="np-rules" aria-label="Password rules"><li>${svg("minus")}At least 8 characters</li><li>${svg("minus")}Not your sign-in name</li><li>${svg("minus")}Not a common password</li></ul></div>
        <div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button><button class="btn primary">Save the password</button></div></form>`,
      );
      const D = A.dialogEl();
      D.onclick = null;
      A.editing();
      D.querySelector("#np-pw").focus();
      D.querySelector("#np-form").onsubmit = (ev) => {
        ev.preventDefault();
        const pw = D.querySelector("#np-pw");
        if (pw.value.length < 8) {
          pw.setAttribute("aria-invalid", "true");
          pw.focus();
          A.say("Use at least 8 characters.");
          return;
        }
        window.boshSignOn.linksOf(myAccount().id).password = true;
        A.closeDialog();
        S.flash = "Password set. It works here and in Jellyfin apps.";
        rerender("h1");
      };
    },
  };

  addMock(
    "Account (phase 1b)",
    `
    <a href="#account/profile">Profile</a>
    <a href="#account/profile/appearance">Profile: Appearance (theme and fonts)</a>
    <a href="#account/profiles">Profiles of the account</a>
    <a href="#account/profiles/kids">A profile's limits, as the main profile: Sees</a>
    <a href="#account/profiles/robin/can-do">A profile's limits: Can do (Robin)</a>
    <a href="#account/profiles/robin/profile">A profile's limits: Profile (name, PIN, removing)</a>
    <a href="#account/sign-in">Sign-in: password, two-step and passkeys</a>
    <a href="#account/email">Email</a>
    <a href="#account/sessions">Sessions</a>
    <a href="#account/apps">Apps and devices</a>
    <a href="?keySync=signin#account/apps">Personal key sync: sign in again</a>
    <a href="?keySync=http#account/apps">Personal key sync: without HTTPS</a>
    <a href="?keySync=error#account/apps">Personal key sync: first save fails</a>
    <p class="mock-note">Switch to Alex or Kids from the user menu to see Account for a profile that isn't the main one.</p>`,
  );
  // A new app password is shown once: leaving its page forgets it.
  renderHooks.push(() => {
    if (S.newPassword && location.hash !== S.npAt) S.newPassword = null;
  });
})();

// Settings → Other apps: Quick Connect on or off.
(() => {
  const A = window.boshAdmin,
    { svg } = A;
  let on = true;
  window.boshAreas ||= {};
  window.boshAreas["other-apps"] = {
    page: () => `<header class="area-head"><a class="area-back phone-only" href="#settings">${svg("left")}Settings</a><div class="area-title"><h1 tabindex="-1">Other apps</h1></div><p class="area-line">Jellyfin apps connect to Bosh just as they would to a Jellyfin server.</p></header>
      <section class="pb-section" aria-labelledby="oa-jf-h"><div class="pb-head"><h2 id="oa-jf-h">Jellyfin apps</h2><span class="saved-note" id="saved-oa" hidden>${svg("check")}Saved</span></div>
        <div class="switch-row"><label class="switch" for="oa-qc"><input type="checkbox" role="switch" id="oa-qc"${on ? " checked" : ""} aria-describedby="oa-qc-desc"><span class="track" aria-hidden="true"></span><span class="switch-label">Quick Connect</span></label><p class="hint" id="oa-qc-desc">${on ? "On: an app shows a code, and someone signed in to Bosh approves it in Account → Quick Connect. Apps sign in without a password." : "Off: apps hide their Quick Connect button, codes waiting end, and apps sign in with a password."}</p></div></section>`,
    mount: () => {
      document.getElementById("oa-qc")?.addEventListener("change", (e) => {
        on = e.target.checked;
        route();
        document.getElementById("saved-oa").hidden = false;
        document.getElementById("oa-qc").focus();
        A.say(`Quick Connect ${on ? "on" : "off"}. Saved.`);
      });
    },
  };
})();
