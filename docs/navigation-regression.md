# Directional navigation after the ten migrations

Reviewed `f0ac6583` on the local demo in Chromium and WebKit. This report follows the
[original audit](navigation-audit.md). It records observed behavior on this revision.
It does not establish which issues predate the migrations.

## Verification after the fixes

All three original findings below were addressed on the web client. The following
checks ran against the rebuilt demo in both Chromium and WebKit.

- Dismissing a later program with remote Back, controller B or Escape restored the
  same program. Right then advanced one program on the same channel.
- With desktop arrows and a simulated controller, Big Buck Bunny and Sprite Fright
  settled about 8 pixels inside the row. The entire outline was visible. Repeated
  Right kept the selected card in view in desktop and TV layouts.
- Up from the first channel reached the filters. Down returned to the current program.
  In program details, Down reached Watch and Right reached More ways to watch.
  Escape returned to the selected program.

The dialog check covered a mounted opener. It did not simulate a channel disappearing
or being virtualized out of the guide while details were open.

## Original findings in priority order

### 1. Closing a Live TV program loses the selected cell

In TV mode, open Live TV, move Down twice from Guide, then Right once to a later
program. Press OK and Back. Repeat with controller A and B in desktop layout, or
Enter and Escape. Both engines left focus on the document body with no visible ring.
After 1.1 seconds, Right landed on the Guide tab in TV and controller runs. It should
move to the next program on the same channel. Desktop Escape also lost focus.

The original program button was still mounted, visible and the guide's tab stop.
In both engines, calling the native dialog's close method before triggering dismissal
restored that exact button. Right then advanced to the following program.
[useModal](../web/src/ui/Dialog.tsx) currently closes in passive effect cleanup,
which can run after the dialog has left the document.

**Recommendation.** Ensure the dialog closes while mounted, for example with layout
effect cleanup. Test the shared hook with nested dialogs, canceled dismissal and a
removed opener. When a guide cell has been virtualized away, restore the corresponding
channel and time through the guide. Avoid restoring the opener when an action launches
playback or replaces the dialog.

### 2. Desktop shelves clip the selected poster

At 1366 × 830, move from Continue Watching through Details to the first movie shelf.
Starting on Wing It!, move Right four times to Big Buck Bunny. Wait for scrolling to
settle. Repeat once to Sprite Fright. Both engines left about 49 CSS pixels of each
focused cover beyond the row's right edge, including the right side of the focus ring.
The same thing happened with a simulated controller and TV layout disabled. During a
held Right, the focused poster could move completely outside the visible row.

[The shelf](../web/src/browse.css) snaps to card starts. [TV styling](../web/src/shell/tv.css)
disables snapping while the shelf has focus. With that rule temporarily applied to
desktop, the next poster settled 8 pixels inside the row in both engines.

**Recommendation.** Share the focused shelf rule across layouts. Preserve pointer
scrolling when focus leaves. Check the entire outline at both edges, including after
a resize. Separately test instant scrolling for repeated directions so a held key or
stick cannot outrun animated scrolling. The temporary rule verified settled position
only.

### 3. Desktop arrows stop at two Live TV boundaries

From a fresh desktop Live TV page press Down three times to reach the first channel.
Repeated Up stays on that channel. Left still changes the program. Press Enter to
open a program and try Down or Right. Focus stays on the heading. The equivalent TV
and controller paths reach the filters and Watch respectively.

