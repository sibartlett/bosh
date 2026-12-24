// Settings → Backups (phase 1b): when backups run, where they go, the list
// with each one's size and health, Back up now, the passphrase for the
// server's keys, and restoring: its question, its progress, and the
// restart. Restoring on a new server's first start is on signin.html.
(() => {
  const A = window.boshAdmin;
  const { svg } = A,
    esc = escapeText;
  const view = document.querySelector("main");
  const B = {
    passphrase: "2026-11-02T14:20", // when it was set, or '' when there's none
    time: "3:00 AM",
    folder: "/volume1/docker/bosh/data/backups",
    running: null, // Back up now's stage
    env: "", // the folder set by the server's environment: "" | set | gone (it isn't there)
    failed: true, // whether the sample has a failed night
    upload: "good", // what an uploaded file turns out to be (the mock's switch)
    backups: [
      { id: "b-1124", at: "2026-11-24T03:00", kind: "daily", size: "418 MB", keys: true },
      { id: "b-1123", at: "2026-11-23T03:00", kind: "daily", size: "417 MB", keys: true },
      { id: "b-1123m", at: "2026-11-23T15:12", kind: "move", size: "417 MB", keys: true },
      { id: "b-1122", at: "2026-11-22T03:00", kind: "daily", size: "415 MB", keys: true },
      {
        id: "b-1121",
        at: "2026-11-21T03:00",
        kind: "daily",
        failed: "Couldn't finish: the disk holding the backup folder was full. The next night's worked.",
        fail: true,
      },
      { id: "b-1120", at: "2026-11-20T03:00", kind: "daily", size: "409 MB", keys: true },
      { id: "b-1119", at: "2026-11-19T03:00", kind: "daily", size: "405 MB", keys: true },
      { id: "b-1118", at: "2026-11-18T03:00", kind: "daily", size: "404 MB", keys: true },
      { id: "b-1116", at: "2026-11-16T03:00", kind: "weekly", size: "398 MB", keys: true },
      { id: "b-1110", at: "2026-11-10T22:41", kind: "upgrade", version: "0.1.0", size: "391 MB", keys: true },
      { id: "b-1109", at: "2026-11-09T03:00", kind: "weekly", size: "390 MB", keys: true },
      { id: "b-1102", at: "2026-11-02T03:00", kind: "weekly", size: "377 MB", keys: false },
      { id: "b-1026", at: "2026-10-26T03:00", kind: "weekly", size: "352 MB", keys: false },
    ],
    flash: "",
  };
  const fullDate = new Intl.DateTimeFormat("en-US", { month: "long", day: "numeric" });
  const timeOf = new Intl.DateTimeFormat("en-US", { hour: "numeric", minute: "2-digit" });
  const longWhen = (iso) => `${fullDate.format(new Date(iso))} at ${timeOf.format(new Date(iso))}`;
  const kindName = (b) =>
    b.kind === "daily"
      ? "Daily"
      : b.kind === "weekly"
        ? "Weekly"
        : b.kind === "upgrade"
          ? `Before upgrading from ${b.version}`
          : b.kind === "move"
            ? b.again
              ? "Before catching up with Plex"
              : "Before moving in from Plex"
            : `Made by ${b.by}`;
  const fileName = (b) => `bosh-${b.at.slice(0, 10)}-${b.at.slice(11, 13)}${b.at.slice(14, 16)}.backup`;

  /* ---------- The page ---------- */

  function row(b) {
    const health = b.fail ? `<span class="pill bad">Failed</span>` : `<span class="pill ok">Checked</span>`;
    return `<li class="bk-row${b.fail ? " is-failed" : ""}${b.fresh ? " is-fresh" : ""}" id="${b.id}">
      <span class="bk-when"><strong>${A.cap(A.when(b.at))}${b.at.slice(0, 10) < "2026-11-23" ? `<span class="bk-time">, ${timeOf.format(new Date(b.at))}</span>` : ""}</strong>${b.kind === "daily" || b.kind === "weekly" ? "" : `<small>${esc(kindName(b))}</small>`}</span>
      <span class="bk-health">${health}${b.fail ? "" : `<small class="bk-keys${b.keys ? "" : " none"}">${svg(b.keys ? "key" : "minus")}${b.keys ? "With keys" : "Without keys"}</small>`}</span>
      <span class="bk-size">${b.fail ? "" : esc(b.size)}</span>
      <span class="bk-act">${b.fail ? "" : `<button type="button" class="btn secondary small" data-restore="${b.id}" aria-label="Restore the backup from ${longWhen(b.at)}">Restore…</button>`}</span>
      ${b.fail ? `<p class="bk-why">${svg("alert")}${esc(b.failed)}</p>` : ""}</li>`;
  }
  // A catch-up (Moving in → Move in again) makes its own backup first; Undo uses the latest.
  function syncMove() {
    const has = B.backups.some((b) => b.id === "b-1124m"),
      want = !!window.boshMovingIn?.caughtUp?.();
    if (want && !has)
      B.backups.splice(
        B.backups.findIndex((b) => b.id === "b-1123m"),
        0,
        { id: "b-1124m", at: "2026-11-24T09:02", kind: "move", again: true, size: "419 MB", keys: true },
      );
    if (!want && has)
      B.backups.splice(
        B.backups.findIndex((b) => b.id === "b-1124m"),
        1,
      );
  }
  function page() {
    syncMove();
    const good = B.backups.find((b) => !b.fail);
    const groups = [
      ["Daily", "The last 7 days", (b) => b.kind === "daily" || b.kind === "manual"],
      ["Weekly", "One a week, for 4 weeks", (b) => b.kind === "weekly"],
      ["Before an upgrade", "Kept until the next one", (b) => b.kind === "upgrade"],
      ["Before moving in", "Each kept a month, for undoing that run", (b) => b.kind === "move"],
    ];
    const running = B.running;
    return `${A.areaHead("backups", { extra: `<button type="button" class="btn primary" data-backup-now${running ? ' aria-disabled="true"' : ""}>${running ? svg("busy", "spin") : svg("archive")}${running ? "Backing up…" : "Back up now"}</button>` })}
      ${B.flash ? `<p class="notice done flash" role="status">${svg("check")}<span>${B.flash}</span></p>` : ""}
      <div class="bk-status">
        <p class="bk-last">${svg("shield")}<span><strong>Last good backup ${A.when(good.at)}.</strong> Checked, and it opens on this version. Next: tomorrow at ${esc(B.time)}.</span></p>
        ${running ? `<div class="bk-running" role="status"><p><strong>${esc(running)}</strong></p><progress class="scan-bar" max="3" value="${["Copying the database…", "Adding uploaded pictures and subtitles…", "Checking it opens…"].indexOf(running) + 1}" aria-label="Backing up"></progress></div>` : ""}
      </div>
      ${B.passphrase ? "" : `<div class="notice caution">${svg("key")}<div><p><strong>Backups leave out the server's keys.</strong> Restoring one would mean pairing other servers again, entering connections' secrets again and setting up two-step sign-in again. Set a passphrase and the keys come along, locked with it.</p><button type="button" class="btn secondary" data-pass-set>Set a passphrase…</button></div></div>`}
      <section class="pb-section bk-list-sec" aria-labelledby="bk-list-h">
        <div class="pb-head"><h2 id="bk-list-h" class="adm-sr">Backups to restore</h2><button type="button" class="btn quiet" data-restore-file>${svg("upload")}Restore from a file…</button></div>
        ${groups
          .map(([t, line, f]) => {
            const items = B.backups.filter(f);
            return items.length
              ? `<h3 class="bk-group">${t} <small>${line}</small></h3><ul class="bk-list">${items.map(row).join("")}</ul>`
              : "";
          })
          .join("")}
      </section>
      <section class="pb-section" aria-labelledby="bk-when-h">
        <div class="pb-head"><h2 id="bk-when-h">When</h2><span class="saved-note" id="saved-bk-time" hidden>${svg("check")}Saved</span></div>
        <div class="field bk-time-field"><label for="bk-time">Each day at</label><div class="control"><select id="bk-time">${["12:00 AM", "1:00 AM", "2:00 AM", "3:00 AM", "4:00 AM", "5:00 AM", "6:00 AM", "12:00 PM"].map((t) => `<option${t === B.time ? " selected" : ""}>${t}</option>`).join("")}</select>${svg("down", "chev")}</div><p class="hint">In the server's time zone. Also when Bosh starts, if the last is over a day old, and before an upgrade that changes the database.</p></div>
      </section>
      <section class="pb-section" aria-labelledby="bk-where-h">
        <div class="pb-head"><h2 id="bk-where-h">Where</h2><span class="saved-note" id="saved-bk-where" hidden>${svg("check")}Saved</span></div>
        ${
          B.env
            ? `${B.env === "gone" ? `<div class="notice problem">${svg("alert")}<div><p><strong>Bosh can’t back up to this folder.</strong> The backups folder /backups isn't there. Mount it, or choose another.</p></div></div>` : ""}
        <dl class="facts"><div><dt>Folder on the server</dt><dd class="mono">/backups</dd></div></dl>
        <p class="rp-locked">${svg("lock")}<span>Set by <span class="mono">BOSH_BACKUP_DIR</span> in the server’s environment.</span></p>
        <p class="hint">Each backup is one file, about 420 MB. A NAS share mounted on the server keeps them off its own disk.</p>`
            : `
        <form class="row" id="bk-where-form" novalidate><div class="field grow"><label for="bk-folder">Folder on the server</label><input id="bk-folder" class="mono" value="${esc(B.folder)}" spellcheck="false" aria-describedby="bk-folder-hint"><p class="hint" id="bk-folder-hint">Each backup is one file, about 420 MB; 12 kept take 4.7 GB, and the disk has 812 GB free. A NAS share mounted on the server keeps them off its own disk.</p></div><button class="btn secondary">Save</button></form>`
        }
      </section>
      <section class="pb-section" aria-labelledby="bk-keys-h">
        <div class="pb-head"><h2 id="bk-keys-h">The server's keys</h2>${B.passphrase ? `<span class="pill keys">${svg("key")}In backups</span>` : '<span class="pill">Left out</span>'}</div>
        <p class="area-sub">Two keys make this server itself: its identity, which paired servers know it by, and the secret that locks connections' passwords, two-step sign-in and paired AirPlay devices. Backups carry them only locked with a passphrase you choose.</p>
        ${B.passphrase ? `<dl class="facts"><div><dt>Passphrase</dt><dd>Set ${A.when(B.passphrase)}. Backups since then carry the keys.</dd></div></dl>` : ""}
        <div class="bk-lost"><h3>${svg("alert")}If the passphrase is lost</h3><p>Bosh doesn't keep it, and can't tell it to you. A backup still restores without it, but without its keys: other servers must pair again, connections' secrets be entered again, and everyone set up two-step sign-in again. Libraries, accounts, progress and lists all come back.</p></div>
        <div class="row-actions">${B.passphrase ? `<button type="button" class="btn secondary" data-pass-set>Change the passphrase…</button>` : `<button type="button" class="btn primary" data-pass-set>Set a passphrase…</button>`}</div>
      </section>
      <section class="pb-section" aria-labelledby="bk-not-h">
        <div class="pb-head"><h2 id="bk-not-h">What isn't in a backup</h2></div>
        <ul class="bk-not"><li><strong>Your media.</strong> Bosh only reads it; back it up as you do now.</li><li><strong>Artwork it downloaded, previews and the cache.</strong> Fetched and made again after a restore.</li><li><strong>Recordings.</strong> They stay in their folders. Once Live TV records (phase 3), those folders are listed here to copy yourself.</li></ul>
      </section>`;
  }
  window.boshAreas ||= {};
  window.boshAreas.backups = {
    page,
    restore: (id) => {
      syncMove();
      restoreDialog(B.backups.find((b) => b.id === id));
    },
  };

  /* ---------- Back up now ---------- */

  function backUpNow() {
    const stages = ["Copying the database…", "Adding uploaded pictures and subtitles…", "Checking it opens…"];
    let i = 0;
    const step = () => {
      B.running = stages[i];
      if (location.hash.startsWith("#settings/backups")) route();
      if (i === 0) A.say("Backing up.");
      i++;
      if (i < stages.length) return A.later(step, 900);
      A.later(() => {
        B.running = null;
        B.backups.unshift({
          id: "b-now",
          at: "2026-11-24T10:12",
          kind: "manual",
          by: mock.profile.name,
          size: "419 MB",
          keys: !!B.passphrase,
          fresh: true,
        });
        B.flashAt = "#settings/backups";
        B.flash = `Backed up and checked: <span class="mono">${fileName(B.backups[0])}</span>.`;
        if (location.hash.startsWith("#settings/backups")) {
          route();
          view.querySelector("#b-now [data-restore]")?.focus();
        }
        A.say("Backed up and checked.");
      }, 900);
    };
    step();
  }

  /* ---------- The passphrase ---------- */

  function passphraseDialog() {
    A.openDialog(
      `<h2 id="adm-dialog-title">${B.passphrase ? "Change the passphrase" : "A passphrase for the keys"}</h2>
      <div class="dialog-lede"><p>${B.passphrase ? "Backups from now on use the new one. Older backups still open with the passphrase they were made with, so keep that too, as long as you keep them." : "From the next backup on, the server's keys are in every backup, locked with this."} Bosh doesn't keep it: write it down somewhere safe, apart from the backups.</p></div>
      <form id="pass-form" class="dialog-form" novalidate>
        <div class="field"><label for="pass-a">Passphrase</label><div class="control"><input id="pass-a" type="password" class="has-toggle" autocomplete="new-password" aria-describedby="pass-hint"><button type="button" class="reveal" aria-pressed="false" aria-controls="pass-a">Show</button></div><p class="hint" id="pass-hint">At least 12 characters. A few words you'll remember works well.</p></div>
        <div class="field"><label for="pass-b">The same again</label><div class="control"><input id="pass-b" type="password" autocomplete="new-password"></div></div>
        <div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button><button class="btn primary">${B.passphrase ? "Use the new passphrase" : "Set the passphrase"}</button></div></form>`,
      false,
    );
    const D = A.dialogEl();
    A.editing();
    D.querySelector("#pass-a").focus();
    D.querySelector("#pass-form").onsubmit = (ev) => {
      ev.preventDefault();
      D.querySelectorAll(".field-error").forEach((x) => x.remove());
      const a = D.querySelector("#pass-a"),
        b = D.querySelector("#pass-b");
      const bad = (i, m) => {
        i.setAttribute("aria-invalid", "true");
        i.closest(".field").insertAdjacentHTML(
          "beforeend",
          `<p class="field-error" role="alert">${svg("alert")}${m}</p>`,
        );
        i.focus();
      };
      if (a.value.length < 12) return bad(a, "Use at least 12 characters.");
      if (a.value !== b.value) return bad(b, "The two don't match.");
      A.closeDialog();
      B.passphrase = "2026-11-24T10:15";
      B.flash = "Passphrase set. The next backup carries the keys.";
      B.flashAt = "#settings/backups";
      route();
      view.querySelector("h1").focus();
    };
  }

  /* ---------- Restoring ---------- */

  // The question: what the backup is, its passphrase, and what's replaced.
  function restoreDialog(b, stage = "checking", err = "") {
    const since = longWhen(b.at);
    const check =
      stage === "checking"
        ? `<p class="rs-checking" role="status">${svg("busy", "spin")}Checking the backup…</p>`
        : `<dl class="facts rs-facts"><div><dt>Made</dt><dd>${since}${b.kind ? ` · ${esc(kindName(b))}` : ""}</dd></div><div><dt>Opens</dt><dd>${svg("check")}Checked. Made by Bosh 0.1.0, this server's version</dd></div><div><dt>Keys</dt><dd>${b.keys ? `${svg("key")}In it, locked with the passphrase in use then` : "Not in it"}</dd></div></dl>`;
    A.openDialog(
      `<h2 id="adm-dialog-title">Restore the backup from ${since}?</h2>
      ${check}
      ${
        stage === "ready"
          ? `<form id="rs-form" class="dialog-form" novalidate>
        ${
          b.keys
            ? `<div class="field"><label for="rs-pass">Backup passphrase</label><div class="control"><input id="rs-pass" type="password" class="has-toggle" autocomplete="off" aria-describedby="${err ? "rs-pass-error " : ""}rs-pass-hint"${err ? ' aria-invalid="true"' : ""}><button type="button" class="reveal" aria-pressed="false" aria-controls="rs-pass">Show</button></div>
          ${err ? `<p class="field-error" id="rs-pass-error" role="alert">${svg("alert")}That passphrase doesn't open this backup's keys. It's the one that was in use on ${fullDate.format(new Date(b.at))}.</p>` : ""}
          <p class="hint" id="rs-pass-hint">${err ? '<button type="button" class="link-btn" data-rs-nokeys>Restore without the keys instead…</button>' : "Unlocks the server's identity and secrets inside it."}</p></div>`
            : `<div class="notice caution">${svg("key")}<p>This backup was made before the passphrase was set, so its keys aren't in it. This server keeps the keys it has now.</p></div>`
        }
        <div class="rs-replaces"><h3>${svg("alert")}Everything since ${since} is replaced</h3>
          <ul><li>What everyone watched since: progress, watched marks, ratings and lists</li><li>Accounts, profiles and invitations, as they were then</li><li>Settings, libraries and matches, as they were then</li><li>Everyone is signed out, and the server restarts. <strong>2 people are watching now</strong>; their playback stops.</li></ul>
          <p class="rs-safe">${svg("shield")}<span>First, Bosh backs up the server as it is now, so you can come back to today. Your media isn't touched.</span></p></div>
        <div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button><button class="btn danger-fill">Replace everything with ${possessive(fullDate.format(new Date(b.at)))} backup</button></div></form>`
          : `<div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button></div>`
      }`,
      true,
    );
    const D = A.dialogEl();
    // The check carries on only in the dialog that started it: a cancel, or another dialog, ends it.
    if (stage === "checking") {
      const ticket = (D.dataset.restoreCheck = String(Date.now()));
      D.querySelector("[data-close]").focus();
      A.later(() => {
        if (D.open && D.dataset.restoreCheck === ticket && D.querySelector(".rs-checking")) restoreDialog(b, "ready");
      }, 1000);
      return;
    }
    (D.querySelector("#rs-pass") || D.querySelector("[data-close]")).focus();
    A.say(`Checked. ${b.keys ? "Enter the backup passphrase." : ""}`);
    D.querySelector("#rs-form").onsubmit = (ev) => {
      ev.preventDefault();
      const p = D.querySelector("#rs-pass");
      if (p && !p.value) {
        p.setAttribute("aria-invalid", "true");
        p.focus();
        A.say("Enter the backup passphrase.");
        return;
      }
      if (p && p.value.toLowerCase().includes("wrong")) return restoreDialog(b, "ready", "pass");
      A.closeDialog();
      restoring(b);
    };
    D.querySelector("[data-rs-nokeys]")?.addEventListener("click", () => {
      A.askFirst({
        title: "Restore without the keys?",
        confirm: `Replace everything, without the keys`,
        body: `<p>Everything else comes back from ${since}. This server keeps its present identity and secrets, which the backup's data won't match: connections' secrets must be entered again, everyone sets up two-step sign-in again, and AirPlay devices pair again.</p><p>Bosh backs up the server as it is now first.</p>`,
        onConfirm: () => restoring(b),
      });
    });
  }
  function fileDialog() {
    A.openDialog(
      `<h2 id="adm-dialog-title">Restore from a file</h2><div class="dialog-lede"><p>A <span class="mono">.backup</span> file from this server or another Bosh server, as when moving to a new computer.</p></div>
      <form id="rf-form" class="dialog-form" novalidate><label class="drop" for="rf-file">${svg("upload")}<span><strong>Choose a backup file</strong><small>or drop it here</small></span></label><input id="rf-file" type="file" accept=".backup" class="adm-sr">
      <div id="rf-said" role="status"></div>
      <div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button><button class="btn primary">Check it</button></div></form>`,
      false,
    );
    const D = A.dialogEl();
    D.querySelector(".drop").focus?.();
    D.querySelector("#rf-form").onsubmit = (ev) => {
      ev.preventDefault();
      const said = D.querySelector("#rf-said");
      if (B.upload === "newer") {
        said.innerHTML = `<div class="notice problem">${svg("alert")}<p><strong>This backup is from a newer Bosh (0.3.0).</strong> Update this server first, then restore it.</p></div>`;
        return;
      }
      if (B.upload === "damaged") {
        said.innerHTML = `<div class="notice problem">${svg("alert")}<p><strong>This file isn't a Bosh backup, or it's damaged.</strong> The backup is missing its description. Nothing was changed. Try another copy of it.</p></div>`;
        return;
      }
      restoreDialog({ id: "b-file", at: "2026-11-18T03:00", kind: "", size: "402 MB", keys: true });
    };
    D.querySelector("#rf-file").onchange = (e) => {
      if (e.target.files.length)
        D.querySelector("#rf-said").innerHTML = `<p class="hint">${esc(e.target.files[0].name)}</p>`;
    };
  }

  // The restore's own screen: it covers the page, since the server is going away under it.
  function restoring(b) {
    const steps = [
      ["Backing up the server as it is now", `Saved as <span class="mono">bosh-2026-11-24-1014.backup</span>`],
      [b.keys ? "Unlocking the keys" : "Keeping this server's keys", ""],
      ["Putting the backup in place", ""],
      ["Restarting", "Usually under a minute"],
    ];
    const host = document.createElement("div");
    host.className = "restore-screen";
    host.setAttribute("role", "dialog");
    host.setAttribute("aria-modal", "true");
    host.setAttribute("aria-labelledby", "rs-title");
    document.body.append(host);
    document.body.classList.add("is-restoring");
    let at = 0;
    const paint = () => {
      host.innerHTML = `<div class="rs-panel"><span class="confirm-chip">${svg("archive")}</span>
        <h1 id="rs-title" tabindex="-1">Restoring ${esc(serverSample.name)}</h1>
        <p class="lede">Back to ${longWhen(b.at)}. It carries on if you close this page.</p>
        <ol class="rs-steps">${steps.map(([t, sub], i) => `<li class="${i < at ? "done" : i === at ? "now" : ""}">${i < at ? svg("check") : i === at ? svg("busy", "spin") : '<span class="rs-dot"></span>'}<span><strong>${t}</strong>${(i < at || i === at) && sub ? `<small>${sub}</small>` : ""}</span>${i === at ? '<span class="adm-sr">, in progress</span>' : i < at ? '<span class="adm-sr">, done</span>' : ""}</li>`).join("")}</ol>
        ${at === steps.length - 1 ? `<p class="rs-wait">The server can't be reached while it restarts. This page waits for it and goes on by itself.</p>` : ""}
        <p class="adm-sr" role="status" id="rs-live"></p></div>`;
      host.querySelector("#rs-live").textContent = at < steps.length ? steps[at][0] + "." : "";
    };
    paint();
    host.querySelector("h1").focus();
    const tick = () => {
      at++;
      paint();
      if (at < steps.length - 1) A.later(tick, 1000);
      else
        A.later(() => {
          location.href = "signin.html#signin/restored";
        }, 2600);
    };
    A.later(tick, 1000);
  }

  /* ---------- Events ---------- */

  document.addEventListener("click", (e) => {
    const t = e.target;
    if (t.closest("[data-backup-now]")) {
      if (!B.running) backUpNow();
      return;
    }
    if (t.closest("[data-pass-set]")) return passphraseDialog();
    if (t.closest("[data-restore-file]")) return fileDialog();
    const r = t.closest("[data-restore]");
    if (r) return restoreDialog(B.backups.find((b) => b.id === r.dataset.restore));
  });
  document.addEventListener("change", (e) => {
    if (e.target.id === "bk-time") {
      B.time = e.target.value;
      document.getElementById("saved-bk-time").hidden = false;
      A.say(`Backups run each day at ${B.time}. Saved.`);
    }
  });
  document.addEventListener("submit", (e) => {
    if (e.target.id !== "bk-where-form") return;
    e.preventDefault();
    const input = e.target.querySelector("#bk-folder"),
      v = input.value.trim();
    e.target.querySelector(".field-error")?.remove();
    input.removeAttribute("aria-invalid");
    if (!v.startsWith("/")) {
      input.setAttribute("aria-invalid", "true");
      input
        .closest(".field")
        .insertAdjacentHTML(
          "beforeend",
          `<p class="field-error" role="alert">${svg("alert")}Enter a full path on the server, starting with /.</p>`,
        );
      input.focus();
      return;
    }
    B.folder = v;
    document.getElementById("saved-bk-where").hidden = false;
    A.say("Saved. The next backup goes there; the others stay where they are.");
  });

  const group = addMock(
    "Backups (phase 1b)",
    `
    <a href="#settings/backups">Backups</a>
    <label><input type="checkbox" id="mock-no-pass"> No passphrase set</label>
    <label>Folder set by the environment <select id="mock-bk-env"><option value="">No</option><option value="set">Yes</option><option value="gone">Yes, and it isn't there</option></select></label>
    <label>An uploaded file is <select id="mock-upload"><option value="good">A good backup</option><option value="newer">From a newer version</option><option value="damaged">Damaged</option></select></label>
    <p class="mock-note">Restore asks for the passphrase; type anything with “wrong” in it to see the error.</p>
    <a href="signin.html#restore">Restoring on a new server's first start</a>
    <a href="signin.html#restore/keys">Started from a backup copied by hand</a>
    <a href="signin.html#signin/restored">Signing in after a restore</a>`,
  );
  group.querySelector("#mock-no-pass").onchange = (e) => {
    B.passphrase = e.target.checked ? "" : "2026-11-02T14:20";
    if (location.hash.startsWith("#settings/backups")) route();
  };
  group.querySelector("#mock-bk-env").onchange = (e) => {
    B.env = e.target.value;
    if (location.hash.startsWith("#settings/backups")) route();
  };
  group.querySelector("#mock-upload").onchange = (e) => {
    B.upload = e.target.value;
  };
  // A done notice is for the visit it reports on.
  renderHooks.push(() => {
    if (B.flash && location.hash !== B.flashAt) B.flash = null;
  });
})();
