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
const mock = {
  state: new URLSearchParams(location.search).get('state') || 'normal',
  // Whether the signed-in profile is an administrator (Simon is).
  admin: true,
  // Whether administration was confirmed in the last 30 minutes.
  confirmed: false,
};
function setMockState(state) {
  const url = new URL(location.href);
  if (state === 'normal') url.searchParams.delete('state'); else url.searchParams.set('state', state);
  location.href = url.href;
}

// The server's libraries and their locations, for Settings, setup and the
// states. Feature scripts may add fields; keep the ones here as they are.
const serverSample = {
  name: "Simon's server",
  version: '0.1.0',
  libraries: [
    { id: 'library', name: 'Movies', kind: 'movies', locations: [
      { id: 'loc-movies', path: '/volume1/media/Movies', finds: 'watching', online: true, lastScan: '2026-11-24T06:12', files: 1342 },
      { id: 'loc-movies-4k', path: '//nas.local/Movies 4K', finds: 'polling', every: 'every 6 hours', online: false, offlineSince: '2026-11-24T05:40', lastScan: '2026-11-24T00:00', files: 212 },
    ] },
    { id: 'kids-movies', name: 'Kids Movies', kind: 'movies', locations: [
      { id: 'loc-kids', path: '/volume1/media/Kids', finds: 'watching', online: true, lastScan: '2026-11-24T06:12', files: 0 },
    ] },
    { id: 'shows', name: 'TV Shows', kind: 'shows', locations: [
      { id: 'loc-tv', path: '/volume1/media/TV', finds: 'watching', online: true, lastScan: '2026-11-24T06:14', files: 4810 },
    ] },
  ],
  // Works whose only copies are on the offline location: unavailable.
  unavailable: ['film-6830390267', 'film-6824669312'],
  // Copies waiting in Needs a match. Each is browsable in its library under
  // the title parsed from its path, marked as waiting, and plays.
  needsMatch: [
    { id: 'nm-beast', library: 'library', path: '/volume1/media/Movies/Beast (2026)/Beast.2026.1080p.WEB-DL.mkv',
      parsed: { title: 'Beast', year: 2026, resolution: '1080p', source: 'WEB-DL' } },
    { id: 'nm-lake', library: 'library', path: '/volume1/media/Movies/Home videos/Lake weekend 2024.mp4',
      parsed: { title: 'Lake weekend', year: 2024 } },
    { id: 'nm-severance', library: 'shows', path: '/volume1/media/TV/Severence/Season 1/Severence.S01E01.mkv',
      parsed: { title: 'Severence', season: 1, episode: 1 }, alike: 9 },
  ],
  // Works found and grouped but not yet fetched: a title from the path, no
  // poster, no summary.
  noMetadata: [
    { id: 'raw-sinners', library: 'library', title: 'Sinners', year: 2025, path: '/volume1/media/Movies/Sinners (2025)/Sinners.2025.2160p.mkv' },
  ],
};

// The "Mockup states" panel. Feature scripts add their own groups:
//   addMock('Player', '<a href="#play/film-1538251548">Playing</a>')
// returns the group's element, for wiring up its controls.
const mockBody = document.getElementById('mock-body');
function addMock(title, html) {
  const group = document.createElement('div');
  group.className = 'mock-group';
  group.innerHTML = `<h2>${title}</h2>${html}`;
  mockBody.append(group);
  return group;
}
addMock('Sample state', `<label>State <select id="mock-state">
  ${[['normal', 'Full library'], ['empty', 'Empty server'], ['filling', 'First scan running'], ['loading', 'Loading'], ['offline', 'Server out of reach'], ['signedout', 'Signed out elsewhere'], ['newer', 'Newer server']]
    .map(([v, l]) => `<option value="${v}"${mock.state === v ? ' selected' : ''}>${l}</option>`).join('')}
</select></label>`).querySelector('select').onchange = e => setMockState(e.target.value);
