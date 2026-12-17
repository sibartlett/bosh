const find = (selector) => document.querySelector(selector);
const topics = find("#topics");
const outline = find("#outline");
const tasks = [...document.querySelectorAll(".paths a")];
const articles = [...document.querySelectorAll("article")];
const drawer = find("#drawer");
const finder = find("#finder");
const input = find("input");
const results = find("#results");

function link(target) {
  const anchor = document.createElement("a");
  anchor.href = "#" + target.id;
  anchor.textContent = target.textContent;
  return anchor;
}

for (const group of document.querySelectorAll(".paths section")) {
  topics.append(group.querySelector("h2").cloneNode(true));
  for (const anchor of group.querySelectorAll("a")) {
    if (articles.includes(find(anchor.hash))) topics.append(anchor.cloneNode(true));
    anchor.insertAdjacentHTML("beforeend", '<svg><use href="#arrow"/></svg>');
  }
}
const mobile = topics.cloneNode(true);
mobile.removeAttribute("id");
drawer.append(mobile);

function render() {
  const target = document.getElementById(location.hash.slice(1));
  const article = target?.closest("article");
  document.body.classList.toggle("reading", Boolean(article));
  for (const page of articles) page.hidden = page !== article;
  for (const anchor of document.querySelectorAll("nav[aria-label=Guides] a")) {
    if (anchor.hash === "#" + (article?.id ?? "home")) anchor.setAttribute("aria-current", "page");
    else anchor.removeAttribute("aria-current");
  }
  find(".sections")?.remove();
  outline.replaceChildren();
  const headings = article?.querySelectorAll("h2");
  if (headings?.length) {
    outline.append("On this page", ...Array.from(headings, link));
    const sections = document.createElement("details");
    sections.className = "sections";
    sections.innerHTML = "<summary>On this page</summary>";
    sections.append(...Array.from(headings, link));
    article.querySelector("h1 + p").after(sections);
  }
  document.title = (article?.querySelector("h1").textContent ?? "Documentation") + " · Bosh";
  if (target?.matches("h2")) {
    target.tabIndex = -1;
    target.focus();
    target.scrollIntoView();
  } else {
    find("main").focus({ preventScroll: true });
    window.scrollTo(0, 0);
  }
}
find(".skip").onclick = (event) => {
  event.preventDefault();
  find("main").focus();
};
window.addEventListener("hashchange", render);
render();

function search() {
  const query = input.value.trim().toLowerCase();
  const titleMatches = (anchor) => anchor.textContent.toLowerCase().includes(query);
  const matches = [
    ...tasks.filter(titleMatches),
    ...tasks.filter((anchor) => !titleMatches(anchor) && find(anchor.hash).textContent.toLowerCase().includes(query)),
  ];
  results.replaceChildren(...matches.map((anchor) => anchor.cloneNode(true)));
  if (!matches.length) {
    results.append("No guides found. Try a shorter search.", topics.firstElementChild.cloneNode(true));
  }
}
function openSearch() {
  input.value = "";
  search();
  finder.showModal();
}
input.oninput = search;
for (const button of document.querySelectorAll(".search")) button.onclick = openSearch;
find("#menu").onclick = () => drawer.showModal();
for (const dialog of [drawer, finder]) {
  dialog.onclick = (event) => {
    const anchor = event.target.closest("a");
    if (anchor || event.target.closest("button")) dialog.close();
    if (anchor?.hash === location.hash) render();
  };
}
document.addEventListener("keydown", (event) => {
  if (event.key === "/" && !find("dialog[open]") && !event.metaKey && !event.ctrlKey && !event.altKey) {
    event.preventDefault();
    openSearch();
  }
  if (event.target === input && event.key === "Enter" && !event.isComposing) results.querySelector("a")?.click();
});
const theme = find("#theme");
function setTheme(dark) {
  document.body.classList.toggle("dark", dark);
  theme.setAttribute("aria-pressed", String(dark));
}
setTheme(matchMedia("(prefers-color-scheme: dark)").matches);
theme.onclick = () => setTheme(!document.body.classList.contains("dark"));
