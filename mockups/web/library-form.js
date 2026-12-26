/* The library form: a library's kind, name and folders, with a folder picker
   that browses the server's own computer. Shared by setup's Libraries step
   (signin.html) and Settings → Libraries → Add library and Edit (index.html).
   Its look comes from library-form.css, which uses only tokens.css.

   API
     const form = libraryForm.render(container, options)
     form.destroy()                removes it and its listeners

   options (all optional)
     library      an existing library to edit: { name, kind, locations: [{ path }] }.
                  Omit to add a new one.
     docker       true when the server runs in Docker with nothing mounted: the
                  picker shows only /media and /data, both empty, and the form
                  says plainly what to do.
     serverName   for the picker's heading ("Folders on Living room server")
     folderLabel  the button that opens the picker (default "Add a folder")
     submitLabel  the main button's words (default "Add library", or "Save"
                  when editing)
     onSave(lib)  called with { name, kind, locations: [{ path }] } once valid
     onCancel()   shows a Cancel button when given
     idPrefix     every id inside starts with it (default "lf"); two forms on one
                  page need different ones
     place()      HTML for fields drawn between the name and the folders (Settings'
                  Add a library: its Language and Country), drawn again with the form

   The server's answers are simulated here: the folders below, and one server
   message (a folder Bosh can't read, at /volume2/private). */
