// The mockup's shared sample data and controls, loaded after index.html's
// own script and before the feature scripts (states.js, player.js, admin.js).
// Not part of Bosh: the real client gets all of this from the server.

// Which sample state the page shows. Kept in the query, so a link can open
// a state directly: index.html?state=filling#home. The states are:
//   normal    a full, well-matched library (the default)
//   empty     a new server with no library yet
//   filling   the first scan running, works arriving as they're found
//   loading   skeletons while the page's data loads
//   offline   the server out of reach, retrying
//   signedout signed out elsewhere (goes back to sign-in, saying why)
//   newer     a newer server, offering to reload
// The account's profiles, as signin.html's "Who's watching?" lists them.
// Roles are the profile's (accounts.md → Roles): Simon's is Owner. limited: it has limits on what it sees (household.js).
const sampleProfiles = {
  simon: { id: "simon", name: "Simon", role: "Owner", admin: true, tone: 1 },
  alex: { id: "alex", name: "Alex", role: "Member", admin: false, tone: 2 },
  robin: { id: "robin", name: "Robin", role: "Member", admin: false, limited: true, tone: 3 },
  kids: { id: "kids", name: "Kids", role: "Member, with limits for children", admin: false, limited: true, tone: 4 },
};
// A bigger household, to show the user menu with more profiles than it
// fits (the Profiles group in the mockup panel). signin.html adds them too.
const moreProfiles = {
  jamie: { id: "jamie", name: "Jamie", role: "Member", admin: false, tone: 2 },
  sam: { id: "sam", name: "Sam", role: "Member", admin: false, tone: 3 },
  nana: { id: "nana", name: "Nana", role: "Member", admin: false, tone: 1 },
  theo: { id: "theo", name: "Theo", role: "Member, with limits for children", admin: false, limited: true, tone: 4 },
};
let manyProfiles = false;
try {
  manyProfiles = sessionStorage.getItem("bosh-many-profiles") === "1";
} catch {}
if (manyProfiles) Object.assign(sampleProfiles, moreProfiles);
let chosenProfile = "simon";
try {
  chosenProfile = sessionStorage.getItem("bosh-profile") || "simon";
} catch {}
// The invitation example opens a new member's main profile, an account of its own with what
// signin.html kept for this tab. A profile is named by its sign-in name until they change it.
const joinedAs = { sign: "sam", method: "", email: "", mailed: false };
if (chosenProfile === "joined") {
  try {
    Object.assign(joinedAs, JSON.parse(sessionStorage.getItem("bosh-joined")));
  } catch {}
  sampleProfiles.joined = { id: "joined", name: joinedAs.sign, role: "Member", admin: false, tone: 2 };
}
const mock = {
  state: new URLSearchParams(location.search).get("state") || "normal",
  // The profile chosen on the sign-in page (Simon's unless another was).
  profile: sampleProfiles[chosenProfile] || sampleProfiles.simon,
  // Whether the signed-in profile is an administrator.
  admin: (sampleProfiles[chosenProfile] || sampleProfiles.simon).admin,
  // Whether administration was confirmed in the last 4 hours.
  confirmed: false,
};
// theme.js drew the stored profile's look before this ran; draw the one
// actually chosen, in case the stored one isn't among the samples.
window.boshTheme?.use(mock.profile.id);
function setMockState(state) {
  const url = new URL(location.href);
  if (state === "normal") url.searchParams.delete("state");
  else url.searchParams.set("state", state);
  location.href = url.href;
}

