# Web prototype parity

This checklist covers the mockup changes from 94a30759 through 578e2408 and the web implementation beginning at 7cad66af. Browser checks used the bundled demo in Chromium at 390, 1440 and 1920 pixels wide, with TV mode at 1920. The mockup state picker and its simulated data are for design review only.

| Surface | What to check | Evidence |
| --- | --- | --- |
| Home | Continue Watching leads when available. Both carousel sizes keep the next shelf still through all six slides. Returning from playback restores the card. | Demo layout and navigation checks, web tests |
| Shelves and Movies | Titles and facts reserve two lines each. Loading cards reserve the same space. Library tabs stay on one line and reveal the selection. | Layout checks and CSS comparison |
| Activity | The selected tab scrolls into view without moving the page. | Demo with Downloads selected |
| Search | Clear and undo recent searches. Keep the query, result type and selected card on return. Include collections and playlists. | Web tests and demo round trips for collections and playlists |
| Shows | The season count jumps to the season controls or straight to Episodes. Changing seasons keeps the return path. | Web tests and demo jump to Episodes |
| Player and queue | Changing items shares one playback history entry. The small player moves clear of focus. Queue actions stay reachable by remote. | Implementation comparison and player tests. Physical remote still to check |
| TV | Keep focus rings inside shelves and tabs. Move along a row before returning to the rail. Reveal the primary action on details. | TV mode and code review. Physical TV still to check |
| Downloads | Show device and free space together. Expand low storage. Keep touch actions visible. | CSS comparison and web tests. Real offline use still to check |
| Live TV | Protect the recording indicator, show elapsed time when recording late and expand conflicts on demand. | Web tests and demo with a simulated conflict at each width |
| Setup | A rejected code opens help. Playback settings disclose hardware details and show updated limits. | Web tests and simulated rejected code at each width |
| Move from Plex | Start with sign-in and scope. Keep library order stable during corrections. Fix folders and PINs from review and return there. | Web tests and code review. A live migration still to check |

## Data limits

- Home and Recommended use server hints, then the profile’s saved row shape. An unknown layout starts with a heading placeholder. New activity can still change a previously known layout.
- Search requests one page of matching collections per accessible library. Counts cover the returned matches.
- The schedule reports the first connection shortage. Older schedules can lack counts until recalculated. A priority preview reflects the current plan and does not reserve connections.
