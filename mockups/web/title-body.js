// A film's and a show's page below the hero (DESIGN.md#below-the-hero;
// specs/web.md#a-works-page). Loaded after logos.js, which leads the page
// with its backdrop; this redraws what comes after the hero, after every
// page (renderHooks):
//
// - the details: the tagline and bylines beside a block of facts (Released
//   or First aired, Studio or Network, Country, Original title and
//   language, Score, Picture and sound, a show's Watched), in place of the
//   one row of byline and side facts;
// - then the rows, in one shelf style, a film's in this order: Part of,
//   Cast & crew (a row of faces; See all opens the full, searchable list as
//   a page of its own), Extras (a slot), More like this, In collections,
//   Where to watch; a show's: Episodes, Cast & crew, Extras, More like this,
//   In collections, Where to watch. Copies and files stays at the foot.
//
// The mockup's switches, in the address:
//   ?body=sparse   The page with little: no cast, no box set, no
//                  collections, nothing like it, two facts.
//   ?body=before   Today's page, for comparing.
//   ?like=none     More like this has nothing to show (the row is left out).
//
// The studios, networks, taglines, scores, services and the one original
// title below are made up for the mockup: they aren't the works' own.
(() => {
  const params = new URLSearchParams(location.search);
  const mode = ["sparse", "before"].includes(params.get("body")) ? params.get("body") : "full";
  const likeNone = params.get("like") === "none";
  if (mode === "before") return void addMock("The page below the hero", beforeNote());

  // What the server would add to a work (each is a field it keeps but
  // doesn't send yet; see the pull request): made up.
  const FACTS = {
    "film-521035514": {
      tagline: "One will survive. Everyone will watch.",
      studios: ["Halberd Pictures", "Copperline Films"],
      countries: ["United States"],
      language: "English",
      score: [7.2, "22k"],
      writers: ["Gary Ross", "Suzanne Collins", "Billy Ray"],
      services: [
        ["Northlight+", "With a subscription"],
        ["Reelbox", "To rent or buy"],
      ],
    },
    "film-6821732138": {
      tagline: "Every road leads home. None of them easily.",
      studios: ["Greyfield Studios"],
      countries: ["United States", "United Kingdom"],
      language: "English",
      score: [8.1, "3.4k"],
      writers: ["Christopher Nolan"],
      services: [["Reelbox", "To rent or buy"]],
    },
    "film-6800063149": {
      tagline: "The flock is on the case.",
      studios: ["Lantern Row", "North Quay Pictures"],
      countries: ["United Kingdom", "Germany"],
      language: "German",
      original: "Die Schafsdetektive",
      lang: "de",
      score: [6.9, "870"],
    },
    "show-slow-horses": {
      tagline: "Failure is an option.",
      network: "Albion One",
      status: "Continuing",
      countries: ["United Kingdom"],
      language: "English",
      score: [8.3, "1.2k"],
      creators: ["Will Smith"],
      services: [["Northlight+", "With a subscription"]],
    },
  };

  const esc = escapeText;
  const svgPath = (d) => `<svg viewBox="0 0 24 24" aria-hidden="true" focusable="false"><path d="${d}"/></svg>`;
  const list = (names) => (names.length > 1 ? names.slice(0, -1).join(", ") + " and " + names.at(-1) : names[0] || "");
  // Two letters, as the client draws a person with no photo.
  const initials = (name) =>
    name
      .split(/\s+/)
      .filter(Boolean)
      .map((w) => w[0])
      .filter((_, i, all) => i === 0 || i === all.length - 1)
      .join("")
      .toUpperCase();

  // What the library holds, in plain words, for everyone: each copy's
  // picture, best first, and the languages it can be heard in ("4K HDR,
  // 1080p · English and French 5.1 · Audio description"). Not what plays
  // here: the playback line in the hero says that. Format names (Dolby
  // Vision, HDR10, codecs) stay in Copies and files.
  function pictureAndSound(id, show) {
    const copy = show ? showCopies[id] || "1080p · SDR" : `${formats[id][1]} · ${formats[id][2]}`;
    const [res, range = "SDR"] = copy.split(" · ");
    const pictures = [`${res}${range === "SDR" ? "" : " HDR"}`];
    // The mock's second copy: a 1080p beside a 4K.
    if (res === "4K" && FACTS[id] && mode !== "sparse") pictures.push("1080p");
    const sound = mode === "sparse" || !FACTS[id] ? "English 5.1" : "English and French 5.1 · Audio description";
    return `${pictures.join(", ")} · ${sound}`;
  }

  /* ---------- The details: tagline and bylines, and the facts ---------- */
  function details(id, show) {
    const f = mode === "sparse" ? {} : FACTS[id] || {};
    const facts = [];
    const add = (term, value, wide) =>
      value && facts.push(`<div${wide ? ' class="lo-wide"' : ""}><dt>${term}</dt><dd>${value}</dd></div>`);
    if (show) {
      const first = seasonOrder(show)[0].episodes[0][3];
      add("First aired", dateLabel(first, { dateStyle: "long" }));
      add("Status", f.status);
      add("Network", f.network && esc(f.network));
    } else {
      const meta = filmCredits[id];
      add("Released", dateLabel(meta.released, { dateStyle: "long" }));
      add(f.studios?.length > 1 ? "Studios" : "Studio", f.studios && esc(f.studios.join(", ")));
    }
    add(f.countries?.length > 1 ? "Countries" : "Country", f.countries && esc(f.countries.join(", ")));
    if (f.original) add("Original title", `<span${f.lang ? ` lang="${esc(f.lang)}"` : ""}>${esc(f.original)}</span>`);
    // Only when it isn't the library's language (English here).
    if (f.language && f.language !== "English") add("Original language", f.language);
    // An outside score is named by where it's from, never a star: the star is the profile's own.
    add("TMDB score", f.score && `${f.score[0].toFixed(1)}<span class="lo-of"> out of 10 · ${f.score[1]} votes</span>`);
    add("Picture and sound", pictureAndSound(id, show), true);
    if (show) {
      const sum = showSummary(show);
      add("Watched", `${sum.watched} of ${sum.aired.length} episodes`);
      if (sum.missing) add("In the library", `${sum.aired.length} of ${sum.aired.length + sum.missing} aired episodes`);
    } else if (formats[id][0] === "Watched") add("Watch status", "Watched");

    const bylines = [];
    if (mode !== "sparse") {
      if (show) {
        if (f.creators) bylines.push(`Created by ${list(f.creators.map(personLink))}`);
        const starring = show.cast
          .filter((c) => c[1] && !/Producer|Director|Writer|Creator/.test(c[1]))
          .slice(0, 3)
          .map((c) => personLink(c[0]));
        if (starring.length) bylines.push(`Starring ${list(starring)}`);
      } else {
        const meta = filmCredits[id];
        bylines.push(`Directed by ${list(meta.director.split(/\s*,\s*|\s+and\s+/).map(personLink))}`);
        if (f.writers) bylines.push(`Written by ${list(f.writers.map(personLink))}`);
        const starring = (meta.cast || [])
          .filter(([, role]) => !crewRoles.has(role))
          .slice(0, 3)
          .map(([name]) => personLink(name));
        if (starring.length) bylines.push(`Starring ${list(starring)}`);
      }
    }
    const lead =
      (f.tagline ? `<p class="lo-tagline">${esc(f.tagline)}</p>` : "") +
      bylines.map((b) => `<p class="sheet-byline">${b}</p>`).join("");
    return `<section class="lo-about${lead ? "" : " no-lead"}" aria-label="Details">${lead ? `<div class="lo-lead">${lead}</div>` : ""}<dl class="lo-facts">${facts.join("")}</dl></section>`;
  }

  /* ---------- Cast & crew: a row of faces, and See all ---------- */
  // The cast in billing order, then those who made it (one credit each,
  // their jobs together), as the full list has them.
  function people(cast) {
    const actors = cast.filter(([, role]) => !crewRoles.has(role));
    const jobs = new Map();
    cast
      .filter(([, role]) => crewRoles.has(role))
      .forEach(([person, role, image]) => {
        const one = jobs.get(person) || { roles: [], image };
        one.roles.push(role);
        one.image ||= image;
        jobs.set(person, one);
      });
    const crew = [...jobs]
      .map(([person, { roles, image }]) => [person, roles.join(", "), image])
      .sort((a, b) => Number(b[1].startsWith("Director")) - Number(a[1].startsWith("Director")));
    return { actors, crew };
  }
  const ROW = 20;
  function face([person, role, image]) {
    const pic = image
      ? `<img src="${esc(image)}" alt="" loading="lazy">`
      : `<span class="lo-initials" aria-hidden="true">${esc(initials(person))}</span>`;
    return `<li><a class="lo-face" href="#person/${personId(person)}">${pic}<strong>${esc(person)}</strong><small>${esc(role)}</small></a></li>`;
  }
  function castRow(id, cast, route) {
    if (!cast?.length || mode === "sparse") return "";
    const { actors, crew } = people(cast);
    const total = actors.length + crew.length;
    // The row: the cast first, then the directors, writers and creators,
    // each person once (who acts in what they made shows their part);
    // producers wait in See all, and lead only when there's no one else.
    const lead = crew.filter(([, roles]) => /Director|Writer|Creator/.test(roles)).slice(0, 4);
    const at = (person) => actors.findIndex(([name]) => name === person);
    const makers = lead.filter(([person]) => !(at(person) >= 0 && at(person) < ROW - lead.length));
    const making = new Set(makers.map(([person]) => person));
    const shown = [...actors.filter(([person]) => !making.has(person)).slice(0, ROW - makers.length), ...makers];
    const row = shown.length ? shown : crew.slice(0, ROW);
    const faced = new Set(row.map(([person]) => person));
    // No cast, and only the people the bylines name: See all would add no one.
    const bylined = route === "show" ? /Creator/ : /Director|Writer/;
    const everyone = [...actors, ...crew].every(([person]) => faced.has(person));
    if (!actors.length && everyone && row.every(([, roles]) => bylined.test(roles))) return "";
    const more = [...actors, ...crew].some(([person]) => !faced.has(person))
      ? `<a href="#${route}/${id}/cast" aria-label="See all ${total} cast and crew">See all ${total}</a>`
      : "";
    return `<section class="movie-shelf lo-cast" aria-labelledby="lo-cast-h"><div class="heading"><h2 id="lo-cast-h">Cast &amp; crew</h2>${more}${shelfControls("cast and crew")}</div><ol class="poster-row lo-faces">${row.map(face).join("")}</ol></section>`;
  }
  // See all: the full list as a page of its own, searchable past 24, as
  // the page's list was; Back from a person comes back to it.
  function castPage(id, route) {
    const film = route === "title" && films.find((f) => f[0] === id);
    const show = route === "show" && shows.find((s) => s.id === id);
    const work = film || show;
    if (!work) return;
    const name = film ? bareTitle(film[1], film[2]) : show.title;
    const cast = film ? filmCredits[id].cast : show.cast;
    document.title = `Bosh · Cast & crew · ${name}`;
    view.className = "title lo-cast-page";
    view.innerHTML = `<a class="back" href="#${route}/${id}">← ${esc(name)}</a>${castSection(cast)
      .replace(
        "<h2>Cast &amp; crew</h2>",
        () => `<h1 data-back-label="Cast &amp; crew · ${esc(name)}">Cast &amp; crew</h1>`,
      )
      .replace('class="credits"', 'class="credits lo-credits"')
      .replace(/<(\/?)h3>/g, "<$1h2>")}`;
  }

  /* ---------- Extras: a slot ---------- */
  // Extras and trailers are the owner's to decide: the row marks the place.
  function extrasSlot(id, show) {
    if (mode === "sparse") return "";
    const existing = view.querySelector(".movie-shelf.extras");
    if (show) {
      if (!existing) return "";
      existing.classList.add("lo-extras");
      const h2 = existing.querySelector(":scope > h2");
      if (h2) h2.outerHTML = `<div class="heading"><h2>${h2.innerHTML}</h2>${slotFlag()}</div>`;
      return existing;
    }
    const still = providerBackdrops[id]?.src;
    if (!still || !FACTS[id]) return "";
    const items = [
      ["Trailer", 150],
      ["Behind the scenes", 520],
      ["A deleted scene", 95],
    ];
    const el = document.createElement("section");
    el.className = "movie-shelf extras lo-extras";
    el.innerHTML = `<div class="heading"><h2>Extras</h2>${slotFlag()}</div><div class="poster-row extras-row">${items
      .map(
        ([n, s]) =>
          `<button class="resume-card" type="button" aria-label="Play ${n}, ${Math.round(s / 60)} min"><img src="${still}" alt="" loading="lazy"><strong>${n}</strong><small>${Math.max(1, Math.round(s / 60))} min</small></button>`,
      )
      .join("")}</div>`;
    return el;
  }
  const slotFlag = () =>
    `<span class="lo-slot" title="The mockup marks this row: what Extras holds is undecided">Slot · undecided</span>`;

  /* ---------- More like this (RW1) ---------- */
  // TMDB's recommendations and similar titles that are in the libraries
  // and that this profile may see, best first; none, and the row is left out.
  function likeThis(id, show) {
    if (mode === "sparse" || likeNone) return "";
    let cards;
    if (show) {
      cards = shows
        .filter((s) => s.id !== id && s.genres.some((g) => show.genres.includes(g)))
        .slice(0, 20)
        .map(showEntry);
    } else {
      const film = films.find((f) => f[0] === id);
      const own = filmCredits[id];
      const same = films.filter((f) => f[0] !== id && f[3] === film[3]);
      const rest = films.filter((f) => f[0] !== id && f[3] !== film[3] && filmCredits[f[0]]?.rating === own.rating);
      cards = [...same, ...rest].slice(0, 20).map(entry);
    }
    if (!cards.length) return "";
    return `<section class="movie-shelf lo-like" aria-labelledby="lo-like-h"><div class="heading"><h2 id="lo-like-h">More like this</h2>${shelfControls("More like this")}</div><div class="poster-row">${cards.join("")}</div></section>`;
  }

  /* ---------- Where to watch ---------- */
  // The services it streams on in the person's country, from JustWatch,
  // unless an administrator turned it off; nothing, and it's left out.
  function whereToWatch(id) {
    const services = mode === "sparse" ? null : FACTS[id]?.services;
    if (!services) return "";
    return `<section class="lo-where" aria-labelledby="lo-where-h"><h2 id="lo-where-h">Where to watch</h2><p>${services
      .map(([name, how]) => `<strong>${esc(name)}</strong> <span class="lo-how">${how.toLowerCase()}</span>`)
      .join(
        '<span aria-hidden="true"> · </span>',
      )}</p><p class="lo-source">Elsewhere, in the United States, from JustWatch</p></section>`;
  }

  // Share the fixtures with the household's access checker.
  const workLabels = new Map();
  function labelFact(id, title, year) {
    const household = window.boshHousehold;
    if (!mock.admin && !household.profiles[mock.profile.id]?.main) return;
    if (!workLabels.has(id)) workLabels.set(id, household.labelsFor(title, year) ?? []);
    const current = workLabels.get(id);
    const editable = mock.admin && params.get("labels") !== "reader";
    if (!current.length && !editable) return;
    const fact = document.createElement("div");
    fact.className = "lo-labels";
    fact.innerHTML = "<dt>Labels</dt><dd><span></span></dd>";
    const value = fact.querySelector("span");
    const edit = editable ? document.createElement("button") : null;
    const draw = () => {
      value.innerHTML = current.map((label) => `<bdi>${esc(label)}</bdi>`).join(" · ");
      if (edit) edit.textContent = current.length ? "Edit labels" : "Add labels";
    };
    draw();
    view.querySelector(".lo-facts").append(fact);
    if (!edit) return;
    fact.querySelector("dd").append(edit);
    edit.onclick = () => {
      const admin = window.boshAdmin;
      const choices = [...new Set([...current, ...household.labels])];
      admin.openDialog(
        `<h2 id="adm-dialog-title">Labels for ${esc(title)}</h2>
        <p class="dialog-lede">Changing labels can change who can watch this title.</p>
        <form class="dialog-form">
          <div class="lo-options">${choices.map((name, i) => `<label><input type="checkbox" value="${i}" ${current.includes(name) ? "checked" : ""}><bdi>${esc(name)}</bdi></label>`).join("")}</div>
          <div class="field"><label for="lo-new">New label</label><div class="control"><input id="lo-new" autocomplete="off"></div></div>
          <div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button><button class="btn primary">Save</button></div>
        </form>`,
        false,
      );
      const form = admin.dialogEl().querySelector("form");
      const input = form.querySelector("#lo-new");
      form.oninput = () => input.setCustomValidity("");
      form.onsubmit = (event) => {
        event.preventDefault();
        const selected = Array.from(form.querySelectorAll(":checked"), (box) => choices[box.value]);
        const name = input.value.trim();
        const fold = (text) => text.replace(/[A-Z]/g, (c) => c.toLowerCase());
        const existing = choices.find((label) => fold(label) === fold(name));
        if (name && !selected.includes(existing)) selected.push(existing ?? name);
        const error = /\p{Cc}/u.test(name)
          ? "Remove control characters from the label."
          : [...name].length > 255
            ? "Use 255 characters or fewer."
            : selected.length > 50 && selected.some((label) => !current.includes(label))
              ? "Keep at most 50 labels to add another."
              : "";
        if (error) {
          input.setCustomValidity(error);
          input.reportValidity();
          return;
        }
        if (name && !existing) household.labels.push(name);
        current.splice(0, current.length, ...selected);
        draw();
        admin.closeDialog();
      };
    };
  }

  /* ---------- Putting the page in order ---------- */
  function body(route, id) {
    const film = route === "title" && films.find((f) => f[0] === id);
    const show = route === "show" && shows.find((s) => s.id === id);
    if (!film && !show) return;
    const sheet = view.querySelector(".title .film-sheet");
    if (!sheet || view.querySelector(".lo-about")) return;
    view.classList.add("lo-body", `lo-${mode}`);
    // The bylines move to the details; the side facts become the facts.
    sheet.querySelectorAll(".sheet-byline").forEach((b) => b.remove());
    sheet.querySelector(".sheet-side dl")?.remove();
    sheet.insertAdjacentHTML("afterend", details(id, show || null));

    labelFact(id, film ? bareTitle(film[1], film[2]) : show.title, film ? film[2] : show.year);
    const one = (sel) => view.querySelector(sel);
    const credits = one(".credits");
    const cast = castRow(id, film ? filmCredits[id].cast : show.cast, route);
    const castEl = cast ? fragment(cast) : null;
    credits?.remove();
    let partOf = one(".bs-strip");
    let inCollections = one(".cl-in");
    const files = one(".adm-files");
    if (mode === "sparse") {
      partOf?.remove();
      inCollections?.remove();
      partOf = inCollections = null;
      one(".movie-shelf.extras")?.remove();
    }
    const extras = extrasSlot(id, show) || null;
    const like = likeThis(id, show);
    const where = whereToWatch(id);
    const order = show
      ? [one(".episodes"), castEl, extras, like && fragment(like), inCollections, where && fragment(where), files]
      : [partOf, castEl, extras, like && fragment(like), inCollections, where && fragment(where), files];
    let at = view.querySelector(".lo-about");
    order.filter(Boolean).forEach((el) => {
      at.after(el);
      at = el;
    });
    view.querySelectorAll(".lo-body .poster-row").forEach((row) => shelfObserver.observe(row));
  }
  function fragment(html) {
    const t = document.createElement("template");
    t.innerHTML = html.trim();
    return t.content.firstElementChild;
  }

  // Placeholder works (waiting for a match, or not fetched yet: states.js)
  // keep their own page, and nothing is drawn while the page is loading.
  const leaveAlone = (id) =>
    window.boshPlaceholderKind?.(id) ||
    view.getAttribute("aria-busy") === "true" ||
    view.querySelector(".raw-sheet") ||
    (id.startsWith("film-") && !filmCredits[id]);
  renderHooks.push((parts) => {
    const [route, id, sub] = parts;
    if (id && leaveAlone(id)) return;
    if ((route === "title" || route === "show") && id && sub === "cast") return castPage(id, route);
    if ((route === "title" || route === "show") && id) body(route, id);
  });

  /* ---------- The mockup's controls ---------- */
  function beforeNote() {
    return `<p class="mock-note">Showing today's page. <a href="${here({ body: "" })}">Show the new one</a></p>`;
  }
  function here(q, hash) {
    const url = new URL(location.href);
    if (hash !== undefined) url.hash = hash;
    for (const [k, v] of Object.entries(q)) {
      if (v) url.searchParams.set(k, v);
      else url.searchParams.delete(k);
    }
    return url.href;
  }
  addMock(
    "The page below the hero",
    `<a href="${here({ body: "", like: "" }, "title/film-521035514")}">A full film: box set, 29 credits, collections, every fact</a>
    <a href="${here({ body: "", like: "" }, "title/film-6821732138")}">A full film with a logo; a person with no photo</a>
    <a href="${here({ body: "", like: "" }, "title/film-6800063149")}">A film with an original title in another language</a>
    <a href="${here({ body: "sparse", like: "" }, "title/film-6805950597")}">A sparse film: no cast, no box set, two facts</a>
    <a href="${here({ body: "", like: "" }, "show/show-slow-horses")}">A full show: episodes, extras, cast</a>
    <a href="${here({ body: "sparse", like: "" }, "show/show-widows-bay")}">A sparse show</a>
    <a href="${here({ body: "", like: "" }, "title/film-521035514/cast")}">See all: the full cast &amp; crew, searchable</a>
    <a href="${here({ body: "", like: "none" }, "title/film-6821732138")}">More like this with nothing to show</a>
    <a href="${here({ body: "before", like: "" }, "title/film-521035514")}">Today's page, to compare</a>
    <p class="mock-note">The studios, networks, taglines, scores, services and the original title here are made up for the mockup, not the works' own.</p>`,
  );
})();