(() => {
  const paths = {
    movies: "M3 5h18v14H3z M7 5v14 M17 5v14 M3 9h4 M3 15h4 M17 9h4 M17 15h4",
    shows: "M3 7h18v13H3z M8 2l4 5 4-5",
    videos: "M3 7h12v10H3z M15 10.5l6-3.5v10l-6-3.5",
    music: "M9 18V5l11-2v13 M9 18a3 3 0 1 1-6 0a3 3 0 0 1 6 0z M20 16a3 3 0 1 1-6 0a3 3 0 0 1 6 0z",
    audiobooks:
      "M4 5.5C6.5 4 9.5 4 12 5.5v14c-2.5-1.5-5.5-1.5-8 0z M12 5.5c2.5-1.5 5.5-1.5 8 0v14c-2.5-1.5-5.5-1.5-8 0",
    podcasts: "M12 3a3 3 0 0 0-3 3v5a3 3 0 0 0 6 0V6a3 3 0 0 0-3-3z M6 11a6 6 0 0 0 12 0 M12 17v4 M9 21h6",
    folder:
      "M3 6.5A1.5 1.5 0 0 1 4.5 5H9l2 2.5h8.5A1.5 1.5 0 0 1 21 9v9.5a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 18.5z",
    disk: "M3 7h18v10H3z M7 12h.01 M11 12h6",
    right: "M9.5 6l6 6-6 6",
    remove: "M7 7l10 10M17 7 7 17",
    plus: "M12 5v14M5 12h14",
    alert: "M12 3a9 9 0 1 0 0 18a9 9 0 0 0 0-18zM12 7.5v5.5M12 16.4v.1",
    info: "M12 3a9 9 0 1 0 0 18a9 9 0 0 0 0-18zM12 11v5.5M12 7.6v.1",
    up: "M6 14.5l6-6 6 6",
  };
  const icon = (name, cls = "") =>
    `<svg class="lf-icon ${cls}" viewBox="0 0 24 24" aria-hidden="true" focusable="false"><path d="${paths[name]}"/></svg>`;
  const esc = (s) =>
    String(s).replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);

  const kinds = [
    { id: "movies", name: "Movies", about: "Films, each in its own folder or file" },
    { id: "shows", name: "Shows", about: "Series, with seasons and episodes" },
    { id: "videos", name: "Home videos", later: true },
    { id: "music", name: "Music", later: true },
    { id: "audiobooks", name: "Audiobooks", later: true },
    { id: "podcasts", name: "Podcasts", later: true },
  ];
  const kindNames = { movies: "Movies", shows: "TV Shows" };

  // The server's computer, as its folder listing answers. note: what's in it.
  const tree = {
    "/": { dirs: ["volume1", "volume2", "mnt"] },
    "/volume1": { dirs: ["docker", "homes", "media"] },
    "/volume1/docker": { dirs: [], note: "Empty" },
    "/volume1/homes": { dirs: ["simon"] },
    "/volume1/homes/simon": { dirs: [], note: "24 videos" },
    "/volume1/media": { dirs: ["Kids", "Movies", "Music", "TV"] },
    "/volume1/media/Kids": { dirs: [], note: "86 videos" },
    "/volume1/media/Movies": { dirs: ["Home videos"], note: "1,342 videos" },
    "/volume1/media/Movies/Home videos": { dirs: [], note: "18 videos" },
    "/volume1/media/Music": { dirs: [], note: "2,310 audio files" },
    "/volume1/media/TV": { dirs: [], note: "4,810 videos" },
    "/volume2": { dirs: ["backup", "private"] },
    "/volume2/backup": { dirs: [], note: "No videos" },
    "/volume2/private": { denied: true },
    "/mnt": { dirs: ["nas"] },
    "/mnt/nas": { dirs: ["Movies 4K", "Photos"], note: "A network share" },
    "/mnt/nas/Movies 4K": { dirs: [], note: "212 videos" },
    "/mnt/nas/Photos": { dirs: [], note: "No videos" },
  };
  const dockerTree = {
    "/": { dirs: ["data", "media"] },
    "/data": { dirs: [], note: "Empty" },
    "/media": { dirs: [], note: "Empty" },
  };
  const join = (dir, name) => (dir === "/" ? "" : dir) + "/" + name;
  const parent = (dir) => dir.replace(/\/[^/]+$/, "") || "/";

  function render(container, options = {}) {
    const o = { idPrefix: "lf", ...options };
    const id = (s) => `${o.idPrefix}-${s}`;
    const editing = Boolean(o.library);
    const fs = o.docker ? dockerTree : tree;
    const state = {
      kind: o.library?.kind || "movies",
      name: o.library?.name || "",
      nameTouched: editing,
      folders: (o.library?.locations || []).map((l) => l.path),
      browsing: null, // the folder the picker shows, or null when it's closed
      failed: null, // a folder the server couldn't read
    };
    if (!state.name) state.name = kindNames[state.kind];

    const root = document.createElement("form");
    root.className = "lf";
    root.noValidate = true;
    root.setAttribute("aria-label", editing ? `Edit ${state.name}` : "Add a library");
    container.replaceChildren(root);

    const kindHTML = () => `
      <fieldset class="lf-field lf-kinds">
        <legend class="lf-label">Kind</legend>
        <div class="lf-kind-grid">${kinds
          .filter((k) => !k.later)
          .map(
            (k) => `
          <label class="lf-kind">
            <input type="radio" name="${id("kind")}" value="${k.id}"${state.kind === k.id ? " checked" : ""}>
            <span class="lf-kind-icon">${icon(k.id)}</span>
            <span class="lf-kind-text"><span class="lf-kind-name">${k.name}</span><span class="lf-kind-about">${k.about}</span></span>
          </label>`,
          )
          .join("")}
        </div>
        <p class="lf-hint">For home videos, choose Movies, then mark them as your own under Needs a match.</p>
      </fieldset>`;

    const nameHTML = () => `
      <div class="lf-field">
        <label class="lf-label" for="${id("name")}">Name</label>
        <input class="lf-input" id="${id("name")}" value="${esc(state.name)}" autocomplete="off" aria-describedby="${id("name-hint")}">
        <p class="lf-hint" id="${id("name-hint")}">What everyone sees in the sidebar.</p>
      </div>`;

    const dockerNote = () =>
      o.docker
        ? `
      <div class="lf-notice" id="${id("docker")}">
        ${icon("info")}
        <div>
          <p><strong>Bosh runs in Docker, and no media folder is mounted yet.</strong> It can see only the folders you mount into its container.</p>
          <p>Stop the container, add your media folder as a volume, then start it again and choose <code>/media</code> here. For example:</p>
          <code class="lf-command">-v /volume1/media:/media:ro</code>
          <p>In Docker Compose, the same goes under <code>volumes:</code>.</p>
        </div>
      </div>`
        : "";

    const foldersHTML = () => `
      <fieldset class="lf-field lf-folders">
        <legend class="lf-label">Folders</legend>
        ${dockerNote()}
        <ul class="lf-chosen" id="${id("chosen")}" aria-label="Chosen folders">${state.folders
          .map(
            (p) => `
          <li>${icon("folder")}<code class="lf-path">${esc(p)}</code><button type="button" class="lf-remove" data-remove="${esc(p)}" aria-label="Remove ${esc(p)}">${icon("remove")}</button></li>`,
          )
          .join("")}
        </ul>
        ${state.browsing === null ? `<button type="button" class="lf-button lf-secondary lf-add" id="${id("add")}" aria-expanded="false" aria-controls="${id("picker")}">${icon("plus")}${o.folderLabel || "Add a folder"}</button>` : ""}
        ${pickerHTML()}
        <p class="lf-hint" id="${id("folders-hint")}">Bosh reads these folders and everything in them. It only reads: your files stay as they are.</p>
      </fieldset>`;

    function pickerHTML() {
      if (state.browsing === null) return `<div id="${id("picker")}" hidden></div>`;
      const dir = state.browsing;
      const here = fs[dir] || { dirs: [] };
      const crumbs = dir === "/" ? [] : dir.slice(1).split("/");
      const trail = [
        `<li><button type="button" class="lf-crumb" data-open="/"${dir === "/" ? ' aria-current="location"' : ""}>${icon("disk")}<span>${o.docker ? "Container" : "This computer"}</span></button></li>`,
      ]
        .concat(
          crumbs.map((c, i) => {
            const p = "/" + crumbs.slice(0, i + 1).join("/");
            return `<li>${icon("right", "lf-sep")}<button type="button" class="lf-crumb" data-open="${esc(p)}"${p === dir ? ' aria-current="location"' : ""}>${esc(c)}</button></li>`;
          }),
        )
        .join("");
      const failed = state.failed;
      const list = failed
        ? `<div class="lf-error-box" role="alert">${icon("alert")}<div><p>Bosh can't read <code>${esc(failed)}</code>. The user the server runs as doesn't have permission to open it.</p><button type="button" class="lf-button lf-secondary lf-small" data-retry="${esc(failed)}">Try again</button></div></div>`
        : here.dirs.length
          ? `<ul class="lf-dirs">${here.dirs
              .map((name) => {
                const p = join(dir, name),
                  d = fs[p] || {};
                const meta = d.denied
                  ? "No permission"
                  : d.dirs?.length
                    ? `${d.dirs.length} folder${d.dirs.length > 1 ? "s" : ""}${d.note ? " · " + d.note : ""}`
                    : d.note || "";
                return `<li><button type="button" class="lf-dir" data-open="${esc(p)}">${icon("folder")}<span class="lf-dir-text"><span class="lf-dir-name">${esc(name)}</span><span class="lf-dir-meta">${esc(meta)}</span></span>${icon("right", "lf-chevron")}</button></li>`;
              })
              .join("")}</ul>`
          : `<p class="lf-empty">${o.docker ? "Nothing is mounted here." : "No folders inside."}${here.note && here.note !== "Empty" ? " " + esc(here.note) + "." : ""}</p>`;
      const can = dir !== "/" && !failed && !(o.docker && here.note === "Empty");
      return `
        <section class="lf-picker" id="${id("picker")}" aria-labelledby="${id("picker-title")}">
          <h3 class="lf-picker-title" id="${id("picker-title")}" tabindex="-1">Folders on ${esc(o.serverName || "the server")}</h3>
          <nav aria-label="Folder path"><ol class="lf-trail">${trail}</ol></nav>
          ${dir !== "/" ? `<button type="button" class="lf-up" data-open="${esc(parent(dir))}">${icon("up")}Up a folder</button>` : ""}
          ${list}
          <div class="lf-path-go">
            <label class="lf-label lf-small-label" for="${id("path")}">Or type a path</label>
            <div class="lf-path-row"><input class="lf-input lf-mono" id="${id("path")}" value="${esc(dir)}" autocomplete="off" spellcheck="false" autocapitalize="none"><button type="button" class="lf-button lf-secondary" data-go-path>Go</button></div>
            <p class="lf-field-error" id="${id("path-error")}" hidden></p>
          </div>
          <div class="lf-picker-actions">
            <button type="button" class="lf-button lf-primary" data-choose${can ? "" : ' aria-disabled="true"'}>${can ? `Choose ${esc(dir.split("/").pop())}` : "Choose this folder"}</button>
            <button type="button" class="lf-button lf-text" data-close-picker>Cancel</button>
          </div>
        </section>`;
    }

    const draw = (focus) => {
      root.innerHTML = `
        ${kindHTML()}
        ${nameHTML()}
        ${o.place ? o.place() : ""}
        ${foldersHTML()}
        <div class="lf-actions">
          <button class="lf-button lf-primary" data-save>${esc(o.submitLabel || (editing ? "Save" : "Add library"))}</button>
          ${o.onCancel ? `<button type="button" class="lf-button lf-text" data-cancel>Cancel</button>` : ""}
        </div>
        <p class="lf-sr" aria-live="polite" id="${id("live")}"></p>`;
      if (focus) root.querySelector(focus)?.focus();
    };
    const say = (text) => {
      const live = root.querySelector(".lf-sr[aria-live]");
      live.textContent = "";
      setTimeout(() => {
        live.textContent = text;
      }, 60);
    };
    const setError = (input, message) => {
      const field = input.closest(".lf-field");
      let el = field.querySelector(".lf-field-error.lf-own");
      if (!el) {
        el = document.createElement("p");
        el.className = "lf-field-error lf-own";
        el.id = input.id ? input.id + "-error" : id("folders-error");
        field.querySelector("legend, label").after(el);
      }
      el.innerHTML = icon("alert") + message;
      if (input.tagName === "INPUT") input.setAttribute("aria-invalid", "true");
      input.setAttribute(
        "aria-describedby",
        [el.id, ...(input.getAttribute("aria-describedby") || "").split(" ").filter((x) => x && x !== el.id)].join(" "),
      );
    };

    function open(dir) {
      if (!fs[dir]) {
        const error = root.querySelector(`#${id("path-error")}`);
        // The picker isn't open (Add another folder from a folder the server
        // no longer lists): open the nearest folder it does list instead.
        if (!error) {
          let up = dir;
          while (up !== "/" && !fs[up]) up = parent(up);
          dir = up;
          return open(dir);
        }
        const input = root.querySelector(`#${id("path")}`);
        error.hidden = false;
        error.innerHTML = icon("alert") + `There's no folder at <code>${esc(dir)}</code> on the server's computer.`;
        input.setAttribute("aria-invalid", "true");
        input.setAttribute("aria-describedby", error.id);
        input.focus();
        return;
      }
      state.failed = fs[dir].denied ? dir : null;
      state.browsing = state.failed ? parent(dir) : dir;
      draw();
      if (state.failed) {
        root.querySelector("[data-retry]").focus();
        return;
      }
      root.querySelector(`#${id("picker-title")}`).focus();
      say(`${dir === "/" ? (o.docker ? "Container" : "This computer") : dir}, ${(fs[dir].dirs || []).length} folders`);
    }

    root.addEventListener("change", (e) => {
      if (e.target.name === id("kind")) {
        state.kind = e.target.value;
        if (!state.nameTouched) {
          state.name = kindNames[state.kind];
          root.querySelector(`#${id("name")}`).value = state.name;
        }
      }
    });
    root.addEventListener("input", (e) => {
      if (e.target.id === id("name")) {
        state.name = e.target.value;
        state.nameTouched = true;
        if (e.target.getAttribute("aria-invalid")) {
          e.target.removeAttribute("aria-invalid");
          e.target.closest(".lf-field").querySelector(".lf-own")?.remove();
          e.target.setAttribute("aria-describedby", id("name-hint"));
        }
      }
    });
    root.addEventListener("keydown", (e) => {
      if (e.key === "Escape" && state.browsing !== null) {
        e.preventDefault();
        state.browsing = null;
        state.failed = null;
        draw(`#${id("add")}`);
      }
      if (e.key === "Enter" && e.target.id === id("path")) {
        e.preventDefault();
        root.querySelector("[data-go-path]").click();
      }
    });
    root.addEventListener("click", (e) => {
      const t = e.target.closest("button");
      if (!t) return;
      if (t.id === id("add")) {
        open(state.folders.length ? parent(state.folders.at(-1)) : o.docker ? "/" : "/volume1/media");
        return;
      }
      if (t.dataset.open !== undefined) {
        open(t.dataset.open);
        return;
      }
      if (t.dataset.retry !== undefined) {
        const dir = t.dataset.retry;
        say("Still no permission.");
        state.failed = null;
        open(dir);
        return;
      }
      if (t.hasAttribute("data-go-path")) {
        open(
          root
            .querySelector(`#${id("path")}`)
            .value.trim()
            .replace(/(.)\/+$/, "$1") || "/",
        );
        return;
      }
      if (t.hasAttribute("data-close-picker")) {
        state.browsing = null;
        state.failed = null;
        draw(`#${id("add")}`);
        return;
      }
      if (t.hasAttribute("data-choose")) {
        if (t.getAttribute("aria-disabled") === "true") {
          say(o.docker ? "Nothing is mounted here yet." : "Open a folder to choose it.");
          return;
        }
        const dir = state.browsing;
        if (!state.folders.includes(dir)) state.folders.push(dir);
        state.browsing = null;
        draw(`#${id("add")}`);
        say(`Added ${dir}`);
        return;
      }
      if (t.dataset.remove !== undefined) {
        state.folders = state.folders.filter((p) => p !== t.dataset.remove);
        draw(`#${id("add")}`);
        say(`Removed ${t.dataset.remove}`);
        return;
      }
      if (t.hasAttribute("data-cancel")) {
        o.onCancel?.();
        return;
      }
    });
    root.addEventListener("submit", (e) => {
      e.preventDefault();
      root.querySelectorAll(".lf-own").forEach((el) => el.remove());
      const name = root.querySelector(`#${id("name")}`);
      const problems = [];
      if (!state.name.trim()) problems.push([name, "Name the library."]);
      if (!state.folders.length)
        problems.push([
          root.querySelector(`#${id("add")}`) || root.querySelector("[data-choose]"),
          "Choose at least one folder for Bosh to read.",
        ]);
      if (problems.length) {
        problems.forEach(([input, message]) => setError(input, message));
        problems[0][0].focus();
        return;
      }
      o.onSave?.({ name: state.name.trim(), kind: state.kind, locations: state.folders.map((path) => ({ path })) });
    });

    draw();
    return {
      destroy() {
        root.remove();
      },
    };
  }

  window.libraryForm = { render };
})();
