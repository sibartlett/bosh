const tour = document.querySelector(".tour-body");
const chapters = [...tour.querySelectorAll(".chapter")];
const links = [...document.querySelectorAll(".chapter-nav a")];
const visual = tour.querySelector(".visual");
const wide = matchMedia("(min-width:900px) and (min-height:660px)");
let current = -1;

function showChapter(index) {
  if (current === index) return;
  links[current]?.removeAttribute("aria-current");
  links[index].setAttribute("aria-current", "location");
  current = index;
  if (!wide.matches) return;

  const source = chapters[index].querySelector(".chapter-media");
  visual.replaceChildren(...[...source.children].map((child) => child.cloneNode(true)));
  visual.classList.toggle("is-phone", source.classList.contains("is-phone"));
  visual.getAnimations().forEach((animation) => animation.cancel());
  visual.classList.remove("is-changing");
  requestAnimationFrame(() => visual.classList.add("is-changing"));
}

if ("IntersectionObserver" in window) {
  let observer;
  let laidOut;
  function updateLayout() {
    // The observer's band and the scroll tour depend only on the height and the wide layout.
    const layout = `${innerHeight} ${wide.matches}`;
    if (layout === laidOut) return;
    laidOut = layout;
    observer?.disconnect();
    tour.toggleAttribute("data-scroll-tour", wide.matches);
    const line = Math.round(innerHeight * 0.4);
    const index = chapters.findLastIndex((chapter) => chapter.getBoundingClientRect().top <= line);
    current = -1;
    links.forEach((link) => link.removeAttribute("aria-current"));
    showChapter(Math.max(0, index));

    observer = new IntersectionObserver(
      (entries) => {
        const active = entries.findLast((entry) => entry.isIntersecting);
        if (active) showChapter(chapters.indexOf(active.target));
      },
      { rootMargin: `-${line}px 0px -${innerHeight - line - 2}px 0px` },
    );
    chapters.forEach((chapter) => observer.observe(chapter));
  }

  window.addEventListener("resize", updateLayout);
  updateLayout();
}
