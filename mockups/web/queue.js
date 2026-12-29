// The queue (specs/playback.md → The queue): one per playback session, held by
// the server, so the player, a remote and the cast menu show the same one.
// Loaded after index.html's script and sample.js, before player.js; uses
// their globals (films, shows, devices, casts, selectedDevice, playlists).
//
// A target is 'here' (this browser's player) or a cast device's index. Each
// has Up next (entries added by hand, which play first) and a source (the
// show or playlist it was started from), whose next titles follow.
// Specs are the mockup's play specs: <film-id> or <show-id>/<season>/<episode>.

(() => {
  const Q_ICONS = {
    grip: "M9 6h.01M15 6h.01M9 12h.01M15 12h.01M9 18h.01M15 18h.01",
    up: "M6 15l6-6 6 6",
    down: "M6 9l6 6 6-6",
    remove: "M6.5 6.5l11 11M17.5 6.5l-11 11",
    shuffle:
      "M4 7h2.5c4.5 0 6.5 10 11 10H20M4 17h2.5c1.7 0 3-1.4 4-3.2M13.5 10.2c1-1.8 2.3-3.2 4-3.2H20M17.5 4.5 20 7l-2.5 2.5M17.5 14.5 20 17l-2.5 2.5",
    queue: "M4 6h12M4 11h12M4 16h6M14 13.5v7l6-3.5z",
    next: "M4 6h16M4 11h9M15 14l5 3-5 3z",
    last: "M4 6h16M4 11h16M4 16h9M18 14v6M15 17h6",
    back: "M14.5 6l-6 6 6 6",
    more: "M5 12h.01M12 12h.01M19 12h.01",
  };
  const qIcon = (name, cls = "q-icon") =>
    `<svg class="${cls}" viewBox="0 0 24 24" aria-hidden="true" focusable="false"><path d="${Q_ICONS[name]}"/></svg>`;

  const BQ = (window.boshQueue = {
    lists: { here: [] }, // target → [{ id, spec, by }]
    source: { here: null }, // target → { kind: 'show', id, season, ep } | { kind: 'playlist', id, at } | null
    autoplay: true, // the profile's, on by default
    fromQueue: false, // the player is opening an entry it took from the queue
    seq: 1,
    listeners: new Set(),
    list(t) {
      return (this.lists[t] ||= []);
    },
    changed(t, said) {
      this.listeners.forEach((f) => f(t, said));
    },
    add(t, specs, at) {
      const items = specs.map((spec) => ({ id: "q" + this.seq++, spec }));
      if (at === "next") this.list(t).unshift(...items);
      else this.list(t).push(...items);
      this.changed(t);
      return items;
    },
    remove(t, id) {
      const l = this.list(t),
        i = l.findIndex((e) => e.id === id);
      if (i < 0) return null;
      const [e] = l.splice(i, 1);
      this.changed(t);
      return { e, i };
    },
    move(t, id, step) {
      const l = this.list(t),
        i = l.findIndex((e) => e.id === id),
        j = i + step;
      if (i < 0 || j < 0 || j >= l.length) return false;
      [l[i], l[j]] = [l[j], l[i]];
      this.changed(t);
      return true;
    },
    place(t, id, before) {
      const l = this.list(t),
        i = l.findIndex((e) => e.id === id);
      if (i < 0) return;
      const [e] = l.splice(i, 1);
      const j = before ? l.findIndex((x) => x.id === before) : -1;
      if (j < 0) l.push(e);
      else l.splice(j, 0, e);
      this.changed(t);
    },
    clear(t) {
      const was = this.list(t).splice(0);
      this.changed(t);
      return was;
    },
    shuffle(t) {
      const l = this.list(t),
        was = l.slice();
      for (let i = l.length - 1; i > 0; i--) {
        const j = Math.floor(Math.random() * (i + 1));
        [l[i], l[j]] = [l[j], l[i]];
      }
      this.changed(t);
      return was;
    },
    // Takes the first entry to play it: it leaves Up next.
    take(t) {
      const e = this.list(t).shift();
      if (e) this.changed(t);
      return e;
    },
    // What a target plays now, for the More menu's wording: this browser's
    // player, else the device Play goes to while it plays something.
    target() {
      if (window.boshPlayingHere?.()) return "here";
      // A Live TV channel has no queue (live.js), playing or stopped.
      const key = castKey(selectedDevice);
      return key !== null && !casts.get(key).live ? key : null;
    },
    forget(t) {
      delete this.lists[t];
      delete this.source[t];
    },
    where(t) {
      return t === "here" || castHere(t) ? "here" : `on ${castName(t)}`;
    },
    // A target's source, from the title it started with.
    started(t, spec, keep) {
      // Extras play on their own: they leave the queue and its source as they are.
      if (/\/extra-/.test(spec)) return;
      // An entry played from the queue keeps the source; one of the source's
      // own titles moves it on past that title.
      if (keep) {
        const [id, season, ep] = spec.split("/"),
          src = this.source[t];
        if (src?.kind === "show" && src.id === id && /^\d+$/.test(season || ""))
          Object.assign(src, { season: Number(season), ep: Number(ep) });
        if (src?.kind === "playlist" && playlists.find((p) => p.id === src.id)?.items.includes(id)) src.at = id;
        this.changed(t);
        return;
      }
      const [id, season, ep] = spec.split("/");
      const pl = (spec.match(/\/pl-([\w-]+)/) || [])[1];
      if (shows.some((s) => s.id === id) && /^\d+$/.test(season || ""))
        this.source[t] = { kind: "show", id, season: Number(season), ep: Number(ep) };
      else if (pl) this.source[t] = { kind: "playlist", id: pl, at: id };
      else this.source[t] = null;
      this.changed(t);
    },
    // What plays in a browser moves to a device with its queue.
    moveTo(from, to) {
      this.lists[to] = this.list(from).splice(0);
      this.source[to] = this.source[from] || null;
      this.source[from] = null;
      this.changed(from);
      this.changed(to);
    },
    sourceName(t) {
      const s = this.source[t];
      if (!s) return "";
      if (s.kind === "show") return shows.find((x) => x.id === s.id)?.title || "";
      return playlists.find((p) => p.id === s.id)?.name || "";
    },
    // The source's next titles after the last of them played, skipping any
    // already in Up next.
    sourceNext(t, n = 3) {
      const s = this.source[t];
      if (!s) return [];
      const queued = new Set(this.list(t).map((e) => e.spec.replace(/\/(start|resume)$/, "")));
      let out = [];
      if (s.kind === "show") {
        const show = shows.find((x) => x.id === s.id);
        if (!show) return [];
        // From a special, the specials that follow it; else the show's own run.
        const all =
          Number(s.season) === 0
            ? (show.seasons.find((x) => x.number === 0)?.episodes || []).map((ep) => ({
                season: 0,
                ep,
                state: episodeState(show, 0, ep),
              }))
            : showEpisodes(show);
        const i = all.findIndex((e) => e.season === Number(s.season) && e.ep[0] === Number(s.ep));
        if (i < 0) return [];
        out = all
          .slice(i + 1)
          .filter((e) => e.state.kind !== "upcoming" && !e.ep[6]?.missing && !e.ep[6]?.withPrev)
          .map((e) => `${show.id}/${e.season}/${e.ep[0]}`);
      } else {
        const pl = playlists.find((p) => p.id === s.id);
        if (!pl) return [];
        out = pl.items.slice(pl.items.indexOf(s.at) + 1).map((id) => `${id}/start/pl-${pl.id}`);
      }
      return out.filter((spec) => !queued.has(spec.replace(/\/start\/pl-.*$/, ""))).slice(0, n);
    },
    // What plays next: Up next's first, else the source's next.
    upcoming(t) {
      const e = this.list(t)[0];
      if (e) return { ...this.info(e.spec), entry: e, from: "In your queue" };
      const spec = this.sourceNext(t, 1)[0];
      if (!spec) return null;
      return { ...this.info(spec), from: `Next in ${this.sourceName(t)}` };
    },
    info(spec) {
      const [id, season, number] = spec.split("/");
      const film = films.find((f) => f[0] === id);
      if (film) {
        const m = filmCredits[id]?.minutes || 110;
        return {
          kind: "film",
          title: film[1],
          line: `${film[2]} · ${Math.floor(m / 60)}h ${m % 60}m`,
          frame: `stills/${id.replace("film-", "")}.jpg`,
          fallback: `${id}.jpg`,
          route: `#play/${spec.includes("/") ? spec : id + "/start"}`,
          minutes: m,
        };
      }
      const show = shows.find((s) => s.id === id);
      if (!show) return { kind: "film", title: id, line: "", route: `#play/${spec}` };
      const s = show.seasons.find((x) => x.number === Number(season)),
        ep = s?.episodes.find((e) => e[0] === Number(number)) || s?.episodes[0];
      // A show's extra (<show>/extra-<n>): never queued, only ever what plays now.
      if (!ep)
        return { kind: "extra", title: show.title, line: "Extra", frame: show.backdrop?.src, route: `#play/${spec}` };
      return {
        kind: "episode",
        title: show.title,
        line: `${epCode(show, Number(season), ep)} · ${titleOfEpisode(show, Number(season), ep)}`,
        frame: ep[5] || show.backdrop?.src,
        fallback: show.backdrop?.src,
        route: `#play/${id}/${season}/${ep[0]}/start`,
        minutes: runtimeOf(show, Number(season), ep),
      };
    },
  });

  // ---- The queue's view: the player's panel and the cast menu draw the same
  // sections, each in its own surface's colors (player.css, queue.css).
  const esc = (s) => escapeText(String(s));
  function art(info) {
    return `<span class="q-art">${info.frame ? `<img src="${esc(info.frame)}" alt="" loading="lazy" onerror="this.onerror=null;${info.fallback ? `this.src='${esc(info.fallback)}'` : "this.remove()"}">` : ""}</span>`;
  }
  function row(t, e, i, n) {
    const info = BQ.info(e.spec),
      name = esc(info.kind === "episode" ? `${info.title}, ${info.line}` : info.title);
    return `<li class="q-row" data-entry="${e.id}" draggable="true">
    <span class="q-grip" aria-hidden="true" title="Drag to move">${qIcon("grip")}</span>
    <button type="button" class="q-main" data-q="play" aria-label="Play now: ${name}">${art(info)}<span class="q-text"><strong>${esc(info.title)}</strong><small>${esc(info.line)}</small>${e.by ? `<small class="q-by">Added on ${esc(e.by)}</small>` : ""}</span></button>
    <span class="q-actions">
      <button type="button" class="q-btn" data-q="up" aria-label="Move ${name} up" title="Move up"${i === 0 ? ' aria-disabled="true"' : ""}>${qIcon("up")}</button>
      <button type="button" class="q-btn" data-q="down" aria-label="Move ${name} down" title="Move down"${i === n - 1 ? ' aria-disabled="true"' : ""}>${qIcon("down")}</button>
      <button type="button" class="q-btn" data-q="remove" aria-label="Remove ${name} from the queue" title="Remove">${qIcon("remove")}</button>
    </span></li>`;
  }
  function sourceRow(spec) {
    const info = BQ.info(spec);
    return `<li class="q-row is-source">${art(info)}<span class="q-text"><strong>${esc(info.kind === "episode" ? info.line : info.title)}</strong><small>${info.minutes ? `${info.minutes >= 60 ? `${Math.floor(info.minutes / 60)}h ${info.minutes % 60}m` : `${info.minutes} min`}` : ""}</small></span></li>`;
  }
  // now: { spec, left } for what plays; ids keep headings unique per surface.
  BQ.body = (t, now, pre) => {
    const l = BQ.list(t),
      src = BQ.sourceNext(t),
      name = BQ.sourceName(t);
    const nowInfo = now ? BQ.info(now.spec) : null;
    const nowRow = nowInfo
      ? `<section class="q-section" aria-labelledby="${pre}-now"><h3 id="${pre}-now">Now playing</h3>
    <div class="q-row is-now" tabindex="-1">${art(nowInfo)}<span class="q-text"><strong>${esc(nowInfo.title)}</strong><small>${esc(nowInfo.kind === "episode" ? nowInfo.line : now.left || nowInfo.line)}${nowInfo.kind === "episode" && now.left ? ` · ${esc(now.left)}` : ""}</small></span>${window.playlistMenuItems && !/\/extra-/.test(now.spec) ? `<button type="button" class="q-btn q-keep" data-pl-pick="${esc(now.spec.replace(/\/(start|resume)(\/.*)?$/, ""))}" aria-label="Add ${esc(nowInfo.title)} to a playlist" title="Add to a playlist"><svg class="q-icon" viewBox="0 0 24 24" aria-hidden="true" focusable="false"><path d="M3 5h14 M3 10h14 M3 15h8 M17 13v8 M13 17h8"/></svg></button>` : ""}</div></section>`
      : "";

    const empty = !l.length && !src.length;
    const upNext = l.length
      ? `<ol class="q-list" aria-labelledby="${pre}-next">${l.map((e, i) => row(t, e, i, l.length)).join("")}</ol>`
      : `<div class="q-empty"><span class="q-chip">${qIcon("queue")}</span><div><p class="q-empty-title">${empty ? "Nothing’s next" : "Nothing added yet"}</p>
       <p>${empty ? `When ${esc(nowInfo ? nowInfo.title : "this")} ends, playing stops. ` : ""}To add a film or episode, choose Add to queue in its page’s More.</p></div></div>`;
    const head = `<div class="q-head"><h3 id="${pre}-next" tabindex="-1">Up next${l.length ? ` <span class="q-count">${l.length}</span>` : ""}</h3>
    ${l.length > 1 ? `<button type="button" class="q-link" data-q="shuffle">${qIcon("shuffle")}Shuffle</button>` : ""}${l.length ? `<button type="button" class="q-link" data-q="clear">Clear</button>` : ""}${l.length > 1 ? `<button type="button" class="q-link" data-q-save>Save as a playlist</button>` : ""}</div>`;

    const source = src.length
      ? `<section class="q-section" aria-labelledby="${pre}-src"><h3 id="${pre}-src">Next in ${esc(name)}</h3>
    <ol class="q-list is-source">${src.map(sourceRow).join("")}</ol>${now?.alone ? "" : `<p class="q-hint">${l.length ? "These play in order once Up next is done." : "These play in order."}</p>`}</section>`
      : "";
    // An extra plays on its own: one hint, after both lists, says they wait.
    const wait =
      now?.alone && (l.length || src.length)
        ? '<p class="q-hint">Nothing plays after an extra: these wait for the next title you play.</p>'
        : "";
    return `${nowRow}<section class="q-section" aria-labelledby="${pre}-next">${head}${upNext}</section>${source}${wait}`;
  };
  BQ.autoplaySwitch = (
    pre,
  ) => `<div class="q-foot"><label class="q-switch" for="${pre}-auto"><input type="checkbox" role="switch" id="${pre}-auto" data-q-autoplay${BQ.autoplay ? " checked" : ""} aria-describedby="${pre}-auto-hint"><span class="q-track" aria-hidden="true"></span><span>Autoplay</span></label>
  <p class="q-hint" id="${pre}-auto-hint">${BQ.autoplay ? "The next one plays after a 10-second count. For your profile, on every device." : "Off: when one ends, the next waits for you. For your profile, on every device."}</p></div>`;
  BQ.icon = qIcon;

  // ---- Changing it: one handler for every view. A view tells it its target
  // with data-q-target, and gets a message to say back (with Undo).
  let undo = null;
  document.addEventListener("click", (e) => {
    const b = e.target.closest("[data-q]");
    if (!b) return;
    const host = b.closest("[data-q-target]");
    if (!host) return;
    // Any touch counts against Still watching? (player.js).
    if (e.isTrusted && host.dataset.qTarget === "here") BQ.autoRun = 0;
    const t = host.dataset.qTarget === "here" ? "here" : Number(host.dataset.qTarget);
    const rowEl = b.closest("[data-entry]"),
      id = rowEl?.dataset.entry;
    const act = b.dataset.q;
    if (b.getAttribute("aria-disabled") === "true") return;
    e.preventDefault();
    if (act === "up" || act === "down") {
      BQ.move(t, id, act === "up" ? -1 : 1);
      host.dispatchEvent(
        new CustomEvent("queue-said", {
          detail: { focus: `[data-entry="${id}"] [data-q="${act}"]`, say: `Moved ${act}.` },
        }),
      );
      return;
    }
    if (act === "remove") {
      const r = BQ.remove(t, id);
      if (!r) return;
      const info = BQ.info(r.e.spec),
        l = BQ.list(t);
      undo = () => {
        BQ.list(t).splice(r.i, 0, r.e);
        BQ.changed(t);
      };
      const next = l[r.i] || l[r.i - 1];
      host.dispatchEvent(
        new CustomEvent("queue-said", {
          detail: {
            focus: next ? `[data-entry="${next.id}"] .q-main` : ".q-head h3",
            note: `Removed ${info.kind === "episode" ? info.line : info.title}.`,
            undo: true,
          },
        }),
      );
      return;
    }
    if (act === "clear") {
      const was = BQ.clear(t);
      undo = () => {
        BQ.list(t).push(...was);
        BQ.changed(t);
      };
      host.dispatchEvent(
        new CustomEvent("queue-said", { detail: { focus: ".q-head h3", note: "Up next is clear.", undo: true } }),
      );
      return;
    }
    if (act === "shuffle") {
      const was = BQ.shuffle(t);
      undo = () => {
        // The order before, for the entries still here; any added since stay last.
        const l = BQ.list(t),
          byId = new Map(l.map((x) => [x.id, x])),
          wasIds = new Set(was.map((x) => x.id));
        const before = was.filter((x) => byId.has(x.id)).map((x) => byId.get(x.id)),
          since = l.filter((x) => !wasIds.has(x.id));
        l.splice(0, Infinity, ...before, ...since);
        BQ.changed(t);
      };
      host.dispatchEvent(
        new CustomEvent("queue-said", {
          detail: { focus: '[data-q="shuffle"]', note: "Up next is shuffled.", undo: true },
        }),
      );
      return;
    }
    if (act === "undo" && undo) {
      const u = undo;
      undo = null;
      u();
      host.dispatchEvent(new CustomEvent("queue-said", { detail: { focus: ".q-head h3", say: "Undone." } }));
      return;
    }
    if (act === "play") host.dispatchEvent(new CustomEvent("queue-play", { detail: { id } }));
  });
  document.addEventListener("change", (e) => {
    if (!e.target.matches?.("[data-q-autoplay]")) return;
    BQ.autoplay = e.target.checked;
    document.querySelectorAll("[data-q-autoplay]").forEach((x) => {
      if (x !== e.target) x.checked = BQ.autoplay;
    });
    const hint = document.getElementById(e.target.getAttribute("aria-describedby"));
    if (hint)
      hint.textContent = BQ.autoplay
        ? "The next one plays after a 10-second count. For your profile, on every device."
        : "Off: when one ends, the next waits for you. For your profile, on every device.";
    BQ.changed("here", "autoplay");
  });
  // Dragging by the row, for a pointer; the buttons stay for keys and the remote.
  let dragging = null,
    dragHome = null;
  document.addEventListener("dragstart", (e) => {
    const r = e.target.closest?.(".q-row[data-entry]");
    if (!r) return;
    dragging = r;
    dragHome = r.nextSibling;
    r.classList.add("is-dragging");
    e.dataTransfer.effectAllowed = "move";
    try {
      e.dataTransfer.setData("text/plain", r.dataset.entry);
    } catch {}
  });
  document.addEventListener("dragover", (e) => {
    if (!dragging?.isConnected || e.target.closest?.(".q-list") !== dragging.parentElement) return;
    e.preventDefault(); // anywhere in its own list, the row can be let go
    const over = e.target.closest(".q-row[data-entry]");
    if (!over || over === dragging) return;
    const r = over.getBoundingClientRect();
    over.parentElement.insertBefore(dragging, e.clientY < r.top + r.height / 2 ? over : over.nextSibling);
  });
  document.addEventListener("drop", (e) => {
    if (dragging && e.target.closest?.(".q-list")) e.preventDefault();
  });
  document.addEventListener("dragend", (e) => {
    if (!dragging) return;
    const r = dragging;
    dragging = null;
    r.classList.remove("is-dragging");
    // Escape, or a drop outside the list: the row goes back where it was.
    if (e.dataTransfer?.dropEffect === "none") {
      r.parentElement?.insertBefore(r, dragHome);
      return;
    }
    const host = r.closest("[data-q-target]");
    if (!host) return;
    const t = host.dataset.qTarget === "here" ? "here" : Number(host.dataset.qTarget);
    BQ.place(t, r.dataset.entry, r.nextElementSibling?.dataset.entry);
    host.dispatchEvent(
      new CustomEvent("queue-said", { detail: { focus: `[data-entry="${r.dataset.entry}"] .q-main`, say: "Moved." } }),
    );
  });

  // ---- A title's page: Play next and Add to queue, first in More, while
  // something plays where Play goes. A show's add its next episode.
  window.queueMenuItems = (spec) => {
    const t = BQ.target();
    if (t === null || !spec) return "";
    const l = BQ.list(t),
      now = t === "here" ? BQ.info(window.boshPlayingHere()).title : casts.get(t)?.title[1];
    const where = esc(BQ.where(t));
    return `<button type="button" data-queue-add="next" data-spec="${esc(spec)}">${qIcon("next", "")}<span>Play next<small>After ${esc(now || "what’s playing")} ${where}</small></span></button>
  <button type="button" data-queue-add="last" data-spec="${esc(spec)}">${qIcon("last", "")}<span>Add to queue<small>${l.length ? `After ${l.length} more ${where}` : `Up next ${where}`}</small></span></button><hr>`;
  };
  // An episode's row: its own More (⋯), only while there's a queue to take it.
  window.queueRowMenu = (spec, label) =>
    BQ.target() === null
      ? ""
      : `<button type="button" class="ep-more" data-ep-queue="${esc(spec)}" aria-label="More for ${esc(label)}" title="More">${qIcon("more", "icon")}</button>`;
  function epMenu() {
    let m = document.getElementById("ep-queue-menu");
    if (!m) {
      m = document.createElement("div");
      m.className = "flyout more-menu ep-queue-menu";
      m.id = "ep-queue-menu";
      m.popover = "auto";
      document.body.append(m);
      m.addEventListener("toggle", (ev) => {
        if (ev.newState === "closed" && (!document.activeElement || document.activeElement === document.body))
          epTrigger?.focus();
      });
    }
    return m;
  }
  let epTrigger = null;
  document.addEventListener("click", (e) => {
    if (e.target.closest("[data-ep-done]")) {
      document.getElementById("ep-queue-menu")?.hidePopover();
      return;
    }
    const trig = e.target.closest("[data-ep-queue]");
    // Playing stopped since the page was drawn: draw it again, without them.
    if ((trig || e.target.closest("[data-queue-add]")) && BQ.target() === null) {
      e.target.closest("[popover]")?.hidePopover();
      rerenderWork(
        typeof selectedDevice === "number" && casts.get(selectedDevice)?.live && !casts.get(selectedDevice).stopped
          ? `${devices[selectedDevice][0]} is playing Live TV, which has no queue.`
          : "Nothing’s playing now, so there’s no queue to add to.",
      );
      return;
    }
    if (trig) {
      const m = epMenu();
      epTrigger = trig;
      m.setAttribute("aria-label", trig.getAttribute("aria-label"));
      m.innerHTML = `<div class="menu-top"><h2>${esc(trig.getAttribute("aria-label").replace("More for ", ""))}</h2><button type="button" class="menu-done" data-ep-done>Done</button></div>${window.queueMenuItems(trig.dataset.epQueue).replace(/<hr>$/, "")}`;
      m.showPopover();
      if (!matchMedia("(max-width:680px)").matches) {
        const r = trig.getBoundingClientRect(),
          w = m.offsetWidth,
          h = m.offsetHeight;
        m.style.inset = "auto";
        m.style.left = Math.max(12, Math.min(r.right - w, innerWidth - w - 12)) + "px";
        m.style.top = (r.bottom + 8 + h < innerHeight ? r.bottom + 8 : Math.max(12, r.top - 8 - h)) + "px";
      } else m.style.cssText = "";
      // After the menus' own focusing (admin.js), which would take the first button: Done, on phones.
      setTimeout(() => m.querySelector("[data-queue-add]")?.focus(), 30);
      return;
    }
    const add = e.target.closest("[data-queue-add]");
    if (!add) return;
    const t = BQ.target();
    if (t === null) return;
    const [item] = BQ.add(t, [add.dataset.spec], add.dataset.queueAdd);
    const info = BQ.info(add.dataset.spec),
      what = info.kind === "episode" ? `${info.line.split(" · ")[0]}` : info.title;
    e.target.closest("[popover]")?.hidePopover();
    const focusSel =
      epTrigger && add.closest("#ep-queue-menu") ? `[data-ep-queue="${CSS.escape(add.dataset.spec)}"]` : ".sheet-more";
    rerenderWork(
      `${what} ${add.dataset.queueAdd === "next" ? "plays next" : "is in the queue"} ${BQ.where(t)}.`,
      focusSel,
      () => BQ.remove(t, item.id),
    );
  });

  // ---- The cast menu: what's next on each device, and its queue, in the menu.
  const picker = document.getElementById("device-picker");
  let castQueueOpen = null;
  window.queueCastLine = (i) => {
    const up = BQ.upcoming(i),
      more = Math.max(0, BQ.list(i).length - (BQ.list(i).length ? 1 : 0));
    const what = up ? `Next: ${esc(up.kind === "episode" ? up.line : up.title)}` : "Nothing next";
    // The count keeps its room; the title gives way.
    return `<button type="button" class="cast-next" data-cast-queue="${i}" aria-label="Queue on ${esc(castName(i))}: ${what}${more ? `, ${more} more` : ""}">${qIcon("queue", "")}<span>${what}</span>${more ? `<small class="cast-next-more">${more} more</small>` : ""}${qIcon("down", "cast-next-go")}</button>`;
  };
  // The head of a page inside the Casting menu: the queue's, and a device group's (groups.js).
  const castHead = (id, title, back, backLabel) =>
    `<div class="cq-head"><button type="button" class="cq-back" ${back} aria-label="${backLabel}">${qIcon("back", "")}</button><h2 id="${id}">${esc(title)}</h2><button type="button" class="dp-done" popovertarget="device-picker" popovertargetaction="hide">Done</button></div>`;
  window.castHead = castHead;
  function drawCastQueue(focus, note) {
    const i = castQueueOpen,
      c = casts.get(i);
    let v = picker.querySelector(".cast-queue");
    if (!v) {
      v = document.createElement("div");
      v.className = "cast-queue";
      picker.append(v);
      v.addEventListener("queue-said", (ev) => drawCastQueue(ev.detail.focus, ev.detail));
      v.addEventListener("queue-play", (ev) => {
        const e = BQ.list(i).find((x) => x.id === ev.detail.id);
        if (!e) return;
        BQ.remove(i, e.id);
        c.title = titleOf(e.spec);
        c.spec = e.spec;
        c.paused = false;
        BQ.started(i, e.spec, true);
        updateDevices();
        drawCastQueue(".q-row.is-now", { say: `Playing ${c.title[1]} on ${castName(i)}.` });
      });
    }
    if (!c) {
      closeCastQueue();
      return;
    }
    v.dataset.qTarget = i;
    v.innerHTML = `${castHead("cq-title", `Queue on ${castName(i)}`, "data-cast-queue-back", "Back to Casting")}
    ${note?.note ? `<p class="q-note">${esc(note.note)}${note.undo ? ` <button type="button" class="q-link" data-q="undo">Undo</button>` : ""}</p>` : ""}
    <div class="cq-body">${BQ.body(i, { spec: c.spec || c.title[0], left: c.paused ? "Paused" : "Playing", alone: /\/extra-/.test(c.spec || "") }, "cq")}</div>`;
    v.setAttribute("aria-labelledby", "cq-title");
    picker.classList.add("showing-queue");
    const say = note?.say || note?.note;
    if (say) {
      const s = document.getElementById("work-status");
      s.textContent = "";
      setTimeout(() => {
        s.textContent = say;
      }, 60);
    }
    (v.querySelector(focus || ".cq-back") || v.querySelector(".cq-back")).focus();
  }
  function closeCastQueue() {
    const i = castQueueOpen;
    castQueueOpen = null;
    picker.classList.remove("showing-queue");
    picker.querySelector(".cast-queue")?.remove();
    if (i !== null) picker.querySelector(`[data-cast-queue="${i}"]`)?.focus();
  }
  picker.addEventListener(
    "click",
    (e) => {
      const open = e.target.closest("[data-cast-queue]");
      if (open) {
        e.stopPropagation();
        castQueueOpen = Number(open.dataset.castQueue);
        drawCastQueue();
        return;
      }
      if (e.target.closest("[data-cast-queue-back]")) {
        e.stopPropagation();
        closeCastQueue();
      }
    },
    true,
  );
  picker.addEventListener("keydown", (e) => {
    if (e.key === "Escape" && castQueueOpen !== null) {
      e.preventDefault();
      e.stopPropagation();
      closeCastQueue();
    }
  });
  picker.addEventListener("toggle", (e) => {
    if (e.newState === "closed" && castQueueOpen !== null) {
      castQueueOpen = null;
      picker.classList.remove("showing-queue");
      picker.querySelector(".cast-queue")?.remove();
    }
  });
  BQ.listeners.add((t) => {
    if (typeof t === "number") updateDevices();
  });

  // ---- The mockup's controls ---------------------------------------------------
  const sampleHere = () => {
    const ted = shows.find((s) => s.id === "show-ted-lasso"),
      tedNext = ted && showSummary(ted).next;
    BQ.lists.here = [];
    BQ.add("here", ["film-1880810604"], "last");
    if (tedNext) BQ.add("here", [`${ted.id}/${tedNext.season}/${tedNext.ep[0]}`], "last");
    const [last] = BQ.add("here", ["film-6800063149"], "last");
    last.by = devices[2][0];
  };
  BQ.sample = sampleHere;
  window.queueCastSample = (withQueue = true) => {
    const i = 1;
    casts.set(i, { title: titleOf("show-slow-horses/5/4"), spec: "show-slow-horses/5/4", paused: false });
    BQ.source[i] = { kind: "show", id: "show-slow-horses", season: 5, ep: 4 };
    BQ.lists[i] = [];
    if (withQueue) {
      BQ.add(i, ["film-6825120884", "film-1880810604"], "last");
    }
    selectedDevice = i;
    updateDevices();
  };
  const ep = "show-slow-horses/5/4";
  addMock(
    "Queue",
    [
      ["Player: the queue", `#play/${ep}/resume/state-queue`],
      ["Player: nothing next", `#play/film-6808370288/start/state-queue-empty`],
      ["Player: nothing added, the show follows", `#play/${ep}/resume/state-queue-source`],
      ["Up next from the queue", `#play/${ep}/resume/state-queue-credits`],
      ["Up next, autoplay off", `#play/${ep}/resume/state-autoplay-off`],
      ["Still watching?", `#play/${ep}/resume/state-still-watching`],
      ["A queue kept from earlier", `#play/${ep}/resume/state-queue-kept`],
      ["A film’s More: Play next, Add to queue", `#play/${ep}/resume/state-browse-film`],
      ["A show’s episodes, each with More", `#play/${ep}/resume/state-browse-show`],
    ]
      .map(([l, h]) => `<a href="${h}">${l}</a>`)
      .join("") +
      '<hr><a href="#home" data-mock-cast-queue>Casting: Kitchen TV’s queue</a><a href="#home" data-mock-cast-queue="empty">Casting: nothing queued</a><a href="#account/profile">Account → Profile: Autoplay</a>',
  );
  document.addEventListener("click", (e) => {
    const m = e.target.closest("[data-mock-cast-queue]");
    if (!m) return;
    e.preventDefault();
    window.boshStopHere?.();
    queueCastSample(m.dataset.mockCastQueue !== "empty");
    if (location.hash !== "#home") location.hash = "#home";
    setTimeout(() => {
      deviceAnchor = document.querySelector(".device-trigger");
      picker.showPopover();
      castQueueOpen = 1;
      drawCastQueue();
    }, 120);
  });
})();
