// Title logos (DESIGN.md#title-logos; specs/web.md#title-logos): a work's
// logo in place of its title where the title already sits over art. Loaded
// after the feature scripts; it redraws the titles index.html drew, after
// every page (renderHooks).
//
// The mockup's switches, in the address:
//   ?logos=c        Option C (the default): Home's carousel only.
//                   A work's page keeps its serif title on the page's surface.
//   ?logos=a        Option A: Home's carousel, and a work's page puts its logo
//                   on the backdrop (bottom left, over a dark gradient), its
//                   title kept as a heading for screen readers only.
//   ?logos=b        Option B (recommended): a work's page is led by its backdrop, with no
//                   poster: the logo (or the title as text) and the facts sit
//                   on night beside or below the picture, never on it.
//   ?bfallback=blur|plain  B with no backdrop: the poster blurred and
//                   enlarged (the default, recommended), or a plain night panel.
//   ?backdrop=none  The work's page pretends it has no backdrop.
//   ?seasons=posters|tabs  B's seasons as poster tiles (the default) or tabs.
//   ?busy=1         Home's carousel leads with the busiest backdrop (The Sheep
//                   Detectives: a cast lined up edge to edge on a bright sky).
//   ?logoload=wait  Each logo comes 1.2 s after the page: its box is held at
//                   its own size, and it fades in.
//   ?logoload=slow  Each logo comes 3.5 s after the page: the title shows as
//                   text after 2 s, and the logo crossfades over it.
//   ?logoload=fail  No logo comes: the title shows as text after 2 s.
//   ?darklogo=shadow|plate  A dark logo drawn over art with a soft light
//                   shadow, or on a light plate: both tried and rejected, so
//                   the owner can see why (by default a dark logo isn't drawn).
//   ?slide=N        Home's carousel opens on slide N (1 to 6).
//
// The logos are fictional lettering made for the mockup (logos/), not the
// films' own: the server's are TMDB's transparent PNGs.
(() => {
  const params = new URLSearchParams(location.search);
  const option = ["a", "b"].includes(params.get("logos")) ? params.get("logos") : "c";
  const fallback = params.get("bfallback") === "plain" ? "plain" : "blur";
  const noBackdrop = params.get("backdrop") === "none";
  const seasonPosters = params.get("seasons") !== "tabs";
  const load = ["wait", "slow", "fail"].includes(params.get("logoload")) ? params.get("logoload") : "";
  const darkTry = ["shadow", "plate"].includes(params.get("darklogo")) ? params.get("darklogo") : "";
  document.documentElement.dataset.logos = option;

  // What the server gives with a work: its chosen logo's picture (address,
  // width and height, as every picture comes) and `logo_tone`. Stick's is
  // the tall, square one; Dark Matter's the wide, short one; Heart of the
  // Beast's is dark; Spider-Man: Brand New Day has none.
  const LOGOS = {
    "film-6821732138": { src: "logos/the-odyssey.png", width: 612, height: 236, tone: "light" },
    "show-stick": { src: "logos/stick.png", width: 488, height: 521, tone: "light" },
    "film-6808370288": { src: "logos/heart-of-the-beast.png", width: 487, height: 250, tone: "dark" },
    "show-dark-matter": { src: "logos/dark-matter.png", width: 1041, height: 69, tone: "light" },
    "show-slow-horses": { src: "logos/slow-horses.png", width: 660, height: 241, tone: "light" },
    "film-6800063149": { src: "logos/the-sheep-detectives.png", width: 458, height: 282, tone: "light" },
  };
  // ?busy=1: the busiest backdrop leads Home's carousel (films' order sets it).
  if (params.get("busy") === "1") {
    const at = films.findIndex((f) => f[0] === "film-6800063149");
    if (at > 0) films.unshift(...films.splice(at, 1));
  }
  // Other logos TMDB offers, for Choose artwork's Logo tab (admin.js).
  const OTHERS = {
    "film-6821732138": [
      { src: "logos/the-odyssey-dark.png", width: 612, height: 236, tone: "dark", from: "TMDB · English" },
    ],
  };
  const chosen = {};
  // The logo shown for a work: the owner's choice (Choose artwork), else the server's.
  function logoOf(id) {
    if (chosen[id] === "none") return null;
    return chosen[id] || LOGOS[id] || null;
  }
  window.boshLogos = {
    option,
    of: logoOf,
    offered: (id) => [...(LOGOS[id] ? [{ ...LOGOS[id], from: "TMDB · English" }] : []), ...(OTHERS[id] || [])],
    // Choose artwork saved a logo, or "none" for the title as text.
    // The titles redraw in place, so the dialog's opener (and focus) stay.
    choose(id, logo) {
      if (logo) chosen[id] = logo;
      else delete chosen[id];
      redraw(id);
    },
    chosen: (id) => chosen[id],
  };

  // Whether a logo is drawn over art: a dark one isn't (unless the mockup
  // is showing what was tried), so the title shows as text.
  const drawn = (logo) => logo && (logo.tone !== "dark" || darkTry);

  // The logo's picture at the widths offered (the server's fixed widths;
  // the browser picks by the laid-out width in `sizes` and the screen's density).
  const srcset = (logo) => [480, 720, 1080, 1600].map((w) => `${logo.src}?width=${w} ${w}w`).join(", ");

  // The title's box: the text title and the logo stacked in one cell, so
  // the logo's box is held at its own size (from its width and height)
  // before it comes, and the text can take its place. The heading's name
  // is always the text: the logo is drawn, not read (alt="").
  function logoMarkup(logo, sizes) {
    return `<img class="title-logo${logo.tone === "dark" ? ` is-dark try-${darkTry}` : ""}" src="${logo.src}" srcset="${srcset(logo)}" sizes="${sizes}" width="${logo.width}" height="${logo.height}" alt="" style="--ratio: ${logo.width} / ${logo.height}" decoding="async">`;
  }

  // Bring a logo in: held until the mockup's delay, then faded in once
  // decoded. Not here after 2 s (or failed), the text title fades in, and a
  // late logo crossfades over it.
  function arrive(box) {
    const img = box.querySelector(".title-logo");
    if (!img) return;
    const src = img.getAttribute("src");
    const set = img.getAttribute("srcset");
    if (load) {
      img.removeAttribute("src");
      img.removeAttribute("srcset");
    }
    box.dataset.logo = "coming";
    const text = setTimeout(() => {
      if (box.dataset.logo === "coming") box.dataset.logo = "text";
    }, 2000);
    // A logo swapped out meanwhile (Choose artwork) no longer speaks for the box.
    const mine = () => box.contains(img);
    const shown = () => {
      clearTimeout(text);
      if (mine()) box.dataset.logo = box.dataset.logo === "text" ? "crossfade" : "shown";
    };
    const failed = () => {
      clearTimeout(text);
      if (mine()) box.dataset.logo = "failed";
    };
    img.addEventListener("error", failed);
    if (load === "fail") return;
    const bring = () => {
      if (load) {
        if (set) img.srcset = set;
        img.src = src;
      }
      img
        .decode()
        .then(shown)
        .catch(() => {
          if (!img.complete || !img.naturalWidth) failed();
        });
    };
    if (load === "wait") setTimeout(bring, 1200);
    else if (load === "slow") setTimeout(bring, 3500);
    else bring();
  }

  // Home's carousel: each slide's title becomes its logo.
  function heroLogos() {
    const compact = !!document.querySelector(".home-continue .resume-item");
    view.querySelectorAll(".home-feature .hero-copy").forEach((copy) => {
      const title = copy.querySelector(".hero-title");
      const link = title?.querySelector("a");
      if (!link || title.classList.contains("title-box")) return;
      const id = link.getAttribute("href").split("/")[1];
      const logo = logoOf(id);
      if (!drawn(logo)) return;
      const name = link.textContent;
      title.classList.add("title-box");
      link.innerHTML = `<span class="title-text">${escapeText(name)}</span>${logoMarkup(
        logo,
        compact ? "(max-width: 680px) min(80vw, 300px), 440px" : "(max-width: 680px) min(80vw, 300px), 500px",
      )}`;
      arrive(title);
    });
    const slide = Number(params.get("slide"));
    if (slide > 1 && !heroLogos.moved) {
      heroLogos.moved = true;
      const next = view.querySelector('.home-feature [data-feature-step="1"]');
      for (let i = 1; i < slide; i++) next?.click();
    }
  }

  // Option A: a work's page puts its logo on the backdrop, and its title
  // becomes a heading for screen readers. With no logo, a dark one, or no
  // backdrop, the page keeps its title as text, as in option C.
  function pageLogo(id) {
    const banner = view.querySelector(".title .film-banner");
    if (banner && noBackdrop) {
      banner.querySelectorAll(":scope > img").forEach((img) => img.remove());
      banner.classList.add("poster-only");
    }
    if (option === "b") return pageLead(id);
    if (option !== "a") return;
    const heading = view.querySelector(".title .sheet-info h1");
    const logo = logoOf(id);
    if (!banner || !heading || !drawn(logo) || banner.querySelector(".banner-logo")) return;
    banner.insertAdjacentHTML(
      "beforeend",
      `<div class="banner-logo title-box" aria-hidden="true">${logoMarkup(logo, "(max-width: 680px) 60vw, 440px")}</div>`,
    );
    const box = banner.querySelector(".banner-logo");
    // The logo shows only on a backdrop, and only once it has come: until
    // then, or if it never does, the heading shows as text.
    const place = () => {
      if (!banner.contains(box)) return watch.disconnect();
      const art = !banner.classList.contains("poster-only") && !["text", "failed"].includes(box.dataset.logo);
      banner.classList.toggle("has-logo", art);
      heading.classList.toggle("logo-heading", art);
      view.querySelector(".film-sheet")?.classList.toggle("has-banner-logo", art);
    };
    // The backdrop is attached after the page draws (attachBackdrop).
    const watch = new MutationObserver(place);
    watch.observe(banner, { attributes: true, attributeFilter: ["class"] });
    watch.observe(box, { attributes: true, attributeFilter: ["data-logo"] });
    watch.observe(banner, { childList: true });
    arrive(box);
    place();
  }

  // Option B: the page is led by its backdrop, with no poster. The picture
  // keeps to the right on wide screens (its left edge fading into night) and
  // to the top on phones (its foot fading into a night band); the logo, or
  // the title as text, and the facts sit on that night, never on the picture.
  // Play and the rest stay on the page's surface below. Without a backdrop:
  // the poster blurred and enlarged, else a plain night panel.
  function pageLead(id) {
    const banner = view.querySelector(".title .film-banner");
    const sheet = view.querySelector(".title .film-sheet");
    const info = sheet?.querySelector(".sheet-info");
    const heading = info?.querySelector("h1");
    if (!banner || !info || !heading || banner.querySelector(".b-copy")) return;
    sheet.classList.add("b-sheet");
    const poster = sheet.querySelector(".sheet-poster")?.getAttribute("src");
    const place = () => {
      const art = !banner.classList.contains("poster-only") && !noBackdrop;
      banner.classList.toggle("b-art", art);
      banner.classList.toggle("b-fallback", !art);
      banner.dataset.fallback = art ? "" : poster && fallback === "blur" ? "blur" : "plain";
      if (!art && banner.dataset.fallback === "blur" && !banner.querySelector(".b-blur"))
        banner.insertAdjacentHTML("afterbegin", `<img class="b-blur" src="${poster}" alt="">`);
    };
    banner.classList.add("b-lead");
    banner.insertAdjacentHTML("beforeend", `<div class="b-copy"></div>`);
    banner.querySelector(".b-copy").append(info);
    leadTitle(heading, id);
    place();
    new MutationObserver(place).observe(banner, { attributes: true, attributeFilter: ["class"] });
    // A show's seasons keep their posters, as tiles in place of the tabs.
    const show = id.startsWith("show-") && shows.find((s) => s.id === id);
    const tabs = view.querySelector(".season-tabs");
    if (show && tabs && seasonPosters && show.seasons.every((s) => s.poster)) {
      tabs.classList.add("has-posters");
      tabs.querySelectorAll("[data-season]").forEach((tab) => {
        const season = show.seasons.find((s) => String(s.number) === tab.dataset.season);
        tab.insertAdjacentHTML("afterbegin", `<img src="${season.poster}" alt="" loading="lazy">`);
      });
      // The tiles are wider than the tabs were: bring the chosen one back to the middle.
      const on = tabs.querySelector('[aria-selected="true"]');
      if (on) {
        const a = on.getBoundingClientRect(),
          b = tabs.getBoundingClientRect();
        tabs.scrollLeft += a.left - b.left - (tabs.clientWidth - a.width) / 2;
      }
    }
  }

  // B's heading: the logo, or the title as text.
  function leadTitle(heading, id) {
    const logo = logoOf(id);
    if (!drawn(logo)) return;
    heading.classList.add("title-box");
    heading.innerHTML = `<span class="title-text">${escapeText(heading.textContent)}</span>${logoMarkup(
      logo,
      "(max-width: 680px) 70vw, 400px",
    )}`;
    arrive(heading);
  }

  // A title box back to its text (the logo it held is gone).
  function untitle(box) {
    const text = box.querySelector(".title-text")?.textContent;
    if (text != null) (box.querySelector("a") || box).textContent = text;
    box.classList.remove("title-box");
    delete box.dataset.logo;
  }

  // After Choose artwork: the work's titles drawn again with its new logo.
  function redraw(id) {
    view.querySelectorAll(".home-feature .hero-title.title-box").forEach((title) => {
      if (title.querySelector("a")?.getAttribute("href").split("/")[1] === id) untitle(title);
    });
    if (view.querySelector(".home-feature")) heroLogos();
    if (location.hash.slice(1).split("/")[1] !== id) return;
    if (option === "a") {
      view.querySelector(".title .banner-logo")?.remove();
      view.querySelector(".title .film-banner")?.classList.remove("has-logo");
      view.querySelector(".title .sheet-info h1")?.classList.remove("logo-heading");
      view.querySelector(".title .film-sheet")?.classList.remove("has-banner-logo");
      pageLogo(id);
    } else if (option === "b") {
      const heading = view.querySelector(".title .b-copy h1");
      if (!heading) return;
      if (heading.classList.contains("title-box")) untitle(heading);
      leadTitle(heading, id);
    }
  }

  renderHooks.push((parts) => {
    const [route0, id] = parts;
    if (!route0 || route0 === "home") heroLogos();
    if ((route0 === "title" || route0 === "show") && id) pageLogo(id);
  });

  // The mockup's controls.
  const here = (q, hash) => {
    const url = new URL(location.href);
    if (hash !== undefined) url.hash = hash;
    for (const [k, v] of Object.entries(q)) {
      if (v) url.searchParams.set(k, v);
      else url.searchParams.delete(k);
    }
    return url.href;
  };
  const group = addMock(
    "Title logos",
    `<label>Option <select data-logo-option>
      <option value="c"${option === "c" ? " selected" : ""}>C: over art only</option>
      <option value="a"${option === "a" ? " selected" : ""}>A: also on a work's backdrop</option>
      <option value="b"${option === "b" ? " selected" : ""}>B: a work's page led by its backdrop, no poster (recommended)</option>
    </select></label>
    <label>Arriving <select data-logo-load>
      <option value=""${!load ? " selected" : ""}>With the page</option>
      <option value="wait"${load === "wait" ? " selected" : ""}>After 1.2 s: box held, fades in</option>
      <option value="slow"${load === "slow" ? " selected" : ""}>After 3.5 s: text first, crossfades</option>
      <option value="fail"${load === "fail" ? " selected" : ""}>Never: the text title</option>
    </select></label>
    <label>A dark logo <select data-logo-dark>
      <option value=""${!darkTry ? " selected" : ""}>The text title (chosen)</option>
      <option value="shadow"${darkTry === "shadow" ? " selected" : ""}>Tried: a soft light shadow</option>
      <option value="plate"${darkTry === "plate" ? " selected" : ""}>Tried: on a light plate</option>
    </select></label>
    <a href="${here({ fresh: "1", slide: "" }, "home")}">Home, full carousel (light logo)</a>
    <a href="${here({ fresh: "1", slide: "2" }, "home")}">Home, a tall logo (Stick)</a>
    <a href="${here({ fresh: "1", slide: "3" }, "home")}">Home, a dark logo (Heart of the Beast)</a>
    <a href="${here({ fresh: "1", slide: "4" }, "home")}">Home, a wide logo (Dark Matter)</a>
    <a href="${here({ fresh: "1", slide: "5" }, "home")}">Home, no logo (Spider-Man)</a>
    <a href="#title/film-6821732138">A film with a light logo</a>
    <a href="#title/film-6808370288">A film with a dark logo</a>
    <a href="#show/show-dark-matter">A show with a wide logo</a>
    <a href="#show/show-stick">A show with a tall logo</a>
    <a href="${here({ fresh: "1", busy: "1", slide: "" }, "home")}">Home, the busiest backdrop</a>
    <a href="#title/film-6800063149">A film with the busiest backdrop</a>
    <a href="#title/film-6805950597">A film with a plain landscape and no logo</a>
    <a href="#show/show-slow-horses/season-5">A show's season (B: season posters)</a>
    <a href="${here({ backdrop: "none" }, "title/film-6821732138")}">A film without a backdrop</a>`,
  );
  const reload = (k, v) => (location.href = here({ [k]: v }));
  group.querySelector("[data-logo-option]").onchange = (e) =>
    reload("logos", e.target.value === "c" ? "" : e.target.value);
  group.querySelector("[data-logo-load]").onchange = (e) => reload("logoload", e.target.value);
  group.querySelector("[data-logo-dark]").onchange = (e) => reload("darklogo", e.target.value);
})();