The [desktop listener](../web/src/shell/tv.ts) excludes the guide and native dialogs.
[Guide](../web/src/live/guide/Guide.tsx) consumes Up even on the first row. The
[desktop contract](../DESIGN.md#focus-and-keyboard) reserves keys for the guide, so
this is a consistency recommendation. Escape and Tab remain separate controls.

**Recommendation.** For arrow entry, let the first channel hand Up to the filters.
Allow movement from the program heading to the dialog actions within the modal.
Keep time and channel changes, form editing, native Tab and Escape intact.

## Checks that worked

- Empty My List recovered on direct entry, sidebar navigation, history and a retry
  after a simulated 403. A delayed response left the user's sidebar selection alone.
- Removing all three Continue Watching entries led to Undo. Undo focused the restored
  episode with desktop arrows, TV keys and a simulated controller.
- Changing slides kept focus on Details. The Movies grid preserved the column on
  Down and Up and restored the card after a sidebar round trip. Reload restored the
  focused library tab. Returning from playback restored the selected card.
- Search respected caret boundaries and pointer entry. Collections sorting let TV
  and controller users cancel or apply a choice and returned focus to the select.
  The profile menu, casting picker, rating and playback settings returned to their
  triggers. The queue closed back into player controls. Chromium focused Queue and
  WebKit focused Pause in the sampled runs.
- Chromium's library tab outlines stayed inside the controls at 390, 1366, 1440
  and 1920 pixels. This was a focused tab check, not a full phone audit.

## Coverage and device handoff

The main runs used fresh 1366 × 830 browser contexts, demo data, keyboard events and a
simulated standard controller with TV mode off. Checks tracked the active element,
route, field value, focus styling and element bounds where relevant. The demo toolbar
was removed from the navigation path. Additional rapid arrow runs used 1280 and 1440
pixel widths. Browser experiments changed only temporary page state.

After fixes, repeat three checks on Samsung and LG remotes and a physical controller.

1. Open a later program, go Back, then press Right. Confirm the next program is selected.
2. Hold Right across a long shelf, release, then reverse direction. Keep the focused
   title and its full ring in view.
3. Open the player queue, move inside it and go Back once. Confirm playback stays open
   and the next direction moves from a visible player control.

Real hardware, offline storage, screen readers and every permission or dialog combination
remain unverified.

## Stress testing after the migrations

The follow-up started from `28f31916`. It found two ways to lose a visible selection.

- After moving along a shelf, pointer movement hid focus as expected. Returning
  with controller A could select another title, sometimes outside the visible
  part of the row. Desktop arrows and controller activation now share the saved
  stop and skip horizontally hidden shelf cards during recovery.
- After selecting the eighth movie on Home, changing the viewport from 700 to
  1280 pixels clipped the poster by 17 pixels in desktop layout. Crossing the
  1600-pixel TV zoom breakpoint could hide the entire poster. Resizing now reveals
  the focused card through the shelf's existing resize observer. Both engines
  kept the same card in view across the tested widths from 700 to 1600 pixels.

For a performance probe, the browser repeated demo posters to make flat shelves
of 15, 150 and 600 entries. It dispatched 12 consecutive Right keys per size.
Checking the adjacent card before scanning the row reduced the middle sample
at 600 entries from about 2 ms to 0.7 ms in Chromium. WebKit stayed around
20–21 ms. These local synchronous event timings exclude paint. They are useful
for investigation, not a frame rate or a performance guarantee.

The [browser suite](../site/capture/navigation.mjs) exercises the built web client
with local fixtures. It checks light and dark poster ring contrast against the
page, outline clearance, reduced motion, shelf resizing, input changes, nested
Back, the guide, collapsed sidebar, keyboard order, search editing, removal and
Undo, dropdowns, a virtualized 1,200-title library, a simulated recording conflict
and a delayed retry after an error. It also checks controller Back from the player
queue and keyboard shortcuts, profile palette changes and the administrator account
filter.

The offline journey loads the built client with the offline marker the service
worker normally supplies. It checks navigation between empty Downloads and the
sidebar, then simulates a server response and checks that Go to Home becomes
reachable without taking focus. [Run the suite locally](../demo/README.md#navigation-regression-tests)
or use the Web workflow. Service worker caching, real video playback, physical
controls and screen readers still need separate coverage.

## WebKit shelf performance follow-up

Starting from `b6f9667b`, direct browser focus and scrolling cost almost as much as
dispatching Right through Bosh. Disabling the shared shell stylesheet removed most
of the cost. Isolating rules showed that nesting `:focus-within` inside `:is()` or
`:not()` could slow focus changes even when the rule targeted a different component.
Use separate hover and focus selectors, or a default state with a positive focus
override. Desktop cards and Continue Watching now also check the neighboring card
before measuring a full row, as flat shelves already did.

For the local WebKit comparison, open Home at 1366 × 830 and focus the first movie
shelf. Clone the first child of the row, including any wrapper, until it contains
the target number of cards. Focus the first card and dispatch 12 synchronous
ArrowRight keydowns, verifying each destination. Repeat four times per size and
discard the warm-up pass. These are approximate median milliseconds per keydown
across the remaining 36 moves, excluding paint.

| Layout | 15 cards | 150 cards | 600 cards |
| --- | --- | --- | --- |
| TV, before | 2 | 6 | 20 |
| TV, after | 1 | 1–2 | 5–7 |
| Desktop, before | 2 | 10 | 39 |
| Desktop, after | 1 | 3 | 15 |

The TV range reflects repeated runs. These synthetic shelves are much longer than
the demo's normal rows. Timings vary with system load. The regression tests check
which cards get measured and where focus lands, without enforcing a timing threshold.
