// Live TV (phase 3, designed ahead of it): the guide, the channel grid, a
// program's detail, the live player with its pause buffer, recordings
// (the schedule with its conflicts, and the rules), and the states: no
// providers yet, a channel offline, a guide that has run out, a profile
// limited to some groups. Settings → Live TV is live-admin.js.
// Loaded after index.html's script and the other feature scripts; uses
// their globals. What live-admin.js and the work pages use is on window.boshLive.
//
// Routes: #live                      the guide (today)
//         #live/day-<n>              the guide on another day (0 to 6)
//         #live/channels             what's on now, for zapping
//         #live/program/<id>         a program's detail, over the guide
//         #live/recordings[/rules]   the schedule, or the rules
//         #live/rule/<id|new-<program>|series-<program>>  a rule's editor
//         #live/watch/<channel>[/state-<name>]           the live player
(() => {
  const esc = escapeText;
  const view = document.querySelector('main');

  // Drawn icons, 24×24, stroked like the rest of the mockup.
  const I = {
    live: 'M12 12h.01 M8.5 8.5a5 5 0 0 0 0 7 M15.5 8.5a5 5 0 0 1 0 7 M5.6 5.6a9 9 0 0 0 0 12.8 M18.4 5.6a9 9 0 0 1 0 12.8',
    star: 'M12 3.8l2.5 5.2 5.6.7-4.1 3.9 1 5.6L12 16.5l-5 2.7 1-5.6-4.1-3.9 5.6-.7z',
    left: 'M14.5 6l-6 6 6 6', right: 'M9.5 6l6 6-6 6', up: 'M6 14.5l6-6 6 6', down: 'M6 9.5l6 6 6-6',
    search: 'M15.5 15.5 21 21 M18 10.5a7.5 7.5 0 1 1-15 0 7.5 7.5 0 0 1 15 0',
    clock: 'M12 7.5V12l3 2 M20.5 12a8.5 8.5 0 1 1-17 0 8.5 8.5 0 0 1 17 0',
    play: 'M8 5.6v12.8a.6.6 0 0 0 .9.5l10.2-6.4a.6.6 0 0 0 0-1L8.9 5.1a.6.6 0 0 0-.9.5z',
    pause: 'M7.5 5h2.5v14H7.5zM14 5h2.5v14H14z',
    rec: 'M12 7a5 5 0 1 0 0 10 5 5 0 0 0 0-10z',
    series: 'M4 7h11v11H4z M8 4h12v12',
    close: 'M6 6l12 12M18 6L6 18',
    alert: 'M12 3.8L2.8 19.5h18.4z M12 9.8v4.6M12 17v.1',
    offline: 'M3 3l18 18 M8.6 5.3A6.5 6.5 0 0 1 18 10.2a4.5 4.5 0 0 1 2.6 7.3 M16.6 19H7a5 5 0 0 1-2.2-9.5',
    guide: 'M3.5 5h17v14h-17z M3.5 9.5h17 M9 9.5V19',
    chUp: 'M7 14l5-5 5 5 M5 19h14', chDown: 'M7 10l5 5 5-5 M5 5h14',
    back10: 'M12 4a8 8 0 1 1-8 8M12 4l2.6-2.4M12 4l2.6 2.4M9.4 10.3l1.5-1v6M15.2 9.3c.9 0 1.5 1.3 1.5 2.9s-.6 2.9-1.5 2.9-1.5-1.3-1.5-2.9.6-2.9 1.5-2.9z',
    fwd10: 'M12 4a8 8 0 1 0 8 8M12 4L9.4 1.6M12 4L9.4 6.4M9.4 10.3l1.5-1v6M15.2 9.3c.9 0 1.5 1.3 1.5 2.9s-.6 2.9-1.5 2.9-1.5-1.3-1.5-2.9.6-2.9 1.5-2.9z',
    toLive: 'M5 6l7 6-7 6z M13 6l7 6-7 6z',
    volume: 'M4 9.5h3.5L12 5.5v13l-4.5-4H4z M15.5 9a4 4 0 0 1 0 6 M18 6.5a7.5 7.5 0 0 1 0 11',
    full: 'M4 9V4h5M15 4h5v5M20 15v5h-5M9 20H4v-5',
    subtitles: 'M3.5 5.5h17v13h-17z M7 11h4M13.5 11h3.5M7 14.5h7M16.5 14.5h.5',
    minimize: 'M6 9l6 6 6-6', keyboard: 'M3 6.5h18v11H3z M7 10h.5M10.5 10h.5M14 10h.5M17 10h.5M7 13.5h.5M17 13.5h.5M9.5 13.5h5',
    swap: 'M4 8h13l-3-3 M20 16H7l3 3',
    link: 'M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1 M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1',
    pencil: 'M4 20h4L19 9l-4-4L4 16z M13.5 6.5l4 4',
    check: 'M5 12.5l4.5 4.5L19 7.5',
    calendar: 'M4 6h16v14H4z M4 10h16 M8 3.5v4 M16 3.5v4',
    lock: 'M6.5 10.5h11v9h-11z M8.5 10.5V8a3.5 3.5 0 0 1 7 0v2.5',
    plus: 'M12 5v14M5 12h14', minus: 'M6 12h12',
    home: 'M4 11l8-7 8 7v9H4z M10 20v-5h4v5',
    tv: 'M3 7h18v13H3z M8 2l4 5 4-5', film: 'M3 5h18v14H3z M7 5v14 M17 5v14 M3 9h4 M3 15h4 M17 9h4 M17 15h4',
    priority: 'M12 4v16 M6 10l6-6 6 6',
  };
  const icon = (n, cls = '') => `<svg class="lv-icon ${cls}" viewBox="0 0 24 24" aria-hidden="true" focusable="false"><path d="${I[n]}"/></svg>`;
  const filled = n => `<svg class="lv-icon lv-filled" viewBox="0 0 24 24" aria-hidden="true" focusable="false"><path d="${I[n]}"/></svg>`;

  /* ---------- The clock ---------- */

  // The mockup's now: Tuesday, November 24, 2026, 8:42 PM. Times are minutes
  // from that day's midnight; a day's guide runs 6:00 AM to 2:00 AM.
  const NOW = 20 * 60 + 42;
  const FROM = 6 * 60, TO = 26 * 60;
  const dayDates = Array.from({ length: 7 }, (_, i) => new Date(2026, 10, 24 + i));
  const dayName = new Intl.DateTimeFormat('en-US', { weekday: 'long' });
  const dayShort = new Intl.DateTimeFormat('en-US', { weekday: 'short', month: 'short', day: 'numeric' });
  const dayLabel = d => d === 0 ? 'Today' : d === 1 ? 'Tomorrow' : dayName.format(dayDates[d]);
  const dayLong = d => `${dayLabel(d)}, ${dayShort.format(dayDates[d]).replace(/^\w+, /, '')}`;
  function clock(m, withDay = false) {
    const mm = ((m % 1440) + 1440) % 1440, h = Math.floor(mm / 60), x = mm % 60;
    return `${(h + 11) % 12 + 1}:${String(x).padStart(2, '0')} ${h < 12 ? 'AM' : 'PM'}`;
  }
  // "8:00–9:00 PM": the first time drops its AM or PM when both share it.
  function span(a, b) {
    const A = clock(a), B = clock(b);
    return A.slice(-2) === B.slice(-2) ? `${A.slice(0, -3)}–${B}` : `${A}–${B}`;
  }
  const mins = n => n >= 60 ? `${Math.floor(n / 60)} hr${n % 60 ? ' ' + (n % 60) + ' min' : ''}` : `${n} min`;
  const whenOn = (d, m) => `${d === 0 ? (m >= 17 * 60 ? 'Tonight' : 'Today') : dayLabel(d)} at ${clock(m)}`;

  /* ---------- Providers, groups and channels ---------- */

  // The providers, in the administrators' order. The connections in use are
  // the sample's: Alex watches Field Sports 1 and Silo records on Drama Box.
  const PROVIDERS = [
    { id: 'iptv', name: 'Northwind IPTV', kind: 'xtream', limit: 2, limitKnown: true, reserve: 1, feeds: 1284, groups: 41 },
    { id: 'hdhr', name: 'HDHomeRun FLEX 4K', kind: 'hdhomerun', limit: 4, limitKnown: true, reserve: 0, feeds: 38, groups: 1 },
    { id: 'm3u', name: 'Backup playlist', kind: 'm3u', limit: 1, limitKnown: false, reserve: 0, feeds: 212, groups: 9 },
  ];
  // Groups in their order on this server: the administrators' where they set it, then the providers'.
  const GROUPS = ['Local', 'News', 'Sport', 'Movies', 'Entertainment', 'Kids', 'Documentaries', 'Music'];
  // [id, number, name, group, monogram, tone, feeds as provider:quality, guide]
  const CH = [
    ['kbsh', '2.1', 'KBSH', 'Local', 'K2', 1, ['hdhr:HD'], 'sd'],
    ['metro', '4.1', 'Metro 4', 'Local', 'M4', 2, ['hdhr:HD', 'iptv:FHD'], 'sd'],
    ['seven', '7.1', 'Seven', 'Local', '7', 3, ['hdhr:HD', 'iptv:HD', 'm3u:SD'], 'sd'],
    ['public', '13.1', 'Public 13', 'Local', 'P13', 4, ['hdhr:HD'], 'sd'],
    ['world', '101', 'World 24', 'News', 'W24', 1, ['iptv:HD', 'm3u:SD'], 'xmltv'],
    ['ledger', '102', 'Ledger Business', 'News', 'LB', 2, ['iptv:HD'], 'xmltv'],
    ['field1', '201', 'Field Sports 1', 'Sport', 'F1', 3, ['iptv:FHD', 'iptv:4K'], 'iptv'],
    ['field2', '202', 'Field Sports 2', 'Sport', 'F2', 3, ['iptv:FHD'], 'iptv'],
    ['racing', '203', 'Racing Live', 'Sport', 'RL', 4, ['m3u:SD'], 'xmltv', 'offline'],
    ['cin1', '301', 'Cinema One', 'Movies', 'C1', 1, ['iptv:FHD', 'm3u:HD'], 'iptv'],
    ['classics', '302', 'Cinema Classics', 'Movies', 'CC', 2, ['iptv:HD'], 'iptv'],
    ['family', '303', 'Cinema Family', 'Movies', 'CF', 3, ['iptv:HD'], 'iptv'],
    ['pilot', '401', 'Pilot', 'Entertainment', 'Pi', 4, ['iptv:FHD'], 'iptv'],
    ['drama', '402', 'Drama Box', 'Entertainment', 'DB', 1, ['iptv:HD', 'm3u:SD'], 'iptv'],
    ['laugh', '403', 'Laugh', 'Entertainment', 'La', 2, ['iptv:HD'], 'iptv'],
    ['tiny', '501', 'Tiny', 'Kids', 'Ti', 3, ['iptv:HD'], 'iptv'],
    ['junior', '502', 'Junior', 'Kids', 'Jr', 4, ['iptv:HD', 'm3u:SD'], 'iptv'],
    ['planet', '601', 'Planet Docs', 'Documentaries', 'PD', 1, ['iptv:HD'], 'iptv'],
    ['loud', '701', 'Loud', 'Music', 'Lo', 2, ['m3u:HD'], null],
  ].map(([id, num, name, group, mono, tone, feeds, guide, state]) => ({ id, num, name, group, mono, tone, feeds: feeds.map(f => { const [prov, q] = f.split(':'); return { prov, q }; }), guide, offline: state === 'offline' }));
  const chById = id => CH.find(c => c.id === id);
  const chLabel = c => `${c.num} ${c.name}`;

  /* ---------- Programs ---------- */

  const showOf = id => shows.find(s => s.id === id);
  const epOf = (id, s, e) => showOf(id)?.seasons.find(x => x.number === s)?.episodes.find(x => x[0] === e);
  const filmOf = id => films.find(f => f[0] === id);
  // A program matched to an episode or a film carries the work's picture and summary.
  const ep = (show, s, e, extra = {}) => ({ work: { kind: 'episode', show, s, e }, ...extra });
  const film = (id, extra = {}) => ({ work: { kind: 'film', id }, ...extra });
  // Tonight, by hand: [start, length, title, details]. Before 6 PM and after, filler from each group's pool.
  const EVENING = {
    kbsh: [[1080, 60, 'KBSH News at 6', { live: true }], [1140, 30, 'Wheel of Chance'], [1170, 30, 'Quiz Night'], [1200, 60, 'Harbor Patrol', { line: 'S3 E8 · Low Tide', fresh: true, rule: 'r-harbor' }], [1260, 60, 'Late Edition'], [1320, 35, 'KBSH News at 10', { live: true }], [1355, 65, 'The Late Hour'], [1420, 60, 'Comedy Hour'], [1480, 80, 'Overnight News']],
    metro: [[1080, 60, 'Metro 4 News', { live: true }], [1140, 60, 'Kitchen Rescue', { line: 'S2 E11' }], [1200, 30, 'Shrinking', ep('show-shrinking', 3, 3)], [1230, 30, 'Shrinking', ep('show-shrinking', 3, 4)], [1260, 60, 'Metro Mysteries'], [1320, 30, 'Metro 4 News at 10', { live: true }], [1350, 60, 'Night Talk', { live: true }], [1410, 150, 'Overnight']],
    seven: [[1080, 60, 'Seven News', { live: true }], [1140, 60, 'Antiques Hunt'], [1200, 60, 'Slow Horses', ep('show-slow-horses', 5, 4)], [1260, 60, 'Slow Horses', ep('show-slow-horses', 5, 5)], [1320, 30, 'Seven News Late', { live: true }], [1350, 70, 'Late with Lou'], [1420, 140, 'Overnight']],
    public: [[1080, 60, 'Evening Report', { live: true }], [1140, 60, 'Nature’s Year', { line: 'Winter' }], [1200, 90, 'Concert Hall', { line: 'The Brahms Requiem' }], [1290, 60, 'Frontline Stories'], [1350, 60, 'Evening Report Late'], [1410, 150, 'Public 13 Overnight']],
    world: [[1080, 30, 'World 24 News', { live: true }], [1110, 30, 'Business Today', { live: true }], [1140, 30, 'World 24 News', { live: true }], [1170, 30, 'Sportsdesk', { live: true }], [1200, 60, 'World Tonight', { live: true }], [1260, 30, 'World 24 News', { live: true }], [1290, 30, 'Clickbait', { line: 'Tech, every week' }], [1320, 60, 'World 24 News', { live: true }], [1380, 180, 'World 24 Overnight', { live: true }]],
    ledger: [[1080, 60, 'Markets Close', { live: true }], [1140, 60, 'Deal or Dud'], [1200, 60, 'The Founders'], [1260, 60, 'Markets Asia', { live: true }], [1320, 240, 'Ledger Overnight']],
    field1: [[1050, 60, 'Pre-match', { live: true }], [1110, 135, 'Football: City v United', { live: true, line: 'Premier Cup, quarter-final' }], [1245, 75, 'Match of the Night'], [1320, 60, 'Fight Night Classics'], [1380, 180, 'Sport Overnight']],
    field2: [[1020, 240, 'Tennis: Finals', { live: true, line: 'Day 6' }], [1260, 60, 'Golf Tonight'], [1320, 60, 'Cycling Highlights'], [1380, 180, 'Field Sports 2 Overnight']],
    racing: [[1080, 120, 'Racing Tonight', { live: true }], [1200, 120, 'Greyhound Racing', { live: true }], [1320, 240, 'Racing Replay']],
    cin1: [[1170, 150, 'Tenet', film('film-1538251548')], [1320, 115, 'Heart of the Beast', film('film-6808370288', { rule: 'r-beast' })], [1435, 125, 'The Hunger Games', film('film-521035514')]],
    classics: [[1080, 115, 'Rear Window', { line: '1954' }], [1195, 130, 'Vertigo', { line: '1958' }], [1325, 120, 'North by Northwest', { line: '1959' }], [1445, 115, 'Rope', { line: '1948' }]],
    family: [[1080, 105, 'Home Alone', film('film-344796733')], [1185, 120, 'Home Alone 2: Lost In New York', film('film-581019360')], [1305, 90, 'Shrek', film('film-1338530881')], [1395, 165, 'Family Overnight']],
    pilot: [[1080, 30, 'Shrinking', ep('show-shrinking', 3, 1)], [1110, 30, 'Shrinking', ep('show-shrinking', 3, 2)], [1140, 60, 'The Comedy Store'], [1200, 60, 'Ted Lasso', ep('show-ted-lasso', 4, 9)], [1260, 60, 'Ted Lasso', ep('show-ted-lasso', 4, 10)], [1320, 60, 'Late Laughs'], [1380, 180, 'Pilot Overnight']],
    drama: [[1080, 60, 'The Night Desk', { line: 'S1 E3 · Proof', rule: 'r-desk' }], [1140, 60, 'Silo', ep('show-silo', 2, 6)], [1200, 60, 'Silo', ep('show-silo', 2, 7, { rule: 'r-silo', recording: true })], [1260, 60, 'Silo', ep('show-silo', 2, 8, { rule: 'r-silo' })], [1320, 60, 'Dark Matter', ep('show-dark-matter', 1, 3)], [1380, 180, 'Drama Box Overnight']],
    laugh: [[1080, 30, 'Sketch Hour'], [1110, 30, 'Sketch Hour'], [1140, 90, 'Stand-up Special', { line: 'Mo Rani: Live at the Palace' }], [1230, 60, 'Panel Show', { fresh: true }], [1290, 60, 'Laugh Lines'], [1350, 210, 'Laugh Overnight']],
    tiny: [[1080, 30, 'Puddle Jumpers'], [1110, 30, 'Moon & Bear'], [1140, 30, 'Night Lights'], [1170, 600, 'Tiny is resting', { line: 'Back at 6:00 AM' }]],
    junior: [[1050, 90, 'Shrek', film('film-1338530881')], [1140, 102, 'Toy Story 5', film('film-6791110621')], [1242, 98, 'The Super Mario Galaxy Movie', film('film-1886871755')], [1340, 220, 'Junior Overnight']],
    planet: [[1080, 60, 'Deep Oceans', { line: 'The Abyss' }], [1140, 60, 'Wild Cities'], [1200, 60, 'The Last Glaciers', { fresh: true }], [1260, 60, 'Deep Oceans', { line: 'The Shallows' }], [1320, 240, 'Planet Docs Overnight']],
  };
  const POOLS = {
    Local: ['Morning Show', 'Midday News', 'Daytime Court', 'Gameshow Gold', 'Afternoon Movie'],
    News: ['World 24 News', 'Newsday', 'Business Today', 'The Briefing'],
    Sport: ['Sport Centre', 'Classic Matches', 'Training Ground', 'Live: Snooker'],
    Movies: ['Matinee', 'Afternoon Feature', 'The Double Bill'],
    Entertainment: ['Repeat Run', 'Quiz Afternoon', 'Home Makeover', 'Talk Back'],
    Kids: ['Cartoon Club', 'Puddle Jumpers', 'Moon & Bear', 'Block Builders'],
    Documentaries: ['Wild Cities', 'How It’s Made Here', 'Deep Oceans'],
    Music: ['Loud'],
  };
  const progCache = {};
  // A channel's programs on a day, as {id, at, len, title, line, work, …}.
  function programs(c, d = 0) {
    const key = c.id + '/' + d;
    if (progCache[key]) return progCache[key];
    let list = [];
    if (c.guide === null) list = [];
    else {
      const evening = (EVENING[c.id] || []).filter(p => p[1]).map(([at, len, title, x = {}]) => {
        const p = { at, len, title, ...x };
        // Tomorrow and after: the evening's shape again, with the next episodes where there are some.
        if (d > 0) {
          Object.assign(p, { recording: false, rule: undefined, fresh: false });
          if (x.work?.kind === 'episode') { const n = x.work.e + d * (x.work.show === 'show-slow-horses' ? 0 : 1); p.work = { ...x.work, e: n }; if (!epOf(p.work.show, p.work.s, n)) { p.work = null; p.line = 'Repeat'; } }
        }
        return p;
      });
      // The daytime is the group's pool, seeded by the channel and the day, so it stays put.
      let t = FROM, seed = [...c.id].reduce((n, ch) => n + ch.charCodeAt(0), d * 7);
      const firstEvening = evening.length ? evening[0].at : TO;
      const pool = POOLS[c.group];
      while (t < firstEvening) {
        const len = [30, 60, 60, 90, 120][seed % 5], title = pool[seed % pool.length];
        list.push({ at: t, len: Math.min(len, firstEvening - t), title, line: '' });
        t += len; seed = (seed * 31 + 7) % 997;
      }
      list.push(...evening);
    }
    list.sort((a, b) => a.at - b.at);
    list.forEach((p, i) => { p.id = `${c.id}-${d}-${i}`; p.ch = c.id; p.day = d; });
    // Tomorrow on Pilot: Stick's new episode, which a rule records (Simon's).
    if (c.id === 'pilot' && d === 1) { const p = list.find(x => x.at === 1260); Object.assign(p, { title: 'Stick', work: { kind: 'episode', show: 'show-stick', s: 2, e: 5 }, fresh: true, rule: 'r-stick', line: '' }); }
    // Thursday at 9: three recordings want Northwind IPTV, which has two connections.
    if (d === 2) {
      if (c.id === 'pilot') { const p = list.find(x => x.at === 1260); Object.assign(p, { title: 'Ted Lasso', work: { kind: 'episode', show: 'show-ted-lasso', s: 4, e: 3 }, line: '', rule: 'r-lasso', conflict: true }); }
      if (c.id === 'drama') { const p = list.find(x => x.at === 1260); Object.assign(p, { title: 'The Night Desk', work: null, line: 'S1 E5 · Sources', rule: 'r-desk', fresh: true }); }
      if (c.id === 'field1') { const p = list.find(x => x.at === 1245) || list.find(x => x.at >= 1200); Object.assign(p, { title: 'Football: Rovers v Albion', work: null, line: 'Premier Cup, semi-final', live: true, rule: 'r-football' }); }
    }
    // Friday: the other airing of Thursday's Ted Lasso, late.
    if (c.id === 'pilot' && d === 3) list.push({ id: `pilot-3-late`, ch: 'pilot', day: 3, at: 1385, len: 30, title: 'Ted Lasso', work: { kind: 'episode', show: 'show-ted-lasso', s: 4, e: 3 }, line: 'Repeat' });
    // A guide that has run out: Schedules Direct's account lapsed, so the antenna channels stop at 10 PM.
    if (S.guideOut && c.guide === 'sd') list = list.filter(p => d === 0 && p.at < 1320).map(p => ({ ...p, len: Math.min(p.len, 1320 - p.at) }));
    progCache[key] = list;
    return list;
  }
  const clearPrograms = () => Object.keys(progCache).forEach(k => delete progCache[k]);
  const progById = id => { const [c, d] = id.split('-'); const ch = chById(c); return ch ? programs(ch, Number(d)).find(p => p.id === id) || (id.endsWith('-') && Number(d) === 0 ? onNow(ch) : null) : null; };
  // (A channel's id and day with no number, as the mockup's links give it, is what's on now.)
  const onNow = c => programs(c, 0).find(p => p.at <= NOW && NOW < p.at + p.len);
  const nextOf = (c, p) => programs(c, p?.day ?? 0).find(x => x.at >= (p ? p.at + p.len : NOW));
  // The work's words and picture.
  function workOf(p) {
    const w = p?.work; if (!w) return null;
    if (w.kind === 'episode') {
      const s = showOf(w.show), e = epOf(w.show, w.s, w.e); if (!s || !e) return null;
      return { kind: 'episode', title: s.title, code: `S${w.s} E${w.e}`, name: e[1], line: `S${w.s} E${w.e} · ${e[1]}`, summary: e[4], art: e[5], backdrop: s.backdrop?.src, href: `#show/${s.id}/season-${w.s}/episode-${w.e}`, key: `${s.id}/${w.s}/${w.e}`, missing: !!e[6]?.missing, aired: e[3], showId: s.id };
    }
    const f = filmOf(w.id); if (!f) return null;
    const num = f[0].replace('film-', '');
    return { kind: 'film', title: bareTitle(f[1], f[2]), line: `${f[2]} · ${f[3]}`, summary: f[4], art: `backdrops/${num}.webp`, backdrop: `backdrops/${num}.webp`, href: `#title/${f[0]}`, year: f[2] };
  }
  const progLine = p => { const w = workOf(p); return w ? (w.kind === 'episode' ? w.line : String(w.year)) : p.line || ''; };

  /* ---------- Recordings ---------- */

  // Rules, as recording rules are: whose, what, which channel, padding, how many to keep, priority.
  const RULES = [
    { id: 'r-silo', kind: 'series', title: 'Silo', work: 'show-silo', episodes: 'all', channel: 'any', before: 1, after: 5, keep: 'all', priority: 'normal', by: 'simon', library: 'TV Shows' },
    { id: 'r-stick', kind: 'series', title: 'Stick', work: 'show-stick', episodes: 'new', channel: 'pilot', before: 0, after: 2, keep: 'all', priority: 'normal', by: 'simon', library: 'TV Shows' },
    { id: 'r-harbor', kind: 'series', title: 'Harbor Patrol', episodes: 'new', channel: 'kbsh', before: 0, after: 0, keep: 'watched', priority: 'normal', by: 'simon', library: 'TV Shows' },
    { id: 'r-desk', kind: 'series', title: 'The Night Desk', episodes: 'all', channel: 'drama', before: 0, after: 2, keep: 'latest', keepN: 5, priority: 'normal', by: 'simon', library: 'TV Shows' },
    { id: 'r-lasso', kind: 'series', title: 'Ted Lasso', work: 'show-ted-lasso', episodes: 'all', channel: 'pilot', before: 0, after: 0, keep: 'latest', keepN: 5, priority: 'low', by: 'priya', library: 'TV Shows' },
    { id: 'r-football', kind: 'program', title: 'Football: Rovers v Albion', channel: 'field1', before: 5, after: 30, keep: 'watched', priority: 'high', by: 'alex', library: 'TV Shows' },
    { id: 'r-beast', kind: 'movie', title: 'Heart of the Beast', work: 'film-6808370288', channel: 'any', before: 2, after: 10, keep: 'all', priority: 'normal', by: 'simon', library: 'Movies' },
  ];
  const ruleById = id => RULES.find(r => r.id === id);
  const PRI = { low: 'Low', normal: 'Normal', high: 'High' };
  const nameOf = id => sampleProfiles?.[id]?.name || id[0].toUpperCase() + id.slice(1);
  const mine = r => r.by === mock.profile.id;
  // Members see their own rules, and others' recordings only as the reason for a conflict.
  const seesRule = r => mock.admin || mine(r);
  // Every airing a rule records in the guide's days, by day and time.
  function scheduled() {
    const out = [];
    for (let d = 0; d < 7; d++) for (const c of CH) for (const p of programs(c, d)) {
      if (!p.rule || (d === 0 && p.at + p.len < NOW)) continue;
      const r = ruleById(p.rule); if (!r || S.skipped[p.id]) continue;
      out.push({ p, r, c, d, now: d === 0 && p.at <= NOW && NOW < p.at + p.len });
    }
    // What Record was chosen on, as a rule of one (or the series, from this airing): the profile's own.
    for (const [id, kind] of Object.entries(S.recording)) {
      const p = progById(id); if (!p || (p.day === 0 && p.at + p.len < NOW) || out.some(x => x.p === p && seesRule(x.r))) continue;
      const r = { id: 'one-' + id, kind: kind === 'series' ? 'series' : 'program', episodes: 'all', title: p.title, channel: p.ch, before: 0, after: 2, keep: 'all', priority: 'normal', by: mock.profile.id, library: 'TV Shows' };
      out.push({ p, r, c: chById(p.ch), d: p.day, now: p.day === 0 && p.at <= NOW && NOW < p.at + p.len });
    }
    // Ted Lasso's moved airing, once its fix was chosen.
    if (S.fixed === 'airing') { const p = progById('pilot-3-late'); if (p) out.push({ p, r: ruleById('r-lasso'), c: chById('pilot'), d: 3, moved: true }); }
    // By when the recording starts, early padding included: that's the time the list shows.
    return out.sort((a, b) => a.d - b.d || (a.p.at - (a.r.before || 0)) - (b.p.at - (b.r.before || 0)));
  }
  // The conflict: Thursday at 9 PM, three recordings for Northwind IPTV's two connections.
  function conflict() {
    // Another airing removes the clash; a raised priority only moves who is missed.
    if (S.fixed === 'airing') return null;
    const list = scheduled().filter(x => x.d === 2 && ['r-lasso', 'r-desk', 'r-football'].includes(x.r.id));
    if (list.length < 3) return null;
    const order = { high: 0, normal: 1, low: 2 };
    list.sort((a, b) => order[a.r.priority] - order[b.r.priority] || a.p.at - b.p.at);
    return { day: 2, at: 1260, provider: PROVIDERS[0], list, missed: list[list.length - 1] };
  }

  /* ---------- State ---------- */

  const S = {
    day: 0, group: 'all', find: '',
    favorites: new Set(['seven', 'cin1', 'drama']),
    recent: ['field1', 'world'],
    skipped: {}, fixed: null, flash: '',
    noProviders: false, guideOut: false,
    recording: {}, // program id → 'program' | 'series', from the player and the detail
    focusProgram: null,
  };
  // What a profile may watch: Kids sees only the Kids group, and doesn't record (household.js's limits).
  const limits = () => {
    const H = window.boshHousehold, prof = H?.profiles?.[mock.profile.id];
    // The profile's own limits within its main profile's (household.js effective).
    const l = prof && prof.role !== 'admin' && prof.role !== 'owner' ? (H.effective?.(mock.profile.id) || prof.limits) : null;
    if (l) return { live: l.live !== false, groups: l.liveGroups === 'all' || !l.liveGroups ? null : l.liveGroups, record: l.record !== false };
    return mock.profile.id === 'kids' ? { live: true, groups: ['Kids'], record: false } : mock.profile.id === 'theo' ? { live: false, groups: null, record: false } : { live: true, groups: null, record: true };
  };
  const visibleChannels = () => { const g = limits().groups; return CH.filter(c => !g || g.includes(c.group)); };
  const visibleGroups = () => { const g = limits().groups; return GROUPS.filter(x => (!g || g.includes(x)) && CH.some(c => c.group === x)); };

  // The sidebar's entry, after My List, for profiles that watch Live TV.
  window.boshLiveNav = () => {
    if (!limits().live) return '';
    if (S.noProviders && !mock.admin) return '';
    return `<a href="#live" data-destination="live"><svg aria-hidden="true" viewBox="0 0 24 24"><path d="${I.live}"/></svg>Live TV</a>`;
  };

  /* ---------- Pieces ---------- */

  const logo = (c, cls = '') => `<span class="lv-logo tone-${c.tone}${c.offline ? ' is-off' : ''} ${cls}" aria-hidden="true">${esc(c.mono)}</span>`;
  const recMark = (label = 'Recording') => `<span class="lv-rec"><i aria-hidden="true"></i>${label}</span>`;
  // A program records when its rule still exists and the profile may see it (a member sees only their own), or when Record was chosen on it.
  const ruleOf = p => (p.rule && ruleById(p.rule)) || null;
  const isRecorded = p => !!(S.recording[p.id] || (ruleOf(p) && seesRule(ruleOf(p))));
  const recNow = p => isRecorded(p) && p.day === 0 && p.at <= NOW && NOW < p.at + p.len;
  const tags = p => [p.fresh ? '<span class="lv-tag">New</span>' : '', p.live ? '<span class="lv-tag">Live</span>' : ''].join('');
  function head(current) {
    const lim = limits();
    const tabs = [['#live', 'Guide', 'guide'], ['#live/channels', 'Channels', 'channels']].concat(lim.record ? [['#live/recordings', 'Recordings', 'recordings']] : []);
    return `<div class="library-head lv-head"><div class="library-name"><svg aria-hidden="true" viewBox="0 0 24 24"><path d="${I.live}"/></svg><h1 tabindex="-1">Live TV</h1></div>
      <nav class="section-links" aria-label="Live TV">${tabs.map(([h, t, k]) => `<a href="${h}"${k === current ? ' aria-current="page"' : ''}>${t}</a>`).join('')}</nav></div>`;
  }
  // The groups as a row of pills: Favorites and Recently watched first, then the server's groups.
  function groupPills(where) {
    const lim = limits();
    const opts = [['all', 'All channels']].concat(lim.groups ? [] : [['favorites', 'Favorites'], ['recent', 'Recently watched']]).concat(visibleGroups().map(g => [g, g]));
    if (lim.groups && lim.groups.length === 1) return '';
    return `<div class="lv-groups" role="group" aria-label="Show">${opts.map(([v, t]) => `<button type="button" class="lv-pill" data-lv-group="${esc(v)}" aria-pressed="${S.group === v}">${v === 'favorites' ? filled('star') : ''}${esc(t)}</button>`).join('')}</div>`;
  }
  // The channels in view, as [heading, channels] sections in the group order.
  function sections() {
    const vis = visibleChannels();
    const find = S.find.trim().toLowerCase();
    const match = c => !find || c.name.toLowerCase().includes(find) || c.num.startsWith(find);
    const byNum = (a, b) => parseFloat(a.num) - parseFloat(b.num) || a.name.localeCompare(b.name);
    const fav = vis.filter(c => S.favorites.has(c.id)).sort(byNum), recent = S.recent.map(chById).filter(c => c && vis.includes(c));
    if (find) return [['Found', vis.filter(match).sort(byNum)]];
    if (S.group === 'favorites') return [['Favorites', fav]];
    if (S.group === 'recent') return [['Recently watched', recent]];
    if (S.group !== 'all') return [[S.group, vis.filter(c => c.group === S.group).sort(byNum)]];
    const out = [];
    if (!limits().groups) { if (fav.length) out.push(['Favorites', fav]); if (recent.length) out.push(['Recently watched', recent]); }
    for (const g of visibleGroups()) out.push([g, vis.filter(c => c.group === g).sort(byNum)]);
    return out;
  }

  /* ---------- The guide ---------- */

  const PPM = () => matchMedia('(max-width: 680px)').matches ? 4 : window.boshTV?.on ? 6 : 5.2;
  let clashP = null;
  function guidePage() {
    const d = S.day, ppm = PPM(), width = (TO - FROM) * ppm;
    // The clash outline, worked out once a render, and only for a profile that sees the missed rule.
    const k = limits().record ? conflict() : null; clashP = k && seesRule(k.missed.r) ? k.missed.p : null;
    const secs = sections();
    const ticks = [];
    // A half hour's mark gives way to the now flag when they'd touch.
    for (let t = FROM; t < TO; t += 30) ticks.push(`<span class="lv-tick" style="left:${(t - FROM) * ppm}px">${S.day === 0 && NOW - t >= 0 && NOW - t < 20 ? '' : clock(t).replace(':00', '')}</span>`);
    const nowX = (NOW - FROM) * ppm;
    const lapsed = S.guideOut && visibleChannels().some(c => c.guide === 'sd');
    let rowIndex = 0;
    const rows = secs.map(([name, list]) => `<div class="lv-sect" role="rowgroup" aria-label="${esc(name)}">
        <div class="lv-sect-head" role="row"><h2 role="rowheader">${name === 'Favorites' ? filled('star') : ''}${esc(name)}<small>${list.length}</small></h2></div>
        ${list.length ? list.map(c => guideRow(c, d, ppm, width, rowIndex++)).join('') : `<p class="lv-sect-none">${name === 'Favorites' ? 'Star a channel to keep it here.' : 'None yet.'}</p>`}</div>`).join('');
    const empty = !secs.some(([, l]) => l.length);
    return `${head('guide')}
      ${lapsed ? (mock.admin ? `<div class="notice-row"><div class="lv-notice caution">${icon('alert')}<div><p><strong>The guide for your antenna channels ends tonight at 10:00 PM.</strong> Schedules Direct says the account has lapsed. Renew it with them, then fetch again.</p><a class="lv-btn secondary small" href="#settings/live-tv/guides">Guides</a></div></div></div>` : '') : ''}
      <div class="lv-bar">
        <div class="lv-day" role="group" aria-label="Day">
          <button type="button" class="lv-icon-btn" data-lv-day="${d - 1}" aria-label="Earlier day"${d === 0 ? ' aria-disabled="true"' : ''}>${icon('left')}</button>
          <span class="lv-day-name" aria-live="polite"><strong>${dayLabel(d)}</strong><small>${dayShort.format(dayDates[d])}</small></span>
          <button type="button" class="lv-icon-btn" data-lv-day="${d + 1}" aria-label="Next day"${d === 6 ? ' aria-disabled="true"' : ''}>${icon('right')}</button>
        </div>
        <button type="button" class="lv-btn secondary small" data-lv-now>${icon('clock')}Now</button>
        <label class="lv-find">${icon('search')}<input type="search" placeholder="Find a channel" aria-label="Find a channel by name or number" value="${esc(S.find)}" data-lv-find></label>
      </div>
      ${groupPills('guide')}
      ${empty ? `<div class="empty-state lv-empty">${icon('search')}<h2>No channel called “${esc(S.find)}”</h2><p>Try its number, or part of its name.</p><button type="button" data-lv-clear>Show every channel</button></div>` :
      `<div class="lv-guide" style="--ppm:${ppm}px;--w:${width}px" data-lv-guide>
        <div class="lv-guide-scroll" tabindex="-1">
          <div class="lv-times" aria-hidden="true"><span class="lv-corner">${dayLabel(d)}</span><div class="lv-ticks" style="width:${width}px">${ticks.join('')}${d === 0 ? `<span class="lv-now-flag" style="left:${nowX}px">${clock(NOW)}</span>` : ''}</div></div>
          <div class="lv-rows" role="grid" aria-label="Guide, ${dayLong(d)}" aria-rowcount="${rowIndex}">${rows}
            ${d === 0 ? `<span class="lv-now-line" style="left:calc(var(--chw) + ${nowX}px)" aria-hidden="true"></span>` : ''}</div>
        </div>
      </div>
      <p class="lv-guide-foot">${visibleChannels().length} channels · the guide reaches ${dayName.format(dayDates[6])} · times are this server’s${limits().groups ? ` · ${esc(mock.profile.name)} sees ${limits().groups.join(' and ')}` : ''}</p>`}`;
  }
  function guideRow(c, d, ppm, width, i) {
    const list = programs(c, d);
    const fav = S.favorites.has(c.id);
    const cell = p => {
      const x = (Math.max(p.at, FROM) - FROM) * ppm, w = Math.max(2, (Math.min(p.at + p.len, TO) - Math.max(p.at, FROM)) * ppm - 2);
      const past = d === 0 && p.at + p.len <= NOW, now = d === 0 && p.at <= NOW && NOW < p.at + p.len;
      const wk = workOf(p), pct = now ? Math.round((NOW - p.at) / p.len * 100) : 0;
      const art = wk && w >= 240 ? `<img class="lv-cell-art" src="${esc(wk.art)}" alt="" loading="lazy" onerror="this.remove()">` : '';
      const rec = isRecorded(p) && !past ? `<i class="lv-dot" title="${recNow(p) ? 'Recording now' : 'Will record'}"></i>` : '';
      const label = `${esc(p.title)}${progLine(p) ? ', ' + esc(progLine(p)) : ''}, ${span(p.at, p.at + p.len)}${now ? `, on now, ${p.at + p.len - NOW} minutes left` : ''}${p.fresh ? ', new' : ''}${p.live ? ', live' : ''}${isRecorded(p) && !past ? (recNow(p) ? ', recording now' : ', will record') : ''}`;
      return `<button type="button" class="lv-cell${now ? ' is-now' : ''}${past ? ' is-past' : ''}${art ? ' has-art' : ''}${clashP === p ? ' is-clash' : ''}" style="left:${x}px;width:${w}px" data-lv-program="${p.id}" tabindex="-1" aria-label="${label}" role="gridcell">
        ${art}<span class="lv-cell-text"><strong>${rec}${esc(p.title)}</strong><small>${now ? `${p.at + p.len - NOW} min left` : clock(p.at)}${progLine(p) && w > 120 ? ' · ' + esc(progLine(p)) : ''}</small></span>${tags(p) && w > 100 ? `<span class="lv-cell-tags">${tags(p)}</span>` : ''}
        ${now ? `<span class="lv-cell-progress" style="width:${pct}%"></span>` : ''}</button>`;
    };
    const lastEnd = list.length ? Math.max(...list.map(p => p.at + p.len)) : FROM;
    const runOut = c.guide === null
      ? `<span class="lv-noguide" style="left:0;width:${width - 2}px">No guide for this channel<small>${mock.admin ? 'Choose its guide channel in Settings → Live TV → Channels.' : 'Its programs aren’t listed.'}</small></span>`
      : lastEnd < TO ? `<span class="lv-noguide is-end" style="left:${(lastEnd - FROM) * ppm}px;width:${(TO - lastEnd) * ppm - 2}px">The guide ends here<small>${mock.admin ? 'Schedules Direct has lapsed' : 'Nothing is listed yet'}</small></span>` : '';
    return `<div class="lv-row${c.offline ? ' is-offline' : ''}" role="row" aria-rowindex="${i + 1}">
      <div class="lv-chan" role="rowheader">
        <a class="lv-chan-link" href="#live/watch/${c.id}" data-lv-watch="${c.id}" tabindex="-1" aria-label="Watch ${esc(chLabel(c))}${c.offline ? ', offline' : ''}">${logo(c)}<span class="lv-chan-text"><b>${esc(c.num)}</b><span>${esc(c.name)}</span>${c.offline ? '<small class="lv-off">Offline</small>' : ''}</span></a>
        <button type="button" class="lv-star" data-lv-star="${c.id}" aria-pressed="${fav}" aria-label="${fav ? 'Remove' : 'Add'} ${esc(c.name)} ${fav ? 'from' : 'to'} Favorites" tabindex="-1">${fav ? filled('star') : icon('star')}</button>
      </div>
      <div class="lv-track">${list.filter(p => p.at + p.len > FROM && p.at < TO).map(cell).join('')}${runOut}</div>
    </div>`;
  }
  // One stop in the tab order for the whole guide; the arrows move within it.
  // Where today's guide opens and where Now goes back to: the half hour at least 30 minutes before now.
  const nowLeft = () => (Math.floor((NOW - 30) / 30) * 30 - FROM) * PPM();
  function mountGuide(focusId, keepX) {
    const g = view.querySelector('[data-lv-guide]'); if (!g) return;
    const sc = g.querySelector('.lv-guide-scroll');
    const nowX = (NOW - FROM) * PPM();
    // Today opens at the half hour at least 30 minutes before now, so what's on keeps its title; another day at 6 PM.
    const target = S.day === 0 ? nowLeft() : (18 * 60 - FROM) * PPM();
    sc.scrollLeft = keepX ?? target;
    // A section's heading spans what's in view, not the whole day.
    const fit = () => g.style.setProperty('--scw', sc.clientWidth + 'px'); fit(); new ResizeObserver(fit).observe(sc);
    // A program that began before the left edge keeps its title in view, as a TV guide's does.
    const tiles = [...g.querySelectorAll('.lv-cell')].map(c => [c, parseFloat(c.style.left), parseFloat(c.style.width)]);
    const keep = () => { const x0 = sc.scrollLeft; for (const [c, x, w] of tiles) { const clip = Math.max(0, Math.min(x0 - x, w - 72)); c.style.setProperty('--clip', clip + 'px'); c.classList.toggle('is-clipped', clip > 0 && w - clip < 160); } };
    let raf = 0; sc.addEventListener('scroll', () => { cancelAnimationFrame(raf); raf = requestAnimationFrame(keep); }, { passive: true });
    keep();
    const cells = [...g.querySelectorAll('.lv-cell, .lv-chan-link')];
    const first = (focusId && g.querySelector(`[data-lv-program="${focusId}"]`)) || g.querySelector('.lv-cell.is-now') || g.querySelector('.lv-cell:not(.is-past)') || cells[0];
    if (first) first.tabIndex = 0;
    if (focusId && first) { first.focus({ preventScroll: true }); first.scrollIntoView({ block: 'nearest', inline: 'nearest' }); }
  }
  function moveInGuide(from, key) {
    const g = from.closest('[data-lv-guide]');
    const row = from.closest('.lv-row'), rows = [...g.querySelectorAll('.lv-row')];
    const r = from.getBoundingClientRect(), mid = r.left + Math.min(r.width, 160) / 2;
    let to = null;
    if (key === 'ArrowLeft' || key === 'ArrowRight') {
      const here = [...row.querySelectorAll('.lv-chan-link, .lv-cell')];
      to = here[here.indexOf(from) + (key === 'ArrowRight' ? 1 : -1)];
    } else if (key === 'Home' || key === 'End') {
      const here = [...row.querySelectorAll('.lv-chan-link, .lv-cell')]; to = key === 'Home' ? here[0] : here[here.length - 1];
    } else {
      const next = rows[rows.indexOf(row) + (key === 'ArrowDown' ? 1 : -1)]; if (!next) return false;
      if (from.matches('.lv-chan-link')) to = next.querySelector('.lv-chan-link');
      else {
        const cs = [...next.querySelectorAll('.lv-cell')];
        to = cs.find(c => { const b = c.getBoundingClientRect(); return b.left <= mid && mid < b.right; }) || cs.find(c => c.getBoundingClientRect().right > mid) || next.querySelector('.lv-chan-link');
      }
    }
    if (!to) return false;
    g.querySelectorAll('[tabindex="0"]').forEach(x => { if (x.matches('.lv-cell, .lv-chan-link')) x.tabIndex = -1; });
    to.tabIndex = 0; to.focus({ preventScroll: true });
    to.scrollIntoView({ block: 'nearest', inline: to.matches('.lv-chan-link') ? 'nearest' : 'center', behavior: matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' });
    return true;
  }

  /* ---------- The channel grid ---------- */

  function channelsPage() {
    // For zapping, each channel once: in the first section that has it (Favorites before its group).
    const seen = new Set();
    const secs = sections().map(([name, list]) => [name, list.filter(c => !seen.has(c.id) && seen.add(c.id))]).filter(([, l]) => l.length);
    const card = c => {
      const p = onNow(c), n = p && nextOf(c, p), wk = workOf(p);
      const pct = p ? Math.round((NOW - p.at) / p.len * 100) : 0;
      const fav = S.favorites.has(c.id);
      return `<li class="lv-card${c.offline ? ' is-offline' : ''}">
        <a class="lv-card-main" href="#live/watch/${c.id}" aria-label="Watch ${esc(chLabel(c))}${p ? `: ${esc(p.title)}, ${p.at + p.len - NOW} minutes left` : ''}${c.offline ? ', offline' : ''}">
          <span class="lv-card-art">${wk ? `<img src="${esc(wk.art)}" alt="" loading="lazy" onerror="this.parentNode.querySelector('.lv-logo')?.classList.replace('is-badge','is-plate');this.remove()">` : ''}${logo(c, wk ? 'is-badge' : 'is-plate')}
            ${p && isRecorded(p) ? `<span class="lv-card-rec">${recMark()}</span>` : ''}${c.offline ? `<span class="lv-card-off">${icon('offline')}Offline</span>` : ''}</span>
          <span class="lv-card-text"><small class="lv-card-ch">${esc(chLabel(c))}</small><strong>${p ? esc(p.title) : c.guide === null ? 'No guide' : 'Nothing listed'}</strong>
            <small>${p ? `${progLine(p) ? esc(progLine(p)) + ' · ' : ''}${p.at + p.len - NOW} min left` : '&nbsp;'}</small></span>
          ${p ? `<span class="lv-card-progress" aria-hidden="true"><span style="width:${pct}%"></span></span>` : ''}
          <span class="lv-card-next">${n ? `<b>${clock(n.at)}</b> ${esc(n.title)}` : '&nbsp;'}</span>
        </a>
        <button type="button" class="lv-star on-art" data-lv-star="${c.id}" aria-pressed="${fav}" aria-label="${fav ? 'Remove' : 'Add'} ${esc(c.name)} ${fav ? 'from' : 'to'} Favorites">${fav ? filled('star') : icon('star')}</button></li>`;
    };
    return `${head('channels')}<div class="lv-bar"><p class="lv-bar-note">On now, ${clock(NOW)}</p><label class="lv-find">${icon('search')}<input type="search" placeholder="Find a channel" aria-label="Find a channel by name or number" value="${esc(S.find)}" data-lv-find></label></div>
      ${groupPills('channels')}
      ${secs.map(([name, list]) => list.length ? `<section class="lv-chgroup" aria-labelledby="lvg-${esc(name).replace(/\W/g, '')}"><h2 id="lvg-${esc(name).replace(/\W/g, '')}">${esc(name)}</h2><ul class="lv-cards">${list.map(card).join('')}</ul></section>` : '').join('')}`;
  }

  /* ---------- A program's detail ---------- */

  const dlg = document.createElement('dialog');
  dlg.className = 'lv-dialog adm';
  dlg.setAttribute('aria-labelledby', 'lv-dlg-title');
  document.body.append(dlg);
  let dlgReturn = null;
  dlg.addEventListener('close', () => {
    // A dialog opened from its address leaves it when it closes.
    if (/^#live\/(program|rule)\//.test(location.hash)) { const back = dlg.dataset.back || '#live'; history.replaceState(null, '', back); shownHashFix(); }
    dlgReturn?.focus?.();
  });
  const shownHashFix = () => { try { shownHash = location.hash; } catch {} };
  dlg.addEventListener('click', e => { if (e.target === dlg) dlg.close(); });

  function programDialog(p) {
    const c = chById(p.ch), wk = workOf(p), d = p.day;
    const now = d === 0 && p.at <= NOW && NOW < p.at + p.len, past = d === 0 && p.at + p.len <= NOW;
    const pct = now ? Math.round((NOW - p.at) / p.len * 100) : 0;
    const r = p.rule && ruleById(p.rule), lim = limits();
    const recState = !isRecorded(p) ? '' : recNow(p) ? 'Recording now' : r && seesRule(r) ? (r.kind === 'series' ? `Will record: your “${esc(r.title)}” rule` : 'Will record') : S.recording[p.id] === 'series' ? 'Will record: the series' : S.recording[p.id] ? 'Will record' : '';
    const others = wk?.kind === 'episode' || wk?.kind === 'film' ? airings(p).slice(0, 3) : [];
    const series = wk?.kind === 'episode' || /S\d+ E\d+/.test(p.line || '');
    // Without a picture (no match, or none found), the channel's plate stands in.
    const plate = `<span class="lv-dlg-plate">${logo(c, 'is-plate')}</span>`;
    const hero = wk ? `<img class="lv-dlg-art" src="${esc(wk.kind === 'episode' ? wk.art : wk.backdrop)}" alt="" onerror="this.outerHTML=this.dataset.plate" data-plate="${esc(plate)}">` : plate;
    dlg.innerHTML = `<div class="lv-dlg-hero">${hero}<button type="button" class="lv-dlg-x" data-lv-close aria-label="Close">${icon('close')}</button>
        <div class="lv-dlg-over"><p class="lv-dlg-ch">${wk ? logo(c) : ''}<span>${esc(chLabel(c))}</span></p></div></div>
      <div class="lv-dlg-body">
        <h2 id="lv-dlg-title">${esc(p.title)}</h2>
        <p class="lv-dlg-line">${[progLine(p) ? esc(progLine(p)) : '', `${d === 0 ? (now ? 'On now' : past ? 'Earlier today' : 'Tonight') : dayLabel(d)}, ${span(p.at, p.at + p.len)}`, mins(p.len)].filter(Boolean).join(' · ')} ${tags(p)}</p>
        ${now ? `<div class="lv-dlg-progress"><progress max="100" value="${pct}" aria-label="How far it is"></progress><span>${p.at + p.len - NOW} min left</span></div>` : ''}
        ${recState && !past ? `<p class="lv-dlg-rec">${recMark(recState)}</p>` : ''}
        ${wk?.summary ? `<p class="lv-dlg-summary">${esc(wk.summary)}</p>` : `<p class="lv-dlg-summary muted">${past ? 'This has aired.' : 'The guide has no summary for this program.'}</p>`}
        ${c.offline ? `<div class="lv-notice trouble">${icon('offline')}<p><strong>${esc(c.name)} is offline.</strong> None of its feeds is playing right now; Bosh keeps trying them.</p></div>` : ''}
        <div class="lv-dlg-actions">
          ${now ? `<a class="lv-btn primary" href="#live/watch/${c.id}" data-lv-go>${icon('play')}Watch</a>` : ''}
          ${!past && lim.record && !isRecorded(p) ? `<button type="button" class="lv-btn ${now ? 'secondary' : 'primary'}" data-lv-record="${p.id}">${icon('rec')}${wk?.kind === 'film' ? 'Record this movie' : 'Record'}</button>${series ? `<button type="button" class="lv-btn secondary" data-lv-record-series="${p.id}">${icon('series')}Record series</button>` : ''}` : ''}
          ${!past && lim.record && (S.recording[p.id] || (r && seesRule(r))) ? `<a class="lv-btn secondary" href="#live/rule/${r && seesRule(r) ? r.id : 'new-' + p.id}" data-lv-go>${icon('pencil')}${r && seesRule(r) && r.kind === 'series' ? 'Change the rule' : 'Recording options'}</a>${S.recording[p.id] ? `<button type="button" class="lv-btn quiet" data-lv-unrecord="${p.id}">Don’t record</button>` : ''}` : ''}
          ${wk ? `<a class="lv-btn quiet lv-dlg-work" href="${wk.href}" data-lv-go>${icon(wk.kind === 'film' ? 'film' : 'tv')}${wk.kind === 'episode' ? `${esc(wk.title)} in your library` : 'In your library'}${icon('right')}</a>` : ''}
        </div>
        ${others.length ? `<div class="lv-dlg-also"><h3>Also airs</h3><ul>${others.map(o => `<li><button type="button" class="lv-also" data-lv-program="${o.id}">${logo(chById(o.ch))}<span><strong>${dayLabel(o.day)}, ${clock(o.at)}</strong><small>${esc(chLabel(chById(o.ch)))}${o.line === 'Repeat' ? ' · Repeat' : ''}</small></span></button></li>`).join('')}</ul></div>` : ''}
        ${wk?.kind === 'episode' && wk.missing ? `<p class="lv-dlg-note">${icon('alert')}This episode isn’t in your library yet. A recording would be its copy.</p>` : wk && !wk.missing ? `<p class="lv-dlg-note">${icon('check')}Already in your library${wk.kind === 'episode' ? ', so a series rule skips it' : ''}.</p>` : !wk ? `<p class="lv-dlg-note">Not matched to a work in your library. A recording of it becomes a work of its own, with the guide’s details.</p>` : ''}
      </div>`;
    dlg.dataset.back = d ? `#live/day-${d}` : '#live';
  }
  // Other airings of the same work or title in the guide's days.
  function airings(p) {
    const same = x => x.id !== p.id && (p.work ? JSON.stringify(x.work) === JSON.stringify(p.work) : x.title === p.title);
    const out = [];
    for (let d = 0; d < 7; d++) for (const c of visibleChannels()) for (const x of programs(c, d)) if (same(x) && !(d === 0 && x.at < NOW)) out.push(x);
    return out.sort((a, b) => a.day - b.day || a.at - b.at);
  }
  function openDialog(html, back) {
    dlgReturn = document.activeElement?.closest?.('main, .player') ? document.activeElement : dlgReturn;
    if (!dlg.open) dlg.showModal();
    (dlg.querySelector('h2') || dlg).setAttribute('tabindex', '-1');
    // The first action, else the rule's chosen kind, else the heading (querySelector would take whichever comes first in the page).
    (dlg.querySelector('.lv-dlg-actions .lv-btn') || dlg.querySelector('[autofocus]') || dlg.querySelector('[name=lv-kind]:checked') || dlg.querySelector('h2'))?.focus();
  }

  /* ---------- A recording rule ---------- */

  const PADS = [0, 1, 2, 5, 10, 15, 30, 60];
  function ruleDialog(r, p) {
    const isNew = !r.id;
    const c = p && chById(p.ch);
    const kinds = r.kind === 'movie' || (p && workOf(p)?.kind === 'film') ? [['program', 'This airing'], ['movie', 'This movie, at any airing']] : r.kind === 'program' && !p?.work && !/S\d+ E\d+/.test(p?.line || '') ? [['program', 'This program']] : [['program', 'This episode'], ['series', 'The series']];
    const owner = r.by && r.by !== mock.profile.id ? nameOf(r.by) : '';
    const padSel = (id, label, v) => `<div class="field"><label for="${id}">${label}</label><div class="control"><select id="${id}">${PADS.map(n => `<option value="${n}"${n === v ? ' selected' : ''}>${n === 0 ? 'On time' : n + ' min'}</option>`).join('')}</select>${icon('down', 'chev')}</div></div>`;
    dlg.innerHTML = `<form class="lv-rule" method="dialog" novalidate>
      <div class="lv-rule-head"><h2 id="lv-dlg-title">${isNew ? 'Record' : 'Recording rule'}</h2><button type="button" class="lv-dlg-x on-paper" data-lv-close aria-label="Close">${icon('close')}</button></div>
      <p class="lv-rule-what">${c ? logo(c) : ''}<span><strong>${esc(r.title)}</strong><small>${p ? `${esc(progLine(p) || '')}${progLine(p) ? ' · ' : ''}${whenOn(p.day, p.at)} on ${esc(chLabel(c))}` : r.channel === 'any' ? 'On any channel' : `On ${esc(chLabel(chById(r.channel)))}`}</small></span></p>
      ${owner ? `<p class="lv-rule-owner">${icon('lock')}${esc(owner)}’s rule. ${mock.admin ? 'As an administrator, you can change it; they’re told.' : ''}</p>` : ''}
      ${kinds.length > 1 ? `<fieldset class="seg lv-seg"><legend>Record</legend><div class="seg-track">${kinds.map(([v, t]) => `<label><input type="radio" name="lv-kind" value="${v}"${r.kind === v ? ' checked' : ''}><span>${t}</span></label>`).join('')}</div></fieldset>` : ''}
      <div class="lv-rule-series"${r.kind === 'series' ? '' : ' hidden'}>
        <fieldset class="choice"><legend>Episodes</legend>
          <label><input type="radio" name="lv-eps" value="all"${r.episodes !== 'new' ? ' checked' : ''}><span>Every episode<small>Except ones already in your library</small></span></label>
          <label><input type="radio" name="lv-eps" value="new"${r.episodes === 'new' ? ' checked' : ''}><span>New episodes only<small>As the guide marks them: first aired this week</small></span></label>
        </fieldset>
        <fieldset class="choice"><legend>Channel</legend>
          <label><input type="radio" name="lv-ch" value="any"${r.channel === 'any' ? ' checked' : ''}><span>Any channel it airs on</span></label>
          <label><input type="radio" name="lv-ch" value="one"${r.channel !== 'any' ? ' checked' : ''}><span>Only ${esc(chLabel(chById(r.channel === 'any' ? p?.ch || 'drama' : r.channel)))}</span></label>
        </fieldset>
      </div>
      <div class="row lv-pads">${padSel('lv-before', 'Start early', r.before)}${padSel('lv-after', 'End late', r.after)}</div>
      <fieldset class="choice lv-keep"><legend>Keep</legend>
        <label><input type="radio" name="lv-keep" value="all"${r.keep === 'all' ? ' checked' : ''}><span>All of them</span></label>
        <label class="lv-keep-n"><input type="radio" name="lv-keep" value="latest"${r.keep === 'latest' ? ' checked' : ''}><span>The latest <select aria-label="How many to keep" id="lv-keepn">${[1, 2, 3, 5, 10, 20].map(n => `<option${n === (r.keepN || 5) ? ' selected' : ''}>${n}</option>`).join('')}</select></span></label>
        <label><input type="radio" name="lv-keep" value="watched"${r.keep === 'watched' ? ' checked' : ''}><span>Each until ${owner ? esc(owner) + ' has' : 'you’ve'} watched it<small>Then it’s removed the next morning</small></span></label>
      </fieldset>
      <fieldset class="seg lv-seg"><legend>Priority</legend><div class="seg-track">${['low', 'normal', 'high'].map(v => `<label><input type="radio" name="lv-pri" value="${v}"${r.priority === v ? ' checked' : ''}><span>${PRI[v]}</span></label>`).join('')}</div><p class="hint">When recordings need more connections than there are, the highest priority records first.</p></fieldset>
      <div class="field"><label for="lv-lib">Goes into</label><div class="control"><select id="lv-lib">${['TV Shows', 'Movies'].map(l => `<option${l === r.library ? ' selected' : ''}>${l}</option>`).join('')}</select>${icon('down', 'chev')}</div><p class="hint">Recordings land on their episode or movie, beside its other copies.</p></div>
      <div class="lv-rule-foot">${isNew ? '' : `<button type="button" class="lv-btn danger" data-lv-drop-rule="${r.id}">Stop recording ${r.kind === 'series' ? 'this series' : 'this'}…</button>`}<span class="lv-grow"></span>
        <button type="button" class="lv-btn quiet" data-lv-close>Cancel</button><button class="lv-btn primary" data-lv-save-rule="${r.id || ''}" data-program="${p?.id || ''}">${isNew ? (r.kind === 'series' ? 'Record the series' : 'Record') : 'Save'}</button></div>
    </form>`;
    dlg.dataset.back = '#live/recordings/rules';
    dlg.querySelectorAll('[name=lv-kind]').forEach(x => x.onchange = () => { dlg.querySelector('.lv-rule-series').hidden = x.value !== 'series' || !x.checked; });
  }

  /* ---------- Recordings: the schedule and the rules ---------- */

  function recordingsPage(sub) {
    const all = scheduled();
    const vis = all.filter(x => seesRule(x.r));
    const k = conflict();
    const tabs = `<nav class="section-links lv-subtabs" aria-label="Recordings"><a href="#live/recordings"${sub ? '' : ' aria-current="page"'}>Coming up<small>${vis.length}</small></a><a href="#live/recordings/rules"${sub === 'rules' ? ' aria-current="page"' : ''}>Rules<small>${RULES.filter(seesRule).length}</small></a></nav>`;
    if (sub === 'rules') return `${head('recordings')}${tabs}${rulesList()}`;
    const days = [...new Set(vis.map(x => x.d))];
    const row = x => {
      const { p, r, c } = x, wk = workOf(p);
      const missed = k && k.missed.p.id === p.id;
      const state = x.now ? `${recMark('Recording now')}<small>${p.at + p.len + r.after - NOW} min to go</small>` : missed ? `<span class="lv-will-miss">${icon('alert')}Will be missed</span>` : x.moved ? `<span class="lv-moved">${icon('check')}Moved here</span>` : `<span class="lv-sched">${icon('clock')}Scheduled</span>`;
      return `<li class="lv-srow${x.now ? ' is-now' : ''}${missed ? ' is-missed' : ''}">
        <span class="lv-stime"><strong>${clock(p.at - r.before)}</strong><small>to ${clock(p.at + p.len + r.after)}</small></span>
        <span class="lv-sart">${wk ? `<img src="${esc(wk.art)}" alt="" loading="lazy" onerror="this.remove()">` : logo(c, 'is-plate')}</span>
        <span class="lv-swhat"><strong>${esc(p.title)}</strong><small>${[progLine(p) ? esc(progLine(p)) : '', esc(chLabel(c)), mock.admin && !mine(r) ? `${esc(nameOf(r.by))}’s rule` : r.kind === 'series' ? 'Series rule' : ''].filter(Boolean).join(' · ')}</small></span>
        <span class="lv-sstate">${state}</span>
        <button type="button" class="lv-icon-btn" data-lv-program="${p.id}" aria-label="Details: ${esc(p.title)}, ${whenOn(x.d, p.at)}">${icon('right')}</button></li>`;
    };
    return `${head('recordings')}${tabs}
      ${S.flash ? `<p class="lv-notice good" role="status">${icon('check')}<span>${S.flash}</span></p>` : ''}
      ${k && k.list.some(x => seesRule(x.r)) ? conflictCard(k) : ''}
      ${vis.length ? days.map(d => `<section class="lv-sday" aria-labelledby="sd-${d}"><h2 id="sd-${d}">${dayLong(d)}</h2><ul class="lv-slist">${vis.filter(x => x.d === d).map(row).join('')}</ul></section>`).join('') : `<div class="empty-state">${icon('rec')}<h2>Nothing to record yet</h2><p>Open a program in the guide and choose Record, or Record series to get every episode.</p><a href="#live">Go to the guide</a></div>`}
      <p class="lv-guide-foot">Recordings go into your libraries, on their episode or movie. ${mock.admin ? 'Members see their own here.' : 'Other people’s recordings aren’t listed.'}</p>`;
  }
  function conflictCard(k) {
    const missed = k.missed;
    const later = airings(missed.p).find(o => o.day >= k.day && o.id !== missed.p.id);
    const canFix = seesRule(missed.r);
    const who = x => seesRule(x.r) ? (mock.admin && !mine(x.r) ? `${esc(nameOf(x.r.by))}’s` : 'Your') : 'Another profile’s';
    return `<section class="lv-clash" aria-labelledby="clash-h">
      <div class="lv-clash-head">${icon('alert')}<div><h2 id="clash-h">${dayLabel(k.day)} at ${clock(k.at)}: 3 recordings, 2 connections</h2>
        <p>${esc(k.provider.name)} plays 2 channels at once. The lowest priority, <strong>${seesRule(missed.r) ? esc(missed.p.title) : 'another recording'}</strong>, will be missed unless something changes.</p></div></div>
      <ol class="lv-clash-list">${k.list.map(x => `<li class="${x === missed ? 'is-out' : ''}"><span class="lv-clash-bar" style="--a:${(x.p.at - 1200) / 180};--b:${(x.p.at + x.p.len - 1200) / 180}"><i></i></span>
        <span><strong>${seesRule(x.r) ? esc(x.p.title) : 'Another recording'}</strong><small>${span(x.p.at - x.r.before, x.p.at + x.p.len + x.r.after)} · ${seesRule(x.r) ? esc(chLabel(x.c)) + ' · ' : ''}${who(x)} rule, ${PRI[x.r.priority].toLowerCase()} priority</small></span>
        ${x === missed ? '<span class="lv-will-miss">Will be missed</span>' : '<span class="lv-sched">Records</span>'}</li>`).join('')}</ol>
      ${canFix ? `<div class="lv-clash-fixes"><p class="lv-clash-label">Ways to fix it</p>
        ${later && !S.fixed ? `<button type="button" class="lv-fix" data-lv-fix="airing"><strong>Record another airing</strong><small>${dayLabel(later.day)} at ${clock(later.at)} on ${esc(chLabel(chById(later.ch)))}. Nothing else needs Northwind IPTV then.</small></button>` : ''}
        ${S.fixed ? '' : `<button type="button" class="lv-fix" data-lv-fix="priority"><strong>Raise ${esc(missed.p.title)}’s priority</strong><small>Then ${seesRule(k.list[1].r) ? esc(k.list[1].p.title) : 'another recording'} is missed instead.</small></button>`}
        <a class="lv-fix" href="#settings/live-tv"><strong>${mock.admin ? 'Add a connection' : 'Ask for another connection'}</strong><small>${mock.admin ? 'A second provider for these channels, or a bigger plan with Northwind.' : 'An administrator can add a provider.'}</small></a>
      </div>` : `<p class="lv-clash-label">${mock.admin ? '' : 'It isn’t yours to change: ask whoever made the rule.'}</p>`}
    </section>`;
  }
  function rulesList() {
    const list = RULES.filter(seesRule);
    const keepText = r => r.keep === 'all' ? 'Keeps all' : r.keep === 'latest' ? `Keeps the latest ${r.keepN}` : 'Keeps each until watched';
    const next = r => scheduled().find(x => x.r === r);
    return list.length ? `<ul class="lv-rules">${list.map(r => { const n = next(r); const wk = r.work && (r.work.startsWith('show') ? showOf(r.work) : null); const f = r.work && filmOf(r.work);
      return `<li class="lv-rrow"><a class="lv-rmain" href="#live/rule/${r.id}">
        <span class="lv-sart">${wk ? `<img src="${esc(wk.poster)}" alt="" class="is-poster" onerror="this.remove()">` : f ? `<img src="${f[0]}.jpg" alt="" class="is-poster" onerror="this.remove()">` : logo(chById(r.channel === 'any' ? 'drama' : r.channel), 'is-plate')}</span>
        <span class="lv-swhat"><strong>${esc(r.title)}</strong><small>${r.kind === 'series' ? (r.episodes === 'new' ? 'New episodes' : 'Every episode') : r.kind === 'movie' ? 'The movie, at any airing' : 'One program'} · ${r.channel === 'any' ? 'Any channel' : esc(chLabel(chById(r.channel)))}</small>
          <small>${[r.before || r.after ? `${r.before} min early, ${r.after} late` : 'On time', keepText(r), mock.admin && !mine(r) ? esc(nameOf(r.by)) + '’s' : ''].filter(Boolean).join(' · ')}</small></span>
        <span class="lv-rpri pri-${r.priority}">${r.priority === 'normal' ? '' : icon('priority')}${PRI[r.priority]}</span>
        <span class="lv-rnext">${n ? (n.d === 0 && n.p.at <= NOW && NOW < n.p.at + n.p.len ? `<small>Now</small>${recMark('Recording')}` : `<small>Next</small>${dayLabel(n.d)}, ${clock(n.p.at)}`) : '<small>Next</small>Not in the guide yet'}</span>${icon('right', 'lv-go')}</a></li>`; }).join('')}</ul>
      <p class="lv-guide-foot">To add a rule, open a program in the guide and choose Record or Record series.</p>`
      : `<div class="empty-state">${icon('series')}<h2>No rules yet</h2><p>Record series on a program makes one, and records every episode the guide shows.</p><a href="#live">Go to the guide</a></div>`;
  }

  /* ---------- Empty and limited ---------- */

  function notSetUp() {
    return `${head('guide')}<div class="empty-state lv-empty">${icon('live')}
      ${mock.admin ? `<h2>Set up Live TV</h2><p>Add an IPTV subscription (M3U or Xtream) or an HDHomeRun tuner, and its channels and guide show here for everyone you let watch.</p><a href="#settings/live-tv/providers/new">Add a provider</a><a class="empty-link" href="#settings/live-tv/guides">Guides</a>`
        : `<h2>Live TV isn’t set up yet</h2><p>When ${esc(Object.values(sampleProfiles).find(p => p.role === 'Owner')?.name || 'the owner')} adds a provider, the channels and their guide show here.</p>`}</div>`;
  }
  function notAllowed() {
    return `<div class="empty-state lv-empty">${icon('lock')}<h2>Live TV isn’t on for ${esc(mock.profile.name)}</h2><p>Whoever manages your profile can turn it on.</p><a href="#home">Go to Home</a></div>`;
  }

  /* ---------- The live player ---------- */

  const LP = { ch: null, behind: 0, paused: false, buffer: 300, state: '', panel: '', timer: 0, rec: null, muted: false, failedOver: false };
  const lp = document.createElement('section');
  lp.className = 'player lv-player';
  lp.hidden = true;
  lp.setAttribute('aria-label', 'Live TV player');
  document.body.append(lp);
  const fmtS = s => { s = Math.round(s); return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`; };
  const spokenS = s => { s = Math.round(s); const m = Math.floor(s / 60), x = s % 60; return [m && `${m} minute${m > 1 ? 's' : ''}`, x && `${x} second${x > 1 ? 's' : ''}`].filter(Boolean).join(' ') || '0 seconds'; };
  function frameFor(c, p) {
    const wk = workOf(p);
    if (wk) return `<img alt="" src="${esc(wk.kind === 'episode' ? wk.art : wk.backdrop)}" onerror="this.remove()">`;
    return `<span class="p-noframe lv-plate" aria-hidden="true">${logo(c, 'is-plate')}<span>${esc(p?.title || c.name)}</span></span>`;
  }
  function openPlayer(parts) {
    const c = chById(parts[2]); if (!c) return;
    const sample = (parts.find(x => x?.startsWith('state-')) || '').slice(6);
    const sameCh = LP.ch === c.id && !lp.hidden;
    LP.ch = c.id; LP.state = ''; LP.panel = '';
    if (!sameCh) { LP.behind = 0; LP.paused = false; LP.failedOver = false; LP.buffer = c.id === 'seven' ? 300 : 70; }
    if (!S.recent.includes(c.id)) S.recent = [c.id, ...S.recent].slice(0, 6);
    if (c.offline) LP.state = 'offline';
    if (sample === 'behind') { LP.behind = 84; LP.paused = false; }
    if (sample === 'paused') { LP.behind = 30; LP.paused = true; }
    if (['guide', 'record'].includes(sample)) LP.panel = sample;
    if (['no-connection', 'taken-over', 'offline', 'switching', 'taken-back'].includes(sample)) LP.state = sample;
    if (sample === 'failover') LP.failedOver = true;
    if (sample === 'recording') S.recording[onNow(c)?.id] = 'program';
    // Cinema Classics is only on Northwind IPTV, whose two connections are in use.
    if (c.id === 'classics' && !sample) LP.state = 'no-connection';
    document.body.classList.add('player-full');
    lp.hidden = false;
    drawPlayer();
    clearInterval(LP.timer);
    LP.timer = setInterval(tick, 1000);
    if (sample === 'failover') setTimeout(() => { LP.failedOver = false; drawNotice(); }, 9000);
    // A card's first focus is its way on (Choose another channel, Next channel), never Take over: one press on a remote mustn't stop someone's picture.
    // After the router's own focus on main, which runs once this render returns.
    setTimeout(() => (LP.state ? lp.querySelector('.p-card-actions .p-action') || lp.querySelector('.p-card-actions a') : lp.querySelector('[data-lv-p="toggle"]'))?.focus());
  }
  function closePlayer(to = '#live') {
    clearInterval(LP.timer); lp.hidden = true; lp.innerHTML = ''; document.body.classList.remove('player-full');
    if (location.hash.startsWith('#live/watch/')) location.hash = to;
  }
  function tick() {
    if (lp.hidden) return clearInterval(LP.timer);
    if (LP.state) return;
    LP.buffer = Math.min(300, LP.buffer + 1);
    if (LP.paused) LP.behind = Math.min(LP.buffer, LP.behind + 1);
    drawSeek();
  }
  function drawPlayer() {
    const c = chById(LP.ch), p = onNow(c), n = p && nextOf(c, p), wk = workOf(p);
    const up = neighbor(c, -1), down = neighbor(c, 1);
    const rec = p && isRecorded(p);
    lp.className = 'player lv-player' + (LP.paused ? ' is-paused' : '') + (LP.state ? ' is-blocked' : '');
    lp.innerHTML = `
      <div class="p-frame">${frameFor(c, p)}</div>
      <div class="p-scrim" aria-hidden="true"></div>
      <div class="p-top">
        <button class="p-button" data-lv-p="close" aria-label="Back to the guide (stops watching)" title="Back to the guide">${icon('left')}</button>
        <div class="p-titles lv-ptitles">${logo(c)}<div><h2>${esc(p?.title || c.name)}${rec ? ` <span class="lv-prec">${recMark(recNow(p) ? 'Recording' : 'Will record')}</span>` : ''}</h2><p>${esc(chLabel(c))}${p ? ` · ${progLine(p) ? esc(progLine(p)) + ' · ' : ''}${span(p.at, p.at + p.len)}` : ''}</p></div></div>
        <button class="p-button" data-lv-p="help" aria-label="Keyboard shortcuts" title="Keyboard shortcuts (?)">${icon('keyboard')}</button>
      </div>
      <div class="p-center"><button class="p-button p-big" data-lv-p="toggle" aria-label="${LP.paused ? 'Play' : 'Pause'}">${filled(LP.paused ? 'play' : 'pause')}</button></div>
      <div class="p-cornered lv-cornered"><div class="p-notice lv-failover" role="status" hidden></div></div>
      <div class="p-bottom">
        <div class="lv-seek">
          <span class="p-time lv-buf-label" aria-hidden="true"></span>
          <div class="p-bar lv-bar-live" role="slider" tabindex="0" aria-label="Pause buffer" aria-valuemin="0" aria-valuemax="${LP.buffer}"><div class="p-track"><span class="lv-empty-buf"></span><span class="p-buffered"></span><span class="p-played"></span></div><span class="p-thumb"></span></div>
          <span class="lv-liveness"></span>
        </div>
        ${p ? `<div class="lv-prog" aria-hidden="true"><span>${clock(p.at)}</span><span class="lv-prog-bar"><i style="width:${Math.round((NOW - p.at) / p.len * 100)}%"></i></span><span>${clock(p.at + p.len)}</span>${n ? `<span class="lv-next">Next: ${esc(n.title)}</span>` : ''}</div>` : ''}
        <div class="p-controls">
          <div class="p-group">
            <button class="p-button p-play" data-lv-p="toggle" aria-label="${LP.paused ? 'Play' : 'Pause'}" title="${LP.paused ? 'Play' : 'Pause'} (K)">${filled(LP.paused ? 'play' : 'pause')}</button>
            <button class="p-button p-step" data-lv-p="back10" aria-label="Back 10 seconds" title="Back 10 seconds (J)">${icon('back10')}</button>
            <button class="p-button p-step" data-lv-p="fwd10" aria-label="Forward 10 seconds" title="Forward 10 seconds (L)">${icon('fwd10')}</button>
            <span class="lv-sep" aria-hidden="true"></span>
            <button class="p-button" data-lv-p="ch-up" aria-label="Channel up: ${esc(chLabel(up))}" title="Channel up: ${esc(chLabel(up))} (Page Up)">${icon('chUp')}</button>
            <button class="p-button" data-lv-p="ch-down" aria-label="Channel down: ${esc(chLabel(down))}" title="Channel down: ${esc(chLabel(down))} (Page Down)">${icon('chDown')}</button>
            <div class="p-volume"><button class="p-button" data-lv-p="mute" aria-label="Mute" title="Mute (M)">${icon('volume')}</button></div>
          </div>
          <div class="p-group">
            ${limits().record ? `<button class="p-button lv-recbtn${rec ? ' is-on' : ''}" data-lv-p="record" aria-label="${rec ? 'Recording: options' : 'Record'}" title="Record (R)" aria-expanded="${LP.panel === 'record'}" aria-controls="lv-record">${icon('rec')}</button>` : ''}
            <button class="p-button" data-lv-p="guide" aria-label="Guide" title="Guide (G)" aria-expanded="${LP.panel === 'guide'}" aria-controls="lv-pguide">${icon('guide')}</button>
            <button class="p-button" data-lv-p="tracks" aria-label="Audio and subtitles" title="Audio and subtitles">${icon('subtitles')}</button>
            <button class="p-button" data-lv-p="full" aria-label="Full screen" title="Full screen (F)">${icon('full')}</button>
          </div>
        </div>
      </div>
      ${recordPanel(c, p)}
      ${playerGuide(c)}
      <div class="p-overlay"${LP.state ? '' : ' hidden'}>${LP.state ? blockCard(c, p) : ''}</div>
      <div class="p-help" role="dialog" aria-modal="true" aria-labelledby="lv-help-title" hidden><div class="p-help-card"><div class="p-view-head"><h3 id="lv-help-title">Keyboard shortcuts</h3><button class="p-button" data-lv-p="help-close" aria-label="Close keyboard shortcuts">${icon('close')}</button></div>
        <dl class="p-keys">${[['<kbd>Space</kbd> or <kbd>K</kbd>', 'Pause, or play from where you paused'], ['<kbd>J</kbd> and <kbd>L</kbd>, or <kbd>←</kbd> and <kbd>→</kbd>', 'Back or forward 10 seconds, within the pause buffer'], ['<kbd>E</kbd>', 'Back to live'], ['<kbd>Page Up</kbd> and <kbd>Page Down</kbd>', 'Channel up or down'], ['<kbd>G</kbd>', 'The guide over the picture'], ['<kbd>R</kbd>', 'Record'], ['<kbd>F</kbd>', 'Full screen'], ['<kbd>M</kbd>', 'Mute'], ['<kbd>Esc</kbd>', 'Close a panel, or back to the guide']].map(([k, d]) => `<div><dt>${k}</dt><dd>${d}</dd></div>`).join('')}</dl></div></div>
      <p class="p-sr" aria-live="polite" data-lv-live></p>`;
    drawSeek(); drawNotice();
    if (LP.panel === 'guide') lp.querySelector('.lv-pg-row.is-here')?.scrollIntoView({ block: 'center' });
  }
  // The region is looked up when it speaks: a save from a dialog redraws the player first.
  function say(t) { const l = lp.querySelector('[data-lv-live]'); if (l) l.textContent = ''; setTimeout(() => { const n = lp.querySelector('[data-lv-live]'); if (n) n.textContent = t; }, 150); }
  // The buffer as a bar: what's held, where you are, and how far behind live.
  function drawSeek() {
    const bar = lp.querySelector('.lv-bar-live'); if (!bar) return;
    const full = 300, held = LP.buffer, at = held - LP.behind;
    const startPct = (full - held) / full * 100, posPct = (full - LP.behind) / full * 100;
    bar.querySelector('.lv-empty-buf').style.width = startPct + '%';
    bar.querySelector('.p-buffered').style.cssText = `left:${startPct}%;width:${100 - startPct}%`;
    bar.querySelector('.p-played').style.cssText = `left:${startPct}%;width:${posPct - startPct}%`;
    bar.querySelector('.p-thumb').style.left = posPct + '%';
    bar.setAttribute('aria-valuemax', held); bar.setAttribute('aria-valuenow', at);
    bar.setAttribute('aria-valuetext', LP.behind < 2 ? 'Live' : `${spokenS(LP.behind)} behind live`);
    lp.querySelector('.lv-buf-label').textContent = held < full ? `${fmtS(held)} held` : `${Math.round(full / 60)} min back`;
    const live = lp.querySelector('.lv-liveness');
    const behind = LP.behind >= 2;
    live.innerHTML = behind
      ? `<span class="lv-behind">${fmtS(LP.behind)} behind</span><button type="button" class="lv-tolive" data-lv-p="live" title="Back to live (E)">${icon('toLive')}Back to live</button>`
      : `<span class="lv-islive"><i aria-hidden="true"></i>Live</span>`;
    lp.classList.toggle('is-behind', behind);
    lp.querySelector('[data-lv-p="fwd10"]')?.setAttribute('aria-disabled', String(!behind));
  }
  function drawNotice() {
    const n = lp.querySelector('.lv-failover'); if (!n) return;
    n.hidden = !LP.failedOver;
    n.innerHTML = LP.failedOver ? `<p>${icon('swap')}<span><strong>Switched to another feed.</strong> Northwind IPTV’s stopped, so this is Seven from your HDHomeRun, at the same place.</span></p>` : '';
  }
  function neighbor(c, step) {
    const list = visibleChannels().slice().sort((a, b) => parseFloat(a.num) - parseFloat(b.num));
    const i = list.indexOf(c);
    return list[(i + step + list.length) % list.length];
  }
  function recordPanel(c, p) {
    if (!p || !limits().record) return '';
    const series = !!workOf(p) && workOf(p).kind === 'episode' || /S\d+ E\d+/.test(p.line || '');
    const has = isRecorded(p);
    return `<div class="p-panel lv-recpanel" id="lv-record" role="dialog" aria-label="Record" ${LP.panel === 'record' ? '' : 'hidden'}>
      <div class="p-view-head p-sheet-head"><h3>Record</h3><button class="p-quiet p-done" data-lv-p="panel-close">Done</button></div>
      ${has ? `<p class="p-hint">${recMark(recNow(p) ? 'Recording now' : 'Will record')} ${ruleOf(p) && seesRule(ruleOf(p)) ? `by the “${esc(ruleOf(p).title)}” rule` : ''}, to ${clock(p.at + p.len + (ruleOf(p) && seesRule(ruleOf(p)) ? ruleOf(p).after : 2))}.</p>
        <div class="p-rows"><a class="p-row" href="#live/rule/${ruleOf(p) && seesRule(ruleOf(p)) ? p.rule : 'new-' + p.id}">${icon('pencil')}${ruleOf(p) && seesRule(ruleOf(p)) ? 'Change the rule' : 'Recording options'}${icon('right')}</a>${S.recording[p.id] ? `<button class="p-row" data-lv-p="unrecord">${icon('close')}Stop recording this</button>` : ''}</div>`
      : `<div class="p-rows lv-recrows">
          <button class="p-row" data-lv-p="rec-one">${icon('rec')}<span>This ${workOf(p)?.kind === 'film' ? 'movie' : 'program'}<small>${esc(p.title)}, from ${clock(p.at)}: what’s aired is in the buffer only, so it starts from now</small></span></button>
          ${series ? `<button class="p-row" data-lv-p="rec-series">${icon('series')}<span>The series<small>Every episode of ${esc(p.title)} the guide shows, on any channel</small></span></button>` : ''}
          <a class="p-row" href="#live/rule/new-${p.id}">${icon('pencil')}<span>Options<small>Padding, how many to keep, priority</small></span>${icon('right')}</a>
        </div>`}
    </div>`;
  }
  function playerGuide(c) {
    const list = visibleChannels().filter(x => x.group === c.group || S.favorites.has(x.id)).sort((a, b) => (S.favorites.has(b.id) - S.favorites.has(a.id)) || parseFloat(a.num) - parseFloat(b.num));
    return `<aside class="lv-pguide" id="lv-pguide" aria-labelledby="lv-pguide-h" ${LP.panel === 'guide' ? '' : 'hidden'}>
      <div class="p-view-head"><h3 id="lv-pguide-h">Guide</h3><span class="lv-pguide-sub">Favorites and ${esc(c.group)} · ${clock(NOW)}</span><a class="p-quiet lv-pg-all" href="#live">The whole guide</a><button class="p-button" data-lv-p="panel-close" aria-label="Close the guide">${icon('close')}</button></div>
      <ol class="lv-pg-list">${list.map(x => { const p = onNow(x), n = p && nextOf(x, p); const pct = p ? Math.round((NOW - p.at) / p.len * 100) : 0;
        return `<li><a class="lv-pg-row${x.id === c.id ? ' is-here' : ''}" href="#live/watch/${x.id}"${x.id === c.id ? ' aria-current="true"' : ''}>${logo(x)}<span class="lv-pg-ch"><b>${esc(x.num)}</b>${esc(x.name)}</span>
          <span class="lv-pg-now"><strong>${p ? esc(p.title) : 'No guide'}</strong>${p ? `<span class="lv-pg-bar"><i style="width:${pct}%"></i></span>` : ''}</span>
          <span class="lv-pg-next">${n ? `<b>${clock(n.at)}</b> ${esc(n.title)}` : ''}</span>${x.id === c.id ? '<span class="lv-pg-here">Watching</span>' : ''}</a></li>`; }).join('')}</ol>
    </aside>`;
  }
  // What stops the picture: no connection free, taken over, a channel offline, a feed changing.
  function blockCard(c, p) {
    const s = LP.state;
    if (s === 'switching') return `<div class="p-card" role="status"><svg class="p-card-spinner" viewBox="0 0 48 48" aria-hidden="true"><circle cx="24" cy="24" r="20"/></svg><h3>Switching to another feed…</h3><p>Northwind IPTV stopped sending ${esc(c.name)}. Bosh is trying its HDHomeRun feed, at the same place.</p></div>`;
    if (s === 'offline') return `<div class="p-card" role="alert">${icon('offline', 'lv-card-icon')}<h3>${esc(c.name)} isn’t on air right now</h3><p>None of its feeds is playing. Bosh tries them again in the background, and it’s back in the guide when one plays.</p><div class="p-card-actions"><button class="p-action" data-lv-p="ch-down">${icon('chDown')}Next channel</button><a class="p-quiet" href="#live">The guide</a></div></div>`;
    if (s === 'taken-over') return `<div class="p-card" role="alert">${icon('swap', 'lv-card-icon')}<h3>Simon took over this connection</h3><p>They’re watching Cinema Classics, and Northwind IPTV plays only 2 channels at once. Channels from your HDHomeRun still play.</p><div class="p-card-actions"><a class="p-action" href="#live/watch/seven">${icon('play')}Watch 7.1 Seven</a><a class="p-quiet" href="#live">The guide</a></div></div>`;
    if (s === 'taken-back') return `<div class="p-card" role="alert">${icon('swap', 'lv-card-icon')}<h3>The channel’s provider needed the connection</h3><p>${esc(c.name)} came from a server that shares its channels with this one, and it needed the connection for its own home. No other feed of ${esc(c.name)} is free.</p><div class="p-card-actions"><a class="p-quiet" href="#live">The guide</a></div></div>`;
    // No connection free: who's using them, and Take over where the rules allow.
    const admin = mock.admin, me = mock.profile.id;
    const used = [
      { ch: 'field1', who: 'alex', device: 'Living Room TV', what: 'watching', admin: false },
      { ch: 'drama', who: 'simon', what: 'recording', title: 'Silo' },
    ];
    const rowsHtml = used.map(u => {
      const x = chById(u.ch), pr = onNow(x);
      const name = u.what === 'recording' ? 'Recording' : admin || u.who === me ? nameOf(u.who) : 'Someone in your home';
      const can = u.what !== 'recording' && (u.who === me || (admin && !u.admin));
      const why = u.what === 'recording' ? 'A recording is never taken over' : can ? '' : 'Only they, or an administrator, can end it';
      return `<li class="lv-conn">${logo(x)}<span class="lv-conn-text"><strong>${esc(chLabel(x))}</strong><small>${u.what === 'recording' ? `Recording ${esc(u.title)} until ${clock(pr.at + pr.len + 5)}` : `${esc(name)}${admin ? ` · ${esc(u.device)}` : ''} · ${esc(pr.title)}`}</small>${why ? `<small class="lv-conn-why">${esc(why)}</small>` : ''}</span>
        ${can ? `<button class="p-quiet lv-take" data-lv-p="take" data-ch="${u.ch}">Take over</button>` : ''}</li>`;
    }).join('');
    return `<div class="p-card lv-noconn" role="alert">${icon('alert', 'lv-card-icon')}<h3>No connection free for ${esc(c.name)}</h3>
      <p>${esc(c.name)} comes only from Northwind IPTV, which plays 2 channels at once. Both are in use:</p>
      <ul class="lv-conns">${rowsHtml}</ul>
      ${admin ? '<p class="lv-noconn-note">Taking over stops Alex’s picture, and tells them why.</p>' : ''}
      <div class="p-card-actions"><button class="p-action" data-lv-p="pick">${icon('guide')}Choose another channel</button><button class="p-quiet" data-lv-p="retry">Try again</button></div></div>`;
  }
  function act(a, t) {
    const c = chById(LP.ch), p = onNow(c);
    const go = ch => { location.hash = `#live/watch/${ch.id}`; };
    switch (a) {
      case 'close': return closePlayer(lastLive);
      case 'toggle': LP.paused = !LP.paused; say(LP.paused ? 'Paused. The pause buffer keeps up to 5 minutes.' : LP.behind >= 2 ? `Playing, ${spokenS(LP.behind)} behind live.` : 'Playing live.'); return drawPlayer();
      case 'back10': LP.behind = Math.min(LP.buffer, LP.behind + 10); drawSeek(); return say(`${spokenS(LP.behind)} behind live.`);
      case 'fwd10': if (LP.behind < 2) return; LP.behind = Math.max(0, LP.behind - 10); drawSeek(); return say(LP.behind < 2 ? 'Live.' : `${spokenS(LP.behind)} behind live.`);
      case 'live': LP.behind = 0; LP.paused = false; drawPlayer(); lp.querySelector('[data-lv-p="toggle"].p-play')?.focus(); return say('Back to live.');
      case 'ch-up': return go(neighbor(c, -1));
      case 'ch-down': return go(neighbor(c, 1));
      case 'guide': case 'record': LP.panel = LP.panel === a ? '' : a; drawPlayer(); (lp.querySelector(a === 'guide' ? '.lv-pg-row.is-here' : '#lv-record .p-row') || lp.querySelector(`[data-lv-p="${a}"]`))?.focus(); return;
      case 'pick': LP.state = ''; LP.panel = 'guide'; drawPlayer(); lp.querySelector('.lv-pg-row')?.focus(); return;
      case 'panel-close': { const was = LP.panel; LP.panel = ''; drawPlayer(); lp.querySelector(`[data-lv-p="${was}"]`)?.focus(); return; }
      case 'rec-one': S.recording[p.id] = 'program'; LP.panel = ''; drawPlayer(); lp.querySelector('[data-lv-p="record"]')?.focus(); return say(`Recording ${p.title} to ${clock(p.at + p.len)}.`);
      case 'rec-series': S.recording[p.id] = 'series'; LP.panel = ''; drawPlayer(); lp.querySelector('[data-lv-p="record"]')?.focus(); return say(`Recording ${p.title}, now and every episode the guide shows.`);
      case 'unrecord': delete S.recording[p.id]; LP.panel = ''; drawPlayer(); return say('Not recording.');
      case 'take': LP.state = ''; drawPlayer(); say(`Took over the connection from Field Sports 1. Playing ${c.name}.`); lp.querySelector('[data-lv-p="toggle"]')?.focus(); return;
      case 'retry': return drawPlayer();
      case 'help': lp.querySelector('.p-help').hidden = false; lp.querySelector('[data-lv-p="help-close"]').focus(); return;
      case 'help-close': lp.querySelector('.p-help').hidden = true; lp.querySelector('[data-lv-p="help"]').focus(); return;
      case 'mute': LP.muted = !LP.muted; (t || lp.querySelector('[data-lv-p="mute"]'))?.setAttribute('aria-pressed', LP.muted); return say(LP.muted ? 'Muted.' : 'Sound on.');
      case 'full': return say('Full screen.');
      case 'tracks': return say('Audio and subtitles: English, stereo. Subtitles off.');
    }
  }
  lp.addEventListener('click', e => { const t = e.target.closest('[data-lv-p]'); if (t && t.getAttribute('aria-disabled') !== 'true') { e.preventDefault(); act(t.dataset.lvP, t); } });
  document.addEventListener('keydown', e => {
    if (lp.hidden || dlg.open || e.target.closest?.('input,select,textarea') || e.metaKey || e.ctrlKey || e.altKey) return;
    const k = e.key;
    if (k === 'Escape') { if (!lp.querySelector('.p-help').hidden) return act('help-close'); if (LP.panel) return act('panel-close'); return act('close'); }
    const map = { ' ': 'toggle', k: 'toggle', K: 'toggle', j: 'back10', J: 'back10', l: 'fwd10', L: 'fwd10', e: 'live', E: 'live', g: 'guide', G: 'guide', r: 'record', R: 'record', m: 'mute', M: 'mute', ArrowLeft: 'back10', ArrowRight: 'fwd10', f: 'full', F: 'full', PageUp: 'ch-up', PageDown: 'ch-down', '?': 'help', ChannelUp: 'ch-up', ChannelDown: 'ch-down' };
    if (k === ' ' && e.target.closest?.('button,a')) return;
    // The arrows seek in the buffer only from the bar or with nothing focused; on a button they move focus (tv.js).
    if ((k === 'ArrowLeft' || k === 'ArrowRight') && e.target.closest?.('button,a')) return;
    if (map[k] && !(LP.state && !['ch-up', 'ch-down', 'guide'].includes(map[k]))) { e.preventDefault(); act(map[k]); }
  });

  /* ---------- Routing and events ---------- */

  let lastLive = '#live';
  function render(parts) {
    const [, sub = '', a = ''] = parts;
    view.classList.add('lv-page');
    // A rule opened from the player's Record opens over it; anything else leaves the player.
    if (sub !== 'watch' && !(sub === 'rule' && !lp.hidden) && !lp.hidden) closePlayer(null);
    if (!limits().live) { view.innerHTML = notAllowed(); return; }
    if (S.noProviders) { view.innerHTML = notSetUp(); return; }
    if (sub === 'watch') {
      // The player covers the guide it came from.
      if (!view.querySelector('.lv-head')) { view.innerHTML = guidePage(); mountGuide(); }
      return openPlayer(parts);
    }
    if (sub.startsWith('day-')) S.day = Math.max(0, Math.min(6, Number(sub.slice(4)) || 0));
    else if (!sub) S.day = 0;
    if (sub === 'channels') { lastLive = '#live/channels'; view.innerHTML = channelsPage(); return; }
    if (sub === 'recordings') { if (!limits().record) { location.replace('#live'); return; } lastLive = location.hash; view.innerHTML = recordingsPage(a); S.flash = ''; return; }
    if (sub === 'rule') {
      if (!view.querySelector('.lv-head')) view.innerHTML = recordingsPage('rules');
      const [kind, pid] = a.startsWith('new-') ? ['program', a.slice(4)] : a.startsWith('series-') ? ['series', a.slice(7)] : [null, null];
      if (kind) {
        const p = progById(pid); if (!p) return;
        const wk = workOf(p);
        ruleDialog({ kind: wk?.kind === 'film' ? 'program' : kind, title: wk?.kind === 'episode' ? wk.title : p.title, channel: kind === 'series' ? 'any' : p.ch, episodes: 'all', before: 0, after: 2, keep: 'all', priority: 'normal', library: wk?.kind === 'film' ? 'Movies' : 'TV Shows' }, p);
      } else {
        // Another profile's rule isn't a member's to open, change or stop.
        const r = ruleById(a); if (!r || !seesRule(r)) { location.replace('#live/recordings/rules'); return; } ruleDialog(r, null);
      }
      if (!lp.hidden && LP.ch) dlg.dataset.back = `#live/watch/${LP.ch}`;
      openDialog();
      return;
    }
    if (sub === 'program') {
      const p = progById(a);
      if (!view.querySelector('[data-lv-guide]')) { S.day = p?.day || 0; view.innerHTML = guidePage(); mountGuide(a); }
      if (p) { programDialog(p); openDialog(); }
      return;
    }
    lastLive = location.hash || '#live';
    view.innerHTML = guidePage();
    mountGuide(S.focusProgram); S.focusProgram = null;
  }
  const redraw = () => { const keep = document.activeElement?.closest?.('[data-lv-group],[data-lv-find]'); route(); if (keep?.dataset.lvGroup) view.querySelector(`[data-lv-group="${CSS.escape(keep.dataset.lvGroup)}"]`)?.focus(); };
  document.addEventListener('click', e => {
    const t = e.target;
    const close = t.closest('[data-lv-close]'); if (close && dlg.contains(close)) { e.preventDefault(); return dlg.close(); }
    const go = t.closest('[data-lv-go]'); if (go && dlg.contains(go)) { dlg.close(); return; }
    const prog = t.closest('[data-lv-program]');
    if (prog) { e.preventDefault(); const p = progById(prog.dataset.lvProgram); if (!p) return; dlgReturn = prog; history.pushState(null, '', `#live/program/${p.id}`); shownHashFix(); programDialog(p); openDialog(); return; }
    const star = t.closest('[data-lv-star]');
    if (star) { const id = star.dataset.lvStar; S.favorites.has(id) ? S.favorites.delete(id) : S.favorites.add(id); const was = star.dataset.lvStar; redraw(); view.querySelector(`[data-lv-star="${was}"]`)?.focus(); return; }
    const grp = t.closest('[data-lv-group]'); if (grp) { S.group = grp.dataset.lvGroup; return redraw(); }
    const day = t.closest('[data-lv-day]'); if (day && day.getAttribute('aria-disabled') !== 'true') { location.hash = Number(day.dataset.lvDay) ? `#live/day-${day.dataset.lvDay}` : '#live'; return; }
    if (t.closest('[data-lv-now]')) { if (S.day) { location.hash = '#live'; return; } const sc = view.querySelector('.lv-guide-scroll'); sc?.scrollTo({ left: Math.max(0, nowLeft()), behavior: matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' }); view.querySelector('.lv-cell.is-now')?.focus({ preventScroll: true }); return; }
    if (t.closest('[data-lv-clear]')) { S.find = ''; return redraw(); }
    const rec = t.closest('[data-lv-record]'); if (rec) { const p = progById(rec.dataset.lvRecord); S.recording[p.id] = 'program'; programDialog(p); openDialog(); dlg.querySelector('.lv-dlg-rec')?.setAttribute('role', 'status'); refreshUnder(); return; }
    const recS = t.closest('[data-lv-record-series]'); if (recS) { dlg.close(); location.hash = `#live/rule/series-${recS.dataset.lvRecordSeries}`; return; }
    const un = t.closest('[data-lv-unrecord]'); if (un) { const p = progById(un.dataset.lvUnrecord); delete S.recording[p.id]; programDialog(p); openDialog(); refreshUnder(); return; }
    const save = t.closest('[data-lv-save-rule]');
    if (save) { e.preventDefault(); const pid = save.dataset.program; if (pid) S.recording[pid] = dlg.querySelector('[name=lv-kind]:checked')?.value === 'series' ? 'series' : 'program'; const r = ruleById(save.dataset.lvSaveRule); if (r) { r.priority = dlg.querySelector('[name=lv-pri]:checked').value; if (r.id === 'r-lasso' && S.fixed !== 'airing') S.fixed = r.priority === 'high' ? 'priority' : null; } const fromPlayer = !lp.hidden && dlg.dataset.back?.startsWith('#live/watch/') ? dlg.dataset.back : ''; if (fromPlayer) say(r ? 'Saved the rule.' : 'Recording added.'); else S.flash = r ? `Saved the “${esc(r.title)}” rule.` : 'Recording added.'; dlg.close(); location.hash = fromPlayer || '#live/recordings'; return; }
    const drop = t.closest('[data-lv-drop-rule]');
    // Stopping a rule asks first, in place: the button turns into the question.
    if (drop && !drop.dataset.sure) { drop.dataset.sure = '1'; drop.textContent = 'Yes, stop it: what it recorded stays'; drop.focus(); return; }
    if (drop) { const i = RULES.findIndex(r => r.id === drop.dataset.lvDropRule); if (i < 0 || !seesRule(RULES[i])) return; const [r] = RULES.splice(i, 1); S.flash = `Stopped the “${esc(r.title)}” rule. What it recorded stays in your library.`; dlg.close(); location.hash = '#live/recordings/rules'; return; }
    const fix = t.closest('[data-lv-fix]');
    if (fix) { S.fixed = fix.dataset.lvFix; if (S.fixed === 'priority') { ruleById('r-lasso').priority = 'high'; ruleById('r-desk').priority = 'normal'; } S.flash = S.fixed === 'airing' ? 'Ted Lasso records on Friday at 11:05 PM instead. Thursday’s conflict is gone.' : 'Ted Lasso is high priority now. The Night Desk will be missed on Thursday.'; route(); view.querySelector('.lv-notice.good')?.focus(); return; }
  });
  // A change in the dialog redraws the guide under it, so its marks agree.
  function refreshUnder() {
    const sc = view.querySelector('.lv-guide-scroll'); if (!sc || !view.querySelector('[data-lv-guide]')) return;
    const x = sc.scrollLeft, back = dlgReturn?.dataset?.lvProgram;
    view.innerHTML = guidePage(); mountGuide(undefined, x);
    // The dialog gives focus back to the same program, now redrawn.
    if (back) dlgReturn = view.querySelector(`[data-lv-program="${CSS.escape(back)}"]`) || dlgReturn;
  }
  document.addEventListener('input', e => {
    const f = e.target.closest('[data-lv-find]'); if (!f) return;
    S.find = f.value; const pos = f.selectionStart;
    const sc = view.querySelector('.lv-guide-scroll')?.scrollLeft;
    view.innerHTML = location.hash.startsWith('#live/channels') ? channelsPage() : guidePage();
    if (view.querySelector('[data-lv-guide]')) mountGuide(undefined, sc);
    const nf = view.querySelector('[data-lv-find]'); nf.focus(); nf.setSelectionRange(pos, pos);
  });
  view.addEventListener('keydown', e => {
    const cell = e.target.closest?.('.lv-cell, .lv-chan-link');
    // The guide moves its own focus, a remote's arrows too; at its edges tv.js takes over (to the toolbar and the rail).
    if (cell && ['ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(e.key) && moveInGuide(cell, e.key)) e.preventDefault();
  });

  extraPages.live = {
    title: parts => parts[1] === 'watch' ? (chById(parts[2])?.name || 'Live TV') + ' · Live TV' : parts[1] === 'channels' ? 'Channels · Live TV' : parts[1] === 'recordings' ? 'Recordings · Live TV' : 'Live TV',
    active: 'live',
    render,
  };
  renderHooks.push(parts => { if (parts[0] !== 'live') view.classList.remove('lv-page'); if (parts[0] !== 'live' && !lp.hidden) closePlayer(null); });
  paintDestinations();

  /* ---------- On a work's page: a recording is a copy like any other ---------- */

  // Silo S2 E7 recorded tonight, E8 at 9; Stick S2 E5 tomorrow. index.html's episode rows ask.
  window.liveEpisodeNote = (show, season, number) => {
    const key = `${show.id}/${season}/${number}`;
    if (key === 'show-silo/2/7') return { now: true, text: 'Recording now on 402 Drama Box, until 9:05 PM', href: '#live/recordings' };
    if (key === 'show-silo/2/8') return { text: 'Records tonight at 9:00 PM on 402 Drama Box', href: '#live/recordings' };
    if (key === 'show-stick/2/5') return { text: 'Records tomorrow at 9:00 PM on 401 Pilot', href: '#live/recordings' };
    if (key === 'show-silo/2/6') return { recorded: 'Recorded from 402 Drama Box on November 17', path: '/volume1/media/TV/Silo/Season 02/Silo - S02E06 - Barricades (recorded 2026-11-17).ts' };
    return null;
  };
  // Home Alone recorded from 303 Family last Friday: a second copy, beside the file that was here.
  if (typeof serverSample !== 'undefined' && !serverSample.copies['film-344796733']) {
    const files = { container: 'MPEG-TS', hdr: 'None (SDR)', subtitles: ['English · Closed captions (CEA-608)'], runtime: '1h 43m' };
    serverSample.copies['film-344796733'] = [
      { id: 'ha-file', edition: 'Theatrical', resolution: '1080p', hdr: 'SDR', audio: 'Dolby Digital 5.1', size: '7.9 GB', location: 'loc-kids',
        file: { ...files, path: '/volume1/media/Kids/Home Alone (1990)/Home.Alone.1990.1080p.BluRay.mkv', container: 'Matroska', video: 'H.264 High · 1920×1080 · 23.976 fps · 9.8 Mbps', audio: ['English · AC-3 5.1 (default)'], subtitles: ['English · SubRip'], probed: '2026-11-02T03:00' } },
      { id: 'ha-rec', edition: 'Recorded from 303 Family', resolution: '720p', hdr: 'SDR', audio: 'AAC 2.0', size: '3.4 GB', location: 'loc-kids',
        file: { ...files, path: '/volume1/media/Kids/Home Alone (1990)/Home Alone (1990) - recorded 2026-11-20.ts', video: 'H.264 High · 1280×720 · 59.94 fps · 4.2 Mbps', audio: ['English · AAC 2.0 (default)', 'Spanish · AAC 2.0'], probed: '2026-11-21T01:52' } },
    ];
  }
  // Thursday's Ted Lasso (S4 E3) isn't in the library, so Priya's series rule wants it.
  { const e = (typeof shows !== 'undefined' ? shows : []).find(s => s.id === 'show-ted-lasso')?.seasons.find(s => s.number === 4)?.episodes.find(x => x[0] === 3); if (e) e[6] = { ...(e[6] || {}), missing: true }; }
  window.boshLive = { PROVIDERS, GROUPS, CH, chById, programs, onNow, logo, icon, filled, clock, NOW, S, RULES, limits, clearPrograms, recMark, nameOf };

  /* ---------- The mockup's controls ---------- */

  const group = addMock('Live TV (phase 3)', `
    <a href="#live">The guide, now</a>
    <a href="#live/day-2">Thursday, with the conflict</a>
    <a href="#live/program/seven-0-">A program matched to a work</a>
    <a href="#live/program/classics-0-">A program matched to nothing</a>
    <a href="#live/channels">Channels: what’s on now</a>
    <a href="#live/recordings">Recordings coming up, with a conflict</a>
    <a href="#live/recordings/rules">Recording rules</a>
    <a href="#live/rule/r-silo">A series rule</a>
    <hr>
    <a href="#live/watch/seven">Watching Seven, live</a>
    <a href="#live/watch/seven/state-behind">Behind live</a>
    <a href="#live/watch/seven/state-paused">Paused</a>
    <a href="#live/watch/seven/state-guide">The guide over the picture</a>
    <a href="#live/watch/seven/state-record">Record</a>
    <a href="#live/watch/drama">Drama Box, recording now</a>
    <a href="#live/watch/seven/state-switching">A feed failing over</a>
    <a href="#live/watch/seven/state-failover">Switched to another feed</a>
    <a href="#live/watch/classics">No connection free</a>
    <a href="#live/watch/field1/state-taken-over">Taken over</a>
    <a href="#live/watch/racing">A channel offline</a>
    <hr>
    <label><input type="checkbox" id="mock-live-none"> No providers yet</label>
    <label><input type="checkbox" id="mock-live-out"> Schedules Direct lapsed (the guide runs out)</label>
    <p class="mock-note">Kids sees only the Kids group and doesn’t record; Theo doesn’t watch Live TV.</p>
    <button type="button" data-live-as="kids">See it as Kids</button>
    <button type="button" data-live-as="robin">See it as Robin (a member)</button>
    <button type="button" data-live-as="simon">See it as Simon</button>`);
  // Program links by their channel and day: the first on now.
  group.querySelectorAll('a[href^="#live/program/"]').forEach(a => { const c = chById(a.getAttribute('href').split('/')[2].split('-')[0]); const p = onNow(c); if (p) a.href = `#live/program/${p.id}`; });
  group.querySelector('#mock-live-none').onchange = e => { S.noProviders = e.target.checked; paintDestinations(); route(); };
  group.querySelector('#mock-live-out').onchange = e => { S.guideOut = e.target.checked; clearPrograms(); route(); };
  group.addEventListener('click', e => { const as = e.target.closest('[data-live-as]'); if (!as) return; try { sessionStorage.setItem('bosh-profile', as.dataset.liveAs); } catch {} location.hash = '#live'; location.reload(); });
})();
