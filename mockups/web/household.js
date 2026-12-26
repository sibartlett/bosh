// The household (phase 1b): accounts, profiles and their limits, as the
// server would send them to an administrator or an account's main profile.
// Loaded after admin.js; users.js (Settings → Users) and account.js
// (Account → Profiles) both draw a profile's limits with the editor here.
// Not part of Bosh: the real client gets all of this from the server.
(() => {
  const A = window.boshAdmin;
  const { svg, esc } = { svg: A.svg, esc: escapeText };
  // Icons the household's pages add to administration's set.
  Object.assign(A.P, {
    computer: "M4 5h16v11H4z M8.5 20h7 M12 16v4",
    phone: "M7.5 3h9v18h-9z M11 18h2",
    key: "M14.5 9.5a5 5 0 1 0-4.6 5L12 16.5h2v2h2v2h3.5v-3.5L14.1 12a5 5 0 0 0 .4-2.5z M8.5 9h.01",
    copy: "M9 9h11v11H9z M5 15H4V4h11v1",
    archive: "M3.5 4.5h17v4h-17z M5 8.5v11h14v-11 M10 12h4",
    upload: "M12 15.5V4 M7.5 8.5 12 4l4.5 4.5 M4 15v5h16v-5",
    shield: "M12 3.5 5 6v5.5c0 4.3 3 7.6 7 9 4-1.4 7-4.7 7-9V6z M9 12l2 2 4-4",
    hidden:
      "M3.5 3.5l17 17 M10.4 6.1A9 9 0 0 1 12 6c5 0 8.5 4 9.5 6-.5 1-1.4 2.3-2.7 3.4 M6.7 7.7C4.7 9 3.2 10.8 2.5 12c1 2 4.5 6 9.5 6 1.5 0 2.9-.4 4.1-.9 M9.9 9.9a3 3 0 0 0 4.2 4.2",
    play: "M8 5.5v13l10-6.5z",
    download: "M12 4v11 M7 10.5l5 5 5-5 M5 20h14",
    users:
      "M9 11a3.5 3.5 0 1 0 0-7 3.5 3.5 0 0 0 0 7z M2.5 20c.6-3.6 3.2-5.5 6.5-5.5s5.9 1.9 6.5 5.5 M16 4.3a3.5 3.5 0 0 1 0 6.4 M18 14.8c1.9.7 3.1 2.4 3.5 5.2",
  });

  // The libraries limits choose from, with how many works each holds.
  const libraryWorks = { library: 1342, "kids-movies": 96, shows: 132 };
  // The owner's labels (catalog.md: labels are the owner's, for rules and collections).
  const labels = [
    "Christmas",
    "Family Night",
    "Not for kids",
    "Scary",
    "Too sad",
    "Not for anyone under sixteen, whatever the rating on the box says",
  ];

  // Age ratings, as Pley's table has them: each rating is an age underneath.
  const systems = {
    "United Kingdom": {
      short: "the UK",
      ratings: [
        ["U", 0, "Suitable for all"],
        ["PG", 8, "General viewing, some scenes may unsettle young children"],
        ["12A", 12, "12 and over, younger with an adult"],
        ["15", 15, "15 and over"],
        ["18", 18, "Adults only"],
      ],
    },
    "United States": {
      short: "the US",
      ratings: [
        ["G", 0, "All ages"],
        ["PG", 10, "Some material may not suit children"],
        ["PG-13", 13, "Some material may not suit under 13"],
        ["R", 17, "Under 17 with a parent"],
        ["NC-17", 18, "Adults only"],
      ],
    },
    Germany: {
      short: "Germany",
      ratings: [
        ["FSK 0", 0, "All ages"],
        ["FSK 6", 6, "6 and over"],
        ["FSK 12", 12, "12 and over"],
        ["FSK 16", 16, "16 and over"],
        ["FSK 18", 18, "Adults only"],
      ],
    },
    // Its youngest is past a limit of 0 to 2: none is chosen then.
    Portugal: {
      short: "Portugal",
      ratings: [3, 4, 6, 12, 14, 16, 18].map((age) => [`M/${age}`, age, `${age} and over`]),
    },
  };
  const serverCountry = "United Kingdom";
  const months = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
  ];
  // The mockup's today: November 25, 2026.
  const today = { y: 2026, m: 11 };

  // Live TV's groups: the server's own, and with a large lineup (live.js BIG) every group shown on the server, by region.
  const LV = () => window.boshLive;
  const bigLive = () => !!(LV()?.BIG && LV().S?.big !== "off");
  const liveUniverse = () => {
    const L = LV();
    if (!L) return [];
    return bigLive() ? [...L.GROUPS, ...L.BIG.visibleGroupNames()] : L.GROUPS;
  };
  const groupChannels = (g) => {
    const L = LV(),
      bg = bigLive() && L.BIG.byName.get(g);
    return bg ? bg.count : (L?.CH || []).filter((c) => c.group === g).length;
  };
  const groupRegion = (g) => (bigLive() && LV().BIG.byName.get(g)?.region) || "";
  // Where "Only these" starts with a large lineup: the server's Start here groups.
  const startGroups = () => (bigLive() ? LV().BIG.picks.filter((g) => liveUniverse().includes(g)) : []);
  const gpick = { open: new Set(), find: "", allChips: false }; // the picker's own state, not saved
  const nf = (x) => x.toLocaleString("en-US");
  function bigGroupPicker(l, topGroups, owner) {
    const L = LV(),
      uni = liveUniverse().filter((g) => !topGroups || topGroups.includes(g));
    const chosen = l.liveGroups.filter((g) => uni.includes(g)),
      chosenSet = new Set(chosen);
    const chCount = chosen.reduce((a, g) => a + groupChannels(g), 0);
    const byR = new Map();
    for (const g of uni) {
      const r = groupRegion(g);
      if (!byR.has(r)) byR.set(r, []);
      byR.get(r).push(g);
    }
    const regions = [
      ...L.BIG.REGIONS.filter((r) => byR.has(r.code)),
      ...(byR.has("") ? [{ code: "", name: "No region" }] : []),
    ];
    const find = gpick.find.trim().toLowerCase();
    const chips = gpick.allChips ? chosen : chosen.slice(0, 24);
    const rows = regions
      .map((r) => {
        const gs = byR.get(r.code),
          k = r.code || "-";
        const regionHit = !find || r.name.toLowerCase().includes(find) || r.code.toLowerCase() === find;
        const hits = regionHit ? gs : gs.filter((g) => g.toLowerCase().includes(find));
        if (!hits.length) return "";
        const on = gs.filter((g) => chosenSet.has(g)),
          open = gpick.open.has(k) || (!!find && !regionHit);
        return `<li class="lim-region">
        <div class="lim-rhead"><input type="checkbox" id="lim-r-${k}" data-lim-region="${k}"${on.length === gs.length ? " checked" : ""}${on.length && on.length < gs.length ? " data-mixed" : ""} aria-label="All of ${esc(r.name)}">
          <button type="button" class="lim-rtoggle" data-lim-ropen="${k}" aria-expanded="${open}" aria-controls="lim-rg-${k}"><span class="lim-rname"><strong>${esc(r.name)}</strong><small>${on.length ? `${on.length} of ${gs.length} groups` : `${gs.length} ${gs.length === 1 ? "group" : "groups"}`} · ${nf(gs.reduce((a, g) => a + groupChannels(g), 0))} channels</small></span>${svg("down", "chev")}</button></div>
        <ul class="lim-lib-list lim-rgroups" id="lim-rg-${k}"${open ? "" : " hidden"}>${
          open
            ? hits
                .slice(0, 200)
                .map(
                  (g) =>
                    `<li><label><input type="checkbox" data-lim-group="${esc(g)}"${chosenSet.has(g) ? " checked" : ""}><span>${L.groupAlike(g, gs) ? L.groupTag(g) : esc(L.groupLabel(g))}<small>${nf(groupChannels(g))} channels</small></span></label></li>`,
                )
                .join("")
            : ""
        }</ul>
      </li>`;
      })
      .join("");
    return `<div class="lim-gpick">
      <p class="lim-gcount" id="lim-gcount"><strong>${chosen.length} ${chosen.length === 1 ? "group" : "groups"}, ${nf(chCount)} ${chCount === 1 ? "channel" : "channels"}</strong></p>
      <ul class="lbl-chips lim-gchips" aria-labelledby="lim-gcount">${chips.map((g) => `<li class="lbl-chip show">${svg("tv")}<span>${window.boshLive?.groupTag?.(g) ?? esc(g)}</span><button type="button" class="lbl-x" data-lim-ungroup="${esc(g)}" aria-label="Take ${esc(L.groupAlike(g, chips) ? L.groupPlain(g) : L.groupLabel(g))} out">${svg("close")}</button></li>`).join("")}${chosen.length > chips.length ? `<li><button type="button" class="link-btn" data-lim-gmore>Show all ${chosen.length}</button></li>` : ""}</ul>
      <div class="field lim-gfind"><label for="lim-gfind">Find a group</label><input id="lim-gfind" type="search" data-lim-gfind value="${esc(gpick.find)}" autocomplete="off" placeholder="A country, its two letters, or Sport…"></div>
      ${rows ? `<ul class="lim-regions" aria-label="Groups, by region">${rows}</ul>` : `<p class="hint">No group called “${esc(gpick.find)}”.</p>`}
      <p class="hint">${nf(uni.length)} groups are shown on this server${topGroups ? `, within ${esc(possessive(owner.name))} groups` : ""}. Hidden ones aren’t listed: they’re nobody’s.</p>
    </div>`;
  }

  const defaults = () => ({
    libraries: "all",
    age: { how: "none" },
    unrated: true,
    hide: [],
    show: [],
    showOnly: false,
    live: true,
    liveGroups: "all",
    record: false,
    streams: 3,
    away: true,
    conversion: true,
    awayQuality: "Original",
    subtitles: true,
    // The three download permissions (accounts.md → Downloads). Download to
    // the device in use: "off", "any" (devices added later too), or the ids
    // of the account's devices chosen (those added later aren't). Send:
    // Download on one device for another, only those the first allows.
    // Manage: every profile's downloads and the account's devices; never
    // with a limit on what it sees. A new profile downloads on any device,
    // no more.
    dlTo: "any",
    dlSend: false,
    dlManage: false,
    // Days a download plays with no check-in; 0, as long as it's kept. Only
    // for a profile with an age limit or a PIN.
    offlineDays: 0,
  });
  // Record is on by default for an account's main profile and off for its
  // others (accounts.md → Live TV): pass main for a main profile.
  const limits = (over, main = false) => Object.assign(defaults(), { record: main }, over);

  // Accounts, in the order the list shows them. `seen` is the last use of any session.
  const accounts = [
    {
      id: "simon",
      sign: "simon",
      home: true,
      twoStep: true,
      seen: "now",
      created: "2026-10-02",
      profiles: ["simon", "alex", "robin", "kids"],
    },
    {
      id: "jordan",
      sign: "jordan",
      home: true,
      twoStep: true,
      seen: "2026-11-24T08:10",
      created: "2026-10-03",
      profiles: ["jordan"],
    },
    {
      id: "priya",
      sign: "priya.n",
      home: false,
      twoStep: false,
      seen: "2026-11-21T20:40",
      created: "2026-10-20",
      profiles: ["priya", "mila"],
    },
    {
      id: "grandad",
      sign: "grandad",
      home: false,
      twoStep: false,
      seen: "2026-10-30T19:02",
      created: "2026-10-11",
      profiles: ["grandad"],
    },
    {
      id: "marcus",
      sign: "marcus",
      home: false,
      twoStep: false,
      seen: "2026-08-12T22:15",
      created: "2026-10-05",
      disabled: "2026-11-01",
      profiles: ["marcus"],
    },
  ];
  const profiles = {
    simon: { name: "Simon", role: "owner", tone: 1, main: true, account: "simon" },
    // Alex manages the account's downloads, given by Simon, its main profile.
    alex: {
      name: "Alex",
      role: "member",
      tone: 2,
      pin: true,
      account: "simon",
      limits: limits({ dlSend: true, dlManage: true }),
    },
    // Robin records: Simon turned it on, so Live TV shows a member's recordings.
    robin: {
      name: "Robin",
      role: "member",
      tone: 3,
      account: "simon",
      limits: limits({
        age: { how: "rating", country: "United Kingdom", rating: "15" },
        hide: ["Too sad", "Not for anyone under sixteen, whatever the rating on the box says"],
        record: true,
        // Robin downloads on the family's Study computer and Robin's own iPad only,
        // and in Swiftfin on the iPad.
        dlTo: ["mac", "ipad", "swiftfin-ipad"],
        offlineDays: 7,
      }),
    },
    kids: {
      name: "Kids",
      role: "member",
      tone: 4,
      account: "simon",
      limits: limits({
        libraries: ["kids-movies"],
        age: { how: "birthday", month: 3, year: 2017 },
        unrated: false,
        hide: ["Scary"],
        show: ["Family Night"],
        live: true,
        liveGroups: ["Kids"],
        record: false,
        streams: 1,
        away: false,
        awayQuality: "720p",
        subtitles: false,
        dlTo: "off",
      }),
    },
    jordan: { name: "Jordan", role: "admin", tone: 2, main: true, account: "jordan" },
    priya: {
      name: "Priya",
      role: "member",
      tone: 3,
      main: true,
      account: "priya",
      limits: limits(
        {
          libraries: ["library", "kids-movies"],
          age: { how: "rating", country: "United States", rating: "R" },
          hide: ["Not for kids"],
          streams: 2,
          record: false,
        },
        true,
      ),
    },
    mila: {
      name: "Mila",
      role: "member",
      tone: 1,
      account: "priya",
      pin: false,
      limits: limits({
        libraries: ["kids-movies"],
        age: { how: "age", age: 8 },
        unrated: false,
        hide: ["Not for kids", "Scary"],
        streams: 1,
        record: false,
        dlTo: "off",
      }),
    },
    grandad: {
      name: "Grandad",
      role: "member",
      tone: 1,
      main: true,
      account: "grandad",
      limits: limits({ libraries: ["library", "shows"], streams: 1 }, true),
    },
    marcus: { name: "Marcus", role: "member", tone: 2, main: true, account: "marcus", limits: limits({}, true) },
  };
  // Each account's devices that keep downloads (playback.md → Devices): the
  // name each is known by (its own, or one chosen: `named`), its room as at
  // its last check-in, and when that was, which is when Bosh last opened
  // there. The account's, not a profile's: every profile's downloads for a
  // device come to it. Downloads (downloads.js) draws Simon's from here.
  const devices = {
    simon: [
      { id: "mac", name: "Study computer · Chrome", free: 41, seen: "today" },
      { id: "iphone", name: "iPhone · Bosh app", free: 22, seen: "2 hours ago" },
      { id: "ipad", name: "iPad · Bosh app", free: 63, seen: "yesterday" },
      // Jellyfin apps, known from their sign-ins: they keep downloads of
      // their own, never Bosh's converted ones, but may be chosen.
      { id: "swiftfin-ipad", name: "Swiftfin · iPad", app: "Swiftfin", seen: "yesterday" },
      { id: "infuse-tv", name: "Infuse · Apple TV", app: "Infuse", seen: "today" },
    ],
    jordan: [{ id: "jordan-pixel", name: "Pixel · Chrome", free: 30, seen: "yesterday" }],
    priya: [
      { id: "priya-pixel", name: "Pixel 8 · Chrome", free: 18, seen: "3 days ago" },
      { id: "priya-ipad", name: "iPad · Bosh app", free: 40, seen: "last week" },
    ],
  };
  // Whoever joined by invitation or was given an account (sample.js): an account of its own.
  if (sampleProfiles.joined) {
    devices.joined = devices.simon.filter((d) => !d.app).map((d) => ({ ...d }));
    profiles.joined = {
      name: joinedAs.sign,
      role: "member",
      tone: 2,
      account: "joined",
      main: true,
      limits: limits({}, true),
    };
    accounts.push({
      id: "joined",
      sign: joinedAs.sign,
      profiles: ["joined"],
      twoStep: false,
      home: false,
      created: "2026-11-24",
      seen: "2026-11-24T10:00",
    });
  }
  // The mockup's bigger household (sample.js → moreProfiles) joins Simon's account.
  for (const [id, sp] of Object.entries(sampleProfiles))
    if (!profiles[id]) {
      profiles[id] = {
        name: sp.name,
        role: "member",
        tone: sp.tone,
        account: "simon",
        limits: limits(
          id === "theo"
            ? {
                libraries: ["kids-movies"],
                age: { how: "age", age: 6 },
                unrated: false,
                streams: 1,
                live: false,
                record: false,
                dlTo: "off",
              }
            : {},
        ),
      };
      accounts[0].profiles.push(id);
    }
  // The bigger household, for the list at 30 accounts (the mockup's Users group).
  const more = [
    "Aisha",
    "Ben",
    "Carla",
    "Dev",
    "Elena",
    "Femi",
    "Gus",
    "Hana",
    "Ivo",
    "Jess",
    "Kofi",
    "Lena",
    "Mateo",
    "Nora",
    "Omar",
    "Pia",
    "Quinn",
    "Rosa",
    "Sanjay",
    "Tess",
    "Uma",
    "Viktor",
    "Wren",
    "Yusuf",
    "Zoe",
  ];
  let big = false;
  try {
    big = sessionStorage.getItem("bosh-many-accounts") === "1";
  } catch {}
  if (big)
    more.forEach((name, i) => {
      const id = name.toLowerCase();
      profiles[id] = {
        name,
        role: i === 3 ? "admin" : "member",
        tone: 1 + (i % 4),
        main: true,
        account: id,
        limits: limits(i % 5 === 0 ? { libraries: ["library", "shows"], streams: 2 } : {}, true),
      };
      accounts.push({
        id,
        sign: id,
        home: i % 6 === 0,
        twoStep: i % 3 === 0,
        seen: `2026-${i % 2 ? "11" : "10"}-${String(1 + ((i * 7) % 24)).padStart(2, "0")}T${String(9 + (i % 12)).padStart(2, "0")}:20`,
        created: "2026-10-21",
        disabled: i === 17 ? "2026-11-12" : undefined,
        profiles: [id],
      });
    });
  const accountOf = (id) => accounts.find((a) => a.id === id);
  // A new id for a profile or account, taken by nothing else.
  function freshId(name) {
    const base =
      name
        .toLowerCase()
        .replace(/[^a-z0-9]+/g, "-")
        .replace(/^-|-$/g, "") || "profile";
    let id = base,
      n = 2;
    while (profiles[id] || accountOf(id)) id = `${base}-${n++}`;
    return id;
  }
  const mainOf = (account) => profiles[account.profiles[0]];

  const ratingAge = ({ country, rating }) => systems[country].ratings.find((r) => r[0] === rating)?.[1];
  // The age a limit holds a profile to: always an age underneath.
  function ageOf(l) {
    const a = l.age;
    if (!a || a.how === "none") return null;
    if (a.how === "age") return a.age;
    if (a.how === "rating") return ratingAge(a) ?? a.held ?? 0;
    // A birthday: the profile's age, going up on the first of its month, ending at 21.
    const age = today.y - a.year - (today.m < a.month ? 1 : 0);
    return Math.min(21, Math.max(0, age));
  }
  function birthdayNext(l) {
    const a = l.age,
      age = ageOf(l);
    if (age >= 21) return "The limit ended at 21.";
    const y = today.m < a.month ? today.y : today.y + 1;
    return `${age + 1} on ${months[a.month - 1]} 1, ${y}, and the limit ends at 21.`;
  }
  // The highest rating of a country's system for an age or younger. Of several
  // for the same age, the one whose name carries it ("MA15+" over "M"), else
  // the first listed, as the server picks.
  function ratingAt(age, country = serverCountry) {
    const under = systems[country].ratings.filter((r) => r[1] <= age);
    const at = under.filter((r) => r[1] === under.at(-1)[1]);
    return (at.find((r) => namesAge(r[0], r[1])) ?? at[0])?.[0] ?? "";
  }
  // Moves a rating limit (or an invitation's draft) to another country's
  // ratings: the one within its age, or the one it had there since a rating
  // was last picked. None ("") where the country's youngest is past the age,
  // which stays (`held`) until one is picked.
  const had = new WeakMap();
  function toCountry(limit, country, most = 21) {
    const ratings = had.get(limit) ?? {};
    ratings[limit.country] = limit.rating;
    had.set(limit, ratings);
    const age = ratingAge(limit) ?? limit.held ?? 0;
    limit.country = country;
    limit.rating = ratings[country];
    if (!(ratingAge(limit) <= most)) limit.rating = ratingAt(Math.min(age, most), country);
    limit.held = age;
  }
  function toRating(limit, rating) {
    had.delete(limit);
    limit.rating = rating;
  }
  // It in words, to say an age plainly: "PG in the UK".
  function ratingFor(age, country = serverCountry) {
    return `${ratingAt(age, country)} in ${systems[country].short}`;
  }
  // The age limit in one line, saying the age once. A rating says the rating
  // it was set by, and the age only where the rating's name doesn't carry it
  // ("up to R in the US, about age 17"; "up to 15 in the UK"). An age or a
  // birthday says the age, and the server's rating for it where that's a
  // name, not the same number ("age 9 and under (PG in the UK)").
  const namesAge = (rating, age) => new RegExp(`(^|\\D)${age}(\\D|$)`).test(rating);
  function ageLine(l, name, age) {
    if (l.age.how === "rating" && l.age.rating) {
      const r = l.age.rating;
      // A rating the table no longer knows: no age to say.
      if (!systems[l.age.country]?.ratings.some(([x]) => x === r))
        return `Works rated up to ${r} in ${systems[l.age.country]?.short ?? l.age.country}.`;
      return `Works rated up to ${r} in ${systems[l.age.country].short}${namesAge(r, age) ? "" : age ? `, about age ${age}` : ", for all ages"}.`;
    }
    const eq = ratingFor(age),
      said = age ? `Works rated for age ${age} and under` : "Works rated for all ages only";
    const line = `${said}${!namesAge(eq.split(" in ")[0], age) ? ` (${eq})` : ""}.`;
    return l.age.how === "birthday" ? `${line} Goes up with ${possessive(name)} birthday: ${birthdayNext(l)}` : line;
  }
  // The most a profile may have: its account's main profile's limits, or none.
  function ceilingOf(id) {
    const p = profiles[id];
    if (!p || p.main) return null;
    const main = mainOf(accountOf(p.account));
    return main.role === "member" ? main.limits : null;
  }
  // What applies: a profile's own limits within its main profile's. Narrowing
  // the main profile narrows the others at once; widening it gives back only
  // what each profile's own limits allow.
  function effective(id) {
    const p = profiles[id];
    if (!p?.limits || ["owner", "admin"].includes(p.role)) return limits({}, true); // administrators have no limits
    const l = p.limits,
      T = ceilingOf(id);
    // The offline limit is only for a profile with an age limit or a PIN.
    const held = (x) => (ageOf(x) !== null || p.pin ? x.offlineDays || 0 : 0);
    if (!T) return { ...l, offlineDays: held(l) };
    const own = ageOf(l),
      top = ageOf(T);
    const age = top === null ? l.age : own === null || top < own ? { how: "age", age: top } : l.age;
    return {
      ...l,
      libraries:
        T.libraries === "all"
          ? l.libraries
          : l.libraries === "all"
            ? T.libraries
            : l.libraries.filter((x) => T.libraries.includes(x)),
      age,
      unrated: l.unrated && (top === null || T.unrated),
      hide: [...new Set([...T.hide, ...l.hide])],
      streams: Math.min(l.streams, T.streams),
      away: l.away && T.away,
      conversion: l.conversion && T.conversion,
      subtitles: l.subtitles && T.subtitles,
      // The shorter offline limit of the two holds (0 is none). The download
      // permissions aren't narrowed: the main profile always has all three.
      offlineDays: Math.min(...[held({ ...l, age }), T.offlineDays].filter(Boolean)) || 0,
      // Live TV narrows the same way: off for the main profile is off here, and only groups both allow.
      ...(() => {
        const groups =
          (T.liveGroups || "all") === "all"
            ? l.liveGroups
            : (l.liveGroups || "all") === "all"
              ? T.liveGroups
              : l.liveGroups.filter((g) => T.liveGroups.includes(g));
        // No group both allow is no Live TV, not an empty guide.
        const none = Array.isArray(groups) && !groups.length;
        return {
          live: l.live !== false && T.live !== false && !none,
          record: l.record !== false && T.record !== false && !none,
          liveGroups: none ? "all" : groups,
        };
      })(),
      // What the main profile's limits add, for the summary to say.
      show: l.show.filter((x) => !T.hide.includes(x)),
      ceilingHidesUnrated: top !== null && !T.unrated,
      within: mainOf(accountOf(p.account)).name,
      onlyShown: T.showOnly && T.show.length ? T.show : null,
    };
  }

  // Works the checker knows (the server would search the whole catalog).
  const works = [
    // Its HD copy is in Kids Movies, on the unplugged disk; its 4K copy is in Movies.
    {
      title: "Toy Story 5",
      year: 2026,
      lib: ["kids-movies", "library"],
      rating: ["U", 0],
      labels: ["Family Night"],
      offline: ["kids-movies"],
    },
    { title: "Home Alone", year: 1990, lib: "kids-movies", rating: ["PG", 8], labels: ["Christmas", "Family Night"] },
    { title: "Shrek", year: 2001, lib: "kids-movies", rating: ["U", 0], labels: [] },
    { title: "The Sheep Detectives", year: 2026, lib: "kids-movies", rating: ["PG", 8], labels: ["Scary"] },
    {
      title: "How to Train Your Dragon",
      year: 2025,
      lib: "kids-movies",
      rating: ["12A", 12],
      labels: ["Family Night"],
    },
    { title: "Rudolph the Red-Nosed Reindeer", year: 2016, lib: "kids-movies", rating: null, labels: ["Christmas"] },
    { title: "Tenet", year: 2020, lib: "library", rating: ["12A", 12], labels: [] },
    { title: "Other Mommy", year: 2026, lib: "library", rating: ["15", 15], labels: ["Scary", "Not for kids"] },
    { title: "Project Hail Mary", year: 2026, lib: "library", rating: ["12A", 12], labels: ["Family Night"] },
    { title: "Slow Horses", year: 2022, lib: "shows", rating: ["15", 15], labels: [] },
    { title: "Ted Lasso", year: 2020, lib: "shows", rating: ["15", 15], labels: ["Family Night"] },
  ];
  const libName = (id) => serverSample.libraries.find((l) => l.id === id)?.name || id;
  const seesLib = (l, lib) => l.libraries === "all" || l.libraries.includes(lib);
  const libsOf = (w) => [].concat(w.lib);
  const andList = (a) => a.map(libName).join(" and ");

  // Whether a profile with these limits sees a work, with the reasons in order.
  function verdict(l, w, name) {
    const why = [];
    const reach = libsOf(w).filter((x) => seesLib(l, x));
    if (!reach.length)
      return { sees: false, why: [["against", `It's in ${andList(libsOf(w))}, which ${name} doesn't see.`]] };
    why.push(["for", `It's in ${andList(reach)}.`]);
    const hidden = w.labels.filter((x) => l.hide.includes(x));
    if (hidden.length)
      return {
        sees: false,
        why: [
          ...why,
          [
            "against",
            `It's labeled ${hidden.join(" and ")}, which ${name} never sees. A hidden label wins over everything else.`,
          ],
        ],
      };
    const shown = w.labels.filter((x) => l.show.includes(x));
    if (l.showOnly && l.show.length && !shown.length)
      return { sees: false, why: [...why, ["against", `${name} sees only works labeled ${l.show.join(" or ")}.`]] };
    const age = ageOf(l);
    if (age === null) return { sees: true, why: [...why, ["for", `${name} has no age limit.`]] };
    if (!w.rating) {
      if (l.unrated) return { sees: true, why: [...why, ["for", `It isn't rated, and ${name} sees unrated works.`]] };
      if (shown.length)
        return {
          sees: true,
          why: [...why, ["for", `It isn't rated, but it's labeled ${shown[0]}, which ${name} always sees.`]],
        };
      return { sees: false, why: [...why, ["against", `It isn't rated, and ${name} doesn't see unrated works.`]] };
    }
    const [r, ra] = w.rating;
    if (ra <= age)
      return {
        sees: true,
        why: [
          ...why,
          ["for", `It's rated ${r}, for ${ra ? `${ra} and over` : "all ages"}, within ${possessive(name)} ${age}.`],
        ],
      };
    if (shown.length)
      return {
        sees: true,
        why: [
          ...why,
          ["for", `It's rated ${r}, above ${age}, but it's labeled ${shown[0]}, which ${name} always sees.`],
        ],
      };
    return {
      sees: false,
      why: [...why, ["against", `It's rated ${r}, for ${ra} and over, above ${possessive(name)} ${age}.`]],
    };
  }

  // A rough count of what a profile sees, for the summary's bar.
  function seenCount(l) {
    const age = ageOf(l);
    const share = age === null ? 1 : age >= 18 ? 0.97 : age >= 15 ? 0.82 : age >= 12 ? 0.58 : age >= 8 ? 0.34 : 0.2;
    let n = 0;
    for (const [lib, works] of Object.entries(libraryWorks))
      if (seesLib(l, lib))
        n += Math.round(
          works *
            (lib === "kids-movies" ? Math.min(1, share * 2.6) : share) *
            (l.unrated ? 1 : 0.96) *
            (1 - 0.03 * l.hide.length),
        );
    // Only works with the shown labels: a few dozen per label, not a share of the catalog.
    if (l.showOnly && l.show.length) n = Math.min(n, 18 * l.show.length);
    return n;
  }
  const allWorks = Object.values(libraryWorks).reduce((a, b) => a + b, 0);

  /* ---------- What a profile sees, in sentences ---------- */

  // Whether a profile sees a work: its own limits, then its main profile's.
  function verdictFor(id, w) {
    const p = profiles[id],
      T = ceilingOf(id);
    // The library reason from what the profile reaches, so it never names a library past the main profile's.
    const v = verdict(T ? { ...p.limits, libraries: effective(id).libraries } : p.limits, w, p.name);
    if (!T || !v.sees) return v;
    const owner = mainOf(accountOf(p.account)),
      t = verdict(T, w, owner.name);
    if (t.sees) return v;
    return {
      sees: false,
      why: [
        ...v.why.filter(([k]) => k === "for"),
        [
          "against",
          `${possessive(owner.name)} own limits come first: ${t.why.at(-1)[1].charAt(0).toLowerCase()}${t.why.at(-1)[1].slice(1)}`,
        ],
      ],
    };
  }

  function summary(id) {
    const p = profiles[id],
      l = effective(id),
      name = p.name,
      age = ageOf(l);
    const lines = [];
    lines.push([
      "library",
      l.libraries === "all"
        ? "Every library, and new ones as they're added."
        : l.libraries.length
          ? `${l.libraries.map(libName).join(" and ")} only.`
          : `No library: none of ${possessive(name)} is one of ${possessive(l.within)}.`,
    ]);
    if (age === null) lines.push(["age", "Every age rating."]);
    else {
      lines.push(["age", ageLine(l, name, age)]);
      lines.push([
        "unrated",
        l.unrated
          ? "Unrated works too."
          : `No unrated works${l.show.length && !l.ceilingHidesUnrated ? ", unless a label below shows them" : ""}.`,
      ]);
    }
    if (l.hide.length) lines.push(["hide", `Never anything labeled ${l.hide.join(" or ")}.`]);
    if (l.show.length && (l.showOnly || age !== null))
      lines.push([
        "show",
        l.showOnly
          ? `Only works labeled ${l.show.join(" or ")}.`
          : l.within
            ? `Always works labeled ${l.show.join(" or ")}, within ${possessive(l.within)} limits.`
            : `Always works labeled ${l.show.join(" or ")}, whatever their rating.`,
      ]);
    if (l.onlyShown)
      lines.push([
        "show",
        `${l.showOnly && l.show.length ? "And also" : "Only works"} labeled ${l.onlyShown.join(" or ")}, as for ${l.within}.`,
      ]);
    lines.push([
      "play",
      `${l.streams} ${l.streams === 1 ? "stream" : "streams"} at a time, ${l.away ? "at home and away" : "at home only"}.`,
    ]);
    {
      const r = downloadRights(id),
        on = rightsDevices(id, r).map(deviceShort);
      lines.push([
        "download",
        r.to === "off"
          ? "No downloads."
          : `Downloads ${r.to === "any" ? "on any device" : `on ${listOf(on)} only`}${r.send ? ", and starts them from another device" : ""}.${r.manage ? " Manages everyone’s downloads." : ""}`,
      ]);
    }
    const own = l;
    if (own.live === false) lines.push(["live", "No Live TV."]);
    else if (own.liveGroups && own.liveGroups !== "all") {
      const g = own.liveGroups.map((x) => window.boshLive?.groupPlain?.(x) ?? x),
        rec = own.record === false ? ", without recording" : "";
      lines.push([
        "live",
        g.length > 3
          ? `Live TV: only ${g.slice(0, 3).join(", ")} and ${g.length - 3} more groups${rec}.`
          : `Live TV: ${g.join(" and ")} only${rec}.`,
      ]);
    } else if (own.record === false) lines.push(["live", "Live TV, without recording."]);
    // Requests: for administrators, where the editor has it (requestsBlock).
    const rq = window.boshRequests;
    if (mock.admin && rq && (rq.takes() || rq.may(id)))
      lines.push(["request", rq.may(id) ? "Requests films and shows." : "No requests."]);
    return lines;
  }
  // What a profile may do with downloads (accounts.md → Downloads): the
  // device in use ("off", "any", or the chosen devices' ids), sending to
  // another, managing everyone's. The main profile, and an administrator,
  // always has all three; managing never goes with a viewing limit.
  // Where a profile downloads, with a chosen list of none read as off.
  const dlToOf = (l) => (Array.isArray(l.dlTo) && !l.dlTo.length ? "off" : l.dlTo);
  // Any limit on what a profile sees (an age, libraries, labels) bars
  // managing: it would show every profile's downloads, titles and all.
  const seesLess = (l) =>
    ageOf(l) !== null ||
    l.libraries !== "all" ||
    l.hide.length > 0 ||
    (l.showOnly && l.show.length > 0) ||
    !!l.onlyShown;
  // An administrator can turn downloads off for a whole member account
  // (?dlaccount=off, for Priya's).
  if (new URLSearchParams(location.search).get("dlaccount") === "off") accountOf("priya").downloads = false;
  const accountOff = (p) => accountOf(p.account)?.downloads === false;
  // Chosen devices that are only Jellyfin apps: they download as they are,
  // but Bosh has no device for its own, so the web client reads it as Off.
  // (?dlapps=1: Robin's list is Swiftfin on the iPad alone.)
  const appsOnly = (to, account) =>
    Array.isArray(to) && to.length > 0 && to.every((x) => (devices[account] || []).find((d) => d.id === x)?.app);
  if (new URLSearchParams(location.search).get("dlapps") === "1") profiles.robin.limits.dlTo = ["swiftfin-ipad"];
  function downloadRights(id) {
    const p = profiles[id];
    if (p && accountOff(p)) return { to: "off", send: false, manage: false };
    // The main profile has all three, but for managing under a limit on what it sees of its own.
    if (!p || p.main || ["owner", "admin"].includes(p.role))
      return { to: "any", send: true, manage: !(p?.main && p.limits && seesLess(effective(id))) };
    const l = effective(id);
    const to = dlToOf(l);
    const bosh = to !== "off" && !appsOnly(to, p.account);
    return { to, send: bosh && l.dlSend, manage: bosh && l.dlManage && !seesLess(l) };
  }
  // Removing a PIN ends the offline limit of a profile without an age limit:
  // it's only for one with either.
  function pinRemoved(p) {
    p.pin = false;
    const id = Object.keys(profiles).find((k) => profiles[k] === p);
    if (p.limits && ageOf(effective(id)) === null) p.limits.offlineDays = 0;
  }
  // A device's name: the one chosen, else its own; short, for a sentence
  // ("iPad"), where a chosen name is short already.
  const deviceName = (d) => d.named || d.name;
  // An app's is the app and the device it's on: "Swiftfin on iPad".
  const deviceShort = (d) => d.named || (d.app ? d.name.replace(" · ", " on ") : d.name.split(" · ")[0]);
  // The account's devices a profile may download to.
  function rightsDevices(id, r = downloadRights(id)) {
    const list = devices[profiles[id]?.account] || [];
    return r.to === "any" ? list : list.filter((d) => r.to.includes(d.id));
  }
  // "A, B and C" (or "A, B or C").
  const listOf = (items, type = "conjunction") => new Intl.ListFormat("en", { style: "long", type }).format(items);
  // Removing a device takes it off the account and off every profile's
  // list of chosen devices: if it comes back, it's new, on nobody's list.
  function removeDevice(account, id) {
    const list = devices[account] || [];
    const at = list.findIndex((d) => d.id === id);
    if (at >= 0) list.splice(at, 1);
    Object.values(profiles).forEach((p) => {
      if (p.account === account && Array.isArray(p.limits?.dlTo)) p.limits.dlTo = p.limits.dlTo.filter((x) => x !== id);
    });
  }
  // A line for lists: libraries and the age limit, in a few words.
  function short(id) {
    const l = effective(id),
      age = ageOf(l);
    const libs = l.libraries === "all" ? "Every library" : l.libraries.map(libName).join(", ") || "No library";
    return `${libs} · ${age === null ? "Any rating" : `Up to ${l.age.how === "rating" && l.age.rating ? l.age.rating : age}${l.age.how === "birthday" ? ", growing" : ""}`}${l.hide.length ? ` · ${l.hide.length} ${l.hide.length === 1 ? "label" : "labels"} hidden` : ""}`;
  }
  const summaryIcons = {
    library: "film",
    age: "clock",
    unrated: "minus",
    hide: "hidden",
    show: "check",
    play: "play",
    download: "download",
    live: "antenna",
    request: "request",
  };
  // The editor's three tabs, each at its own address: Sees at the
  // profile's own, the others after it. Profile holds Name (or Role), PIN
  // and removing, drawn by the page; the other two are the editor's.
  const TABS = [
    ["", "Sees"],
    ["can-do", "Can do"],
    ["profile", "Profile"],
  ];
  const tabOf = (slug) => (TABS.some(([t]) => t === slug) ? slug : "");
  let current = null, // the profile being edited
    tab = "", // its tab
    base = ""; // its address, the tab left off
  const tabHref = (t) => (t ? `${base}/${t}` : base);
  function tabsNav(id) {
    const name = profiles[id].name;
    return `<nav class="section-links lim-tabs" aria-label="${esc(possessive(name))} limits">${TABS.map(
      ([t, label]) => `<a href="${tabHref(t)}"${t === tab ? ' aria-current="page"' : ""}>${label}</a>`,
    ).join("")}</nav>`;
  }
  // Where each line of the panel is changed: its tab and its section.
  const lineHome = {
    library: ["", "lim-lib-h", "Libraries"],
    age: ["", "lim-age-h", "Age limit"],
    unrated: ["", "lim-age-h", "Age limit"],
    hide: ["", "lim-lbl-h", "Labels"],
    show: ["", "lim-lbl-h", "Labels"],
    play: ["can-do", "lim-play-h", "Playing"],
    download: ["can-do", "lim-dl-h", "Downloads"],
    live: ["can-do", "lim-live-h", "Live TV"],
    request: ["can-do", "lim-rq-h", "Requests"],
  };
  const lineItems = (lines) =>
    lines
      .map(([k, t]) => {
        const [to, h, section] = lineHome[k];
        return `<li><a class="seen-line" href="${tabHref(to)}" data-jump="${h}">${svg(summaryIcons[k])}<span>${A.namesIn(esc(t), labels)}<span class="adm-sr">. Change it in ${section}</span></span>${svg("right", "seen-go")}</a></li>`;
      })
      .join("");
  const sees = (lines) => lines.filter(([k]) => lineHome[k][0] === "");
  const does = (lines) => lines.filter(([k]) => lineHome[k][0] === "can-do");
  // On a phone the panel sits under the tabs, on Sees only,
  // closed to its count; opening it is remembered for the visit.
  let seenOpen = false;
  function seenPanel(id) {
    const p = profiles[id],
      n = seenCount(effective(id)),
      lines = summary(id);
    return `<aside class="seen-panel${seenOpen ? " is-open" : ""}" aria-label="${esc(possessive(p.name))} limits, in short">
      <div class="seen-top"><h2 id="seen-h">What ${esc(p.name)} sees</h2>
        <button type="button" class="btn quiet small seen-toggle" data-seen-toggle aria-expanded="${seenOpen}" aria-controls="seen-more">${seenOpen ? "Less" : "More"}${svg("down", "seen-chev")}</button></div>
      <div class="seen-count" id="seen-count"><p><strong>${A.num(n)}</strong> of ${A.num(allWorks)} works</p><span class="seen-bar" aria-hidden="true"><span style="width:${Math.max(2, (n / allWorks) * 100).toFixed(1)}%"></span></span></div>
      <div class="seen-more" id="seen-more">
      <ul class="seen-lines" id="seen-lines">${lineItems(sees(lines))}</ul>
      <h3 class="seen-sub" id="seen-can-h">What ${esc(p.name)} can do</h3>
      <ul class="seen-lines" id="seen-lines-can" aria-labelledby="seen-can-h">${lineItems(does(lines))}</ul>
      <form class="seen-check" id="seen-check" role="search" novalidate>
        <label for="seen-q">Check a title</label>
        <div class="seen-q"><input id="seen-q" type="search" autocomplete="off" placeholder="Toy Story, Tenet…" aria-describedby="seen-q-hint" aria-controls="seen-results">${svg("search")}</div>
        <p class="hint" id="seen-q-hint">Whether ${esc(p.name)} would see it, and why.</p>
        <ul class="seen-results" id="seen-results" aria-label="Titles"></ul>
        <div class="seen-verdict" id="seen-verdict" aria-live="polite"></div>
      </form>
      </div>
    </aside>`;
  }

  /* ---------- The limits editor ---------- */

  const chip = (label, kind, locked) =>
    `<li class="lbl-chip ${kind}${locked ? " locked" : ""}">${svg(kind === "hide" ? "hidden" : "check")}<bdi>${esc(label)}</bdi>${locked ? `<span class="adm-sr">, set by the main profile</span>${svg("lock", "lbl-lock")}` : `<button type="button" class="lbl-x" data-lbl-remove="${kind}" data-lbl="${esc(label)}" aria-label="Stop ${kind === "hide" ? "hiding" : "showing"} ${esc(label)}">${svg("close")}</button>`}</li>`;
  const savedNote = (key) => `<span class="saved-note" id="saved-lim-${key}" hidden>${svg("check")}Saved</span>`;

  function editor(id) {
    const p = profiles[id],
      l = p.limits,
      top = ceilingOf(id),
      owner = top ? mainOf(accountOf(p.account)) : null;
    const name = esc(p.name),
      age = ageOf(l),
      topAge = top ? ageOf(top.limits ?? top) : null;
    const T = top;
    const libs = serverSample.libraries;
    const libAllowed = (lib) => !T || seesLib(T, lib);
    const how = l.age.how;
    const ratingOpts = (c) =>
      systems[c].ratings
        .map(
          ([r, a, meaning]) =>
            `<option value="${r}"${l.age.rating === r ? " selected" : ""}${T && topAge !== null && a > topAge ? " disabled" : ""}>${r}: ${meaning}${T && topAge !== null && a > topAge ? ` (above ${esc(owner.name)})` : ""}</option>`,
        )
        .join("");
    const ageNote =
      age === null
        ? ""
        : `<p class="age-held" id="age-held"><span class="age-num">${age}</span><span><strong>${name} is held to age ${age}</strong>${how === "birthday" ? `. ${birthdayNext(l)}` : how === "age" ? `: about ${ratingFor(age)}.` : l.age.rating ? `: works rated ${l.age.rating} and under.` : "."}</span></p>`;
    if (tab === "profile") return "";
    const ceiling = T
      ? `<div class="notice ceiling" role="note">${svg("lock")}<p><strong>${esc(possessive(owner.name))} own limits are as far as ${name} can go.</strong> ${A.namesIn(esc(summaryOfTop(T, owner.name)), T.hide)} Choices past them are grayed out.</p></div>`
      : "";
    if (tab === "can-do") return `${ceiling}${canDo()}`;
    return `${ceiling}
    <section class="pb-section lim" aria-labelledby="lim-lib-h">
      <div class="pb-head"><h2 id="lim-lib-h">Libraries</h2>${savedNote("lib")}</div>
      <fieldset class="choice lim-libs"><legend class="adm-sr">Libraries ${name} sees</legend>
        <label><input type="radio" name="lim-libs" value="all"${l.libraries === "all" ? " checked" : ""}${T && T.libraries !== "all" ? " disabled" : ""}><span>Every library<small>And new ones as they're added</small></span></label>
        <label><input type="radio" name="lim-libs" value="some"${l.libraries !== "all" ? " checked" : ""}><span>Only these</span></label>
        <ul class="lim-lib-list">${libs
          .map((lib) => {
            const ok = libAllowed(lib.id),
              on = l.libraries === "all" || l.libraries.includes(lib.id);
            return `<li><label class="${ok ? "" : "is-off"}"><input type="checkbox" data-lim-lib="${lib.id}"${on && ok ? " checked" : ""}${!ok || l.libraries === "all" ? " disabled" : ""}><span>${esc(lib.name)}<small>${ok ? `${A.num(libraryWorks[lib.id] || 0)} ${lib.kind === "shows" ? "shows" : "movies"}` : `Not one of ${esc(possessive(owner.name))} libraries`}</small></span></label></li>`;
          })
          .join("")}</ul>
      </fieldset>
    </section>
    <section class="pb-section lim" aria-labelledby="lim-age-h">
      <div class="pb-head"><h2 id="lim-age-h">Age limit</h2>${savedNote("age")}</div>
      <fieldset class="seg lim-how"><legend>Set it by</legend><div class="seg-track">
        ${[
          ["none", "No limit"],
          ["rating", "A rating"],
          ["age", "An age"],
          ["birthday", "A birthday"],
        ]
          .map(
            ([v, t]) =>
              `<label><input type="radio" name="lim-how" value="${v}"${how === v ? " checked" : ""}${v === "none" && T && topAge !== null ? " disabled" : ""}><span>${t}</span></label>`,
          )
          .join("")}
      </div></fieldset>
      <div class="lim-how-detail">
        ${
          how === "rating"
            ? `<p class="hint lim-means">The rating a work was given where it was rated counts: an “A” means all ages in Denmark and adults in India.</p><div class="row lim-row"><div class="field"><label for="lim-country">Ratings of</label><div class="control"><select id="lim-country">${Object.keys(
                systems,
              )
                .filter((c) => c === l.age.country || !T || topAge === null || ratingAt(topAge, c))
                .map((c) => `<option${c === l.age.country ? " selected" : ""}>${c}</option>`)
                .join(
                  "",
                )}</select>${svg("down", "chev")}</div></div><div class="field grow"><label for="lim-rating">Up to</label><div class="control"><select id="lim-rating">${l.age.rating ? "" : `<option value="">Choose…</option>`}${ratingOpts(l.age.country)}</select>${svg("down", "chev")}</div></div></div>`
            : ""
        }
        ${how === "age" ? `<div class="field num"><label for="lim-age">Age</label><div class="stepper"><button type="button" data-lim-age="-1" aria-label="Younger">${svg("minus")}</button><input id="lim-age" type="number" inputmode="numeric" min="0" max="${T && topAge !== null ? topAge : 21}" value="${l.age.age}"><button type="button" data-lim-age="1" aria-label="Older"${T && topAge !== null && l.age.age >= topAge ? ' aria-disabled="true"' : ""}>${svg("plus")}</button></div></div>` : ""}
        ${
          how === "birthday"
            ? `<div class="row lim-row"><div class="field"><label for="lim-month">Month</label><div class="control"><select id="lim-month">${months.map((m, i) => `<option value="${i + 1}"${l.age.month === i + 1 ? " selected" : ""}>${m}</option>`).join("")}</select>${svg("down", "chev")}</div></div><div class="field"><label for="lim-year">Year</label><div class="control"><select id="lim-year">${Array.from(
                { length: 22 },
                (_, i) => today.y - i,
              )
                .map((y) => {
                  const past =
                    T && topAge !== null && ageOf({ age: { how: "birthday", month: l.age.month, year: y } }) > topAge;
                  return `<option${l.age.year === y ? " selected" : ""}${past ? " disabled" : ""}>${y}${past ? ` (above ${esc(owner.name)})` : ""}</option>`;
                })
                .join("")}</select>${svg("down", "chev")}</div></div></div>`
            : ""
        }
        ${ageNote}
        ${how !== "none" ? (T && topAge !== null && !T.unrated ? lsw("lim-unrated", "Show unrated works", false, true, "") : A.sw("lim-unrated", "Show unrated works", l.unrated, l.unrated ? "Works with no rating show, as if rated for everyone." : "Works with no rating stay hidden, unless a label below shows them.")) : ""}
      </div>
    </section>
    ${labelsBlock({ scope: "lim", key: id, l, T, owner, subj: p.name, saved: savedNote("lbl"), hasAge: ageOf(l) !== null || (T && ageOf(T) !== null) })}`;
    function canDo() {
      return `<section class="pb-section lim" aria-labelledby="lim-play-h">
      <div class="pb-head"><h2 id="lim-play-h">Playing</h2>${savedNote("play")}</div>
      <div class="field num"><label for="lim-streams">Streams at once</label><div class="stepper"><button type="button" data-lim-streams="-1" aria-label="Fewer streams">${svg("minus")}</button><input id="lim-streams" type="number" inputmode="numeric" min="1" max="${T ? T.streams : 20}" value="${l.streams}" ${T ? ' aria-describedby="lim-streams-hint"' : ""}><button type="button" data-lim-streams="1" aria-label="More streams"${T && l.streams >= T.streams ? ' aria-disabled="true"' : ""}>${svg("plus")}</button></div>${T ? `<p class="hint" id="lim-streams-hint">At most ${T.streams}, as ${esc(owner.name)}.</p>` : ""}</div>
      ${lsw("lim-away", "Watch away from home", l.away, T && !T.away, "")}
      ${lsw("lim-conversion", "Convert video when a device needs it", l.conversion, T && !T.conversion, "")}
      ${l.away && l.conversion ? `<div class="field lim-quality"><label for="lim-quality">Best quality away from home</label><div class="control"><select id="lim-quality">${["Original", "1080p, 8 Mbps", "720p, 4 Mbps", "480p, 2 Mbps"].map((q) => `<option${q.startsWith(l.awayQuality) ? " selected" : ""}>${q}</option>`).join("")}</select>${svg("down", "chev")}</div></div>` : ""}
      ${lsw("lim-subtitles", "Add subtitles to copies", l.subtitles, T && !T.subtitles, "Uploading them, or fetching them from a subtitle service.")}
    </section>
    ${downloadsBlock(id, p, l, T, owner, age !== null || topAge !== null)}
    <section class="pb-section lim" aria-labelledby="lim-live-h">
      <div class="pb-head"><h2 id="lim-live-h">Live TV</h2>${savedNote("live")}</div>
      ${lsw("lim-live", "Watch Live TV", l.live, T && T.live === false, T && T.live === false ? `Off for ${esc(owner.name)}, so off for ${name} too.` : l.live ? "" : `Live TV isn't in ${esc(possessive(p.name))} sidebar.`)}
      ${
        l.live && !(T && T.live === false)
          ? (() => {
              const groups = window.boshLive?.GROUPS || [];
              const topGroups = T && T.liveGroups && T.liveGroups !== "all" ? T.liveGroups : null;
              const all = l.liveGroups === "all" || !l.liveGroups;
              return `<fieldset class="choice lim-live-groups"><legend>Channel groups</legend>
          <label><input type="radio" name="lim-live-groups" value="all"${all ? " checked" : ""}${topGroups ? " disabled" : ""}><span>Every group<small>${bigLive() ? "Every group shown on this server, and new ones as they’re shown" : "And new ones as providers add them"}</small></span></label>
          <label><input type="radio" name="lim-live-groups" value="some"${all ? "" : " checked"}><span>Only these${bigLive() && all ? "<small>Starts with this server’s Start here groups</small>" : ""}</span></label>
          ${
            bigLive()
              ? all
                ? ""
                : bigGroupPicker(l, topGroups, owner)
              : `<ul class="lim-lib-list lim-group-list">${groups
                  .map((g) => {
                    const ok = !topGroups || topGroups.includes(g);
                    const on = all || l.liveGroups.includes(g);
                    return `<li><label class="${ok ? "" : "is-off"}"><input type="checkbox" data-lim-group="${esc(g)}"${on && ok ? " checked" : ""}${!ok || all ? " disabled" : ""}><span>${esc(g)}<small>${ok ? ((n) => `${n} ${n === 1 ? "channel" : "channels"}`)((window.boshLive?.CH || []).filter((c) => c.group === g).length) : `Not one of ${esc(possessive(owner.name))} groups`}</small></span></label></li>`;
                  })
                  .join("")}</ul>`
          }
          </fieldset>
        ${lsw("lim-record", "Record programs", l.record, T && T.record === false, l.record ? "Recordings land in the libraries it sees." : "It watches, but has no Record and no Recordings page.")}`;
            })()
          : ""
      }
    </section>
    ${requestsBlock()}`;
    }
    // Requests (Wanting): for administrators, once a library takes requests.
    function requestsBlock() {
      const rq = window.boshRequests;
      const on = !!rq?.may(id);
      if (!mock.admin || !rq || (!rq.takes() && !on)) return "";
      return `<section class="pb-section lim" aria-labelledby="lim-rq-h">
      <div class="pb-head"><h2 id="lim-rq-h">Requests</h2>${savedNote("rq")}</div>
      ${A.sw("lim-wanting", "Request films and shows", on, on ? `${esc(p.name)} can ask for what isn’t here, and it’s fetched straight away.` : `${esc(p.name)} can’t ask for what isn’t here.`)}
    </section>`;
    }
  }
  // Downloads: the three permissions, then the offline limit. The main
  // profile always has all three, shown and not changed. Only the main
  // profile and administrators open the editor, so a manager who isn't the
  // main profile never gives managing (the server refuses it too).
  function downloadsBlock(id, p, l, T, owner, hasAge) {
    const name = esc(p.name);
    const list = devices[p.account] || [];
    const main = !!p.main;
    const acctOff = accountOff(p);
    const mainP = mainOf(accountOf(p.account));
    const to = acctOff ? "off" : main ? "any" : l.dlTo;
    // Held where it is: the main profile's, or a whole account's off.
    const held = main || acctOff;
    const acctWhy = `Off for ${esc(possessive(mainP.name))} account.`;
    const some = Array.isArray(to);
    const off = dlToOf({ dlTo: to }) === "off";
    // Only apps chosen: no downloads in Bosh, so the switches and the
    // offline limit go as at Off.
    const apps = appsOnly(to, p.account);
    const noBosh = off || apps;
    const seenNote = (d) =>
      d.app
        ? `Last used ${d.seen}`
        : list.some((o) => o !== d && deviceName(o) === deviceName(d))
          ? `Opened ${d.seen}`
          : `Last opened Bosh ${d.seen}`;
    // The devices that keep Bosh's downloads, then, under Apps, the
    // Jellyfin apps the account signs in to.
    const devList = (items, label, labelledBy) =>
      `<ul class="lim-lib-list lim-dl-devs" ${labelledBy ? `aria-labelledby="${labelledBy}"` : `aria-label="${label}"`}>${items
        .map(
          (d) =>
            `<li><label><input type="checkbox" data-lim-dldev="${esc(d.id)}"${to.includes(d.id) ? " checked" : ""}><span>${esc(deviceName(d))}<small>${seenNote(d)}</small></span></label></li>`,
        )
        .join("")}</ul>`;
    const radio = (v, t, small) =>
      `<label><input type="radio" name="lim-dl-to" value="${v}"${(v === "some" ? some : to === v) ? " checked" : ""}${held ? " disabled" : ""}><span>${t}${small ? `<small>${small}</small>` : ""}</span></label>`;
    // With no device that keeps downloads yet, a line says so in the
    // list's place; the apps still follow it.
    const boshList = list.filter((d) => !d.app);
    const appList = list.filter((d) => d.app);
    const devs = some
      ? `${
          boshList.length
            ? devList(boshList, `Devices ${name} downloads to`)
            : `<p class="hint">None of the account’s devices keeps downloads yet. Each one shows here once Bosh opens on it.</p>`
        }${
          appList.length
            ? `<p class="lim-dl-apps-h" id="lim-dl-apps-h">Apps</p>${devList(appList, "", "lim-dl-apps-h")}`
            : ""
        }${list.length && !to.length ? `<p class="hint is-caution" id="lim-dl-none">None chosen, so ${name} can’t download.</p>` : ""}${apps ? `<p class="hint is-caution" id="lim-dl-apps-only">Only Jellyfin apps: no downloads in Bosh.</p>` : ""}`
      : "";
    // Never managing under a limit on what it sees, the main profile's own
    // included: managing would show other profiles' titles past it.
    const less = seesLess(effective(id));
    // Its line only when it can't be turned on: why, in a few words.
    const manageWhy = less ? (main ? "Off while its own limits narrow what it sees." : "Not with viewing limits.") : "";
    // An administrator, on a member account's main profile: the account's
    // downloads, on or off.
    const acctSwitch =
      main && mock.admin && !["owner", "admin"].includes(p.role)
        ? lsw(
            "lim-dl-account",
            `Downloads for ${esc(possessive(p.name))} account`,
            !acctOff,
            false,
            acctOff
              ? "Off for every profile on it: no downloads of any kind."
              : `On: ${name}, its main profile, has all three, and chooses for its other profiles.`,
          )
        : "";
    return `<section class="pb-section lim" aria-labelledby="lim-dl-h">
      <div class="pb-head"><h2 id="lim-dl-h">Downloads</h2>${savedNote("dl")}</div>
      ${acctSwitch}
      ${acctSwitch ? "" : acctOff ? `<p class="area-sub lim-dl-main">${svg("lock")}<span>Downloads are off for ${esc(possessive(mainP.name))} account, so for all its profiles.</span></p>` : main ? `<p class="area-sub lim-dl-main">${svg("lock")}<span>${name} is the account’s main profile, so has all three.</span></p>` : ""}
      <fieldset class="choice lim-dl-to"><legend class="adm-sr">Download on</legend>
        ${radio("off", "Off")}
        ${radio("any", "Any device")}
        ${radio("some", "Only these devices", some ? "" : "Not devices added later")}
        ${devs}
      </fieldset>
      ${lsw("lim-dl-send", "Start downloads from another device", !acctOff && (main || (!noBosh && l.dlSend)), held || noBosh, "", { why: acctOff ? acctWhy : main ? "" : "Needs downloading on at least one device.", held: main && !acctOff })}
      ${lsw("lim-dl-manage", "Manage everyone’s downloads", !acctOff && !less && (main || (!noBosh && l.dlManage)), held || less || noBosh, manageWhy, { why: acctOff ? acctWhy : less ? manageWhy : main ? "" : "Needs downloading on at least one device.", held: main && !acctOff && !less })}
      ${
        !noBosh && (hasAge || p.pin)
          ? `<div class="field lim-offline"><label for="lim-offline">Play offline for</label><div class="control"><select id="lim-offline">${[
              [0, "As long as they’re kept"],
              [1, "1 day"],
              [3, "3 days"],
              [7, "7 days"],
              [14, "14 days"],
              [30, "30 days"],
            ]
              .map(([v, t]) => {
                // Never longer than the main profile's own limit.
                const past = T && T.offlineDays && (v === 0 || v > T.offlineDays);
                return `<option value="${v}"${l.offlineDays === v ? " selected" : ""}${past ? " disabled" : ""}>${t}${past ? ` (above ${esc(owner.name)})` : ""}</option>`;
              })
              .join("")}</select>${svg("down", "chev")}</div></div>`
          : ""
      }
    </section>`;
  }
  // A switch. Locked, it's held where it is, saying why: by default, off
  // for the main profile; `why` gives another reason (empty keeps `desc`),
  // and `held` keeps it on.
  const lsw = (
    id,
    label,
    on,
    locked,
    desc,
    { why = "Off for the main profile, so off here too.", held = false } = {},
  ) =>
    `<div class="switch-row${locked ? " is-locked" : ""}"><label class="switch" for="${id}"><input type="checkbox" role="switch" id="${id}"${on && (!locked || held) ? " checked" : ""}${locked ? " disabled" : ""}${(locked && why) || desc ? ` aria-describedby="${id}-desc"` : ""}><span class="track" aria-hidden="true"></span><span class="switch-label">${label}</span>${locked ? `${svg("lock", "lsw-lock")}<span class="adm-sr">, can't be changed</span>` : ""}</label>${locked && why ? `<p class="hint" id="${id}-desc">${why}</p>` : desc ? `<p class="hint" id="${id}-desc">${desc}</p>` : ""}</div>`;
  function addLabel(kind, l, T, scope) {
    const taken = new Set([...l.hide, ...l.show, ...(T ? T.hide : [])]);
    const left = labels.filter((x) => !taken.has(x));
    if (!left.length) return "";
    return `<div class="field lbl-add"><label class="adm-sr" for="${scope}-lbl-add-${kind}">Add a label to ${kind === "hide" ? "hide" : "show"}</label><div class="control"><select id="${scope}-lbl-add-${kind}" data-lbl-add="${kind}"><option value="">Add a label…</option>${left.map((x) => `<option>${esc(x)}</option>`).join("")}</select>${svg("down", "chev")}</div></div>`;
  }

  /* ---------- Labels: one component, for a profile's limits and an invitation ---------- */

  // Collapsed while nothing is set, with a line saying so; open once labels
  // are set, so what's applied is in view. Toggling remembers the choice.
  const labelsOpen = {};
  function labelsLine(l, T, hasAge = true) {
    const hides = [...new Set([...(T ? T.hide : []), ...l.hide])].length,
      shows = l.show.length;
    if (!hides && !(shows && (l.showOnly || hasAge))) return "None";
    return [
      hides ? `Hides ${hides} ${hides === 1 ? "label" : "labels"}` : "",
      shows && (l.showOnly || hasAge)
        ? l.showOnly
          ? `Only works labeled ${l.show.map((x) => `“${x}”`).join(" or ")}`
          : `Shows ${shows} past the age limit`
        : "",
    ]
      .filter(Boolean)
      .join(" · ");
  }
  // subj: the profile's name, or null for an invitation ("they").
  // hasAge: whether an age limit applies. Without one there's nothing to show "past", so the
  // shown labels can only narrow: "Only show works with these labels".
  function labelsBlock({ scope, key, l, T, owner, subj, saved = "", hasAge = true }) {
    const Who = subj ? esc(subj) : "They",
      who = subj ? esc(subj) : "them";
    const any = l.hide.length || l.show.length || (T && T.hide.length);
    const k = `${scope}:${key}`,
      open = labelsOpen[k] ?? !!any;
    return `<section class="pb-section lim lbl-sec" aria-labelledby="${scope}-lbl-h" data-lbl-scope="${scope}" data-lbl-age="${hasAge ? "set" : "none"}">
      <div class="pb-head"><h2 id="${scope}-lbl-h">Labels</h2>${saved}</div>
      <p class="area-sub lbl-intro">${mock.admin ? "Your own tags on works, added on a work's page." : "Tags your server's administrators put on works."}</p>
      <div class="lbl-summary"><span class="lbl-line" id="${scope}-lbl-line">${A.namesIn(esc(labelsLine(l, T, hasAge)), l.show)}</span><button type="button" class="btn secondary small" data-lbl-toggle="${k}" aria-expanded="${open}" aria-controls="${scope}-lbl-body">${open ? "Done" : any ? "Change" : "Add labels"}</button></div>
      <div class="lbl-body" id="${scope}-lbl-body"${open ? "" : " hidden"}>
      <div class="lbl-group"><h3 id="${scope}-lbl-hide-h">${svg("hidden")}Hide works with these labels</h3>
        <ul class="lbl-chips" aria-labelledby="${scope}-lbl-hide-h">${[...(T ? T.hide : []), ...l.hide.filter((x) => !T || !T.hide.includes(x))].map((x) => chip(x, "hide", T && T.hide.includes(x))).join("") || '<li class="lbl-none">None</li>'}</ul>
        ${addLabel("hide", l, T, scope)}</div>
      ${
        hasAge
          ? `<div class="lbl-group"><h3 id="${scope}-lbl-show-h">${svg("check")}Also show works with these labels</h3>
        <p class="hint">Even above the age limit, or unrated.</p>
        <ul class="lbl-chips" aria-labelledby="${scope}-lbl-show-h">${l.show.map((x) => chip(x, "show")).join("") || '<li class="lbl-none">None</li>'}</ul>
        ${addLabel("show", l, T, scope)}
        ${
          l.show.length
            ? `<fieldset class="choice lbl-mode"><legend class="adm-sr">How works with these labels show</legend>
          <label><input type="radio" name="${scope}-show-mode" value="add"${l.showOnly ? "" : " checked"}><span>As well as the rest<small>Along with everything else ${who} can see</small></span></label>
          <label><input type="radio" name="${scope}-show-mode" value="only"${l.showOnly ? " checked" : ""}><span>Instead of the rest<small>${Who} ${subj ? "sees" : "see"} only works with one of these labels</small></span></label></fieldset>`
            : ""
        }`
          : `<div class="lbl-group"><h3 id="${scope}-lbl-show-h">${svg("check")}Only show works with these labels</h3>
        ${l.show.length && !l.showOnly ? "" : `<p class="hint">Leave it empty to show everything. With labels here, ${subj ? `${who} sees` : "they see"} only works that have one of them.</p>`}
        <ul class="lbl-chips${l.show.length && !l.showOnly ? " is-idle" : ""}" aria-labelledby="${scope}-lbl-show-h">${l.show.map((x) => chip(x, "show")).join("") || '<li class="lbl-none">None</li>'}</ul>
        ${addLabel("show", l, T, scope)}
        ${l.show.length && !l.showOnly ? `<p class="lbl-idle">${svg("clock")}<span>These were set to show works past an age limit, and there's none now, so they change nothing until one is set. <button type="button" class="link-btn" data-lbl-only>Show only these works instead</button></span></p>` : ""}`
      }
      </div>
      ${(l.hide.length && l.show.length) || T ? `<p class="lbl-wins">${svg("alert")}<span>${l.hide.length && l.show.length ? "If a work has labels in both lists, it stays hidden." : ""}${T ? `${l.hide.length && l.show.length ? " And a" : "A"} label here can't show ${who} anything ${esc(possessive(owner.name))} own limits keep out.` : ""}</span></p>` : ""}
      </div>
    </section>`;
  }
  // Where each scope's labels live, and how it redraws after a change.
  const labelScopes = {
    lim: { get: () => profiles[current]?.limits, redraw: (sel, msg) => redraw("lbl", sel, msg) },
  };
  function onLabelChange(t) {
    const box = t.closest("[data-lbl-scope]");
    if (!box) return false;
    const sc = labelScopes[box.dataset.lblScope],
      l = sc?.get();
    if (!l) return false;
    const scope = box.dataset.lblScope;
    if (t.name === `${scope}-show-mode`) {
      l.showOnly = t.value === "only";
      sc.redraw(`[name=${scope}-show-mode][value=${t.value}]`);
      return true;
    }
    if (t.dataset.lblAdd && t.value) {
      const k = t.dataset.lblAdd,
        v = t.value;
      l[k].push(v);
      if (k === "show" && l.show.length === 1) l.showOnly = box.dataset.lblAge === "none";
      sc.redraw(`#${scope}-lbl-add-${k}`, `${k === "hide" ? "Hiding" : "Showing"} works labeled ${v}. Saved.`);
      return true;
    }
    return false;
  }
  function onLabelClick(t) {
    const tg = t.closest("[data-lbl-toggle]");
    if (tg) {
      const open = tg.getAttribute("aria-expanded") !== "true",
        box = tg.closest("[data-lbl-scope]");
      labelsOpen[tg.dataset.lblToggle] = open;
      box.querySelector(".lbl-body").hidden = !open;
      tg.setAttribute("aria-expanded", String(open));
      const any = box.querySelector(".lbl-line").textContent !== "None";
      tg.textContent = open ? "Done" : any ? "Change" : "Add labels";
      return true;
    }
    const only = t.closest("[data-lbl-only]");
    if (only) {
      const bx = only.closest("[data-lbl-scope]"),
        sc = labelScopes[bx.dataset.lblScope],
        l = sc?.get();
      if (!l) return false;
      l.showOnly = true;
      sc.redraw(`#${bx.dataset.lblScope}-lbl-add-show`, "Showing only works with these labels. Saved.");
      return true;
    }
    const rm = t.closest("[data-lbl-remove]"),
      box = t.closest("[data-lbl-scope]");
    if (rm && box) {
      const scope = box.dataset.lblScope,
        sc = labelScopes[scope],
        l = sc?.get();
      if (!l) return false;
      const k = rm.dataset.lblRemove,
        v = rm.dataset.lbl;
      l[k] = l[k].filter((x) => x !== v);
      if (k === "show" && !l.show.length) l.showOnly = false;
      sc.redraw(`#${scope}-lbl-add-${k}`, `Stopped ${k === "hide" ? "hiding" : "showing"} works labeled ${v}. Saved.`);
      return true;
    }
    return false;
  }
  function summaryOfTop(T, name) {
    const parts = [T.libraries === "all" ? "every library" : T.libraries.map(libName).join(" and ")];
    const age = ageOf(T);
    if (age !== null) parts.push(`rated up to ${T.age.how === "rating" && T.age.rating ? T.age.rating : age}`);
    if (T.hide.length) parts.push(`nothing labeled ${T.hide.join(" or ")}`);
    return `${name}: ${parts.join(", ")}.`;
  }

  /* ---------- Changes: each saves on its own ---------- */

  const savedKey = {
    "lim-libs": "lib",
    "lim-how": "age",
    "lim-country": "age",
    "lim-rating": "age",
    "lim-age": "age",
    "lim-month": "age",
    "lim-year": "age",
    "lim-unrated": "age",
    "lim-show-mode": "lbl",
    "lim-streams": "play",
    "lim-live": "live",
    "lim-wanting": "rq",
    "lim-live-groups": "live",
    "lim-record": "live",
    "lim-away": "play",
    "lim-conversion": "play",
    "lim-quality": "play",
    "lim-subtitles": "play",
    "lim-dl-to": "dl",
    "lim-dl-send": "dl",
    "lim-dl-manage": "dl",
    "lim-dl-account": "dl",
    "lim-offline": "dl",
  };
  // A redraw that saves nothing: the group picker opening a region, or finding.
  function refreshLive(focusSel) {
    const host = document.getElementById("lim-host");
    if (!host) return;
    host.innerHTML = editor(current);
    mixed(host);
    if (focusSel) host.querySelector(focusSel)?.focus({ preventScroll: true });
  }
  const mixed = (host) =>
    host.querySelectorAll("input[data-mixed]").forEach((i) => {
      i.indeterminate = true;
    });
  // A region's checkbox is mixed when some of its groups are chosen; the editor's first draw is users.js's, so watch for it.
  new MutationObserver(() => {
    const h = document.getElementById("lim-host");
    if (h) mixed(h);
  }).observe(document.querySelector("main"), { childList: true, subtree: true });
  function redraw(key, focusSel, message) {
    const host = document.getElementById("lim-host");
    if (!host) return;
    // A limit on what it sees turns managing off, for the main profile's
    // other profiles too: taking it off again doesn't bring it back.
    const p = profiles[current];
    if (["age", "lib", "lbl"].includes(key) && p && seesLess(effective(current)))
      (p.main ? accountOf(p.account).profiles : [current]).forEach((id) => {
        if (profiles[id]?.limits && !profiles[id].main) profiles[id].limits.dlManage = false;
      });
    host.innerHTML = editor(current);
    mixed(host);
    const panel = document.getElementById("seen-panel-host");
    if (panel) {
      document.getElementById("seen-count").outerHTML = seenPanel(current).match(
        /<div class="seen-count"[\s\S]*?<\/div>/,
      )[0];
      const lines = summary(current);
      document.getElementById("seen-lines").innerHTML = lineItems(sees(lines));
      document.getElementById("seen-lines-can").innerHTML = lineItems(does(lines));
      const q = document.getElementById("seen-q");
      if (q?.value) check(q.value, true);
    }
    const mark = document.getElementById("saved-lim-" + key);
    if (mark) mark.hidden = false;
    A.say(message || "Saved.");
    if (focusSel) host.querySelector(focusSel)?.focus();
  }
  const accountDeviceIds = () => (devices[profiles[current].account] || []).map((d) => d.id);
  function onChange(e) {
    const t = e.target,
      l = profiles[current]?.limits;
    if (!l || !t.closest("#lim-host")) return;
    const key = savedKey[t.name] || savedKey[t.id];
    if (t.name === "lim-libs") {
      l.libraries =
        t.value === "all"
          ? "all"
          : serverSample.libraries
              .filter((x) => !ceilingOf(current) || seesLib(ceilingOf(current), x.id))
              .map((x) => x.id);
      return redraw("lib", `[name=lim-libs][value=${t.value}]`);
    }
    if (t.dataset.limLib) {
      const on = new Set(l.libraries === "all" ? serverSample.libraries.map((x) => x.id) : l.libraries);
      if (t.checked) on.add(t.dataset.limLib);
      else on.delete(t.dataset.limLib);
      const T = ceilingOf(current);
      if (![...on].some((x) => !T || seesLib(T, x))) {
        t.checked = true;
        A.say("Keep at least one library. To stop someone watching, disable their account.");
        return;
      }
      l.libraries = [...on];
      return redraw("lib", `[data-lim-lib="${t.dataset.limLib}"]`);
    }
    if (t.name === "lim-how") {
      const T = ceilingOf(current),
        top = T ? ageOf(T) : null;
      const base = Math.min(ageOf(l) ?? top ?? 12, top ?? 21);
      l.age =
        t.value === "none"
          ? { how: "none" }
          : t.value === "age"
            ? { how: "age", age: base }
            : t.value === "rating"
              ? {
                  how: "rating",
                  country: serverCountry,
                  rating: ratingAt(base),
                  held: base,
                }
              : { how: "birthday", month: 3, year: today.y - base };
      return redraw("age", `[name=lim-how][value=${t.value}]`);
    }
    if (t.id === "lim-country") {
      const T = ceilingOf(current);
      toCountry(l.age, t.value, (T && ageOf(T)) ?? 21);
      return redraw("age", "#lim-country");
    }
    if (t.id === "lim-rating") {
      toRating(l.age, t.value);
      return redraw("age", "#lim-rating");
    }
    if (t.id === "lim-month") {
      l.age.month = Number(t.value);
      // Past the main profile's age with this month? A year later keeps it within.
      const T = ceilingOf(current),
        top = T ? ageOf(T) : null;
      if (top !== null && ageOf(l) > top) {
        l.age.year += ageOf(l) - top;
        return redraw(
          "age",
          "#lim-month",
          `Saved, with the year moved to ${l.age.year} to stay within ${possessive(mainOf(accountOf(profiles[current].account)).name)} limits.`,
        );
      }
      return redraw("age", "#lim-month");
    }
    if (t.id === "lim-year") {
      l.age.year = Number(t.value);
      return redraw("age", "#lim-year");
    }
    if (t.id === "lim-age") {
      const T = ceilingOf(current),
        max = T && ageOf(T) !== null ? ageOf(T) : 21;
      l.age.age = Math.max(0, Math.min(max, Number(t.value) || 0));
      return redraw("age", "#lim-age");
    }
    if (t.id === "lim-unrated") {
      l.unrated = t.checked;
      return redraw("age", "#lim-unrated");
    }
    if (onLabelChange(t)) return;
    if (t.id === "lim-streams") {
      const T = ceilingOf(current);
      l.streams = Math.max(1, Math.min(T ? T.streams : 20, Number(t.value) || 1));
      return redraw("play", "#lim-streams");
    }
    if (t.id === "lim-away") {
      l.away = t.checked;
      return redraw("play", "#lim-away");
    }
    if (t.id === "lim-conversion") {
      l.conversion = t.checked;
      return redraw("play", "#lim-conversion");
    }
    if (t.id === "lim-quality") {
      l.awayQuality = t.value.split(",")[0];
      return redraw("play", "#lim-quality");
    }
    if (t.id === "lim-subtitles") {
      l.subtitles = t.checked;
      return redraw("play", "#lim-subtitles");
    }
    if (t.name === "lim-dl-to") {
      // Only these starts with every device the account has now.
      l.dlTo = t.value === "some" ? accountDeviceIds() : t.value;
      return redraw(
        "dl",
        `[name=lim-dl-to][value=${t.value}]`,
        t.value === "off" ? `Saved. Downloads are off for ${profiles[current].name}.` : "Saved.",
      );
    }
    if (t.dataset.limDldev) {
      const on = new Set(Array.isArray(l.dlTo) ? l.dlTo : []);
      if (t.checked) on.add(t.dataset.limDldev);
      else on.delete(t.dataset.limDldev);
      l.dlTo = accountDeviceIds().filter((x) => on.has(x));
      return redraw("dl", `[data-lim-dldev="${t.dataset.limDldev}"]`);
    }
    if (t.id === "lim-dl-send") {
      l.dlSend = t.checked;
      return redraw("dl", "#lim-dl-send");
    }
    if (t.id === "lim-dl-account") {
      const a = accountOf(profiles[current].account);
      if (t.checked) delete a.downloads;
      else a.downloads = false;
      return redraw("dl", "#lim-dl-account");
    }
    if (t.id === "lim-dl-manage") {
      l.dlManage = t.checked;
      return redraw("dl", "#lim-dl-manage");
    }
    if (t.id === "lim-offline") {
      l.offlineDays = Number(t.value);
      return redraw("dl", "#lim-offline");
    }
    if (t.id === "lim-wanting") {
      window.boshRequests?.setMay(current, t.checked);
      return redraw("rq", "#lim-wanting", t.checked ? "Saved. Requests are on." : "Saved. Requests are off.");
    }
    if (t.id === "lim-live") {
      l.live = t.checked;
      return redraw("live", "#lim-live", t.checked ? "Saved. Live TV is on." : "Saved. Live TV is off.");
    }
    if (t.name === "lim-live-groups") {
      const T = ceilingOf(current);
      l.liveGroups =
        t.value === "all"
          ? "all"
          : T && T.liveGroups && T.liveGroups !== "all"
            ? [...T.liveGroups]
            : bigLive()
              ? startGroups().length
                ? startGroups()
                : liveUniverse().slice(0, 1)
              : [...(window.boshLive?.GROUPS || [])];
      return redraw("live", `[name=lim-live-groups][value=${t.value}]`);
    }
    if (t.dataset.limGroup) {
      const on = new Set(l.liveGroups === "all" ? liveUniverse() : l.liveGroups);
      if (t.checked) on.add(t.dataset.limGroup);
      else on.delete(t.dataset.limGroup);
      if (!on.size) {
        t.checked = true;
        A.say("Keep at least one group, or turn Live TV off.");
        return;
      }
      l.liveGroups = [...on];
      return redraw("live", `[data-lim-group="${CSS.escape(t.dataset.limGroup)}"]`);
    }
    if (t.dataset.limRegion) {
      const k = t.dataset.limRegion,
        T = ceilingOf(current),
        top = T && T.liveGroups && T.liveGroups !== "all" ? T.liveGroups : null;
      const gs = liveUniverse().filter((g) => (groupRegion(g) || "-") === k && (!top || top.includes(g)));
      const on = new Set(l.liveGroups === "all" ? liveUniverse() : l.liveGroups);
      gs.forEach((g) => (t.checked ? on.add(g) : on.delete(g)));
      if (!on.size) {
        t.checked = true;
        A.say("Keep at least one group, or turn Live TV off.");
        return;
      }
      l.liveGroups = [...on];
      return redraw(
        "live",
        `[data-lim-region="${k}"]`,
        `Saved. ${t.checked ? "All" : "None"} of its ${gs.length} groups.`,
      );
    }
    if (t.id === "lim-record") {
      l.record = t.checked;
      return redraw("live", "#lim-record");
    }
    if (key) redraw(key);
  }
  document.addEventListener("change", (e) => {
    if (!profiles[current] || !e.target.closest("#lim-host")) {
      onLabelChange(e.target);
      return;
    }
    onChange(e);
  });
  // A line of the panel: its section, on this tab or once its tab is drawn
  // (after the page's own scroll to the top and focus on arriving).
  let pendingJump = "";
  function toSection(id) {
    const h = document.getElementById(id);
    if (!h) return;
    h.tabIndex = -1;
    h.scrollIntoView({ block: "start" });
    h.focus({ preventScroll: true });
  }
  function closeSeen() {
    if (!seenOpen) return;
    seenOpen = false;
    const panel = document.querySelector(".seen-panel");
    panel?.classList.remove("is-open");
    const tog = panel?.querySelector("[data-seen-toggle]");
    if (tog) {
      tog.setAttribute("aria-expanded", "false");
      tog.firstChild.textContent = "More";
    }
  }
  addEventListener("hashchange", () => {
    if (pendingJump) toSection(pendingJump);
    pendingJump = "";
  });
  document.addEventListener("click", (e) => {
    const jump = e.target.closest("[data-jump]");
    if (jump && !e.metaKey && !e.ctrlKey && !e.shiftKey && !e.altKey) {
      // The panel closes on a phone, so the section comes into view.
      closeSeen();
      if (document.getElementById(jump.dataset.jump)) {
        e.preventDefault();
        toSection(jump.dataset.jump);
      } else {
        pendingJump = jump.dataset.jump;
        // Cleared if no navigation followed.
        setTimeout(() => (pendingJump = ""), 300);
      }
      return;
    }
    const tog = e.target.closest("[data-seen-toggle]");
    if (tog) {
      seenOpen = !seenOpen;
      const panel = tog.closest(".seen-panel");
      panel.classList.toggle("is-open", seenOpen);
      tog.setAttribute("aria-expanded", seenOpen);
      tog.firstChild.textContent = seenOpen ? "Less" : "More";
      return;
    }
    if (onLabelClick(e.target)) return;
    const l = profiles[current]?.limits;
    if (!l) return;
    // The group picker: opening a region and showing every chip only redraw; taking a group out saves.
    const ro = e.target.closest("[data-lim-ropen]");
    if (ro) {
      const k = ro.dataset.limRopen;
      gpick.open.has(k) ? gpick.open.delete(k) : gpick.open.add(k);
      return refreshLive(`[data-lim-ropen="${k}"]`);
    }
    if (e.target.closest("[data-lim-gmore]")) {
      gpick.allChips = true;
      return refreshLive("#lim-gcount");
    }
    const ug = e.target.closest("[data-lim-ungroup]");
    if (ug && Array.isArray(l.liveGroups)) {
      const g = ug.dataset.limUngroup;
      if (l.liveGroups.length === 1) {
        A.say("Keep at least one group, or turn Live TV off.");
        return;
      }
      l.liveGroups = l.liveGroups.filter((x) => x !== g);
      return redraw("live", "#lim-gfind", `Saved. ${g} is out.`);
    }
    const st = e.target.closest("[data-lim-streams]");
    if (st && st.getAttribute("aria-disabled") !== "true") {
      const T = ceilingOf(current);
      l.streams = Math.max(1, Math.min(T ? T.streams : 20, l.streams + Number(st.dataset.limStreams)));
      return redraw("play", `[data-lim-streams="${st.dataset.limStreams}"]`);
    }
    const ag = e.target.closest("[data-lim-age]");
    if (ag && ag.getAttribute("aria-disabled") !== "true") {
      const T = ceilingOf(current),
        max = T && ageOf(T) !== null ? ageOf(T) : 21;
      l.age.age = Math.max(0, Math.min(max, l.age.age + Number(ag.dataset.limAge)));
      return redraw("age", `[data-lim-age="${ag.dataset.limAge}"]`);
    }
    const pick = e.target.closest("[data-seen-pick]");
    if (pick) {
      showVerdict(works[Number(pick.dataset.seenPick)]);
    }
  });

  // The checker: matches as typed, then a verdict for the one chosen.
  function check(q, keep) {
    const list = document.getElementById("seen-results");
    if (!list) return;
    const hits = q.trim()
      ? works
          .map((w, i) => [w, i])
          .filter(([w]) => w.title.toLowerCase().includes(q.trim().toLowerCase()))
          .slice(0, 5)
      : [];
    list.innerHTML =
      hits
        .map(
          ([w, i]) =>
            `<li><button type="button" data-seen-pick="${i}">${esc(w.title)} <span class="media-meta">${w.year}</span></button></li>`,
        )
        .join("") || (q.trim() ? '<li class="seen-none">No title by that name.</li>' : "");
    if (keep && document.getElementById("seen-verdict").dataset.work)
      showVerdict(works[Number(document.getElementById("seen-verdict").dataset.work)], true);
  }
  function showVerdict(w, quiet) {
    const p = profiles[current],
      v = verdictFor(current, w),
      box = document.getElementById("seen-verdict");
    box.dataset.work = works.indexOf(w);
    const reach = libsOf(w).filter((x) => seesLib(effective(current), x));
    const offline = reach.length && reach.every((x) => (w.offline || []).includes(x));
    const avail =
      v.sees && offline
        ? `<p class="seen-avail">${svg("offline")}It's unavailable right now: the only copy ${esc(p.name)} can reach, in ${esc(andList(reach))}, is in a folder that's offline. ${esc(p.name)} sees it, marked Unavailable, and can't play it until the folder is back. Nothing tells ${esc(p.name)} other copies exist.</p>`
        : "";
    box.innerHTML = `<p class="seen-answer ${v.sees ? "yes" : "no"}">${svg(v.sees ? "check" : "close")}<strong>${v.sees ? `${esc(p.name)} sees ${esc(w.title)}` : `Hidden from ${esc(p.name)}`}</strong></p><ul class="why">${v.why.map(([k, t]) => `<li class="${k}">${svg(k === "for" ? "check" : "minus")}<span>${A.namesIn(esc(t), labels)}</span></li>`).join("")}</ul>${avail}`;
    if (!quiet) box.closest(".seen-check").querySelector("#seen-q").focus();
  }
  document.addEventListener("input", (e) => {
    if (e.target.id === "seen-q") check(e.target.value);
    if (e.target.id === "lim-gfind") {
      const pos = e.target.selectionStart;
      gpick.find = e.target.value;
      refreshLive("#lim-gfind");
      document.getElementById("lim-gfind")?.setSelectionRange(pos, pos);
    }
  });
  document.addEventListener("submit", (e) => {
    if (e.target.id === "seen-check") {
      e.preventDefault();
      e.target.querySelector("[data-seen-pick]")?.click();
    }
  });

  window.boshHousehold = {
    labelsFor: (title, year) => works.find((w) => w.title === title && w.year === Number(year))?.labels,
    accounts,
    profiles,
    accountOf,
    mainOf,
    freshId,
    labels,
    systems,
    ageOf,
    ratingAge,
    ratingAt,
    ratingFor,
    toCountry,
    toRating,
    summary,
    libName,
    limits,
    defaults,
    more: big,
    // The editor and its panel, for a profile: `use(id, slug, address)`
    // before drawing, with the tab's slug from the address ("" is
    // Sees) and the profile's address without it. Gives the tab drawn.
    use: (id, slug = "", address = "") => {
      current = id;
      tab = tabOf(slug);
      base = address;
      return tab;
    },
    tabsNav,
    editor,
    seenPanel,
    devices,
    deviceName,
    deviceShort,
    downloadRights,
    appsOnly,
    pinRemoved,
    rightsDevices,
    listOf,
    removeDevice,
    ceilingOf,
    effective,
    labelsBlock,
    labelsLine,
    labelScopes,
    short,
    seenCount,
    allWorks,
  };
})();