// The server's libraries and their locations, for Settings, setup and the
// states. Feature scripts may add fields; keep the ones here as they are.
const serverSample = {
  name: "Living room server",
  version: "0.1.0",
  libraries: [
    {
      id: "library",
      name: "Movies",
      kind: "movies",
      locations: [
        {
          id: "loc-movies",
          path: "/volume1/media/Movies",
          finds: "watching",
          online: true,
          lastScan: "2026-11-24T06:12",
          files: 1342,
        },
        {
          id: "loc-movies-4k",
          path: "/mnt/nas/Movies 4K",
          finds: "polling",
          every: "every 6 hours",
          online: false,
          offlineSince: "2026-11-24T05:40",
          lastScan: "2026-11-24T00:00",
          files: 212,
        },
      ],
    },
    {
      id: "kids-movies",
      name: "Kids Movies",
      kind: "movies",
      locations: [
        {
          id: "loc-kids",
          path: "/volume1/media/Kids",
          finds: "watching",
          online: true,
          lastScan: "2026-11-24T06:12",
          files: 0,
        },
        // A USB disk unplugged: the household test (PLAN.md, phase 1b). Toy
        // Story 5's HD copy is here; its 4K copy is in Movies, which Kids
        // doesn't see. Simon can play it; for Kids it's unavailable.
        {
          id: "loc-kids-usb",
          path: "/mnt/usb/Kids",
          finds: "polling",
          every: "every hour",
          online: false,
          offlineSince: "2026-11-24T19:05",
          lastScan: "2026-11-24T18:00",
          files: 14,
        },
      ],
    },
    {
      id: "shows",
      name: "TV Shows",
      kind: "shows",
      locations: [
        {
          id: "loc-tv",
          path: "/volume1/media/TV",
          finds: "watching",
          online: true,
          lastScan: "2026-11-24T06:14",
          files: 4810,
          // So many went missing at once that the scan holds them (Settings → Libraries).
          missing: 120,
        },
        {
          id: "loc-tv-archive",
          path: "/volume1/media/TV archive",
          finds: "watching",
          online: true,
          lastScan: "2026-11-24T06:14",
          files: 312,
          // Held for a drive mounted inside it Bosh can't find.
          missing: 48,
          driveAway: 48,
        },
      ],
    },
  ],
  // Works whose only copies are on the offline location: unavailable.
  unavailable: ["film-6830390267", "film-6824669312"],
  // Movies and shows waiting in Needs a match. Each is browsable in its library under
  // the title parsed from its path, marked as waiting, and plays.
  needsMatch: [
    {
      id: "nm-beast",
      library: "library",
      path: "/volume1/media/Movies/Beast (2026)/Beast.2026.1080p.WEB-DL.mkv",
      parsed: { title: "Beast", year: 2026, resolution: "1080p", source: "WEB-DL" },
    },
    {
      id: "nm-lake",
      library: "library",
      path: "/volume1/media/Movies/Home videos/Lake weekend 2024.mp4",
      parsed: { title: "Lake weekend", year: 2024 },
    },
    {
      id: "nm-severance",
      library: "shows",
      // A show waits whole: its folder, and its episodes' files.
      path: "/volume1/media/TV/Severence",
      parsed: { title: "Severence" },
      files: 10,
    },
  ],
  // Works found and grouped but not yet fetched: a title from the path, no
  // poster, no summary.
  noMetadata: [
    {
      id: "raw-sinners",
      library: "library",
      title: "Sinners",
      year: 2025,
      path: "/volume1/media/Movies/Sinners (2025)/Sinners.2025.2160p.mkv",
    },
  ],
  // A work's copies and their files, as probed (admin.js). A work not
  // listed has one copy, described by index.html's formats.
  copies: {
    "film-6791110621": [
      {
        id: "toy5-4k",
        edition: "Theatrical",
        resolution: "4K",
        hdr: "HDR10",
        audio: "Dolby Atmos 7.1",
        size: "24.1 GB",
        location: "loc-movies",
        file: {
          path: "/volume1/media/Movies/Toy Story 5 (2026)/Toy.Story.5.2026.2160p.UHD.mkv",
          container: "Matroska",
          video: "HEVC Main 10 · 3840×2160 · 23.976 fps · 21.4 Mbps",
          hdr: "HDR10",
          audio: ["English · Dolby TrueHD Atmos 7.1 (default)", "English · AC-3 5.1"],
          subtitles: ["English · PGS"],
          runtime: "1h 42m",
          probed: "2026-11-21T03:00",
        },
      },
      {
        id: "toy5-1080",
        edition: "Theatrical",
        resolution: "1080p",
        hdr: "SDR",
        audio: "Dolby Digital Plus 5.1",
        size: "5.8 GB",
        location: "loc-kids-usb",
        file: {
          path: "/mnt/usb/Kids/Toy Story 5 (2026)/Toy.Story.5.2026.1080p.WEB-DL.mkv",
          container: "Matroska",
          video: "H.264 High · 1920×1080 · 23.976 fps · 6.4 Mbps",
          hdr: "None (SDR)",
          audio: ["English · E-AC-3 5.1 (default)", "English · AAC 2.0 · Audio description"],
          subtitles: ["English · SubRip", "English · SubRip · SDH"],
          runtime: "1h 42m",
          probed: "2026-11-20T03:00",
        },
      },
    ],
    "film-1538251548": [
      {
        id: "tenet-4k",
        edition: "Theatrical",
        resolution: "4K",
        hdr: "Dolby Vision",
        audio: "Dolby Atmos 7.1",
        size: "61.8 GB",
        location: "loc-movies-4k",
        file: {
          path: "/mnt/nas/Movies 4K/Tenet (2020)/Tenet.2020.2160p.UHD.BluRay.REMUX.DV.mkv",
          container: "Matroska",
          video: "HEVC Main 10 · 3840×2160 · 23.976 fps · 68.4 Mbps",
          hdr: "Dolby Vision profile 7, HDR10 fallback",
          audio: [
            "English · Dolby TrueHD Atmos 7.1 (default)",
            "English · AC-3 5.1",
            "French · AC-3 5.1",
            "English · AAC 2.0 · Commentary",
          ],
          subtitles: ["English · PGS", "English · PGS · SDH", "French · PGS", "Spanish · PGS"],
          runtime: "2h 30m",
          probed: "2026-11-10T03:12",
        },
      },
      {
        id: "tenet-1080",
        edition: "Theatrical",
        resolution: "1080p",
        hdr: "SDR",
        audio: "Dolby Digital Plus 5.1",
        size: "9.4 GB",
        location: "loc-movies",
        file: {
          path: "/volume1/media/Movies/Tenet (2020)/Tenet.2020.1080p.WEB-DL.DDP5.1.H.264.mkv",
          container: "Matroska",
          video: "H.264 High · 1920×1080 · 23.976 fps · 7.9 Mbps",
          hdr: "None (SDR)",
          audio: ["English · E-AC-3 5.1 (default)", "English · AAC 2.0 · Audio description"],
          subtitles: ["English · SubRip", "English · SubRip · SDH", "English · SubRip · Forced"],
          runtime: "2h 30m",
          probed: "2026-11-02T22:40",
        },
      },
    ],
    "film-6830390267": [
      {
        id: "beast-4k",
        edition: "Theatrical",
        resolution: "4K",
        hdr: "HDR10",
        audio: "Dolby Digital Plus 5.1",
        size: "18.2 GB",
        location: "loc-movies-4k",
        file: {
          path: "/mnt/nas/Movies 4K/The Beast (2026)/The.Beast.2026.2160p.WEB-DL.mkv",
          container: "Matroska",
          video: "HEVC Main 10 · 3840×2160 · 24 fps · 15.1 Mbps",
          hdr: "HDR10",
          audio: ["English · E-AC-3 5.1 (default)"],
          subtitles: ["English · SubRip"],
          runtime: "1h 58m",
          probed: "2026-11-19T04:02",
        },
      },
    ],
    "film-6824669312": [
      {
        id: "talent-4k",
        edition: "Theatrical",
        resolution: "4K",
        hdr: "SDR",
        audio: "AAC 5.1",
        size: "11.6 GB",
        location: "loc-movies-4k",
        file: {
          path: "/mnt/nas/Movies 4K/A Talent for Murder (2026)/A.Talent.for.Murder.2026.2160p.mkv",
          container: "Matroska",
          video: "HEVC Main · 3840×2160 · 24 fps · 12.0 Mbps",
          hdr: "None (SDR)",
          audio: ["English · AAC 5.1 (default)"],
          subtitles: [],
          runtime: "1h 52m",
          probed: "2026-11-20T01:30",
        },
      },
    ],
  },
  // Files that couldn't be read or probed (Settings → Libraries → Files
  // with problems), tried again on the next scan.
  problems: [
    {
      path: "/volume1/media/Movies/Oppenheimer (2023)/Oppenheimer.2023.2160p.mkv",
      reason:
        "The file ends early: it's 38.2 GB, and its index expects 74.6 GB. It may still be copying, or the copy was cut short.",
      since: "2026-11-23T21:04",
    },
    {
      path: "/volume1/media/TV/The Bear/Season 3/The.Bear.S03E07.mkv",
      reason: "Bosh can't read this file: the server's account doesn't have permission.",
      since: "2026-11-22T09:15",
    },
    {
      path: "/volume1/media/Movies/Arrival (2016)/Arrival.2016.1080p.avi",
      reason: "No video or audio stream could be found. The file may be damaged.",
      since: "2026-11-18T14:40",
    },
  ],
};

