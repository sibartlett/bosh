// Settings → Moving in (phase 1c): bringing a Plex server over. Signing in
// with Plex (or an address and a token), choosing the server, then what
// was found, step by step (libraries and their folders, people, what to
// bring, and a last check before anything is written), the move's
// progress, which survives a restart and waits for Plex, and the report:
// what came over for each person and library, what didn't and why, and
// moving in again or undoing it. Home shows progress and the bell shows blocked moves;
// setup's offer is on signin.html (#setup/start).
(() => {
  const A = window.boshAdmin;
  const { svg, num } = A,
    esc = escapeText;
  const view = document.querySelector("main");
  Object.assign(A.P, {
    mvMove: "M4 12h12 M12 7l5 5-5 5 M20 5v14",
    mvPerson: "M12 12a4 4 0 1 0 0-8 4 4 0 0 0 0 8z M4.5 20a7.5 7.5 0 0 1 15 0",
    mvStack: "M4 8h16v12H4z M6.5 5h11 M9 2.5h6",
    mvPen: "M4 20h4L19 9l-4-4L4 16z M13.5 6.5l4 4",
    mvRec: "M12 7.5a4.5 4.5 0 1 0 0 9 4.5 4.5 0 0 0 0-9z M20.5 12a8.5 8.5 0 1 1-17 0 8.5 8.5 0 0 1 17 0",
    mvPlayed: "M5 12.5l4.5 4.5L19 7.5 M20.5 12a8.5 8.5 0 1 1-17 0",
    mvArchive: "M3.5 4.5h17v4h-17z M5 8.5v11h14v-11 M10 12h4",
    mvPhoto: "M3.5 5h17v14h-17z M3.5 16l5-5 4 4 3-3 5 5 M15.5 9.5h.01",
    mvTag: "M3.5 12.5V4h8.5l8.5 8.5-8.5 8.5z M8 8h.01",
    mvUndo: "M9 14.5 4.5 10 9 5.5 M4.5 10h10a5 5 0 0 1 0 10H11",
    mvOut: "M14 5h5v5 M19 5l-8 8 M17 14v5H5V7h5",
    mvKey: "M14.5 4a5.5 5.5 0 1 0 0 11 5.5 5.5 0 0 0 0-11z M10.5 13.5 4 20 M7 17l2 2",
    mvWait: "M7 3.5h10 M7 20.5h10 M8 3.5c0 4.5 8 4.5 8 8.5s-8 4-8 8.5 M16 3.5c0 4.5-8 4.5-8 8.5s8 4 8 8.5",
  });

  /* ---------- What Plex has, as the server reads it ---------- */

  const PLEX = { name: "Hall server", address: "192.168.1.20:32400", version: "1.41.3" };
  // Each Plex library, where its files are here, and so where it goes.
  //   here: its files are in one of this server's libraries
  //   check: some are, split across libraries; it goes into the one with most
  //   new: a new library, from Plex's folders found here (or asked for)
  //   ask: Plex's folder isn't found here; the administrator says where
  //   behind: nothing here can take it (photos)
  const LIBS = [
    {
      id: "p-movies",
      name: "Movies",
      kind: "movies",
      count: "812 movies",
      plex: ["/data/media/Movies", "/data/media/Movies 4K"],
      fate: "here",
      into: "Movies",
      sample: "20 of 20",
    },
    {
      id: "p-tv",
      name: "TV Shows",
      kind: "shows",
      count: "138 shows, 6,509 episodes",
      plex: ["/data/media/TV"],
      fate: "here",
      into: "TV Shows",
      sample: "20 of 20",
    },
    {
      id: "p-kids",
      name: "Kids",
      kind: "movies",
      count: "164 movies",
      plex: ["/data/media/Kids"],
      fate: "here",
      into: "Kids Movies",
      sample: "20 of 20",
    },
    {
      id: "p-kidstv",
      name: "Kids TV",
      kind: "shows",
      count: "41 shows, 1,212 episodes",
      plex: ["/data/media/Kids TV"],
      fate: "new",
      here: "/volume1/media/Kids TV",
      found: true,
    },
    {
      id: "p-docs",
      name: "Documentaries",
      kind: "movies",
      count: "57 movies",
      plex: ["/data/media/Docs"],
      fate: "check",
      split: [
        ["Movies", 41],
        ["Kids Movies", 16],
      ],
      into: "Movies",
    },
    {
      id: "p-anime",
      name: "Anime",
      kind: "shows",
      count: "18 shows, 640 episodes",
      plex: ["/data/anime"],
      fate: "ask",
      example: "/data/anime/Frieren/Season 1/Frieren.S01E01.mkv",
    },
    {
      id: "p-photos",
      name: "Photos",
      kind: "photos",
      count: "3,120 photos",
      plex: ["/data/media/Photos"],
      fate: "behind",
    },
  ];
  // The server's folders, as the folder picker shows them: /data isn't
  // here, so Anime's picker opens at the top.
  const PICK = {
    "/": ["volume1"],
    "/volume1": ["media"],
    "/volume1/media": ["Anime", "Movies", "TV"],
    "/volume1/media/Anime": [],
    "/volume1/media/Movies": [],
    "/volume1/media/TV": [],
  };
  // Plex's Home: the signed-in owner, a member with their own Plex account,
  // and managed users with Plex's presets. Friends stay behind.
  const PEOPLE = [
    {
      id: "simon",
      name: "Simon",
      tone: 1,
      plex: "owner",
      watched: 412,
      resume: 23,
      ratings: 18,
      playlists: 4,
      plays: 1032,
    },
    {
      id: "alex",
      name: "Alex",
      tone: 2,
      plex: "member",
      pin: true,
      watched: 655,
      resume: 31,
      ratings: 52,
      playlists: 6,
      plays: 1410,
    },
    {
      id: "robin",
      name: "Robin",
      tone: 3,
      plex: "managed",
      preset: "Teen",
      age: 14,
      never: "Not for anyone under sixteen, whatever the rating on the box says",
      libs: "every library but Documentaries",
      watched: 288,
      resume: 14,
      ratings: 9,
      playlists: 2,
      plays: 640,
    },
    {
      id: "kids",
      name: "Kids",
      tone: 4,
      plex: "managed",
      preset: "Older kid",
      age: 11,
      never: "Scary",
      libs: "Kids and Kids TV",
      here: "Kids",
      watched: 590,
      resume: 9,
      ratings: 0,
      playlists: 1,
      plays: 2214,
    },
    {
      id: "nana",
      name: "Nana",
      tone: 1,
      plex: "managed",
      pin: true,
      watched: 97,
      resume: 6,
      ratings: 17,
      playlists: 1,
      plays: 160,
    },
  ];
  const FRIENDS = ["Jamie", "Sam", "Theo"];
  const SERVERS = [
    { id: "hall", name: "Hall server", line: `${PLEX.address} · Plex ${PLEX.version} · 7 libraries`, own: true },
    { id: "cabin", name: "Cabin", line: "Plex 1.40.0", own: true, away: true },
    { id: "nana", name: "Nana's Plex", line: "Shared with you by Nana", own: false },
  ];

  /* ---------- The mock's state ---------- */

  // state: never · planning (signed in, choosing) · running · done
  // signin: how Plex answers the next sign-in (works, refused, unreachable, none, other: an
  //   account that doesn't own the move's server)
  // scene (running): going · waiting (Plex not answering) · signin (the Plex sign-in ended)
  //   · other (signed in to an account that doesn't own the server) · declined (the same, the owner signed in from another tab meanwhile) · stopped; at: the step it's on. done: clean · problems; again: a later move.
  const params = new URLSearchParams(location.search);
  const M = {
    state: "never",
    signin: "works",
    server: "hall",
    looked: false,
    forgot: false,
    scene: "going",
    at: 4,
    done: "problems",
    again: false,
    member: false,
    off: {},
    into: { "p-docs": "Movies" },
    asked: {},
    askErr: {},
    askChosen: {},
    askOpen: {},
    askBusy: null,
    triedOn: false,
    becomes: { alex: "profile", robin: "new", kids: "here", nana: "new" },
    pins: { alex: "checked" },
    ownPin: false,
    bring: { history: true, collections: true, edits: true, rules: true },
    catching: false,
    typed: {},
    flash: "",
  };
  try {
    Object.assign(M, JSON.parse(sessionStorage.getItem("bosh-moving") || "{}"), { flash: "" });
  } catch {}
  // Arriving from setup's end (signin.html#ready): signed in with Plex, the
  // server chosen, and setup's sign-in counts as confirming administration.
  if (params.get("moving") === "plan") {
    Object.assign(M, { state: "planning", looked: true, forgot: false });
    mock.confirmed = true;
  }
  if (params.get("moving") === "running") {
    Object.assign(M, { state: "running", scene: "going", at: 4 });
    mock.confirmed = true;
  }
  if (params.has("moving")) {
    params.delete("moving");
    history.replaceState(null, "", location.pathname + (params.size ? "?" + params : "") + location.hash);
  }
  const save = () => {
    try {
      const { flash, ...kept } = M;
      kept.typed = Object.fromEntries(Object.entries(M.typed).filter(([k]) => !/^mv-(own-)?pin/.test(k)));
      sessionStorage.setItem("bosh-moving", JSON.stringify(kept));
    } catch {}
  };
  const typed = (id) => esc(M.typed[id] || "");

  const at = "#settings/moving-in";
  const go = (hash) => {
    if (location.hash === hash) route();
    else location.hash = hash;
  };
  const plural = (n, one, many = one + "s") => `${num(n)} ${n === 1 ? one : many}`;
  // With a serial comma, for lists whose items have an "and" of their own.
  const andS = (list) =>
    list.length < 2 || !list.some((x) => /,| and /.test(x))
      ? and(list)
      : list.slice(0, -1).join(", ") + ", and " + list.at(-1);
  const and = (list) => (list.length < 2 ? list.join("") : list.slice(0, -1).join(", ") + " and " + list.at(-1));
  const avatar = (p, size = "mid") =>
    `<span class="hh-avatar ${size} tone-${p.tone}" aria-hidden="true">${boshInitial(p.name)}</span>`;
  const kindIcon = (k) => (k === "shows" ? "tv" : k === "photos" ? "mvPhoto" : "film");
  // At step 4 (watch history) the sample has read Simon's and Alex's, if they're coming.
  const historyDone = () => coming().filter((p) => p.id === "simon" || p.id === "alex");
  const notYet = () => coming().filter((p) => !historyDone().includes(p));
  const coming = () =>
    PEOPLE.filter((p) => M.becomes[p.id] !== "out" && !(p.pin && !M.pins[p.id] && p.plex !== "owner"));
  const fateOf = (l) => (M.asked[l.id] ? "new" : l.fate);
  const libsComing = () => LIBS.filter((l) => fateOf(l) !== "behind" && fateOf(l) !== "ask" && !M.off[l.id]);

  /* ---------- Pieces ---------- */

  // The steps of choosing, across the top: Plex is done once the server is
  // chosen; each step before the current one is a link back.
  const STEPS = [
    ["plex", "Plex"],
    ["libraries", "Libraries"],
    ["people", "People"],
    ["bring", "What to bring"],
    ["check", "Check and move in"],
  ];
  function stepper(cur) {
    const i = STEPS.findIndex((s) => s[0] === cur);
    return `<nav class="mv-steps" aria-label="Moving in"><ol>${STEPS.map(([id, name], n) => {
      const state = n < i ? "done" : n === i ? "current" : "";
      const mark = state === "done" ? `${svg("check")}<span class="adm-sr">Done: </span>` : n + 1;
      const inner = `<span class="mv-step-mark">${mark}</span><span class="mv-step-name">${name}</span>`;
      const href = id === "plex" ? `${at}/server` : `${at}/plan/${id}`;
      return `<li class="${state}"${state === "current" ? ' aria-current="step"' : ""}>${state === "done" ? `<a href="${href}">${inner}</a>` : inner}</li>`;
    }).join(
      "",
    )}</ol><p class="mv-step-count">Step ${i + 1} of ${STEPS.length}: <strong>${STEPS[i][1]}</strong></p></nav>`;
  }
  function planFoot(prev, next, label = "Continue") {
    return `<div class="mv-foot">${prev ? `<a class="btn quiet" href="${at}/plan/${prev}">${svg("left")}Back</a>` : `<a class="btn quiet" href="${at}/server">${svg("left")}Back</a>`}<a class="btn primary" href="${at}/plan/${next}">${label}</a></div>`;
  }
  const flash = () =>
    M.flash ? `<p class="notice done flash" role="status">${svg("check")}<span>${M.flash}</span></p>` : "";
  // Plex's sign-in is kept in memory only: a restart, or an hour away, forgets it.
  const forgotNotice = () =>
    M.forgot
      ? `<div class="notice trouble mv-forgot" role="status">${svg("mvKey")}<div><p><strong>Your Plex sign-in ended.</strong> Sign in with Plex again to carry on. Your choices are as you left them.</p><button type="button" class="btn secondary" data-mv-signin>Sign in with Plex</button></div></div>`
      : "";

  // Signed in to a Plex account that doesn't own the server the move is from: another is asked for.
  const otherNotice = (line, resume = "") =>
    `<div class="notice trouble" role="status">${svg("mvKey")}<div><p><strong>This Plex account doesn't own ${esc(PLEX.name)}.</strong> Only the account that owns a server can move it in. ${line}</p><div class="row-actions"><button type="button" class="btn primary" data-mv-signin data-mv-outcome="works"${resume}>Sign in with another Plex account</button></div></div></div>`;

  /* ---------- Before anything: what moving in is ---------- */

  function introPage() {
    const choosing = M.state === "planning";
    return `${A.areaHead("moving-in", { title: "Move from Plex" })}${flash()}
      ${choosing ? `<div class="notice trouble mv-resume" role="status">${svg("mvMove")}<div><p><strong>You were choosing what comes over from ${esc(PLEX.name)}.</strong> Nothing has been brought yet.</p><a class="btn secondary" href="${at}/plan/libraries">Go on choosing</a></div></div>` : ""}
      <div class="mv-intro">
        <p class="area-sub">Sign in as the server owner to review what to bring over without changing Plex.</p>
        <div class="row-actions mv-start">
          <button type="button" class="btn primary" data-mv-signin>${svg("mvMove")}Sign in with Plex</button>
          <a class="btn quiet" href="${at}/connect/token">Use a server address and token instead</a>
        </div>
      </div>
      <section class="pb-section mv-lists" aria-label="What comes over and what stays behind">
        <div><h2>Comes over</h2><ul class="mv-bullets">
          <li>Movie and show libraries, into the ones here that have their files, or new ones</li>
          <li>Plex Home's people, as profiles, with their pictures, PINs and limits</li>
          <li>What each person watched, where they stopped, their ratings and plays</li>
          <li>Collections, smart ones too, and everyone's playlists</li>
          <li>Matches fixed in Plex, edited details, chosen posters and backgrounds</li>
          <li>Labels, dates added, intro and credits markers, and recording rules</li>
        </ul></div>
        <div><h2>Stays behind</h2><ul class="mv-bullets quiet">
          <li>Photo libraries: Bosh has no photos</li>
          <li>Artwork Plex fetched by itself: Bosh fetches its own, in your language</li>
          <li>Friends the server shares with: invite them here afterward, and they start fresh</li>
          <li>Plex's tuners and guides: set them up again in Live TV</li>
        </ul></div>
      </section>`;
  }

  /* ---------- Signing in, and choosing the server ---------- */

  function connectPage(sub) {
    const head = A.areaHead("moving-in", { title: "Sign in with Plex", back: [at, "Moving in"] });
    if (sub === "token" || sub === "refused" || sub === "unreachable") {
      const refused = sub === "refused",
        away = sub === "unreachable";
      return `${head}
        <p class="area-sub mv-lede">For a server signed in to Plex another way, or one plex.tv can't see. The token is used for this move only: never stored, logged or shown, and forgotten when the move ends.</p>
        ${away ? `<div class="notice trouble" role="status">${svg("offline")}<div><p><strong>Can't reach Plex at 192.168.1.20:32400.</strong> Is Plex running, and can this server reach that address? From Docker, the computer's own address works where localhost doesn't.</p></div></div>` : ""}
        <form class="mv-token" id="mv-token-form" novalidate>
          <div class="field"><label for="mv-address">Plex server's address</label><input id="mv-address" class="mono" value="${refused || away ? "192.168.1.20:32400" : ""}" placeholder="192.168.1.20:32400" spellcheck="false" autocomplete="off" aria-describedby="mv-address-hint"><p class="hint" id="mv-address-hint">Its address and port on your network, as Plex's own apps use it.</p></div>
          <div class="field"><label for="mv-token">Plex token</label><div class="control"><input id="mv-token" type="password" class="has-toggle mono" autocomplete="off" spellcheck="false" aria-describedby="${refused ? "mv-token-error " : ""}mv-token-hint"${refused ? ' aria-invalid="true" value="xQ3wpL8kVn2R9sTy4mZb"' : ""}><button type="button" class="reveal" aria-pressed="false" aria-controls="mv-token">Show</button></div>
            ${refused ? `<p class="field-error" id="mv-token-error" role="alert">${svg("alert")}Plex didn't accept that token. It may be an old one: tokens change when you sign out of Plex everywhere.</p>` : ""}
            <p class="hint" id="mv-token-hint">In Plex's web app, open any title's ⋯ menu, then Get Info and View XML: the token is the end of that page's address, after X-Plex-Token=.</p></div>
          <div class="mv-foot"><a class="btn quiet" href="${at}">Cancel</a><button class="btn primary">Connect</button></div>
        </form>`;
    }
    // Plex's PIN flow: its page opens in a window; this page waits.
    return `${head}
      <div class="mv-waiting" role="status">
        <span class="mv-waiting-chip">${svg("busy", "spin")}</span>
        <h2>Allow Bosh in Plex's window</h2>
        <p>Sign in there with the Plex account that owns the server, and choose Allow. This page goes on by itself.</p>
        <div class="row-actions"><button type="button" class="btn secondary" data-mv-reopen>${svg("mvOut")}Open Plex's sign-in again</button><a class="btn quiet" href="${at}">Cancel</a></div>
        <p class="hint">No window? Your browser may have blocked it: open it again from here. Or <a href="${at}/connect/token">use a server address and token</a>.</p>
      </div>`;
  }

  function serverPage() {
    if (M.signin === "none") {
      return `${A.areaHead("moving-in", { title: "Choose the server", back: [at, "Moving in"] })}
        <div class="mv-empty"><span class="mv-empty-chip">${svg("mvKey")}</span><h2>This Plex account doesn't own a server</h2>
        <p>Only a server's owner can bring it over: only the owner can read everyone's history and the Home's limits. Sign in with the Plex account that set the server up.</p>
        <div class="row-actions"><button type="button" class="btn primary" data-mv-signin data-mv-outcome="works">Sign in with another Plex account</button></div>
        <ul class="mv-servers is-plain" aria-label="Servers shared with this account">${SERVERS.filter((s) => !s.own)
          .map(
            (s) =>
              `<li class="mv-server is-off"><span class="mv-server-text"><strong>${esc(s.name)}</strong><small>${esc(s.line)}. Only its owner can bring it over.</small></span></li>`,
          )
          .join("")}</ul></div>`;
    }
    return `${A.areaHead("moving-in", { title: "Choose the server", back: [at, "Moving in"] })}
      ${stepper("plex")}
      <p class="area-sub mv-lede">Signed in to Plex as <strong>simon@plex</strong>. Only a server this account owns can be brought over.</p>
      <form id="mv-server-form" novalidate>
        <fieldset class="mv-servers"><legend class="adm-sr">Plex servers</legend>
        ${SERVERS.map((s) => (s.own ? `<label class="mv-server${s.away ? " is-away" : ""}"><input type="radio" name="mv-server" value="${s.id}"${M.server === s.id ? " checked" : ""}><span class="mv-server-text"><strong>${esc(s.name)}</strong><small>${esc(s.line)}</small>${s.away ? `<small class="mv-away">${svg("offline")}Not answering at the addresses plex.tv gave. Give its address below.</small>` : ""}</span><span class="pill ok">Yours</span></label>` : `<div class="mv-server is-off"><span class="mv-server-text"><strong>${esc(s.name)}</strong><small>${esc(s.line)}. Only its owner can bring it over.</small></span><span class="pill">Shared with you</span></div>`)).join("")}
        </fieldset>
        ${M.server === "cabin" ? `<div class="field mv-by-address"><label for="mv-cabin">Cabin's address</label><input id="mv-cabin" class="mono" placeholder="10.0.4.12:32400" spellcheck="false" autocomplete="off" value="${typed("mv-cabin")}"><p class="hint">Where this server can reach it, with its port.</p></div>` : ""}
        <div class="mv-foot"><a class="btn quiet" href="${at}">Cancel</a><button class="btn primary">Continue with ${esc(SERVERS.find((s) => s.id === M.server).name)}</button></div>
      </form>`;
  }

  /* ---------- What was found: a step at a time, nothing written ---------- */

  // The dry run: Plex is read and every folder looked for, before any choice.
  function lookingPage() {
    const rows = [
      ["done", "Read 7 libraries and their folders"],
      ["now", "Finding where Plex's folders are on this server"],
      ["", "Reading 5 people and their limits"],
      ["", "Counting what each person watched, rated and listed"],
    ];
    return `${A.areaHead("moving-in", { title: `Looking through ${PLEX.name}`, back: [at, "Moving in"] })}${stepper("libraries")}
      <div class="mv-looking" role="status" aria-busy="true"><p class="mv-looking-line">Nothing is written while Bosh looks: you choose first. A large server takes a minute or two.</p>
      <ul class="mv-checks">${rows.map(([s, t]) => `<li class="${s}">${s === "done" ? svg("check") : s === "now" ? svg("busy", "spin") : svg("clock")}<span>${t}${s === "done" ? '<span class="adm-sr"> (done)</span>' : s === "now" ? '<span class="adm-sr"> (now)</span>' : ""}</span></li>`).join("")}</ul></div>`;
  }

  function folderLine(l) {
    const fate = fateOf(l);
    if (fate === "here")
      return `<p class="mv-dest">${svg("check")}<span>Into <strong>${esc(l.into)}</strong>, which has its files <small class="mv-paths">(Plex sees ${l.plex.map((p) => `<span class="mono">${esc(p)}</span>`).join(" and ")}; ${l.sample} of its files checked by name and size)</small></span></p>`;
    if (fate === "check")
      return `<p class="mv-dest">${svg("alert", "mv-caution")}<span>Its files are split here: ${l.split.map(([n, c]) => `${c} in ${esc(n)}`).join(", ")}. It goes into the one with most, so check that's right.</span></p>
      <div class="field mv-into"><label for="mv-into-${l.id}">Goes into</label><div class="control"><select id="mv-into-${l.id}" data-mv-into="${l.id}">${["Movies", "Kids Movies"].map((n) => `<option${M.into[l.id] === n ? " selected" : ""}>${n}</option>`).join("")}</select>${svg("down", "chev")}</div><p class="hint">Titles whose files are in the other library come over there all the same: a title follows its file.</p></div>`;
    if (fate === "new") {
      const path = M.asked[l.id] || l.here;
      return `<p class="mv-dest">${svg("plus")}<span>A new ${l.kind === "shows" ? "shows" : "movies"} library, <strong>${esc(l.name)}</strong>, reading the folder below.</span></p>
        <dl class="mv-map"><div><dt>Plex sees</dt><dd class="mono">${esc(l.plex[0])}</dd></div><div><dt>Bosh sees</dt><dd><span class="mono">${esc(path)}</span><small>${svg("check")}${M.asked[l.id] ? `All 640 of Plex's files are there.` : `Found by Bosh: all 1,212 of Plex's files are there.`}</small></dd></div></dl>`;
    }
    if (fate === "ask") {
      // The shared folder picker, closed until asked; it opens at the
      // deepest parent of Plex's folder that's here, else the top.
      const err = M.askErr[l.id],
        chosen = M.askChosen[l.id],
        dir = M.askOpen[l.id];
      const q = `Where is <span class="mono">${esc(l.plex[0])}</span> on this server?`;
      const needs = !fixing && !chosen && M.triedOn;
      const kids = dir !== undefined ? PICK[dir] || [] : [];
      const panel =
        dir === undefined
          ? ""
          : `<section class="mv-pick" id="mv-pick-${l.id}" tabindex="-1" aria-label="Where is ${esc(l.plex[0])} on this server?">
          <div class="mv-pick-head"><p>Folders on the server: <span class="mono">${dir === "/" ? "the top" : esc(dir)}</span></p><div class="row">${dir !== "/" ? `<button type="button" class="btn secondary" data-mv-pick-use="${l.id}">Use this folder</button>` : ""}<button type="button" class="btn quiet" data-mv-pick-cancel="${l.id}">Cancel</button></div></div>
          <ul>${dir !== "/" ? `<li><button type="button" data-mv-pick-dir="${l.id}" data-dir="${esc(dir.split("/").slice(0, -1).join("/") || "/")}">${svg("up")}Up</button></li>` : ""}${kids.map((n) => `<li><button type="button" data-mv-pick-dir="${l.id}" data-dir="${esc((dir === "/" ? "" : dir) + "/" + n)}">${svg("folder")}${esc(n)}</button></li>`).join("")}</ul>
          ${kids.length ? "" : '<p class="hint">No folders in here.</p>'}
        </section>`;
      return `<p class="mv-dest">${svg("folder", "mv-caution")}<span>Bosh can't find this folder here.</span></p>
        <div class="mv-ask" role="group" aria-labelledby="mv-ask-${l.id}-q" data-mv-ask-group>
          <p class="mv-ask-q" id="mv-ask-${l.id}-q">${q}</p>
          <div class="mv-chosen${err || needs ? " bad" : ""}"><p id="mv-ask-${l.id}-c">${svg("folder")}${chosen ? `<span class="mono">${esc(chosen)}</span>` : '<span class="muted">No folder chosen</span>'}</p>
            <button type="button" class="btn secondary" id="mv-ask-${l.id}" data-mv-pick-open="${l.id}" data-tv-first aria-expanded="${dir !== undefined}"${dir !== undefined ? ` aria-controls="mv-pick-${l.id}"` : ""} aria-describedby="mv-ask-${l.id}-c${err || needs ? ` mv-ask-${l.id}-error` : ""}">${M.askBusy === l.id ? `${svg("busy", "spin")}Checking…` : chosen ? "Change…" : "Choose folder…"}</button></div>
          ${err ? `<p class="field-error" id="mv-ask-${l.id}-error" role="alert">${svg("alert")}None of Plex's files are in ${esc(err)}. Bosh looked for <span class="mono">${esc(l.example.replace("/data/anime/", ""))}</span>.</p>` : needs ? `<p class="field-error" id="mv-ask-${l.id}-error" role="alert">${svg("alert")}Choose where its folder is, or turn Bring off.</p>` : ""}
          ${panel}
        </div>`;
    }
    return `<p class="mv-dest quiet">${svg("minus")}<span>Stays behind: Bosh has no photo libraries.</span></p>`;
  }
  function libsPage() {
    // Keep rows stable as folders are confirmed.
    const rank = { ask: 0, check: 1, new: 2, here: 3, behind: 4 };
    const ordered = [...LIBS].sort((a, b) => rank[a.fate] - rank[b.fate]);
    const found = LIBS.filter((l) => l.fate === "new").length,
      ask = LIBS.filter((l) => fateOf(l) === "ask").length,
      check = LIBS.filter((l) => fateOf(l) === "check").length;
    const pills = {
      here: '<span class="pill ok">Already here</span>',
      new: '<span class="pill ok">New</span>',
      check: '<span class="pill mv-look">Check this</span>',
      ask: '<span class="pill mv-look">Where is it?</span>',
      behind: '<span class="pill">Stays behind</span>',
    };
    return `${A.areaHead("moving-in", { title: `What's on ${PLEX.name}`, back: [at, "Moving in"] })}${stepper("libraries")}${flash()}${forgotNotice()}
      <p class="area-sub mv-lede">Plex and Bosh see the same files at different paths here (Plex <span class="mono">/data/media</span>, Bosh <span class="mono">/volume1/media</span>). Bosh found ${found === 1 ? "one new folder" : `${found} new folders`} by Plex's own files${ask || check ? `; ${and([check ? `${check} ${check === 1 ? "library needs" : "libraries need"} a look` : "", ask ? `${ask} ${ask === 1 ? "folder" : "folders"} it couldn't find` : ""].filter(Boolean))}.` : "."}</p>
      <ul class="mv-libs">${ordered
        .map((l) => {
          const fate = fateOf(l),
            off = !!M.off[l.id],
            behind = fate === "behind";
          return `<li class="mv-lib${off ? " is-off" : ""}${behind ? " is-behind" : ""}${fate === "ask" || fate === "check" ? " is-look" : ""}" id="${l.id}">
          <div class="mv-lib-head"><span class="lib-kind">${svg(kindIcon(l.kind))}</span><div class="mv-lib-title"><h3>${esc(l.name)}</h3><p>${l.count}</p></div>${pills[fate]}
          ${behind ? "" : `<label class="switch mv-bring" for="mv-bring-${l.id}"><input type="checkbox" role="switch" id="mv-bring-${l.id}" data-mv-lib="${l.id}"${off ? "" : " checked"}><span class="track" aria-hidden="true"></span><span class="switch-label">Bring it<span class="adm-sr">: ${esc(l.name)}</span></span></label>`}</div>
          <div class="mv-lib-body">${off ? `<p class="mv-dest quiet">${svg("minus")}<span>Left out. Nothing in it comes over, and nobody's history of it.</span></p>` : folderLine(l)}</div></li>`;
        })
        .join("")}</ul>
      ${libsFoot()}`;
  }
  // Continue doesn't go on while a library is brought without its folder.
  function libsFoot() {
    const left = LIBS.filter((l) => fateOf(l) === "ask" && !M.off[l.id]).length;
    return `<div class="mv-foot"><a class="btn quiet" href="${at}/server">${svg("left")}Back</a><div class="row"><p class="mv-left" role="status">${M.triedOn && left ? `${left} ${left === 1 ? "library still needs its folder" : "libraries still need their folders"}.` : ""}</p><a class="btn primary" href="${at}/plan/people" data-mv-libs-next>Continue</a></div></div>`;
  }

  // What each Home user becomes. A member with their own Plex account may
  // also become an account of their own; a name already here can be joined.
  function pinField(p) {
    return `<form class="mv-pin-form" data-mv-pin="${p.id}" novalidate><div class="field"><label for="mv-pin-${p.id}">${esc(possessive(p.name))} Plex PIN</label><div class="row"><input id="mv-pin-${p.id}" class="mono mv-pin-input" data-tv-first inputmode="numeric" maxlength="4" autocomplete="off" aria-describedby="mv-pin-${p.id}-hint" value="${typed(`mv-pin-${p.id}`)}"><button class="btn secondary">Check with Plex</button></div><p class="hint" id="mv-pin-${p.id}-hint">Plex asks for it before Bosh can read what ${esc(p.name)} watched. Ask them to type it, or leave them out.</p></div></form>`;
  }
  function personRow(p) {
    const b = M.becomes[p.id],
      out = b === "out";
    const pinMissing = p.pin && !M.pins[p.id];
    const kind =
      p.plex === "owner"
        ? "You: the Plex account that owns the server"
        : p.plex === "member"
          ? "Plex Home member, with a Plex account of their own"
          : `Managed user${p.preset ? `, Plex's ${p.preset}` : ""}`;
    let becomes;
    if (p.plex === "owner")
      becomes = `<p class="mv-becomes">${svg("mvPerson")}<span>Your profile, <strong>Simon</strong>, already here. Plex's picture comes with it where you have none.</span></p>
      ${M.ownPin ? `<div class="field mv-pin-field"><label for="mv-own-pin">A PIN for your profile <span class="optional">(optional)</span></label><input id="mv-own-pin" class="mono" inputmode="numeric" maxlength="6" autocomplete="off" aria-describedby="mv-own-pin-hint" value="${typed("mv-own-pin")}"><p class="hint" id="mv-own-pin-hint">So the others can't switch to your profile. 4 to 6 digits.</p></div>` : `<button type="button" class="btn quiet mv-add-pin" data-mv-own-pin>${svg("lock")}Type your PIN</button>`}`;
    else {
      const opts = [
        p.here ? ["here", `Into ${p.here}, already here`] : null,
        ["new", p.here ? "A new profile" : "A profile of yours"],
        p.plex === "member" ? ["account", "An account of their own"] : null,
        ["out", "Leave out"],
      ].filter(Boolean);
      const val = b === "profile" ? "new" : b;
      becomes = `<div class="field mv-becomes-field"><label for="mv-becomes-${p.id}">Becomes</label><div class="control"><select id="mv-becomes-${p.id}" data-mv-becomes="${p.id}">${opts.map(([v, t]) => `<option value="${v}"${v === val ? " selected" : ""}>${t}</option>`).join("")}</select>${svg("down", "chev")}</div>
        ${val === "account" ? `<p class="hint">Bosh makes ${esc(p.name)} an account with what they watched, and a link to choose a password. They sign in as themselves; nobody switches to them.</p>` : val === "here" ? `<p class="hint">${esc(p.here)} keeps its own limits and gains Plex's history.</p>` : ""}</div>`;
    }
    const limits = p.age
      ? `<ul class="mv-limits" aria-label="${esc(possessive(p.name))} limits"><li>${svg("lock")}Up to age ${p.age}, from Plex's ${p.preset}</li><li>${svg("folder")}Opens ${esc(p.libs)}, as Plex shared</li>${p.never ? `<li>${svg("mvTag")}<span>Never shows what's labeled ${A.namesIn(esc(p.never), [p.never])}</span></li>` : ""}</ul>`
      : p.plex === "owner"
        ? ""
        : `<ul class="mv-limits" aria-label="${esc(possessive(p.name))} limits"><li>${svg("check")}No limits on Plex, so none here</li></ul>`;
    const pin =
      p.pin && p.plex !== "owner" && !out
        ? `<div class="mv-pin-row">${M.pins[p.id] ? `<p class="mv-pin-ok">${svg("check")}<span>${esc(possessive(p.name))} Plex PIN, checked with Plex. It becomes the profile's PIN.</span><button type="button" class="link-btn" data-mv-pin-clear="${p.id}">Change</button></p>` : pinField(p)}</div>`
        : "";
    return `<li class="mv-person${out ? " is-off" : ""}${pinMissing && !out ? " is-look" : ""}">
      <div class="mv-person-head">${avatar(p)}<div class="mv-person-title"><h3>${esc(p.name)}</h3><p>${kind}</p></div>${pinMissing && !out ? '<span class="pill mv-look">Needs a PIN</span>' : ""}</div>
      <div class="mv-person-body">${becomes}${out || b === "account" || b === "here" ? "" : limits}${pin}</div></li>`;
  }
  function peoplePage() {
    return `${A.areaHead("moving-in", { title: `Who's on ${PLEX.name}`, back: [at, "Moving in"] })}${stepper("people")}${flash()}${forgotNotice()}
      <p class="area-sub mv-lede">Choose a profile or account for each person you want to bring over.</p>
      <ul class="mv-people">${PEOPLE.map(personRow).join("")}</ul>
      <p class="mv-friends">${svg("mvPerson")}<span><strong>${and(FRIENDS)}</strong>, friends this server is shared with, stay behind: nothing of theirs comes over. Invite them from <a href="#settings/users/invitations/new">Users</a> afterward, and they start fresh.</span></p>
      ${planFoot("libraries", "bring")}`;
  }

  // The four parts, each with what was found; labels, dates and markers always come.
  function counts() {
    const ps = coming();
    const sum = (k) => ps.reduce((t, p) => t + p[k], 0);
    return {
      people: ps,
      watched: sum("watched"),
      resume: sum("resume"),
      ratings: sum("ratings"),
      plays: sum("plays"),
      playlists: sum("playlists"),
    };
  }
  function bringPage() {
    const c = counts();
    const row = (id, icon, name, line) =>
      `<li class="mv-part${M.bring[id] ? "" : " is-off"}"><span class="mv-part-icon">${svg(icon)}</span><div class="mv-part-text"><label class="switch" for="mv-part-${id}"><input type="checkbox" role="switch" id="mv-part-${id}" data-mv-part="${id}"${M.bring[id] ? " checked" : ""} aria-describedby="mv-part-${id}-line"><span class="track" aria-hidden="true"></span><span class="switch-label">${name}</span></label><p class="hint" id="mv-part-${id}-line">${line}</p></div></li>`;
    return `${A.areaHead("moving-in", { title: "What to bring", back: [at, "Moving in"] })}${stepper("bring")}${flash()}${forgotNotice()}
      <ul class="mv-parts">
        ${row("history", "mvPlayed", "Watch history", `${num(c.watched)} watched, ${num(c.resume)} resume points, ${num(c.ratings)} ratings and ${num(c.plays)} plays, for the ${c.people.length} people coming. A resume point goes to the copy it was on.`)}
        ${row("collections", "mvStack", "Collections and playlists", `31 collections, 6 of them smart, with the posters chosen for 9 of them and backdrops for 2, and ${c.playlists} playlists. Smart ones keep their rules where Bosh can; 1 can't, and comes as an ordinary collection of what it lists now.`)}
        ${row("edits", "mvPen", "Matches and edits", "23 titles Plex matched differently, 418 edited details, and 61 posters and backgrounds someone chose. 12 posters a tool drew on stay behind, so it can draw them again here.")}
        ${row("rules", "mvRec", "Recording rules", "12 rules. 10 have their channel in Live TV here; the other 2 are listed in the report until their channels are added.")}
      </ul>
      ${planFoot("people", "check")}`;
  }

  // The last look, the dry run's sum: what comes, what doesn't, and what happens first.
  const review = at + "/plan/check";
  const correction = (step, item, label) =>
    `<a class="mv-correct" href="${at}/plan/${step}/${item.id}" aria-label="${label} for ${esc(item.name)}">${label}</a>`;
  function checkPage() {
    const c = counts(),
      libs = libsComing();
    const left = [
      ...LIBS.filter((l) => M.off[l.id] || fateOf(l) === "ask").map(
        (l) =>
          `${esc(l.name)}${M.off[l.id] ? ", left out" : `: Folder not found. ${correction("libraries", l, "Choose folder")}`}`,
      ),
      "Photos: Bosh has no photos",
      ...PEOPLE.filter((p) => !c.people.includes(p)).map(
        (p) =>
          `${esc(p.name)}${M.becomes[p.id] === "out" ? ", left out" : `: Plex asks for ${esc(possessive(p.name))} PIN. ${correction("people", p, "Enter PIN")}`}`,
      ),
      `${and(FRIENDS)}: friends, not Home`,
    ];
    // Moving in again: after a finished move it catches up; after a stopped one it picks up.
    const again = M.catching,
      pickUp = again && M.state === "running";
    if (again && M.signin === "other")
      return `${A.areaHead("moving-in", { title: pickUp ? "Pick up the move" : "Catch up with Plex", back: [at, "Moving in"] })}
        ${otherNotice("Sign in with that one first.")}`;
    const missingFolder = !again && LIBS.some((l) => fateOf(l) === "ask" && !M.off[l.id]);
    const still = RUN.slice(M.at);
    const comes = pickUp
      ? [
          M.at === 4 && notYet().length
            ? ["mvPlayed", `${and(notYet().map((p) => esc(possessive(p.name))))} watch history, which hadn't come yet`]
            : null,
          [
            "mvStack",
            (M.at === 4 ? "Then " : "Still to do: ") +
              andS(still.filter((s) => M.at !== 4 || s.id !== "history").map((s) => s.left)),
          ],
          ["mvTag", "What came before the stop stays, and nothing comes twice"],
        ].filter(Boolean)
      : again
        ? [
            ["mvPlayed", "38 plays and 6 newly watched since November 23, and 4 resume points further on"],
            ["mvStack", "1 new playlist (Alex: Rainy Sunday), and 3 titles added to Plex collections"],
            ["mvPen", "2 posters chosen in Plex since"],
            [
              "mvStack",
              "Posters for 9 collections brought before, and backdrops for 2. A collection whose poster was chosen here since keeps it.",
            ],
            ["mvTag", "Nothing twice: what was brought before, and what changed here since, stays as it is"],
          ]
        : [
            libs.length ? ["film", and(libs.map((l) => esc(l.name)))] : null,
            c.people.length ? ["mvPerson", and(c.people.map((p) => esc(p.name)))] : null,
            M.bring.history
              ? [
                  "mvPlayed",
                  `${num(c.watched)} watched, ${num(c.resume)} resume points, ${num(c.ratings)} ratings, ${num(c.plays)} plays`,
                ]
              : null,
            M.bring.collections
              ? ["mvStack", `31 collections, 9 with their own posters, and ${c.playlists} playlists`]
              : null,
            M.bring.edits ? ["mvPen", "23 matches, 418 edited details, 61 chosen posters and backgrounds"] : null,
            M.bring.rules ? ["mvRec", "12 recording rules"] : null,
          ].filter(Boolean);
    return `${A.areaHead("moving-in", { title: pickUp ? "Pick up the move" : again ? "Catch up with Plex" : "Check, then move in", back: [at, "Moving in"] })}${again ? "" : stepper("check")}${flash()}${forgotNotice()}
      <p class="area-sub mv-lede">${pickUp ? `It stopped at 3:36 PM, on ${RUN[M.at].on}. Your choices hold.` : again ? `What's new on ${esc(PLEX.name)} since you moved in on November 23. Your earlier choices hold.` : `What Bosh will bring from ${esc(PLEX.name)}.`}</p>
      <section class="mv-sum" aria-labelledby="mv-comes-h"><h2 id="mv-comes-h" data-tv-first>${pickUp ? "Still to come" : again ? "New since last time" : "Comes over"}</h2>
        <ul class="mv-sum-list">${comes.map(([i, t]) => `<li>${svg(i)}<span>${t}</span></li>`).join("")}</ul></section>
      ${
        again
          ? ""
          : `<section class="mv-sum" aria-labelledby="mv-stays-h"><h2 id="mv-stays-h">Stays behind</h2>
        <ul class="mv-sum-list quiet">${left.map((t) => `<li>${svg("minus")}<span>${t}</span></li>`).join("")}</ul></section>`
      }
      <section class="mv-first" aria-labelledby="mv-first-h"><h2 id="mv-first-h" class="adm-sr">What happens</h2>
        <ul class="mv-sum-list">
          ${pickUp ? "" : again ? `<li>${svg("mvArchive")}<span><strong>Bosh backs up this server first</strong>, in a minute or so, so the catch-up can be undone on its own.</span></li>` : `<li>${svg("mvArchive")}<span><strong>A backup comes first</strong>, so the move can be undone.</span></li>`}
          <li>${svg("shield")}<span><strong>Plex isn't changed.</strong> Bosh only reads it, and it keeps playing for everyone while the move runs.</span></li>
          <li>${svg("clock")}<span>${pickUp || again ? `${pickUp ? (M.at <= 4 ? "About 12 minutes." : "A few minutes.") : "About 2 minutes."} Closing this page doesn't stop it, and a restart doesn't lose it.` : "The move can take a while. You can leave this page; it carries on."}</span></li>
        </ul></section>
      <div class="mv-foot">${again ? `<a class="btn quiet" href="${at}">Cancel</a>` : `<a class="btn quiet" href="${at}/plan/bring">${svg("left")}Back</a>`}<button type="button" class="btn primary" data-mv-start${M.forgot || missingFolder ? ' aria-disabled="true" aria-describedby="mv-start-why"' : ""}>${svg("mvMove")}${pickUp ? "Pick up now" : again ? "Catch up now" : "Move in now"}</button></div>
      ${M.forgot ? '<p class="hint mv-start-why" id="mv-start-why">Sign in with Plex again first.</p>' : missingFolder ? '<p class="hint mv-start-why" id="mv-start-why">Choose each missing folder or turn off Bring for its library before moving in.</p>' : ""}`;
  }

  /* ---------- The move under way ---------- */

  const RUN = [
    {
      id: "backup",
      on: "the backup",
      left: "the backup",
      came: "the backup",
      name: "Back up this server",
      done: "Backed up and checked, 418 MB. Undo uses it.",
    },
    {
      id: "people",
      on: "the profiles",
      left: "the profiles",
      came: "the profiles",
      name: "Profiles",
      done: "Made Alex and Robin; Kids joined the Kids profile here. Simon was here already.",
    },
    {
      id: "libraries",
      on: "the new libraries",
      left: "Kids TV and Anime",
      came: "Kids TV and Anime",
      name: "Libraries",
      done: "Made Kids TV and Anime, and read their 1,852 files.",
    },
    {
      id: "titles",
      on: "finding Plex's titles",
      left: "finding Plex's titles",
      came: "Plex's titles found",
      name: "Find Plex's titles",
      done: "9,882 of 10,060 found, almost all by their files.",
    },
    {
      id: "history",
      on: "watch history",
      left: "everyone's watch history",
      came: "everyone's watch history",
      name: "Watch history",
      done: "2,042 watched, 83 resume points, 96 ratings and 5,456 plays.",
    },
    {
      id: "collections",
      on: "collections and playlists",
      left: "collections and playlists",
      came: "collections and playlists",
      name: "Collections and playlists",
      done: "31 collections, 5 of 6 smart ones as rules, and 14 playlists.",
    },
    {
      id: "edits",
      on: "matches and edits",
      left: "matches and edits",
      came: "matches and edits",
      name: "Matches and edits",
      done: "23 matches, 418 details, 49 posters and backgrounds.",
    },
    {
      id: "markers",
      on: "labels and markers",
      left: "labels, dates added and markers",
      came: "labels, dates added and markers",
      name: "Labels, dates added and markers",
      done: "84 labels, 9,410 dates moved earlier, markers for 5,980 episodes.",
    },
    {
      id: "rules",
      on: "recording rules",
      left: "recording rules",
      came: "",
      name: "Recording rules",
      done: "10 of 12; 2 wait for their channels.",
    },
  ];
  // What the step it's on is doing now, in its own words.
  function nowOf(step) {
    if (step.id === "libraries")
      return `<div class="mv-now-detail"><p><strong>Kids TV:</strong> reading files, 812 of 1,212. About 3 minutes left.</p><progress class="scan-bar" max="1212" value="812" aria-label="Kids TV: files read"></progress><p class="mv-then">Anime is next, 640 files. Titles in Movies, TV Shows and Kids are being found meanwhile.</p></div>`;
    if (step.id === "titles")
      return `<div class="mv-now-detail"><p>9,204 found by their files. 412 more wait for Bosh's details for Anime, to be found by their TMDB or TheTVDB ids.</p><progress class="scan-bar" max="10060" value="9204" aria-label="Plex's titles found"></progress></div>`;
    if (step.id === "history") {
      const ps = [
        ["simon", "done", "412 watched, 23 in progress, 18 ratings"],
        ["alex", "now", "Reading what Alex watched: 410 of 655"],
        ["robin", "", "Next"],
        ["kids", "", "Then"],
      ];
      return `<ul class="mv-who">${ps
        .map(([id, s, t]) => {
          const p = PEOPLE.find((x) => x.id === id);
          return `<li class="${s}">${avatar(p, "small")}<span><strong>${esc(p.name)}</strong> ${s === "done" ? svg("check", "mv-tick") : ""}<small>${t}</small></span>${s === "now" ? `<progress class="scan-bar" max="655" value="410" aria-label="Alex's history read"></progress>` : ""}</li>`;
        })
        .join("")}</ul>`;
    }
    if (step.id === "collections")
      return '<p class="mv-now-detail">19 of 31 collections. Next: Christmas, a smart collection.</p>';
    return '<p class="mv-now-detail">Under way.</p>';
  }
  function progressPage() {
    const sc = M.scene,
      cur = RUN[M.at],
      stopped = sc === "stopped";
    const waiting = sc === "waiting",
      other = sc === "other",
      signin = sc === "signin" || other;
    const done = M.at,
      total = RUN.length;
    const head = stopped
      ? `<div class="notice trouble" role="status">${svg("pause")}<div><p><strong>Stopped by Simon at 3:36 PM.</strong> What came over stays: ${M.at ? andS([...RUN.slice(0, M.at).map((s) => s.came), ...(M.at === 4 && historyDone().length ? [`${and(historyDone().map((p) => esc(possessive(p.name))))} watch history`] : [])]) : "nothing yet"}. Moving in again picks up from here, bringing nothing twice.</p><div class="row-actions"><button type="button" class="btn primary" data-mv-again>${svg("mvMove")}Move in again</button><a class="btn quiet" href="${at}/report">See what came over</a></div></div></div>`
      : waiting
        ? `<div class="notice trouble" role="status">${svg("offline")}<div><p><strong>Waiting for Plex.</strong> It stopped answering at ${PLEX.address} at 3:31 PM. Bosh asks again every minute and goes on from where it was; nothing is lost meanwhile. If Plex is restarting or updating, this carries on by itself.</p><div class="row-actions"><button type="button" class="btn secondary" data-mv-trynow>Try now</button></div></div></div>`
        : other
          ? otherNotice("Sign in with that one and the move picks up where it was.", " data-mv-resume")
          : sc === "declined"
            ? `<div class="notice trouble" role="status">${svg("mvKey")}<div><p><strong>This Plex account doesn't own ${esc(PLEX.name)}.</strong> Only the account that owns a server can move it in. The move carries on with the sign-in it already has.</p></div></div>`
            : signin
              ? `<div class="notice trouble" role="status">${svg("mvKey")}<div><p><strong>Your Plex sign-in ended at 3:40 PM.</strong> The move is kept: sign in with Plex again and it goes on from where it was, bringing nothing twice. Reading Kids TV's files goes on meanwhile.</p><div class="row-actions"><button type="button" class="btn primary" data-mv-signin data-mv-resume>Sign in with Plex</button></div></div></div>`
              : "";
    const state = (n) =>
      n < done ? "done" : n === done ? (stopped ? "stopped" : waiting || signin ? "held" : "now") : "";
    return `${A.areaHead("moving-in", { title: stopped ? "Moving in stopped" : "Moving in from Plex", extra: stopped ? "" : `<button type="button" class="btn secondary" data-mv-stop>${svg("pause")}Stop</button>` })}${flash()}
      ${head}
      <div class="mv-run-sum"><p><strong>${esc(PLEX.name)} → ${esc(serverSample.name)}</strong> <span>Started at 3:12 PM${stopped ? "" : ", about 14 minutes left"}. ${stopped ? "" : "Plex keeps playing meanwhile, and closing this page doesn't stop it."}</span></p>
        <progress class="scan-bar" max="${total}" value="${done + (stopped ? 0 : 0.5)}" aria-label="Moving in: ${done} of ${total} steps done"></progress><p class="mv-run-count">${done} of ${total} steps done</p></div>
      <ol class="mv-run" aria-label="Steps">${RUN.map((s, n) => {
        const st = state(n);
        return `<li class="mv-run-step ${st}"${st === "now" || st === "held" ? ' aria-current="step"' : ""}>
        <span class="mv-run-mark">${st === "done" ? svg("check") : st === "now" ? svg("busy", "spin") : st === "held" ? svg(waiting ? "offline" : "mvKey") : st === "stopped" ? svg("pause") : svg("clock")}</span>
        <div class="mv-run-text"><h3>${s.name}<span class="adm-sr">${st === "done" ? ": done" : st === "now" ? ": now" : st === "held" ? ": waiting" : st === "stopped" ? ": stopped here" : ": to come"}</span></h3>
        ${st === "done" ? `<p>${s.done}</p>` : st === "now" ? nowOf(s) : st === "held" ? `<p>${waiting ? "Waiting for Plex to answer." : "Waiting for the Plex sign-in."}</p>` : st === "stopped" ? "<p>Stopped here. Alex's history came over; Robin's and Kids' didn't yet.</p>" : ""}</div></li>`;
      }).join("")}</ol>`;
  }

  /* ---------- When it ends: how it went, per person, and what next ---------- */

  function personSum(p, { short = false } = {}) {
    const skipped = p.id === "nana" && M.done === "problems";
    const part = p.id === "robin" && M.done === "problems";
    const watched = part ? 141 : p.watched;
    const facts = skipped
      ? ""
      : `${num(watched)} watched, ${num(p.resume)} in progress, ${plural(p.ratings, "rating")}, ${plural(p.playlists, "playlist")}`;
    return `<li class="mv-who-card${skipped || part ? " is-look" : ""}">${avatar(p)}<div><h3>${esc(p.name)}${M.becomes[p.id] === "account" ? " <small>an account</small>" : ""}</h3>
      ${
        skipped
          ? `<p class="mv-who-why">${svg("alert", "mv-caution")}<span>Left out: Plex asks for Nana's PIN before Bosh can read what Nana watched. Move in again and type it.</span></p>`
          : `<p>${facts}${short ? "" : `, ${plural(p.plays, "play")}`}</p>${part ? `<p class="mv-who-why">${svg("alert", "mv-caution")}<span>Incomplete: Plex refused the rest of Robin's history partway (it answered "server busy"). Move in again to bring the rest.</span></p>` : ""}`
      }</div></li>`;
  }
  function donePage() {
    const problems = M.done === "problems";
    const again = M.again;
    const people = PEOPLE.filter((p) => M.becomes[p.id] !== "out");
    return `${A.areaHead("moving-in")}${flash()}
      <div class="mv-done${problems ? " has-problems" : ""}"><span class="mv-done-chip">${svg(problems ? "alert" : "check")}</span><div>
        <h2>${again ? "Caught up with Plex" : problems ? "Moved in, but for a few things" : "Moved in from Plex"}</h2>
        <p>${again ? "Today at 9:04 AM: 38 plays, 6 newly watched and 1 new playlist came over. Nothing twice, and nothing here was taken away." : `From ${esc(PLEX.name)}, November 23, 3:12 to 3:58 PM. ${problems ? "Most of it came over. What didn't is below, each with what to do; moving in again brings what still can come, and nothing twice." : "Everything you chose came over."}`}</p>
        <a class="btn secondary" href="${at}/report">See everything that came over</a></div></div>
      <section class="pb-section" aria-labelledby="mv-ppl-h"><div class="pb-head"><h2 id="mv-ppl-h">Each person</h2></div>
        <ul class="mv-who-cards">${people.map((p) => personSum(p, { short: true })).join("")}</ul></section>
      ${problems ? shortLists() : ""}
      ${
        problems
          ? `<section class="pb-section" aria-labelledby="mv-left-h"><div class="pb-head"><h2 id="mv-left-h">What didn't come over</h2></div>
        <ul class="mv-sum-list mv-todo">
          <li>${svg("film")}<span><strong>178 titles weren't found here</strong>, in 4 libraries: their files aren't in the folders Bosh reads, and Plex had no id for them. <a href="${at}/report" data-mv-jump-to="mv-r-libs">See which</a></span></li>
          <li>${svg("mvStack")}<span><strong>Recently rated by me</strong> came as an ordinary collection: its rule asks when you rated a title, which Bosh doesn't keep. <a href="${at}/report" data-mv-jump-to="mv-r-cols">See it</a></span></li>
          <li>${svg("mvTag")}<span><strong>2 titles had more labels than fit.</strong> Check them if a label hides them from someone. <a href="${at}/report" data-mv-jump-to="mv-r-edits">See them</a></span></li>
          <li>${svg("match")}<span><strong>2 titles couldn't take their matches from Plex.</strong> <a href="${at}/report" data-mv-jump-to="mv-r-edits">See them</a></span></li>
          <li>${svg("mvPhoto")}<span><strong>Plex wouldn't give 3 pictures.</strong> <a href="${at}/report" data-mv-jump-to="mv-r-edits">See them</a></span></li>
          <li>${svg("mvRec")}<span><strong>2 recording rules wait</strong> for BBC One HD, which isn't in Live TV here. <a href="${at}/report" data-mv-jump-to="mv-r-rules">See them</a></span></li>
        </ul></section>`
          : ""
      }
      <section class="pb-section" aria-labelledby="mv-again-h"><div class="pb-head"><h2 id="mv-again-h">Still using Plex?</h2></div>
        <p class="area-sub">Moving in again brings what's new since: plays, ratings, resume points, new playlists and collections${problems ? ", and what didn't come this time" : ""}. Nothing comes twice and nothing here is taken away: a title watched here stays watched, a later resume point stays, and what you changed here stays.</p>
        <div class="row-actions"><button type="button" class="btn primary" data-mv-again>${svg("mvMove")}Move in again</button></div></section>
      <section class="pb-section" aria-labelledby="mv-undo-h"><div class="pb-head"><h2 id="mv-undo-h">${again ? "Undo the catch-up" : "Undo the move"}</h2></div>
        <p class="area-sub">${
          again
            ? "Restores the backup Bosh made just before catching up, today at 9:02 AM. It undoes today's catch-up and everything done here since; what came over on November 23 stays. To undo the whole move, restore November 23's backup in Backups."
            : "Restores the backup Bosh made just before moving in, on November 23 at 3:12 PM. It replaces everything since, not only what came from Plex. The report is kept for a week."
        }</p>
        <div class="row-actions"><button type="button" class="btn danger" data-mv-undo="${again ? "b-1124m" : "b-1123m"}">${svg("mvUndo")}${again ? "Undo the catch-up…" : "Undo the move…"}</button></div></section>`;
  }

  // Lists that came without all their titles, or not at all: a playlist with
  // whose it is. On Done and at the top of the report.
  const shortLists = () =>
    `<ul class="mv-sum-list mv-todo">${[
      "Bosh couldn't read the titles in Robin's playlist Evening from Plex. Move in again to retry.",
      "Every Film is full, so some of its titles from Plex were left out. A collection holds up to 10,000.",
      "Alex's playlist Everything is full, so some of its titles from Plex were left out. A playlist holds up to 5,000.",
    ]
      .map((line) => `<li class="is-look">${svg("mvStack", "mv-caution")}<span>${line}</span></li>`)
      .join("")}</ul>`;

  // The report: a week, then gone. Per person, per library, collections,
  // matches and edits, recording rules, and how long each step took.
  function reportPage() {
    const problems = M.done === "problems";
    const people = PEOPLE.filter((p) => M.becomes[p.id] !== "out");
    const libs = [
      ["Movies", 812, problems ? 9 : 0],
      ["TV Shows", 6647, problems ? 141 : 0],
      ["Kids", 164, 0],
      ["Kids TV", 1253, problems ? 16 : 0],
      ["Documentaries", 57, problems ? 0 : 0],
      ["Anime", 658, problems ? 12 : 0],
    ];
    const notFound = [
      [
        "Movies",
        "Oppenheimer (2023)",
        "Its file here is still being copied, so Bosh couldn't read it yet.",
        "It comes over when you move in again, once the file is read.",
      ],
      [
        "Movies",
        "Sports Day 2019",
        "No file of the same name and size, and Plex has no TMDB or IMDb id for it.",
        "If the file was renamed, match it in Plex, then move in again.",
      ],
      [
        "TV Shows",
        "The Bear, season 3 (10 episodes)",
        "Plex's files are in /data/media/TV/The Bear/Season 3, which isn't in TV Shows' folders here.",
        "Add that folder to TV Shows, then move in again.",
      ],
    ];
    const steps = [
      ["Backing up", "1 min"],
      ["Profiles", "under a minute"],
      ["Libraries", "18 min"],
      ["Finding Plex's titles", "4 min"],
      ["Watch history", "9 min"],
      ["Collections and playlists", "2 min"],
      ["Matches and edits", "6 min"],
      ["Labels, dates added and markers", "5 min"],
      ["Recording rules", "under a minute"],
    ];
    return `${A.areaHead("moving-in", { title: "What came over", back: [at, "Moving in"] })}
      <p class="area-sub mv-lede">From ${esc(PLEX.name)}, November 23, 3:12 to 3:58 PM. Kept until November 30.</p>
      <nav class="mv-jump" aria-label="On this page">${[
        ["people", "People"],
        ["libs", "Libraries"],
        ["cols", "Collections and playlists"],
        ["edits", "Matches and edits"],
        ["rules", "Recording rules"],
        ["time", "Time"],
      ]
        .map(([id, n]) => `<button type="button" class="link-btn" data-mv-jump="mv-r-${id}">${n}</button>`)
        .join("")}</nav>
      ${problems ? shortLists() : ""}
      <section class="pb-section mv-r" id="mv-r-people" aria-labelledby="mv-r-people-h"><h2 id="mv-r-people-h">People</h2>
        <ul class="mv-r-people">${people
          .map((p) => {
            const lim = p.age
              ? `Up to age ${p.age}${p.never ? `, never ${p.never}` : ""}; opens ${p.libs}`
              : p.plex === "owner"
                ? "Administrator"
                : "No limits";
            const kept =
              p.id === "kids"
                ? "Kept Kids' own limits here; Plex's matched them. Documentaries stays closed to Kids: it holds films from Plex's Kids library too, but Plex shared none of Documentaries."
                : p.id === "robin"
                  ? "Documentaries stays closed to Robin, as on Plex."
                  : "";
            return `${personSum(p).replace("</div></li>", `<p class="mv-r-lim">${svg("lock")}<span>${esc(lim)}${p.pin && p.id !== "nana" ? "; PIN kept" : ""}</span></p>${kept ? `<p class="mv-r-lim">${svg("folder")}<span>${kept}</span></p>` : ""}</div></li>`)}`;
          })
          .join("")}</ul></section>
      <section class="pb-section mv-r" id="mv-r-libs" aria-labelledby="mv-r-libs-h"><h2 id="mv-r-libs-h">Libraries</h2>
        <table class="mv-table"><thead><tr><th scope="col">From Plex</th><th scope="col">Titles found</th><th scope="col">Not found</th></tr></thead>
        <tbody>${libs.map(([n, all, miss]) => `<tr><th scope="row">${esc(n)}</th><td class="num">${num(all - miss)} of ${num(all)}</td><td class="num">${miss ? num(miss) : '<span class="mv-none">None</span>'}</td></tr>`).join("")}</tbody></table>
        ${
          problems
            ? `<details class="mv-miss"><summary>${svg("alert", "mv-caution")}<span>178 titles weren't found: see which, and why</span>${svg("down", "chev")}</summary>
          <p class="mv-miss-line">Everything else about them, a person's history included, comes over once they're found: move in again after fixing what's below.</p>
          <ul>${notFound.map(([lib, t, why, todo]) => `<li><strong>${esc(t)}</strong> <small>${esc(lib)}</small><p>${esc(why)}</p><p class="mv-todo-line">${svg("right")}${esc(todo)}</p></li>`).join("")}</ul>
          <p class="mv-miss-more">And 175 more, as a list of Plex's paths: <button type="button" class="link-btn" data-mv-copy>Copy the list</button></p></details>`
            : ""
        }</section>
      <section class="pb-section mv-r" id="mv-r-cols" aria-labelledby="mv-r-cols-h"><h2 id="mv-r-cols-h">Collections and playlists</h2>
        <ul class="mv-sum-list"><li>${svg("mvStack")}<span>25 collections, in Plex's order, with their labels</span></li>
        <li>${svg("image")}<span>9 collections' own posters and 2 backdrops, as chosen in Plex. The rest show their first films' posters.</span></li>
        <li>${svg("check")}<span>5 smart collections, their rules translated and checked against what Plex lists. <em>Unwatched 4K</em> lists 3 fewer here: the 3 aren't found here. <em>Favourites</em>: sorted by title. Bosh can't sort by your rating, as Plex did.</span></li>
        ${problems ? `<li class="is-look">${svg("alert", "mv-caution")}<span><strong>Recently rated by me</strong> came as an ordinary collection of the 40 titles Plex lists in it now: its rule asks when you rated a title, which Bosh doesn't keep. <a href="#library/collections">Make it smart again</a> with another rule.</span></li>` : ""}
        <li>${svg("list")}<span>14 playlists, each its owner's; 2 smart ones as rules</span></li></ul></section>
      <section class="pb-section mv-r" id="mv-r-edits" aria-labelledby="mv-r-edits-h"><h2 id="mv-r-edits-h">Matches and edits</h2>
        <ul class="mv-sum-list"><li>${svg("match")}<span>9,652 titles are matched as they were on Plex. 23 were matched to something else here before.</span></li>
        <li>${svg("check")}<span>1 match made here was kept over Plex's.</span></li>
        <li>${svg("mvPen")}<span>418 edited details: titles, sort titles, summaries, years and content ratings</span></li>
        <li>${svg("image")}<span>49 chosen posters and backgrounds. 12 posters a tool drew on stayed behind: each title shows its own poster until the tool draws on it here.</span></li>
        <li>${svg("clock")}<span>9,410 titles keep the date they were added on Plex.</span></li>${
          problems
            ? `<li class="is-look">${svg("alert", "mv-caution")}<span>2 titles had more labels than fit. Check them if a label hides them from someone.</span></li>
        <li class="is-look">${svg("alert", "mv-caution")}<span>TMDB doesn't know what Plex matched 2 titles to. Check their matches here: A Trip Out West (2009), Night Shift.</span></li>
        <li class="is-look">${svg("alert", "mv-caution")}<span>3 pictures Plex wouldn't give.</span></li>`
            : ""
        }</ul></section>
      <section class="pb-section mv-r" id="mv-r-rules" aria-labelledby="mv-r-rules-h"><h2 id="mv-r-rules-h">Recording rules</h2>
        <ul class="mv-sum-list"><li>${svg("mvRec")}<span>10 rules, in <a href="#live/recordings">Live TV's recordings</a></span></li>
        ${problems ? `<li class="is-look">${svg("alert", "mv-caution")}<span><strong>The Late Show</strong> and <strong>Newsnight</strong> wait: no channel here has BBC One HD's guide id, its number 101 or its call sign. Add the channel in <a href="#settings/live-tv">Live TV</a>, then move in again.</span></li>` : ""}</ul></section>
      <section class="pb-section mv-r" id="mv-r-time" aria-labelledby="mv-r-time-h"><h2 id="mv-r-time-h">How long each step took</h2>
        <dl class="facts mv-times">${steps.map(([n, t]) => `<div><dt>${n}</dt><dd>${t}</dd></div>`).join("")}<div><dt><strong>In all</strong></dt><dd><strong>46 min</strong></dd></div></dl></section>`;
  }

  /* ---------- The area ---------- */

  // Only the review's correction links bypass the remaining wizard steps.
  let fixing;
  function page(parts) {
    fixing = null;
    const [, , sub = "", sub2 = ""] = parts;
    if (sub === "connect") return connectPage(sub2);
    if (M.catching && sub === "plan" && sub2 === "check") return checkPage();
    if (M.state === "running" && sub !== "report") return progressPage();
    if (sub === "server") return serverPage();
    if (sub === "plan") {
      if (M.state === "never") return introPage();
      if (!M.looked) return lookingPage();
      const id = parts[4];
      if (id && sub2 === "libraries") fixing = LIBS.find((l) => l.id === id && !M.off[id] && fateOf(l) === "ask");
      if (id && sub2 === "people")
        fixing = PEOPLE.find(
          (p) => p.id === id && p.pin && !M.pins[id] && M.becomes[id] !== "out" && p.plex !== "owner",
        );
      if (fixing) {
        const folder = sub2 === "libraries";
        const title = folder ? "Choose a folder for " + fixing.name : `Enter ${possessive(fixing.name, "’")} PIN`;
        return (
          A.areaHead("moving-in", { title, back: [review, "Back to review"] }) +
          (folder ? folderLine(fixing) : pinField(fixing))
        );
      }
      return (
        { libraries: libsPage, people: peoplePage, bring: bringPage, check: checkPage }[sub2 || "libraries"]?.() ||
        libsPage()
      );
    }
    if (sub === "report")
      return M.state === "done" || (M.state === "running" && M.scene === "stopped") ? reportPage() : introPage();
    return M.state === "done" ? donePage() : introPage();
  }
  function title(parts) {
    const [, , sub, sub2] = parts;
    if (sub === "connect") return "Sign in with Plex";
    if (sub === "server") return "Choose the server";
    if (sub === "plan") return STEPS.find((s) => s[0] === (sub2 || "libraries"))?.[1] || "Moving in";
    if (sub === "report") return "What came over";
    return "Moving in";
  }
  // What a sign-in was for: a move waiting after a restart, choices kept
  // through a restart, moving in again, or a first move.
  function signedIn({ looked = true } = {}) {
    const resume = M.resume;
    M.resume = false;
    if (resume && M.signin === "other") {
      M.scene = "other";
      save();
      go(at);
      return;
    }
    if (resume) {
      M.scene = "going";
      M.flash = "Signed in with Plex again. The move goes on from where it was.";
      save();
      go(at);
      return;
    }
    if (M.catching) {
      M.forgot = false;
      save();
      go(`${at}/plan/check`);
      return;
    }
    if (M.forgot) {
      M.forgot = false;
      M.flash = "Signed in with Plex again. Your choices are kept.";
      save();
      go(`${at}/plan/check`);
      A.say(M.flash);
      return;
    }
    M.state = "planning";
    M.server = "hall";
    if (!looked) {
      M.looked = false;
      save();
      go(`${at}/plan/libraries`);
      return;
    }
    save();
    go(`${at}/server`);
  }
  let timer = null,
    jumpTo = "";
  function mount(parts) {
    clearTimeout(timer);
    M.flash = "";
    const [, , sub, sub2] = parts;
    // Leaving the sign-in or a catch-up's check by Cancel drops what it was for.
    if (sub !== "connect") M.resume = false;
    if (M.catching && sub !== "connect" && !(sub === "plan" && sub2 === "check")) M.catching = false;
    save();
    // After index.html's hashchange handler, which scrolls to the top and focuses main.
    if (jumpTo && sub === "report") {
      const id = jumpTo;
      jumpTo = "";
      setTimeout(() => {
        const el = document.getElementById(id),
          h = el?.querySelector("h2");
        el?.scrollIntoView();
        h?.setAttribute("tabindex", "-1");
        h?.focus({ preventScroll: true });
      });
    }
    // Plex's window answers after a moment (the mock's choice of how).
    if (sub === "connect" && !sub2)
      timer = A.later(() => {
        if (!location.hash.startsWith(`${at}/connect`)) return;
        if (M.signin === "refused" || M.signin === "unreachable") {
          go(`${at}/connect/${M.signin}`);
          return;
        }
        signedIn();
      }, 1800);
    if (sub === "plan" && !M.catching && M.state !== "never" && M.state !== "running" && !M.looked)
      timer = A.later(() => {
        if (!location.hash.startsWith(`${at}/plan`)) return;
        M.looked = true;
        save();
        route();
        A.say(`Found 7 libraries and 5 people on ${PLEX.name}.`);
      }, 1800);
  }
  window.boshAreas ||= {};
  window.boshAreas["moving-in"] = { page, mount, title };

  /* ---------- What it does ---------- */

  // Run after the page's normal hash navigation has focused main.
  window.addEventListener("hashchange", (event) => {
    if (!location.hash.startsWith(at + "/plan/")) return;
    const previous = new URL(event.oldURL).hash;
    if (
      location.hash === review &&
      (previous.startsWith(at + "/plan/libraries/") || previous.startsWith(at + "/plan/people/"))
    ) {
      const heading = view.querySelector(".settings-body .flash, #mv-stays-h");
      if (heading) {
        heading.tabIndex = -1;
        heading.focus();
        heading.scrollIntoView({ block: "center" });
      }
    } else if (fixing && location.hash.endsWith("/" + fixing.id)) {
      const field = document.getElementById("mv-pin-" + fixing.id);
      const button = document.getElementById("mv-ask-" + fixing.id);
      if (button?.getAttribute("aria-expanded") === "false") button.click();
      const target = field || document.getElementById("mv-pick-" + fixing.id);
      target?.focus();
      target?.scrollIntoView({ block: "center" });
    }
  });
  function finishCorrection() {
    M.flash = esc(fixing.name) + " will come over.";
    location.replace(review);
  }
  const redraw = (focus) => {
    const y = scrollY;
    route();
    scrollTo(0, y);
    if (focus) view.querySelector(focus)?.focus();
  };
  view.addEventListener("keydown", (e) => {
    const pick = e.key === "Escape" && e.target.closest(".mv-pick");
    if (!pick) return;
    e.preventDefault();
    e.stopPropagation();
    const id = pick.id.replace("mv-pick-", "");
    delete M.askOpen[id];
    redraw(`#mv-ask-${id}`);
  });
  view.addEventListener("click", (e) => {
    if (!location.hash.startsWith(at)) return;
    const t = e.target;
    if (t.closest("[data-mv-signin]")) {
      const b = t.closest("[data-mv-signin]");
      if (b.dataset.mvOutcome) M.signin = b.dataset.mvOutcome;
      if (b.hasAttribute("data-mv-resume")) M.resume = true;
      save();
      go(`${at}/connect`);
      return;
    }
    if (t.closest("[data-mv-reopen]")) {
      A.say("Opened Plex's sign-in again.");
      return;
    }
    if (t.closest("[data-mv-own-pin]")) {
      M.ownPin = true;
      redraw("#mv-own-pin");
      return;
    }
    // The folder picker: closed until asked; choosing, Cancel or Esc closes it.
    const pickOpen = t.closest("[data-mv-pick-open]");
    if (pickOpen) {
      const id = pickOpen.dataset.mvPickOpen;
      if (M.askOpen[id] !== undefined) {
        delete M.askOpen[id];
        redraw(`#mv-ask-${id}`);
        return;
      }
      const near = M.askChosen[id] ? M.askChosen[id].split("/").slice(0, -1).join("/") : "/data";
      M.askOpen[id] = PICK[near] ? near : "/";
      redraw(`#mv-pick-${id}`);
      return;
    }
    const pickDir = t.closest("[data-mv-pick-dir]");
    if (pickDir) {
      M.askOpen[pickDir.dataset.mvPickDir] = pickDir.dataset.dir;
      redraw(`#mv-pick-${pickDir.dataset.mvPickDir}`);
      return;
    }
    const pickCancel = t.closest("[data-mv-pick-cancel]");
    if (pickCancel) {
      delete M.askOpen[pickCancel.dataset.mvPickCancel];
      redraw(`#mv-ask-${pickCancel.dataset.mvPickCancel}`);
      return;
    }
    const pickUse = t.closest("[data-mv-pick-use]");
    if (pickUse) {
      const id = pickUse.dataset.mvPickUse,
        v = M.askOpen[id];
      delete M.askOpen[id];
      M.askChosen[id] = v;
      M.askBusy = id;
      delete M.askErr[id];
      redraw(`#mv-ask-${id}`);
      A.later(() => {
        M.askBusy = null;
        if (/anime/i.test(v)) {
          M.asked[id] = v;
          save();
          if (fixing?.id === id) finishCorrection();
          else redraw(`#${id} h3`);
          A.say(`Found: all 640 of Plex's Anime files are in ${v}.`);
        } else {
          M.askErr[id] = v;
          save();
          redraw(`#mv-ask-${id}`);
        }
      }, 800);
      return;
    }
    const libsNext = t.closest("[data-mv-libs-next]");
    if (libsNext && LIBS.some((l) => fateOf(l) === "ask" && !M.off[l.id])) {
      e.preventDefault();
      M.triedOn = true;
      redraw("[data-mv-pick-open]");
      return;
    }
    const clear = t.closest("[data-mv-pin-clear]");
    if (clear) {
      delete M.pins[clear.dataset.mvPinClear];
      redraw(`#mv-pin-${clear.dataset.mvPinClear}`);
      return;
    }
    const start = t.closest("[data-mv-start]");
    if (start && start.getAttribute("aria-disabled") !== "true") {
      start.innerHTML = `${svg("busy", "spin")}Starting…`;
      start.setAttribute("aria-disabled", "true");
      const pickUp = M.catching && M.state === "running";
      A.later(() => {
        Object.assign(M, {
          state: "running",
          scene: "going",
          at: pickUp ? M.at : 0,
          again: M.catching && !pickUp,
          catching: false,
        });
        save();
        go(at);
        A.say(pickUp ? "The move goes on from where it stopped." : "Moving in has started. Bosh is backing up first.");
      }, 700);
      return;
    }
    if (t.closest("[data-mv-stop]")) {
      A.askFirst({
        title: "Stop moving in?",
        body: "<p>What came over so far stays. Moving in again picks up from where it stopped, bringing nothing twice.</p>",
        confirm: "Stop moving in",
        danger: false,
        onConfirm: () => {
          M.scene = "stopped";
          save();
          redraw("h1");
          A.say("Moving in stopped. What came over stays.");
        },
      });
      return;
    }
    if (t.closest("[data-mv-trynow]")) {
      const b = t.closest("[data-mv-trynow]");
      b.innerHTML = `${svg("busy", "spin")}Asking Plex…`;
      b.setAttribute("aria-disabled", "true");
      A.later(() => {
        M.scene = "going";
        M.flash = "Plex answered. The move goes on from where it was.";
        save();
        redraw("h1");
      }, 900);
      return;
    }
    if (t.closest("[data-mv-again]")) {
      M.catching = true;
      save();
      go(`${at}/connect`);
      return;
    }
    // Undoing is restoring the backup made first, with the question every restore asks.
    if (t.closest("[data-mv-undo]")) {
      const id = t.closest("[data-mv-undo]").dataset.mvUndo;
      addEventListener("hashchange", () => setTimeout(() => window.boshAreas.backups?.restore(id)), { once: true });
      go("#settings/backups");
      return;
    }
    const jump = t.closest("[data-mv-jump]");
    if (jump) {
      const el = document.getElementById(jump.dataset.mvJump);
      el?.scrollIntoView();
      const h = el?.querySelector("h2");
      h?.setAttribute("tabindex", "-1");
      h?.focus({ preventScroll: true });
      return;
    }
    const to = t.closest("[data-mv-jump-to]");
    if (to) {
      if (!e.metaKey && !e.ctrlKey && !e.shiftKey && !e.altKey) jumpTo = to.dataset.mvJumpTo;
      return;
    }
    if (t.closest("[data-mv-copy]")) {
      A.say("Copied the list of 178 paths.");
      t.closest("[data-mv-copy]").textContent = "Copied";
      return;
    }
  });
  view.addEventListener("change", (e) => {
    if (!location.hash.startsWith(at)) return;
    const t = e.target;
    if (t.dataset.mvLib) {
      M.off[t.dataset.mvLib] = !t.checked;
      save();
      redraw(`#mv-bring-${t.dataset.mvLib}`);
      return;
    }
    if (t.dataset.mvBecomes) {
      M.becomes[t.dataset.mvBecomes] = t.value;
      save();
      redraw(`#mv-becomes-${t.dataset.mvBecomes}`);
      return;
    }
    if (t.dataset.mvInto) {
      M.into[t.dataset.mvInto] = t.value;
      save();
      return;
    }
    if (t.dataset.mvPart) {
      M.bring[t.dataset.mvPart] = t.checked;
      save();
      redraw(`#mv-part-${t.dataset.mvPart}`);
      return;
    }
    if (t.name === "mv-server") {
      M.server = t.value;
      save();
      redraw(`input[value="${t.value}"]`);
    }
  });
  view.addEventListener("input", (e) => {
    if (location.hash.startsWith(at) && /^mv-(ask|pin|own-pin|cabin)/.test(e.target.id))
      M.typed[e.target.id] = e.target.value;
  });
  view.addEventListener("submit", (e) => {
    if (!location.hash.startsWith(at)) return;
    const f = e.target;
    e.preventDefault();
    const bad = (input, msg) => {
      f.querySelectorAll(".field-error").forEach((x) => x.remove());
      input.setAttribute("aria-invalid", "true");
      input
        .closest(".field")
        .querySelector(".hint")
        ?.insertAdjacentHTML("beforebegin", `<p class="field-error" role="alert">${svg("alert")}${msg}</p>`);
      input.focus();
    };
    if (f.id === "mv-token-form") {
      const a = f.querySelector("#mv-address"),
        tk = f.querySelector("#mv-token");
      if (!a.value.trim()) return bad(a, "Enter the Plex server's address.");
      if (!tk.value.trim()) return bad(tk, "Enter the Plex token.");
      const b = f.querySelector(".btn.primary");
      b.innerHTML = `${svg("busy", "spin")}Connecting…`;
      b.setAttribute("aria-disabled", "true");
      A.later(() => {
        if (M.signin === "refused") {
          go(`${at}/connect/refused`);
          return;
        }
        if (M.signin === "unreachable") {
          go(`${at}/connect/unreachable`);
          return;
        }
        signedIn({ looked: false });
      }, 900);
      return;
    }
    if (f.id === "mv-server-form") {
      const cabin = f.querySelector("#mv-cabin");
      if (cabin && !cabin.value.trim()) return bad(cabin, "Enter Cabin's address, or choose another server.");
      M.looked = false;
      save();
      go(`${at}/plan/libraries`);
      return;
    }
    if (f.dataset.mvPin) {
      const id = f.dataset.mvPin,
        input = f.querySelector("input");
      if (!/^\d{4}$/.test(input.value)) return bad(input, "Type Plex's PIN: 4 digits.");
      const b = f.querySelector(".btn");
      b.innerHTML = `${svg("busy", "spin")}Checking…`;
      b.setAttribute("aria-disabled", "true");
      A.later(() => {
        if (input.value === "0000") {
          b.textContent = "Check with Plex";
          b.removeAttribute("aria-disabled");
          return bad(input, `Plex says that isn't ${possessive(PEOPLE.find((p) => p.id === id).name)} PIN.`);
        }
        M.pins[id] = "checked";
        delete M.typed[`mv-pin-${id}`];
        save();
        if (fixing?.id === id) finishCorrection();
        else redraw(`[data-mv-pin-clear="${id}"]`);
      }, 800);
    }
  });

  /* ---------- Home, the bell and Tasks, while it runs ---------- */

  const running = () => M.state === "running" && M.scene !== "stopped";
  window.boshMovingIn = {
    running,
    caughtUp: () => M.state === "done" && M.again,
    attention() {
      if (M.state !== "running") return [];
      if (M.scene === "signin" || M.scene === "other")
        return [
          {
            kind: "trouble",
            icon: "mvKey",
            text: "Moving in needs the Plex sign-in",
            sub:
              M.scene === "other"
                ? "Sign in with the account that owns the server"
                : "It ended, and the move waits for it",
            href: at,
          },
        ];
      if (M.scene === "waiting")
        return [
          {
            kind: "trouble",
            icon: "offline",
            text: "Moving in is waiting for Plex",
            sub: `Plex isn't answering at ${PLEX.address}`,
            href: at,
          },
        ];
      return [];
    },
    task: () =>
      running()
        ? {
            id: "mv",
            kind: "Moving in from Plex",
            subject: `${RUN[M.at].name}, step ${M.at + 1} of ${RUN.length}`,
            count: [M.at, RUN.length],
            link: at,
          }
        : null,
  };
  // Home: the move in the one status strip above the rows (states.js), with
  // the first scan it waits on as its progress; waiting, the reason and the
  // one thing to do.
  renderHooks.push((parts) => {
    if (!running() || (parts[0] && parts[0] !== "home") || !["normal", "filling"].includes(mock.state)) return;
    if (view.querySelector(".home-strip[data-move]") || !window.boshHomeStrip) return;
    const scanStrip = view.querySelector(".home-strip");
    const me = PEOPLE.find((p) => p.name === mock.profile.name);
    const icons = window.boshStripPaths;
    let html = "";
    if (mock.admin) {
      const waiting = M.scene === "waiting",
        signin = M.scene === "signin" || M.scene === "other";
      const step = RUN[M.at].name;
      html = window.boshHomeStrip({
        icon: waiting ? icons.offline : signin ? A.P.mvKey : A.P.mvMove,
        lead: "Moving in from Plex",
        kind: waiting || signin ? "attention is-move" : "move",
        parts: waiting
          ? ['<span class="home-strip-meta">Waiting for Plex to answer. Bosh asks again every minute.</span>']
          : signin
            ? [
                `<span class="home-strip-meta">${M.scene === "other" ? "This Plex account doesn't own the server. Sign in with the one that does to carry on." : "Your Plex sign-in ended. Sign in again to carry on."}</span>`,
              ]
            : [
                `<span class="home-strip-step"><span class="home-strip-step-name">${step.charAt(0).toLowerCase() + step.slice(1)} </span><span class="home-strip-paren">(</span>step ${M.at + 1} of ${RUN.length}<span class="home-strip-paren">)</span></span>`,
                scanStrip?.querySelector("[data-strip-scan]") && window.boshScanStrip ? window.boshScanStrip(true) : "",
              ],
        go: signin ? { href: at, text: "Sign in with Plex", primary: true } : { href: at, text: "See how it's going" },
      });
    } else if (me && coming().includes(me) && M.at <= 4) {
      // Someone whose Plex history is on its way: what they'll see, in their words.
      html = window.boshHomeStrip({
        kind: "quiet",
        icon: A.P.mvMove,
        lead: "What you watched on Plex is on its way.",
        parts: [
          '<span class="home-strip-meta">It shows up here as it comes over.</span>',
          scanStrip?.querySelector("[data-strip-scan]") && window.boshScanStrip ? window.boshScanStrip(true) : "",
        ],
      });
    }
    if (!html) return;
    // One strip, never two: the move's takes the scan's place.
    if (scanStrip) scanStrip.outerHTML = html;
    else (view.querySelector("h1.sr-only") || view.firstElementChild)?.insertAdjacentHTML("afterend", html);
  });

  /* ---------- The mock's controls ---------- */

  const group = addMock(
    "Moving in (phase 1c)",
    `
    <a href="${at}">Moving in: before anything</a>
    <a href="${at}/connect">Signing in: waiting for Plex's window</a>
    <a href="${at}/connect/token">Signing in with an address and token</a>
    <a href="${at}/connect/refused">… the token refused</a>
    <a href="${at}/connect/unreachable">… Plex out of reach</a>
    <label>Plex's answer <select id="mv-mock-signin"><option value="works">Signs in</option><option value="refused">Refuses the token</option><option value="unreachable">Out of reach</option><option value="none">Owns no server</option><option value="other">Doesn't own the move's server</option></select></label>
    <a href="${at}/server" data-mv-mock="planning">Choose the server</a>
    <a href="${at}/plan/libraries" data-mv-mock="looking">Looking through Plex</a>
    <a href="${at}/plan/libraries" data-mv-mock="planning">What's on it: libraries</a>
    <a href="${at}/plan/people" data-mv-mock="planning">People</a>
    <a href="${at}/plan/bring" data-mv-mock="planning">What to bring</a>
    <a href="${at}/plan/check" data-mv-mock="planning">Check, then move in</a>
    <a href="${at}/plan/check" data-mv-mock="forgot">… the Plex sign-in ended while choosing</a>
    <label>The move <select id="mv-mock-run"><option value="going">Running</option><option value="waiting">Waiting for Plex</option><option value="signin">Needs the sign-in</option><option value="other">Signed in to another account</option><option value="declined">Another account, the owner signed in too</option><option value="stopped">Stopped</option></select></label>
    <label>On step <select id="mv-mock-at">${RUN.map((s, i) => `<option value="${i}"${i === 4 ? " selected" : ""}>${i + 1}. ${s.name}</option>`).join("")}</select></label>
    <a href="${at}" data-mv-mock="running">The move under way</a>
    <a href="#home" data-mv-mock="running">Home while it runs</a>
    <a href="#activity/tasks" data-mv-mock="running">Activity → Tasks while it runs</a>
    <a href="${at}" data-mv-mock="done-problems">Moved in, but for a few things</a>
    <a href="${at}" data-mv-mock="done-clean">Moved in</a>
    <a href="${at}/report" data-mv-mock="done-problems">What came over (the report)</a>
    <a href="${at}" data-mv-mock="done-again">Caught up (moved in again)</a>
    <a href="${at}/plan/check" data-mv-mock="again">Moving in again: what's new</a>
    <button type="button" class="mock-button" data-mv-reset>Start over</button>`,
  );
  group.querySelector("#mv-mock-signin").onchange = (e) => {
    M.signin = e.target.value;
    save();
  };
  group.querySelector("#mv-mock-run").onchange = (e) => {
    Object.assign(M, { state: "running", scene: e.target.value });
    save();
    if (location.hash.startsWith(at) || location.hash === "#home") route();
  };
  group.querySelector("#mv-mock-at").onchange = (e) => {
    Object.assign(M, { state: "running", at: Number(e.target.value) });
    save();
    if (location.hash.startsWith(at) || location.hash === "#home") route();
  };
  group.addEventListener("click", (e) => {
    const a = e.target.closest("[data-mv-mock]");
    if (e.target.closest("[data-mv-reset]")) {
      sessionStorage.removeItem("bosh-moving");
      location.hash = at;
      location.reload();
      return;
    }
    if (!a) return;
    mock.confirmed = true;
    const v = a.dataset.mvMock;
    M.catching = false;
    M.resume = false;
    if (v === "planning")
      Object.assign(M, {
        state: "planning",
        looked: true,
        forgot: false,
        again: false,
        signin: M.signin === "none" ? "works" : M.signin,
      });
    if (v === "looking") Object.assign(M, { state: "planning", looked: false, forgot: false, again: false });
    if (v === "forgot") Object.assign(M, { state: "planning", looked: true, forgot: true, again: false });
    if (v === "running")
      Object.assign(M, {
        forgot: false,
        state: "running",
        scene: group.querySelector("#mv-mock-run").value,
        at: Number(group.querySelector("#mv-mock-at").value),
      });
    if (v.startsWith("done"))
      Object.assign(M, {
        forgot: false,
        state: "done",
        done: v === "done-clean" ? "clean" : "problems",
        again: v === "done-again",
      });
    if (v === "again")
      Object.assign(M, { state: "done", done: "clean", looked: true, forgot: false, again: false, catching: true });
    save();
    if (location.hash === a.getAttribute("href")) {
      e.preventDefault();
      route();
    }
  });
})();
