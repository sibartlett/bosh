# Directional navigation audit

Reviewed at `feed15f0` on the web client. This is an investigation and migration proposal.
The behavior contract is in [Focus and keyboard](../DESIGN.md#focus-and-keyboard)
and [Browsers and devices](../specs/web.md#browsers-and-devices).

**Start with focus recovery.** The same empty list is usable from the sidebar and unusable
from a direct link. The decisive difference is which element still has focus when the new
page settles. Keep the existing geometry for ordinary controls and the working history
restoration. Give the shell one way to resolve a missing target across input modes.

## Implementation follow-up

The findings below describe the original behavior at `feed15f0`. Steps 1–3 now have a
shared resolver in [tv.ts](../web/src/shell/tv.ts). It uses history completion, loading
markers and DOM changes to resolve pending focus. It watches the ancestors of a focused
page control for removal. Home and box sets no longer separately assign focus after loading.
The browser checks reproduced the fixes for direct entry, Back, retry, delayed content
and controller activation with TV mode off. A delayed box set opened on Play when left
alone and kept focus on Search when the user had moved there.

[Browsing tests](../web/src/browse.test.tsx) cover direct entry, history, retry, library
tabs and controller activation. [Input tests](../web/src/shell/gamepad.test.tsx) cover
loading, manual departure, dialogs and hidden rails. Right from an empty page's sidebar
still follows the existing geometry.

Step 4 splits directional behavior into [navigation modules](../web/src/navigation).
Segmented controls, shelves, the Home carousel, library tabs, search fields, poster grids,
menus, sliders and ratings, the Live TV guide, and the player and queue now own their
movement rules. The shell still resolves spatial exits and applies focus and scrolling.
The broader device matrix in step 5 remains open.

## Reproduced failures

Browser checks used the local demo at 1366 × 830 in Chromium and WebKit, each in a fresh
context. Both engines agreed on the failures below. TV means TV mode driven with keys.
Controller means a simulated standard gamepad with TV mode explicitly disabled. Desktop
means keyboard arrows in the desktop layout. The demo-only controls were removed from the
navigation path. Checks tracked the active element, route and rendered content.

### 1. High priority — no directional exit from an empty page

| Entry into an empty My List | How to reproduce | Result |
| --- | --- | --- |
| Direct link | Load `/my-list` with no saved titles. Wait past the initial focus retries. Press Left, Up, Down and Right. | Focus stays on the body in TV, desktop and controller runs. |
| History | In TV mode open My List from the sidebar, select Home, then use browser Back. Wait for restoration and press Left. | Focus stays on main. |
| Retry | In TV mode return a 403 once for the list request, then return an empty list. Press OK on Try again, then Left. | Try again initially has focus. Removing it leaves focus on the body. |
| Sidebar selection | From Home in TV mode select My List. Press Up, then OK. | Works. The focused sidebar link survives and Home opens. |

This is a directional trap. Tab or browser navigation may still provide an exit. The earlier
sidebar fix is effective for the last path. Testing that path alone misses the others.

[My List](../web/src/myList/MyListPage.tsx) has a legitimate empty state with no action.
Both `focusFirst` and the no-focus branch of `moveByArrow` in [tv.ts](../web/src/shell/tv.ts)
look inside main. Neither can choose the current sidebar link. [Scroll restoration](../web/src/shell/scrollPlace.ts)
records controls in main, so a sidebar-only visit has no saved content target.

**Acceptance test.** Exercise all four entries. In directional mode, with no content action,
land on the visible current sidebar link. Up and Down must move immediately. If the rail is
hidden, use a visible shell action appropriate to the layout. Never escape an active dialog.
Desktop must still open quietly until the first directional input.

### 2. High priority — controller loses the primary action after navigation

Seed My List with Sintel. On desktop with TV mode disabled, use the D-pad to highlight
Sintel and A to open it. After the details load, focus is on main. Left lands on the Movies
back link. In TV and desktop keyboard runs the page opens on Resume and Left reaches the
Movies sidebar link. This is a missing starting point, distinct from the empty-page trap.

[gamepad.ts](../web/src/shell/gamepad.ts) marks controller focus on first input.
`keepSidebarFocus` consults that marker, but `useTvFocus` schedules page entry only for TV or
desktop arrows. A controller can be active in either layout.

**Acceptance test.** With TV mode off, A on a title opens Play or Resume with its ring visible.
A on a sidebar destination keeps that link focused. A first press from rest only reveals focus.
Pointer and Tab must still take over. Check both a warm cache and a delayed title response.

### 3. Medium priority — slow content misses initial focus

Load My List directly in TV mode with one title. With a normal response, Sintel gets focus
and Left reaches My List. Delay the same successful list response by 3.3 seconds. The card
renders with focus on the body. The next Left selects the card instead of leaving for the
sidebar. A delayed empty response stays stranded. This reproduces with a single item, without
virtualization.

`focusFirst` retries about 20 times at 100 ms intervals for loading or missing content.
Home already handles a change of loading phase locally. More polling would still miss slower
responses and would leave retry and removal dependent on individual pages.

**Acceptance test.** Signal when content becomes actionable or resolves empty or failed. A
pending request for focus completes once, only on the matching route and only if the user
has not moved. During a delay the sidebar must be reachable. Loading must never pull focus
back from a chosen link, field, overlay or a different page.

## What already works

| Path | Evidence and behavior to preserve |
| --- | --- |
| Home in TV mode | Coffee Run → Up to Remove → Down to the card → Down to Details → Right changed Wing It! to Singularity → Up returned to Coffee Run. Left to Home and Right restored the card. |
| Movies → Recommended | In all three modes Down selected Coffee Run. Opening playback focused Pause. Browser Back restored the same card in both engines. |
| Downloads with no devices or conversions | Earlier checks on this branch exercised Mine → Everyone → Mine → Left to Downloads → Right to Mine in both engines. A controller moves radio focus and A commits. |
| Live TV | In TV mode Down from Guide reached channel search, then the current program. Left moved through earlier programs. Up from the first row returned through the controls to Guide. |
| Other TV entry points | A no-result search offered Edit search. Playlists started at New playlist. Collections and Box sets started at their current section links. These were entry checks only. |

An empty My List opened from the TV rail has a **predictability issue** even when focus survives.
Right reached casting, then Left reached Search and another Left returned to My List. That route
depends on header geometry. Recommendation: keep focus on the sidebar when Right has no
content destination, with an explicit way to reach the top bar. Decide the top-bar path before
changing this behavior. Do not remove the only reachable search or profile entry.

## Where the rules live

The inventory covers the directional router and its component exceptions. Individual
form validation and ordinary Tab order remain local. Paths below are relative to
[web/src](../web/src). A rule in this table is not by itself a defect.

| Surface | Current ownership and exceptions | Migration boundary |
| --- | --- | --- |
| Input and layout | `shell/tv.ts` listens in capture for TV and controller events and in bubble for desktop. `shell/gamepad.ts` handles activation, repeat, stick thresholds and player commands. `Shell.tsx` opts browsing paths into desktop arrows above 680px. | Track input separately from layout. Keep controller translation and native keyboard defaults. |
| Shell and history | `Shell.tsx` focuses main except for search, retained destinations and same-page changes. `scrollPlace.ts` restores anchors, scroll offsets and names. `useTvFocus` schedules entry after 60 ms. `railReturn` remembers the covered element. Offline has a separate rail. | One route-entry decision after restoration, with validated return targets. |
| Regions and candidate filtering | `scope`, `part`, `reachable` and `ui/focusable.ts` distinguish dialog, queue, panel, rail, bar and page. Skip link, rail head, paging and card menu shortcuts are excluded at different stages. | Use the same eligibility checks for entry, movement and recovery. Keep Tab and pointer access independent. |
| Home and shelves | `nearest` keeps Left/Right on cards, stops at the end, remembers each row and exits left to the rail. `closest` treats the hero as full width and handles All above a short row. `moveByArrow` activates slide controls. `home.tsx` transfers Details focus, handles retry and selects a neighbor or Undo after removal. | Shelf and carousel own horizontal movement, card identity and action transfer. Region handles exits. |
| Library and title entry | Selected library section ↔ first or remembered shelf card. Entry also recognizes Continue Watching, Details, Play, recent searches, profile choice, PIN and migration steps. `boxSets/BoxSets.tsx` focuses Play when data arrives. | Declare one preferred action per ready surface. Guard late focus requests. |
| Grids, collections and lists | Poster grids use geometry. `ui/VirtualList.tsx` keeps nearby focused rows drawn. `ui/LoadMore.tsx` hands off Show more. `collections/CardMenu.tsx`, `OrderedList.tsx` and `queue/QueueView.tsx` restore after changes. TV omits card context shortcuts. | Preserve stable item keys and adjacent-item recovery when paging, reordering or deleting. |
| Search and fields | `desktopKey`, `rememberField`, `fieldExit`, `owns` and `padAdjusts` split caret and navigation handling. Down prefers the last result for the same query. Slash, Tab, pointer, selection, composition and suggestions need native behavior. | Field owns editing and reports when a direction can leave. Search owns query-specific return memory. |
| Radios, tabs and sliders | Downloads checks a specific wrapper and Mine value. Native radios, season tabs, artwork tabs, ratings, ranges and custom sliders differ across keyboard and simulated keys. `ui/Segmented.tsx` renders native radios. | Opt segmented controls into a directional edge rule. Preserve radio selection, disabled choices, RTL and native Tab entry. Keep widget-specific commands local. |
| Menus and dialogs | `ui/Menu.tsx`, `Dialog.tsx`, `backOut.tsx` and `shell/tvSelect.ts` own initial choice, cancellation and trigger return. Back also checks open dialogs and player state. | Topmost active scope wins. Return to the trigger or recover inside its parent if it disappeared. |
| Guide and specialist controls | `live/guide/Guide.tsx` keeps channel time and roving focus. The router recognizes first-row keys and the selected cell. Logs reserves all arrows except Left. Activity chart handles its own keys. | Keep domain logic local. Declare entry and exit directions explicitly. |
| Playback | `Player.tsx`, `player/keys.ts`, `SeekBar.tsx`, panels, queue and live player split seek, volume, Back, overlay focus and controller shortcuts. | Preserve playback priority, modal scope and mini-player behavior. Migrate last. |
| Mockup | `mockups/web/tv.js` independently handles geometry, modes and route entry. It recognizes browsing by rendered selectors and includes controller mode in its route callback. | Share behavioral examples with the app. Verify both implementations against the same journeys. |

## Incremental implementation plan

1. **Capture the failures first.** Add table-driven route tests to the shell suite and input
   tests to the existing gamepad suite. Run the browser journeys above using the demo transport
   with empty, one-item, delayed and fail-once responses. Assert the actual active control,
   visible focus treatment, selected value, scroll position and next successful movement.
2. **Unify entry and recovery.** Keep the existing spatial scorer. Give the shell one resolver
   for first input, route changes, retry, removal and a missing focus target. Respect the
   topmost scope and valid user focus first, then a restored item, a preferred action, an
   eligible content control and finally the current rail or a visible shell fallback. Include
   controller input with TV layout off. Reject hidden, inert, disconnected and unusable targets.
   Leave idle desktop, pointer, native Tab and active editing alone.
3. **Replace the loading deadline with completion signals.** Start with My List and Home.
   Distinguish pending, empty, error and ready. Cancel pending work on new input, navigation
   or overlay changes. Remove Home's special retry path once its tests pass through the shared
   resolver. Verify slow Box sets cannot steal focus after a user has moved away.
4. **Move repeated behavior into components.** Pilot the edge rule with Downloads, then
   shelves, carousels and library sections. Each component either handles the direction,
   leaves it to the browser or asks its region to exit. Consume each press once. Remove
   the matching global selector in the same change. Keep spatial scoring for unstructured
   layouts. Reuse the existing row and history memory.
5. **Exercise the remaining boundaries.** Test last-item removal, Undo, pagination errors,
   virtualized rows, nested dialogs, guide edges, playback overlays, layout changes, held
   inputs, RTL and hidden rails. Include physical Samsung and LG remotes and a controller
   before claiming device coverage. Keep unrelated player and guide rewrites out of the first fix.

**Verification limits.** The focused web run passed 351 tests in 12 files. Many unit tests
supply synthetic rectangles. The browser journeys above add real layout but cover selected
routes at one viewport, with mocked data and input. No physical TV, real controller, offline
device storage, screen reader or exhaustive traversal of every permission and dialog was
tested in this audit. The implementation follow-up above records the subsequent regression coverage.