// The "Mockup states" panel. Feature scripts add their own groups:
//   addMock('Player', '<a href="#play/film-1538251548">Playing</a>')
// returns the group's element, for wiring up its controls.
const mockBody = document.getElementById("mock-body");
function addMock(title, html) {
  const group = document.createElement("div");
  group.className = "mock-group";
  group.innerHTML = `<h2>${title}</h2>${html}`;
  mockBody.append(group);
  return group;
}
// A link with the query the page already has changes only its hash, which
// wouldn't start its sample again: load it anew.
mockBody.addEventListener("click", (e) => {
  const link = e.target.closest('a[href^="?"]');
  if (!link || link.search !== location.search || e.metaKey || e.ctrlKey || e.shiftKey) return;
  e.preventDefault();
  history.pushState(null, "", link.href);
  location.reload();
});
addMock(
  "Sample state",
  `<label>State <select id="mock-state">
  ${[
    ["normal", "Full library"],
    ["empty", "Empty server"],
    ["filling", "First scan running"],
    ["loading", "Loading"],
    ["offline", "Server out of reach"],
    ["signedout", "Signed out elsewhere"],
    ["newer", "Newer server"],
  ]
    .map(([v, l]) => `<option value="${v}"${mock.state === v ? " selected" : ""}>${l}</option>`)
    .join("")}
</select></label>`,
).querySelector("select").onchange = (e) => setMockState(e.target.value);
// tv.js decides from the browser; the mockup can pretend.
const tvSwitch = addMock(
  "Device",
  `<label><input type="checkbox"${window.boshTV?.on ? " checked" : ""}> TV browser (remote's arrows)</label>`,
).querySelector("input");
tvSwitch.onchange = () => window.boshTV.set(tvSwitch.checked);

// The shell shows whose profile it is, and Settings only to administrators.
function syncProfile() {
  const p = mock.profile;
  const role = p.admin === mock.admin ? p.role : mock.admin ? "Administrator" : "Member";
  const button = document.querySelector(".toolbar .profile");
  button.innerHTML = boshInitial(p.name);
  button.className = `profile tone-${p.tone}`;
  button.setAttribute("aria-label", `User menu for ${p.name}`);
  button.title = p.name;
  const panel = document.getElementById("user-panel");
  panel.querySelector("strong").textContent = p.name;
  panel.querySelector("small").textContent = role;
  const avatar = panel.querySelector(".um-avatar");
  avatar.innerHTML = boshInitial(p.name);
  avatar.className = `sw-avatar um-avatar tone-${p.tone}`;
  document.querySelectorAll(".settings-link, .flyout .mobile-settings").forEach((link) => {
    link.style.display = mock.admin ? "" : "none";
  });
}
syncProfile();
renderHooks.push(syncProfile);

// Details in the server's language (Settings → Server → Language). Only
// Tenet is translated here, with its title as released in each language:
// enough to see each script's faces on the poster, the hero, the work's
// page and the player. ?details=ja in the address does the same.
const detailLanguages = {
  ja: [
    "日本語",
    "TENET テネット",
    "「テネット」という言葉だけを手がかりに、世界の存亡をかけて戦う名もなき男。国際的な諜報活動の闇の世界を駆け抜け、時間を超えた任務に挑む。",
  ],
  "zh-Hans": [
    "简体中文",
    "信条",
    "主角仅凭一个词——“信条”——为拯救整个世界而战，他穿梭于国际谍报的暗影世界，执行一项超越真实时间的任务。",
  ],
  "zh-Hant": [
    "繁體中文",
    "天能",
    "主角僅憑一個詞——「天能」——為拯救整個世界而戰，他穿梭於國際諜報的暗影世界，執行一項超越真實時間的任務。",
  ],
  ko: [
    "한국어",
    "테넷",
    "단 하나의 단어 ‘테넷’만을 가지고 전 세계의 생존을 위해 싸우는 주도자는 실제 시간을 넘어서는 임무를 위해 국제 첩보의 어두운 세계로 뛰어든다.",
  ],
  ru: [
    "Русский",
    "Довод",
    "Вооружённый лишь одним словом — «Довод» — и сражающийся за выживание всего мира, Протагонист отправляется в сумеречный мир международного шпионажа, выполняя задание, которое разворачивается за пределами реального времени.",
  ],
  vi: [
    "Tiếng Việt",
    "Tenet: Nhiệm Vụ Đối Nghịch",
    "Chỉ với một từ duy nhất — Tenet — và chiến đấu vì sự sống còn của cả thế giới, Nhân Vật Chính bước vào thế giới mờ ám của hoạt động gián điệp quốc tế, trong một nhiệm vụ diễn ra vượt ngoài thời gian thực.",
  ],
  ar: [
    "العربية",
    "تينيت",
    "مسلحًا بكلمة واحدة فقط — «تينيت» — ويقاتل من أجل بقاء العالم بأسره، يخوض البطل رحلة عبر عالم غامض من التجسس الدولي في مهمة تتكشف خارج حدود الزمن الحقيقي.",
  ],
  he: [
    "עברית",
    "טנט",
    "חמוש במילה אחת בלבד — טנט — ונלחם על הישרדות העולם כולו, הגיבור יוצא למסע בעולם הדמדומים של ריגול בינלאומי, במשימה שתתרחש מעבר לזמן האמיתי.",
  ],
  th: [
    "ไทย",
    "TENET เทเน็ท",
    "ด้วยอาวุธเพียงคำเดียว—เทเน็ท—และการต่อสู้เพื่อความอยู่รอดของโลกทั้งใบ ตัวเอกต้องเดินทางผ่านโลกสนธยาแห่งการจารกรรมระหว่างประเทศ ในภารกิจที่จะคลี่คลายในสิ่งที่อยู่เหนือกาลเวลาจริง",
  ],
  hi: [
    "हिन्दी",
    "टेनेट",
    "केवल एक शब्द — टेनेट — से लैस होकर और पूरी दुनिया के अस्तित्व के लिए लड़ते हुए, नायक अंतरराष्ट्रीय जासूसी की धुंधली दुनिया से गुज़रता है, एक ऐसे मिशन पर जो वास्तविक समय से परे घटित होगा।",
  ],
};
let detailLanguage = new URLSearchParams(location.search).get("details");
try {
  detailLanguage ||= sessionStorage.getItem("bosh-details");
} catch {}
if (detailLanguages[detailLanguage]) {
  const tenet = films.find((f) => f[0] === "film-1538251548");
  [, tenet[1], tenet[4]] = detailLanguages[detailLanguage];
  workLang[tenet[0]] = detailLanguage;
}
addMock(
  "Server language",
  `<label>Details in <select>
  <option value="">English</option>${Object.entries(detailLanguages)
    .map(
      ([code, [name]]) =>
        `<option value="${code}" lang="${code}"${detailLanguage === code ? " selected" : ""}>${name}</option>`,
    )
    .join("")}
</select></label>`,
).querySelector("select").onchange = (e) => {
  try {
    if (e.target.value) sessionStorage.setItem("bosh-details", e.target.value);
    else sessionStorage.removeItem("bosh-details");
  } catch {}
  location.reload();
};
// The cast menu's browsers (index.html's devices): another tab of this browser playing.
{
  const group = addMock(
    "Casting",
    `<label><input type="checkbox" id="mock-other-tab"> Another tab of this browser plays</label>
     <label>Group timing <select id="mock-group-timing"><option>In sync</option><option>Waiting</option><option>Catching up</option></select></label>`,
  );
  group.querySelector("#mock-other-tab").onchange = (e) => {
    otherTab = e.target.checked ? { title: "The Odyssey", paused: false } : null;
    updateDevices();
  };
}
