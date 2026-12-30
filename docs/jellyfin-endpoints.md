# Jellyfin 12.4 endpoint results

The December 30 comparison covers 183 operations on 146 paths. Of the primary requests,
34 differ in HTTP status and another 33 in the selected fields. The other 116 agree on the
measurements taken. Compare the [original table](https://github.com/sibartlett/bosh/blob/974558dd9be385e4fcc65a1bf757e1d6917cfe9a/docs/jellyfin-endpoints.md).
The **Result** link opens the paired evidence for that row. Search for its case number in quotes,
such as `"b26"`. The statuses and result describe the primary case only, even when the note
also mentions another input. See the [comparison](jellyfin-comparison.md) for variants and follow-ups.

Read the [findings and reproduction steps](jellyfin-audit.md) for the two builds, test data, follow-up requests
and what the codes B, D, I and U mean. Each row gives **one primary request**. Matching status codes alone
say nothing about response fields, permissions or later reads. A missing resource tests only that failure.

The first link goes to Bosh's route registration. The last goes to the Jellyfin controller or middleware for the
tested file and method. “Other verb” links to the available method when Jellyfin returns 405. “Bosh only”
means the live segment template has no direct counterpart. Paths use Bosh's placeholder names and casing.
Rows follow registration order. For write order, see the reproduction steps.
IDs refer to the first movie and signed-in user unless the note names another resource. Image requests use
Primary and index 0 where present. Subtitle start ticks are 0. B and J in the status columns mean Bosh and Jellyfin.

The [local comparison](jellyfin-comparison.md) uses each row’s link label (such as `b0`) as its stable
case number. Keep the labels when moving rows.

## Discovery and user data

| Method and Bosh route | B | J | Result | Request and observation | Jellyfin source |
| --- | --- | --- | --- | --- | --- |
| [`GET /items/filters`][b0] | 200 | 200 | [same](../tools/jellyfin/expected/browse.jsonl) | No years without a parent. Movies gives 2025 and 2026. B2 | [Filter][j0] |
| [`GET /items/filters2`][b1] | 200 | 200 | [same](../tools/jellyfin/expected/browse.jsonl) | No tags on bare movies. See B2 for populated filters and audio | [Filter][j1] |
| [`GET /items/{id}/similar`][b2] | 200 | 200 | [same](../tools/jellyfin/expected/browse.jsonl) | Empty results. Bad limit gets 400. B3 | [Library][j2] |
| [`GET /persons`][b3] | 200 | 200 | [same](../tools/jellyfin/expected/browse.jsonl) | Empty results. Bad limit gets 400. B3 | [Persons][j3] |
| [`GET /genres`][b4] | 200 | 200 | [same](../tools/jellyfin/expected/browse.jsonl) | Empty results. Bad limit gets 400. B3 | [Genres][j4] |
| [`GET /studios`][b5] | 200 | 200 | [same](../tools/jellyfin/expected/browse.jsonl) | Empty results. Bad limit gets 400. B3 | [Studios][j5] |
| [`GET /artists`][b6] | 200 | 200 | [same](../tools/jellyfin/expected/browse.jsonl) | Always empty on Bosh. I3. Bad limit gets 400. B3 | [Artists][j6] |
| [`GET /artists/albumartists`][b7] | 200 | 200 | [same](../tools/jellyfin/expected/browse.jsonl) | Always empty on Bosh. I3. Bad limit gets 400. B3 | [Artists][j7] |
| [`POST /userfavoriteitems/{id}`][b8] | 200 | 200 | [same](../tools/jellyfin/expected/history.jsonl) | Favorite becomes true | [UserLibrary][j8] |
| [`DELETE /userfavoriteitems/{id}`][b9] | 200 | 200 | [same](../tools/jellyfin/expected/history.jsonl) | Favorite becomes false | [UserLibrary][j9] |
| [`POST /users/{user}/favoriteitems/{id}`][b10] | 200 | 200 | [same](../tools/jellyfin/expected/history.jsonl) | Favorite becomes true | [UserLibrary][j10] |
| [`DELETE /users/{user}/favoriteitems/{id}`][b11] | 200 | 200 | [same](../tools/jellyfin/expected/history.jsonl) | Favorite becomes false | [UserLibrary][j11] |
| [`POST /useritems/{id}/rating`][b12] | 200 | 200 | [fields](../tools/jellyfin/expected/history.jsonl) | likes=true sets Likes and rating 10. B4 | [UserLibrary][j12] |
| [`DELETE /useritems/{id}/rating`][b13] | 200 | 200 | [same](../tools/jellyfin/expected/history.jsonl) | Rating and Likes disappear | [UserLibrary][j13] |
| [`POST /users/{user}/items/{id}/rating`][b14] | 200 | 200 | [fields](../tools/jellyfin/expected/history.jsonl) | likes=true sets Likes and rating 10. B4 | [UserLibrary][j14] |
| [`DELETE /users/{user}/items/{id}/rating`][b15] | 200 | 200 | [same](../tools/jellyfin/expected/history.jsonl) | Rating and Likes disappear | [UserLibrary][j15] |
| [`POST /useritems/{id}/userdata`][b16] | 200 | 200 | [fields](../tools/jellyfin/expected/history.jsonl) | Save played, count, date, position and rating. See B4 for validation | [Items][j16] |
| [`GET /useritems/{id}/userdata`][b17] | 200 | 200 | [fields](../tools/jellyfin/expected/history.jsonl) | Read back count 3 and 25% played | [Items][j17] |
| [`POST /users/{user}/items/{id}/userdata`][b18] | 200 | 200 | [fields](../tools/jellyfin/expected/history.jsonl) | Save played, count, date, position and rating. See B4 for validation | [Items][j18] |
| [`GET /users/{user}/items/{id}/userdata`][b19] | 200 | 200 | [fields](../tools/jellyfin/expected/history.jsonl) | Read back count 3 and 25% played | [Items][j19] |

## Libraries and items

| Method and Bosh route | B | J | Result | Request and observation | Jellyfin source |
| --- | --- | --- | --- | --- | --- |
| [`GET /userviews`][b20] | 200 | 200 | [fields](../tools/jellyfin/expected/browse.jsonl) | One Movies library. Path and user data differ. I1 | [UserViews][j20] |
| [`GET /users/{user}/views`][b21] | 200 | 200 | [fields](../tools/jellyfin/expected/browse.jsonl) | One Movies library. Path and user data differ. I1 | [UserViews][j21] |
| [`GET /userviews/groupingoptions`][b22] | 200 | 200 | [same](../tools/jellyfin/expected/browse.jsonl) | One grouping choice | [UserViews][j22] |
| [`GET /users/{user}/groupingoptions`][b23] | 200 | 200 | [same](../tools/jellyfin/expected/browse.jsonl) | One grouping choice | [UserViews][j23] |
| [`GET /library/virtualfolders`][b24] | 403 | 200 | [status](../tools/jellyfin/expected/browse.jsonl) | No administration through an app token. I1 | [LibraryStructure][j24] |
| [`GET /library/mediafolders`][b25] | 200 | 200 | [fields](../tools/jellyfin/expected/browse.jsonl) | Movies vs Movies and Playlists. I1 | [Library][j25] |
| [`GET /items`][b26] | 200 | 200 | [fields](../tools/jellyfin/expected/browse.jsonl) | Root listing differs. See B1–B3 and I1 for recursive queries | [Items][j26] |
| [`GET /users/{user}/items`][b27] | 200 | 200 | [fields](../tools/jellyfin/expected/browse.jsonl) | Root listing differs. See B1–B3 and I1 for recursive queries | [Items][j27] |
| [`GET /items/{id}`][b28] | 200 | 200 | [fields](../tools/jellyfin/expected/browse.jsonl) | Movie CanDelete false vs true. I1 | [UserLibrary][j28] |
| [`DELETE /items/{id}`][b29] | 403 | 404 | [status](../tools/jellyfin/expected/browse.jsonl) | Missing ID. Also 403 vs 204 on visible Beta. I1 | [Library][j29] |
| [`GET /users/{user}/items/{id}`][b30] | 200 | 200 | [fields](../tools/jellyfin/expected/browse.jsonl) | Movie CanDelete false vs true. I1 | [UserLibrary][j30] |
| [`GET /useritems/resume`][b31] | 200 | 200 | [same](../tools/jellyfin/expected/browse.jsonl) | Empty resume list. Bad limit gets 400. B3 | [Items][j31] |
| [`GET /users/{user}/items/resume`][b32] | 200 | 200 | [same](../tools/jellyfin/expected/browse.jsonl) | Empty resume list. Bad limit gets 400. B3 | [Items][j32] |
| [`GET /items/latest`][b33] | 200 | 200 | [fields](../tools/jellyfin/expected/browse.jsonl) | Two movies. Permission fields differ. Bad limit gets 400. B3 | [UserLibrary][j33] |
| [`GET /users/{user}/items/latest`][b34] | 200 | 200 | [fields](../tools/jellyfin/expected/browse.jsonl) | Two movies. Permission fields differ. Bad limit gets 400. B3 | [UserLibrary][j34] |
| [`GET /items/{id}/specialfeatures`][b35] | 200 | 200 | [same](../tools/jellyfin/expected/browse.jsonl) | Empty array for movie with no extras. See B5 for missing IDs | [UserLibrary][j35] |
| [`GET /users/{user}/items/{id}/specialfeatures`][b36] | 200 | 200 | [same](../tools/jellyfin/expected/browse.jsonl) | Empty array for movie with no extras. See B5 for missing IDs | [UserLibrary][j36] |
| [`GET /items/{id}/localtrailers`][b37] | 200 | 200 | [same](../tools/jellyfin/expected/browse.jsonl) | Empty array for movie with no extras. See B5 for missing IDs | [UserLibrary][j37] |
| [`GET /users/{user}/items/{id}/localtrailers`][b38] | 200 | 200 | [same](../tools/jellyfin/expected/browse.jsonl) | Empty array for movie with no extras. See B5 for missing IDs | [UserLibrary][j38] |
| [`GET /items/{id}/thememedia`][b39] | 200 | 200 | [same](../tools/jellyfin/expected/browse.jsonl) | Three empty pages with owner IDs. B5 | [Library][j39] |
| [`GET /items/{id}/intros`][b40] | 200 | 200 | [same](../tools/jellyfin/expected/browse.jsonl) | Empty result for movie. See B5 for missing IDs | [UserLibrary][j40] |
| [`GET /users/{user}/items/{id}/intros`][b41] | 200 | 200 | [same](../tools/jellyfin/expected/browse.jsonl) | Empty result for movie. See B5 for missing IDs | [UserLibrary][j41] |
| [`GET /items/{id}/ancestors`][b42] | 200 | 200 | [fields](../tools/jellyfin/expected/browse.jsonl) | Jellyfin also includes UserRootFolder. B5 | [Library][j42] |

## Images

| Method and Bosh route | B | J | Result | Request and observation | Jellyfin source |
| --- | --- | --- | --- | --- | --- |
| [`GET /items/{id}/images/{kind}`][b43] | 404 | 404 | [same](../tools/jellyfin/expected/browse.jsonl) | Absent poster. Both resize a real poster to 320×480. U1 | [Image][j43] |
| [`HEAD /items/{id}/images/{kind}`][b44] | 404 | 404 | [same](../tools/jellyfin/expected/browse.jsonl) | Absent poster. Both answer 200 with a real poster. U1 | [Image][j44] |
| [`GET /items/{id}/images/{kind}/{index}`][b45] | 404 | 404 | [same](../tools/jellyfin/expected/browse.jsonl) | Absent poster. Both resize index 0 to 240×360. U1 | [Image][j45] |
| [`HEAD /items/{id}/images/{kind}/{index}`][b46] | 404 | 404 | [same](../tools/jellyfin/expected/browse.jsonl) | Absent poster. Both answer 200 for populated index 0. U1 | [Image][j46] |
| [`GET /persons/{name}/images/{kind}`][b47] | 404 | 404 | [same](../tools/jellyfin/expected/browse.jsonl) | Unknown person, primary image | [Image][j47] |
| [`HEAD /persons/{name}/images/{kind}`][b48] | 404 | 404 | [same](../tools/jellyfin/expected/browse.jsonl) | Unknown person, primary image | [Image][j48] |
| [`GET /persons/{name}/images/{kind}/{index}`][b49] | 404 | 404 | [same](../tools/jellyfin/expected/browse.jsonl) | Unknown person, primary image | [Image][j49] |
| [`HEAD /persons/{name}/images/{kind}/{index}`][b50] | 404 | 404 | [same](../tools/jellyfin/expected/browse.jsonl) | Unknown person, primary image | [Image][j50] |

## Collections and playlists

| Method and Bosh route | B | J | Result | Request and observation | Jellyfin source |
| --- | --- | --- | --- | --- | --- |
| [`POST /collections`][b51] | 200 | 200 | [same](../tools/jellyfin/expected/lists.jsonl) | Create with first movie. Empty succeeds with one library. I2 | [Collection][j51] |
| [`POST /collections/{id}/items`][b52] | 204 | 204 | [same](../tools/jellyfin/expected/lists.jsonl) | Add second movie | [Collection][j52] |
| [`DELETE /collections/{id}/items`][b53] | 204 | 204 | [same](../tools/jellyfin/expected/lists.jsonl) | Remove second movie | [Collection][j53] |
| [`GET /items/{id}/collections`][b54] | 200 | 200 | [fields](../tools/jellyfin/expected/lists.jsonl) | First movie belongs to one collection. Year and permissions differ | [Library][j54] |
| [`POST /playlists`][b55] | 200 | 200 | [same](../tools/jellyfin/expected/lists.jsonl) | Private playlist with one movie. Public differs. I2 | [Playlists][j55] |
| [`GET /playlists/{id}`][b56] | 200 | 200 | [same](../tools/jellyfin/expected/lists.jsonl) | One item before edits and after removal | [Playlists][j56] |
| [`POST /playlists/{id}`][b57] | 204 | 204 | [same](../tools/jellyfin/expected/lists.jsonl) | Rename and replace with first movie | [Playlists][j57] |
| [`GET /playlists/{id}/items`][b58] | 200 | 200 | [fields](../tools/jellyfin/expected/lists.jsonl) | Both movies with entry IDs. Different duplicate handling. I2 | [Playlists][j58] |
| [`POST /playlists/{id}/items`][b59] | 204 | 204 | [same](../tools/jellyfin/expected/lists.jsonl) | Append second movie for owner | [Playlists][j59] |
| [`DELETE /playlists/{id}/items`][b60] | 204 | 204 | [same](../tools/jellyfin/expected/lists.jsonl) | Remove by first entry ID | [Playlists][j60] |
| [`POST /playlists/{id}/items/{entry}/move/{index}`][b61] | 204 | 204 | [same](../tools/jellyfin/expected/lists.jsonl) | Move first entry to index 1. Both then list Beta first | [Playlists][j61] |
| [`GET /playlists/{id}/users`][b62] | 200 | 200 | [same](../tools/jellyfin/expected/lists.jsonl) | No shares | [Playlists][j62] |
| [`GET /playlists/{id}/users/{user}`][b63] | 200 | 200 | [same](../tools/jellyfin/expected/lists.jsonl) | Owner can edit. See I2 for second user | [Playlists][j63] |
| [`POST /playlists/{id}/users/{user}`][b64] | 400 | 500 | [status](../tools/jellyfin/expected/lists.jsonl) | CanEdit=true for absent user. I2 | [Playlists][j64] |
| [`DELETE /playlists/{id}/users/{user}`][b65] | 204 | 404 | [status](../tools/jellyfin/expected/lists.jsonl) | Remove absent user. I2 | [Playlists][j65] |

## Live TV and streams

| Method and Bosh route | B | J | Result | Request and observation | Jellyfin source |
| --- | --- | --- | --- | --- | --- |
| [`GET /livetv/info`][b66] | 200 | 200 | [fields](../tools/jellyfin/expected/live.jsonl) | No tuner. IsEnabled false vs true. Both true with a visible channel | [LiveTv][j66] |
| [`GET /livetv/guideinfo`][b67] | 200 | 200 | [same](../tools/jellyfin/expected/live.jsonl) | Start and end dates present | [LiveTv][j67] |
| [`GET /livetv/channels`][b68] | 200 | 200 | [same](../tools/jellyfin/expected/live.jsonl) | No tuner. Bad limit gets 400. B3 | [LiveTv][j68] |
| [`GET /livetv/channels/{id}`][b69] | 404 | 404 | [same](../tools/jellyfin/expected/live.jsonl) | Missing ID, no tuner | [LiveTv][j69] |
| [`GET /livetv/programs`][b70] | 200 | 200 | [same](../tools/jellyfin/expected/live.jsonl) | No tuner. Bad limit gets 400. B3 | [LiveTv][j70] |
| [`POST /livetv/programs`][b71] | 200 | 200 | [same](../tools/jellyfin/expected/live.jsonl) | Empty JSON object, no programs | [LiveTv][j71] |
| [`GET /livetv/programs/recommended`][b72] | 200 | 200 | [same](../tools/jellyfin/expected/live.jsonl) | No recommendations | [LiveTv][j72] |
| [`GET /livetv/programs/{id}`][b73] | 404 | 404 | [same](../tools/jellyfin/expected/live.jsonl) | Missing ID, no tuner | [LiveTv][j73] |
| [`POST /livestreams/open`][b74] | 404 | 500 | [status](../tools/jellyfin/expected/live.jsonl) | Unknown OpenToken. U1 | [MediaInfo][j74] |
| [`POST /livestreams/close`][b75] | 204 | 204 | [same](../tools/jellyfin/expected/live.jsonl) | Unknown liveStreamId | [MediaInfo][j75] |
| [`GET /videos/{id}/live/{key}/{file}`][b76] | 404 | 404 | [same](../tools/jellyfin/expected/live.jsonl) | Bosh live segment URL with missing key and 0.ts. U1 | Bosh only |
| [`HEAD /videos/{id}/live/{key}/{file}`][b77] | 404 | 404 | [same](../tools/jellyfin/expected/live.jsonl) | Bosh live segment URL with missing key and 0.ts. U1 | Bosh only |

## Playback and downloads

| Method and Bosh route | B | J | Result | Request and observation | Jellyfin source |
| --- | --- | --- | --- | --- | --- |
| [`DELETE /videos/activeencodings`][b78] | 204 | 204 | [same](../tools/jellyfin/expected/media.jsonl) | No matching job. Both require device and session IDs. D2 | [HlsSegment][j78] |
| [`POST /sessions/playing`][b79] | 204 | 204 | [same](../tools/jellyfin/expected/playback.jsonl) | 120 s position, no play session ID. Read back state in D1 | [Playstate][j79] |
| [`POST /sessions/playing/progress`][b80] | 204 | 204 | [same](../tools/jellyfin/expected/playback.jsonl) | 120 s position, no play session ID. Read back state in D1 | [Playstate][j80] |
| [`POST /sessions/playing/stopped`][b81] | 204 | 204 | [same](../tools/jellyfin/expected/playback.jsonl) | 120 s position, no play session ID. Read back state in D1 | [Playstate][j81] |
| [`POST /sessions/playing/ping`][b82] | 400 | 400 | [same](../tools/jellyfin/expected/media.jsonl) | Missing playSessionId. With a valid ID both return 204. B6 | [Playstate][j82] |
| [`GET /mediasegments/{id}`][b83] | 200 | 200 | [same](../tools/jellyfin/expected/media.jsonl) | Movie without markers | [MediaSegments][j83] |
| [`GET /items/{id}/playbackinfo`][b84] | 200 | 200 | [fields](../tools/jellyfin/expected/media.jsonl) | Own user ID, empty object on POST. Different container strings. U1 | [MediaInfo][j84] |
| [`POST /items/{id}/playbackinfo`][b85] | 200 | 200 | [fields](../tools/jellyfin/expected/media.jsonl) | Own user ID, empty object on POST. Different container strings. U1 | [MediaInfo][j85] |
| [`GET /playback/bitratetest`][b86] | 200 | 200 | [fields](../tools/jellyfin/expected/media.jsonl) | 102400 vs 131072 bytes. D3 | [MediaInfo][j86] |
| [`GET /videos/{id}/hls1/{key}/{file}`][b87] | 404 | 400 | [status](../tools/jellyfin/expected/media.jsonl) | Missing playlist key, 0.ts. U1 | [DynamicHls][j87] |
| [`GET /videos/{id}/{file}`][b88] | 206 | 206 | [same](../tools/jellyfin/expected/media.jsonl) | stream.mp4, static=true, bytes 0–15 | [Videos][j88] |
| [`HEAD /videos/{id}/{file}`][b89] | 206 | 206 | [same](../tools/jellyfin/expected/media.jsonl) | stream.mp4, static=true, bytes 0–15 | [Videos][j89] |
| [`GET /videos/{id}/{source}/subtitles/{index}/{file}`][b90] | 404 | 500 | [status](../tools/jellyfin/expected/media.jsonl) | Stream.srt, missing track 99. U1 | [Subtitle][j90] |
| [`HEAD /videos/{id}/{source}/subtitles/{index}/{file}`][b91] | 404 | 405 | [status](../tools/jellyfin/expected/media.jsonl) | Stream.srt, missing track 99. With a real track, 200 vs 405. I3 | [Other verb][j91] |
| [`GET /videos/{id}/{source}/subtitles/{index}/{ticks}/{file}`][b92] | 404 | 500 | [status](../tools/jellyfin/expected/media.jsonl) | Stream.srt, missing track 99. U1 | [Subtitle][j92] |
| [`HEAD /videos/{id}/{source}/subtitles/{index}/{ticks}/{file}`][b93] | 404 | 405 | [status](../tools/jellyfin/expected/media.jsonl) | Stream.srt, missing track 99. With a real track, 200 vs 405. I3 | [Other verb][j93] |
| [`GET /items/{id}/download`][b94] | 206 | 206 | [same](../tools/jellyfin/expected/media.jsonl) | static=true, bytes 0–15. Extra HEAD support. I3 | [Library][j94] |
| [`HEAD /items/{id}/download`][b95] | 206 | 405 | [status](../tools/jellyfin/expected/media.jsonl) | static=true, bytes 0–15. Extra HEAD support. I3 | [Other verb][j95] |

## Quick Connect

| Method and Bosh route | B | J | Result | Request and observation | Jellyfin source |
| --- | --- | --- | --- | --- | --- |
| [`GET /quickconnect/enabled`][b96] | 200 | 200 | [same](../tools/jellyfin/expected/pairing.jsonl) | Quick Connect enabled | [QuickConnect][j96] |
| [`POST /quickconnect/initiate`][b97] | 200 | 200 | [same](../tools/jellyfin/expected/pairing.jsonl) | Start pairing. See I1 for completed exchange | [QuickConnect][j97] |
| [`GET /quickconnect/initiate`][b98] | 200 | 405 | [status](../tools/jellyfin/expected/pairing.jsonl) | Extra GET alias. I3 | [Other verb][j98] |
| [`GET /quickconnect/connect`][b99] | 404 | 404 | [same](../tools/jellyfin/expected/pairing.jsonl) | Unknown secret. Both report approval for a real request. I1 | [QuickConnect][j99] |
| [`POST /quickconnect/authorize`][b100] | 403 | 404 | [status](../tools/jellyfin/expected/pairing.jsonl) | Invalid six-digit code. Browser approval only. I1 | [QuickConnect][j100] |
| [`POST /users/authenticatewithquickconnect`][b101] | 404 | 404 | [same](../tools/jellyfin/expected/pairing.jsonl) | Unknown secret. Both issue a usable token after approval. I1 | [User][j101] |

## Timers and recordings

| Method and Bosh route | B | J | Result | Request and observation | Jellyfin source |
| --- | --- | --- | --- | --- | --- |
| [`GET /livetv/timers`][b102] | 200 | 200 | [same](../tools/jellyfin/expected/live.jsonl) | Empty list, no tuner | [LiveTv][j102] |
| [`POST /livetv/timers`][b103] | 400 | 500 | [status](../tools/jellyfin/expected/live.jsonl) | Empty JSON object, no tuner. U1 | [LiveTv][j103] |
| [`GET /livetv/timers/defaults`][b104] | 200 | 200 | [same](../tools/jellyfin/expected/live.jsonl) | Generic defaults without programId. B7 | [LiveTv][j104] |
| [`GET /livetv/timers/{id}`][b105] | 200 | 200 | [same](../tools/jellyfin/expected/live.jsonl) | Absent single timer returns JSON null. B7 | [LiveTv][j105] |
| [`POST /livetv/timers/{id}`][b106] | 404 | 500 | [status](../tools/jellyfin/expected/live.jsonl) | Missing ID and empty JSON object. U1 | [LiveTv][j106] |
| [`DELETE /livetv/timers/{id}`][b107] | 404 | 404 | [same](../tools/jellyfin/expected/live.jsonl) | Missing ID, no tuner | [LiveTv][j107] |
| [`GET /livetv/seriestimers`][b108] | 200 | 200 | [same](../tools/jellyfin/expected/live.jsonl) | Empty list, no tuner | [LiveTv][j108] |
| [`POST /livetv/seriestimers`][b109] | 400 | 500 | [status](../tools/jellyfin/expected/live.jsonl) | Empty JSON object, no tuner. U1 | [LiveTv][j109] |
| [`GET /livetv/seriestimers/{id}`][b110] | 404 | 404 | [same](../tools/jellyfin/expected/live.jsonl) | Missing ID, no tuner | [LiveTv][j110] |
| [`POST /livetv/seriestimers/{id}`][b111] | 404 | 500 | [status](../tools/jellyfin/expected/live.jsonl) | Missing ID and empty JSON object. U1 | [LiveTv][j111] |
| [`DELETE /livetv/seriestimers/{id}`][b112] | 404 | 404 | [same](../tools/jellyfin/expected/live.jsonl) | Missing ID, no tuner | [LiveTv][j112] |
| [`GET /livetv/recordings`][b113] | 200 | 200 | [same](../tools/jellyfin/expected/live.jsonl) | No recordings. Bad limit gets 400. B3 | [LiveTv][j113] |
| [`GET /livetv/recordings/series`][b114] | 200 | 200 | [same](../tools/jellyfin/expected/live.jsonl) | Empty list, no tuner | [LiveTv][j114] |
| [`GET /livetv/recordings/groups`][b115] | 200 | 200 | [same](../tools/jellyfin/expected/live.jsonl) | Empty list, no tuner | [LiveTv][j115] |
| [`GET /livetv/recordings/folders`][b116] | 200 | 200 | [same](../tools/jellyfin/expected/live.jsonl) | Empty list, no tuner | [LiveTv][j116] |
| [`GET /livetv/recordings/{id}`][b117] | 404 | 404 | [same](../tools/jellyfin/expected/live.jsonl) | Missing ID, no tuner | [LiveTv][j117] |
| [`DELETE /livetv/recordings/{id}`][b118] | 404 | 404 | [same](../tools/jellyfin/expected/live.jsonl) | Missing ID, no tuner | [LiveTv][j118] |

## Sessions and remote control

| Method and Bosh route | B | J | Result | Request and observation | Jellyfin source |
| --- | --- | --- | --- | --- | --- |
| [`GET /sessions`][b119] | 200 | 200 | [same](../tools/jellyfin/expected/sessions.jsonl) | One signed-in session | [Session][j119] |
| [`POST /sessions/capabilities`][b120] | 204 | 204 | [same](../tools/jellyfin/expected/sessions.jsonl) | SupportsMediaControl=true in query. See D2 for readback | [Session][j120] |
| [`POST /sessions/capabilities/full`][b121] | 204 | 204 | [same](../tools/jellyfin/expected/sessions.jsonl) | SupportsMediaControl=true in JSON. See D2 for readback | [Session][j121] |
| [`POST /sessions/{id}/playing`][b122] | 404 | 404 | [same](../tools/jellyfin/expected/sessions.jsonl) | PlayNow with first movie, missing session | [Session][j122] |
| [`POST /sessions/{id}/playing/{command}`][b123] | 404 | 404 | [same](../tools/jellyfin/expected/sessions.jsonl) | Pause, missing session | [Session][j123] |
| [`POST /sessions/{id}/command`][b124] | 404 | 400 | [status](../tools/jellyfin/expected/sessions.jsonl) | DisplayHome, missing session | [Session][j124] |
| [`POST /sessions/{id}/command/{command}`][b125] | 404 | 400 | [status](../tools/jellyfin/expected/sessions.jsonl) | DisplayHome, missing session | [Session][j125] |
| [`POST /sessions/{id}/message`][b126] | 404 | 404 | [same](../tools/jellyfin/expected/sessions.jsonl) | Text only, missing session | [Session][j126] |
| [`POST /sessions/{id}/viewing`][b127] | 400 | 400 | [same](../tools/jellyfin/expected/sessions.jsonl) | Only itemId, missing session. Both deliver a complete request to a connected player. D2 | [Session][j127] |
| [`POST /sessions/{id}/system/{command}`][b128] | 400 | 400 | [same](../tools/jellyfin/expected/sessions.jsonl) | Unknown command, missing session. D2 | [Session][j128] |
| [`POST /sessions/{id}/user/{user}`][b129] | 400 | 404 | [status](../tools/jellyfin/expected/sessions.jsonl) | Own user, missing session. D2 | [Session][j129] |
| [`DELETE /sessions/{id}/user/{user}`][b130] | 400 | 404 | [status](../tools/jellyfin/expected/sessions.jsonl) | Own user, missing session. D2 | [Session][j130] |

## Shows, movies, socket and previews

| Method and Bosh route | B | J | Result | Request and observation | Jellyfin source |
| --- | --- | --- | --- | --- | --- |
| [`GET /shows/nextup`][b131] | 200 | 200 | [same](../tools/jellyfin/expected/browse.jsonl) | No shows initially. Episode 2 after episode 1. B3 | [TvShows][j131] |
| [`GET /shows/upcoming`][b132] | 200 | 200 | [same](../tools/jellyfin/expected/browse.jsonl) | No shows initially. Bad limit gets 400. B3 | [TvShows][j132] |
| [`GET /movies/recommendations`][b133] | 200 | 200 | [same](../tools/jellyfin/expected/browse.jsonl) | Empty. Unknown user differs. I1 | [Movies][j133] |
| [`GET /shows/{id}/seasons`][b134] | 404 | 404 | [same](../tools/jellyfin/expected/browse.jsonl) | Missing show. One season in follow-up | [TvShows][j134] |
| [`GET /shows/{id}/episodes`][b135] | 404 | 404 | [same](../tools/jellyfin/expected/browse.jsonl) | Missing show. See B2 for populated show | [TvShows][j135] |
| [`GET /socket`][b136] | 101 | 101 | [same](../tools/jellyfin/expected/sessions.jsonl) | Authenticated upgrade. See D2 for received frames and U1 for revocation | [WebSocket][j136] |
| [`GET /videos/{id}/trickplay/{width}/{file}`][b137] | 200 | 404 | [status](../tools/jellyfin/expected/media.jsonl) | 320, tiles.m3u8 on bare movie. Both serve generated sheets. U1 | [Trickplay][j137] |

## Server and branding

| Method and Bosh route | B | J | Result | Request and observation | Jellyfin source |
| --- | --- | --- | --- | --- | --- |
| [`GET /system/info/public`][b138] | 200 | 200 | [fields](../tools/jellyfin/expected/system.jsonl) | Both advertise 12.4.0. Server details differ | [System][j138] |
| [`GET /system/info`][b139] | 200 | 200 | [fields](../tools/jellyfin/expected/system.jsonl) | Both advertise 12.4.0. Server details differ | [System][j139] |
| [`GET /system/ping`][b140] | 200 | 200 | [same](../tools/jellyfin/expected/system.jsonl) | Quoted JSON product name. B6 | [System][j140] |
| [`POST /system/ping`][b141] | 200 | 200 | [same](../tools/jellyfin/expected/system.jsonl) | Quoted JSON product name. B6 | [System][j141] |
| [`GET /system/endpoint`][b142] | 200 | 200 | [same](../tools/jellyfin/expected/system.jsonl) | Loopback IsLocal and IsInNetwork true. See B6 for proxy cases | [System][j142] |
| [`GET /branding/configuration`][b143] | 200 | 200 | [same](../tools/jellyfin/expected/system.jsonl) | Unset strings omitted, splash screen off | [Branding][j143] |
| [`GET /branding/css`][b144] | 200 | 200 | [same](../tools/jellyfin/expected/system.jsonl) | Empty CSS | [Branding][j144] |
| [`GET /branding/css.css`][b145] | 200 | 200 | [same](../tools/jellyfin/expected/system.jsonl) | Empty CSS | [Branding][j145] |
| [`GET /plugins`][b146] | 200 | 200 | [fields](../tools/jellyfin/expected/system.jsonl) | Bosh returns empty list. Jellyfin lists entries. I3 | [Plugins][j146] |
| [`GET /packages`][b147] | 200 | 200 | [fields](../tools/jellyfin/expected/system.jsonl) | Bosh returns empty list. Jellyfin lists entries. I3 | [Package][j147] |
| [`GET /syncplay/list`][b148] | 200 | 200 | [same](../tools/jellyfin/expected/system.jsonl) | No eligible playback in this fixture. I3 | [SyncPlay][j148] |
| [`GET /system/configuration/encoding`][b149] | 200 | 200 | [fields](../tools/jellyfin/expected/system.jsonl) | Only EnableFallbackFont vs full settings. I3 | [Configuration][j149] |
| [`GET /localization/cultures`][b150] | 200 | 200 | [fields](../tools/jellyfin/expected/system.jsonl) | 183 vs 494 language entries. I3 | [Localization][j150] |

## Users, preferences and played state

| Method and Bosh route | B | J | Result | Request and observation | Jellyfin source |
| --- | --- | --- | --- | --- | --- |
| [`GET /users/public`][b151] | 200 | 200 | [same](../tools/jellyfin/expected/system.jsonl) | No public users | [User][j151] |
| [`GET /users/me`][b152] | 200 | 200 | [fields](../tools/jellyfin/expected/system.jsonl) | Own account. IsAdministrator false vs true. I1 | [User][j152] |
| [`GET /users`][b153] | 200 | 200 | [fields](../tools/jellyfin/expected/system.jsonl) | One user initially. Bosh lists only self after adding another. I1 | [User][j153] |
| [`GET /users/{id}`][b154] | 200 | 200 | [fields](../tools/jellyfin/expected/system.jsonl) | Own account. IsAdministrator false vs true. I1 | [User][j154] |
| [`POST /sessions/logout`][b155] | 204 | 204 | [same](../tools/jellyfin/expected/account.jsonl) | Logout. Both reject the old token with 401 | [Session][j155] |
| [`GET /displaypreferences/{id}`][b156] | 200 | 200 | [fields](../tools/jellyfin/expected/settings.jsonl) | Default sort. IDs and built-in keys differ. I3 | [DisplayPreferences][j156] |
| [`POST /displaypreferences/{id}`][b157] | 204 | 204 | [same](../tools/jellyfin/expected/settings.jsonl) | Both save the sort and custom key. I3 | [DisplayPreferences][j157] |
| [`POST /users/authenticatebyname`][b158] | 200 | 200 | [fields](../tools/jellyfin/expected/system.jsonl) | Own account. IsAdministrator false vs true. I1 | [User][j158] |
| [`POST /users/password`][b159] | 204 | 204 | [same](../tools/jellyfin/expected/account.jsonl) | Set same password, own account | [User][j159] |
| [`POST /users/{id}/password`][b160] | 204 | 204 | [same](../tools/jellyfin/expected/account.jsonl) | Set same password. A separate change revokes another token. I1 | [User][j160] |
| [`GET /userimage`][b161] | 404 | 404 | [same](../tools/jellyfin/expected/system.jsonl) | No profile image. See U1 for resized portrait | [Image][j161] |
| [`GET /users/{id}/images/primary`][b162] | 404 | 404 | [same](../tools/jellyfin/expected/system.jsonl) | No profile image. See I1 for family and other accounts | [Image][j162] |
| [`POST /users/configuration`][b163] | 204 | 204 | [same](../tools/jellyfin/expected/settings.jsonl) | Set autoplay false. Read back after both writes. I3 | [User][j163] |
| [`POST /users/{id}/configuration`][b164] | 204 | 204 | [same](../tools/jellyfin/expected/settings.jsonl) | Set autoplay false. Read back after both writes. I3 | [User][j164] |
| [`POST /userplayeditems/{id}`][b165] | 200 | 200 | [same](../tools/jellyfin/expected/history.jsonl) | Dated mark raises count to 4 | [Playstate][j165] |
| [`DELETE /userplayeditems/{id}`][b166] | 200 | 200 | [same](../tools/jellyfin/expected/history.jsonl) | Clear played, date, count and position | [Playstate][j166] |
| [`POST /users/{user}/playeditems/{id}`][b167] | 200 | 200 | [same](../tools/jellyfin/expected/history.jsonl) | Repeat dated mark raises count to 5 | [Playstate][j167] |
| [`DELETE /users/{user}/playeditems/{id}`][b168] | 200 | 200 | [same](../tools/jellyfin/expected/history.jsonl) | Clear played, date, count and position | [Playstate][j168] |

## Joining playback

The SyncPlay probes use a signed-in app without an open socket or a membership.
The [adapter tests](../crates/jellyfin/tests/it/home_assistant/groups/syncplay.rs)
cover accepted joins and playback. Client checks remain separate.

| Method and Bosh route | B | J | Result | Request and observation | Jellyfin source |
| --- | --- | --- | --- | --- | --- |
| [`GET /getutctime`][b169] | 200 | 200 | [same](../tools/jellyfin/expected/system.jsonl) | Both timestamps in UTC. I3 | [TimeSync][j169] |
| [`GET /syncplay/{id}`][b170] | 404 | 404 | [same](../tools/jellyfin/expected/system.jsonl) | Missing group. I3 | [SyncPlay][j170] |
| [`POST /syncplay/join`][b171] | 409 | 204 | [status](../tools/jellyfin/expected/system.jsonl) | Missing group without a socket. I3 | [SyncPlay][j171] |
| [`POST /syncplay/ping`][b172] | 409 | 204 | [status](../tools/jellyfin/expected/system.jsonl) | No player socket. I3 | [SyncPlay][j172] |
| [`POST /syncplay/ready`][b173] | 409 | 204 | [status](../tools/jellyfin/expected/system.jsonl) | No player socket. I3 | [SyncPlay][j173] |
| [`POST /syncplay/buffering`][b174] | 409 | 204 | [status](../tools/jellyfin/expected/system.jsonl) | No player socket. I3 | [SyncPlay][j174] |
| [`POST /syncplay/setignorewait`][b175] | 409 | 204 | [status](../tools/jellyfin/expected/system.jsonl) | No player socket. I3 | [SyncPlay][j175] |
| [`POST /syncplay/pause`][b176] | 409 | 204 | [status](../tools/jellyfin/expected/system.jsonl) | No player socket. I3 | [SyncPlay][j176] |
| [`POST /syncplay/unpause`][b177] | 409 | 204 | [status](../tools/jellyfin/expected/system.jsonl) | No player socket. I3 | [SyncPlay][j177] |
| [`POST /syncplay/seek`][b178] | 409 | 204 | [status](../tools/jellyfin/expected/system.jsonl) | No player socket. I3 | [SyncPlay][j178] |
| [`POST /syncplay/nextitem`][b179] | 409 | 204 | [status](../tools/jellyfin/expected/system.jsonl) | No player socket. I3 | [SyncPlay][j179] |
| [`POST /syncplay/previousitem`][b180] | 409 | 204 | [status](../tools/jellyfin/expected/system.jsonl) | No player socket. I3 | [SyncPlay][j180] |
| [`POST /syncplay/leave`][b181] | 409 | 204 | [status](../tools/jellyfin/expected/system.jsonl) | No player socket. I3 | [SyncPlay][j181] |
| [`POST /syncplay/stop`][b182] | 409 | 204 | [status](../tools/jellyfin/expected/system.jsonl) | No player socket. I3 | [SyncPlay][j182] |

[Back to the findings](jellyfin-audit.md)

<!-- Source links stay on the audited commits. -->

[b0]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/browse.rs#L117
[j0]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/FilterController.cs#L53
[b1]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/browse.rs#L118
[j1]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/FilterController.cs#L112
[b2]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/browse.rs#L119
[j2]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/LibraryController.cs#L801
[b3]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/browse.rs#L120
[j3]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/PersonsController.cs#L72
[b4]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/browse.rs#L121
[j4]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/GenresController.cs#L74
[b5]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/browse.rs#L122
[j5]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/StudiosController.cs#L70
[b6]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/browse.rs#L123
[j6]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/ArtistsController.cs#L88
[b7]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/browse.rs#L124
[j7]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/ArtistsController.cs#L242
[b8]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/favorites.rs#L33
[j8]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/UserLibraryController.cs#L220
[b9]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/favorites.rs#L33
[j9]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/UserLibraryController.cs#L268
[b10]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/favorites.rs#L34
[j10]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/UserLibraryController.cs#L252
[b11]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/favorites.rs#L34
[j11]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/UserLibraryController.cs#L300
[b12]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/favorites.rs#L35
[j12]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/UserLibraryController.cs#L365
[b13]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/favorites.rs#L35
[j13]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/UserLibraryController.cs#L316
[b14]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/favorites.rs#L36
[j14]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/UserLibraryController.cs#L399
[b15]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/favorites.rs#L36
[j15]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/UserLibraryController.cs#L348
[b16]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/favorites.rs#L37
[j16]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/ItemsController.cs#L1128
[b17]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/favorites.rs#L37
[j17]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/ItemsController.cs#L1072
[b18]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/favorites.rs#L38
[j18]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/ItemsController.cs#L1169
[b19]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/favorites.rs#L38
[j19]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/ItemsController.cs#L1109
[b20]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/items.rs#L71
[j20]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/UserViewsController.cs#L65
[b21]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/items.rs#L72
[j21]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/UserViewsController.cs#L107
[b22]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/items.rs#L73
[j22]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/UserViewsController.cs#L128
[b23]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/items.rs#L74
[j23]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/UserViewsController.cs#L163
[b24]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/items.rs#L75
[j24]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/LibraryStructureController.cs#L72
[b25]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/items.rs#L76
[j25]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/LibraryController.cs#L547
[b26]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/items.rs#L77
[j26]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/ItemsController.cs#L171
[b27]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/items.rs#L78
[j27]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/ItemsController.cs#L721
[b28]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/items.rs#L79
[j28]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/UserLibraryController.cs#L82
[b29]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/items.rs#L79
[j29]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/LibraryController.cs#L362
[b30]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/items.rs#L80
[j30]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/UserLibraryController.cs#L117
[b31]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/items.rs#L81
[j31]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/ItemsController.cs#L921
[b32]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/items.rs#L82
[j32]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/ItemsController.cs#L1027
[b33]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/items.rs#L83
[j33]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/UserLibraryController.cs#L527
[b34]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/items.rs#L84
[j34]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/UserLibraryController.cs#L619
[b35]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/items.rs#L85
[j35]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/UserLibraryController.cs#L466
[b36]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/items.rs#L86
[j36]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/UserLibraryController.cs#L502
[b37]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/items.rs#L87
[j37]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/UserLibraryController.cs#L416
[b38]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/items.rs#L88
[j38]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/UserLibraryController.cs#L450
[b39]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/items.rs#L89
[j39]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/LibraryController.cs#L294
[b40]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/items.rs#L91
[j40]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/UserLibraryController.cs#L169
[b41]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/items.rs#L92
[j41]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/UserLibraryController.cs#L204
[b42]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/items.rs#L93
[j42]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/LibraryController.cs#L487
[b43]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/items.rs#L94
[j43]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/ImageController.cs#L552
[b44]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/items.rs#L94
[j44]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/ImageController.cs#L553
[b45]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/items.rs#L95
[j45]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/ImageController.cs#L630
[b46]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/items.rs#L95
[j46]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/ImageController.cs#L631
[b47]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/items.rs#L96
[j47]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/ImageController.cs#L1176
[b48]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/items.rs#L96
[j48]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/ImageController.cs#L1177
[b49]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/items.rs#L97
[j49]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/ImageController.cs#L1254
[b50]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/items.rs#L97
[j50]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/ImageController.cs#L1255
[b51]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/lists.rs#L54
[j51]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/CollectionController.cs#L49
[b52]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/lists.rs#L55
[j52]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/CollectionController.cs#L85
[b53]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/lists.rs#L55
[j53]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/CollectionController.cs#L102
[b54]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/lists.rs#L56
[j54]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/LibraryController.cs#L735
[b55]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/lists.rs#L57
[j55]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/PlaylistsController.cs#L76
[b56]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/lists.rs#L58
[j56]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/PlaylistsController.cs#L163
[b57]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/lists.rs#L58
[j57]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/PlaylistsController.cs#L117
[b58]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/lists.rs#L59
[j58]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/PlaylistsController.cs#L509
[b59]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/lists.rs#L59
[j59]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/PlaylistsController.cs#L369
[b60]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/lists.rs#L59
[j60]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/PlaylistsController.cs#L446
[b61]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/lists.rs#L63
[j61]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/PlaylistsController.cs#L408
[b62]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/lists.rs#L64
[j62]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/PlaylistsController.cs#L195
[b63]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/lists.rs#L65
[j63]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/PlaylistsController.cs#L226
[b64]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/lists.rs#L65
[j64]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/PlaylistsController.cs#L277
[b65]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/lists.rs#L65
[j65]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/PlaylistsController.cs#L323
[b66]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/live_tv.rs#L64
[j66]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/LiveTvController.cs#L102
[b67]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/live_tv.rs#L65
[j67]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/LiveTvController.cs#L938
[b68]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/live_tv.rs#L66
[j68]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/LiveTvController.cs#L138
[b69]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/live_tv.rs#L67
[j69]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/LiveTvController.cs#L218
[b70]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/live_tv.rs#L75
[j70]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/LiveTvController.cs#L542
[b71]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/live_tv.rs#L75
[j71]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/LiveTvController.cs#L626
[b72]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/live_tv.rs#L76
[j72]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/LiveTvController.cs#L694
[b73]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/live_tv.rs#L77
[j73]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/LiveTvController.cs#L749
[b74]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/live_tv.rs#L82
[j74]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/MediaInfoController.cs#L270
[b75]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/live_tv.rs#L83
[j75]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/MediaInfoController.cs#L315
[b76]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/live_tv.rs#L84
[b77]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/live_tv.rs#L84
[b78]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/play.rs#L90
[j78]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/HlsSegmentController.cs#L103
[b79]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/play.rs#L91
[j79]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/PlaystateController.cs#L201
[b80]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/play.rs#L92
[j80]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/PlaystateController.cs#L217
[b81]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/play.rs#L93
[j81]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/PlaystateController.cs#L247
[b82]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/play.rs#L94
[j82]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/PlaystateController.cs#L233
[b83]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/play.rs#L95
[j83]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/MediaSegmentsController.cs#L46
[b84]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/play.rs#L102
[j84]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/MediaInfoController.cs#L72
[b85]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/play.rs#L102
[j85]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/MediaInfoController.cs#L116
[b86]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/play.rs#L103
[j86]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/MediaInfoController.cs#L329
[b87]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/play.rs#L104
[j87]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/DynamicHlsController.cs#L1086
[b88]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/play.rs#L105
[j88]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/VideosController.cs#L552
[b89]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/play.rs#L105
[j89]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/VideosController.cs#L553
[b90]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/play.rs#L106
[j90]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SubtitleController.cs#L208
[b91]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/play.rs#L106
[j91]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SubtitleController.cs#L208
[b92]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/play.rs#L107
[j92]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SubtitleController.cs#L294
[b93]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/play.rs#L107
[j93]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SubtitleController.cs#L294
[b94]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/play.rs#L111
[j94]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/LibraryController.cs#L669
[b95]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/play.rs#L111
[j95]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/LibraryController.cs#L669
[b96]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/quick_connect.rs#L26
[j96]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/QuickConnectController.cs#L41
[b97]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/quick_connect.rs#L27
[j97]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/QuickConnectController.cs#L54
[b98]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/quick_connect.rs#L27
[j98]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/QuickConnectController.cs#L54
[b99]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/quick_connect.rs#L28
[j99]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/QuickConnectController.cs#L77
[b100]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/quick_connect.rs#L29
[j100]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/QuickConnectController.cs#L104
[b101]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/quick_connect.rs#L30
[j101]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/UserController.cs#L245
[b102]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/recordings.rs#L62
[j102]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/LiveTvController.cs#L488
[b103]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/recordings.rs#L62
[j103]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/LiveTvController.cs#L835
[b104]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/recordings.rs#L63
[j104]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/LiveTvController.cs#L468
[b105]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/recordings.rs#L64
[j105]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/LiveTvController.cs#L452
[b106]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/recordings.rs#L64
[j106]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/LiveTvController.cs#L820
[b107]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/recordings.rs#L64
[j107]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/LiveTvController.cs#L804
[b108]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/recordings.rs#L68
[j108]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/LiveTvController.cs#L873
[b109]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/recordings.rs#L68
[j109]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/LiveTvController.cs#L924
[b110]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/recordings.rs#L68
[j110]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/LiveTvController.cs#L851
[b111]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/recordings.rs#L68
[j111]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/LiveTvController.cs#L909
[b112]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/recordings.rs#L68
[j112]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/LiveTvController.cs#L893
[b113]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/recordings.rs#L76
[j113]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/LiveTvController.cs#L265
[b114]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/recordings.rs#L77
[j114]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/LiveTvController.cs#L336
[b115]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/recordings.rs#L78
[j115]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/LiveTvController.cs#L366
[b116]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/recordings.rs#L79
[j116]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/LiveTvController.cs#L382
[b117]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/recordings.rs#L80
[j117]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/LiveTvController.cs#L406
[b118]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/recordings.rs#L80
[j118]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/LiveTvController.cs#L778
[b119]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/sessions.rs#L71
[j119]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SessionController.cs#L52
[b120]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/sessions.rs#L72
[j120]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SessionController.cs#L351
[b121]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/sessions.rs#L73
[j121]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SessionController.cs#L384
[b122]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/sessions.rs#L74
[j122]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SessionController.cs#L119
[b123]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/sessions.rs#L75
[j123]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SessionController.cs#L162
[b124]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/sessions.rs#L76
[j124]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SessionController.cs#L247
[b125]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/sessions.rs#L77
[j125]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SessionController.cs#L219
[b126]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/sessions.rs#L78
[j126]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SessionController.cs#L277
[b127]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/sessions.rs#L79
[j127]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SessionController.cs#L80
[b128]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/sessions.rs#L80
[j128]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SessionController.cs#L193
[b129]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/sessions.rs#L81
[j129]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SessionController.cs#L306
[b130]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/sessions.rs#L81
[j130]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SessionController.cs#L327
[b131]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/shows.rs#L38
[j131]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/TvShowsController.cs#L75
[b132]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/shows.rs#L39
[j132]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/TvShowsController.cs#L138
[b133]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/shows.rs#L40
[j133]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/MoviesController.cs#L59
[b134]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/shows.rs#L41
[j134]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/TvShowsController.cs#L332
[b135]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/shows.rs#L42
[j135]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/TvShowsController.cs#L202
[b136]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/socket.rs#L83
[j136]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Middleware/WebSocketHandlerMiddleware.cs#L29
[b137]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/trickplay.rs#L21
[j137]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/TrickplayController.cs#L50
[b138]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/users.rs#L28
[j138]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SystemController.cs#L92
[b139]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/users.rs#L29
[j139]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SystemController.cs#L67
[b140]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/users.rs#L30
[j140]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SystemController.cs#L102
[b141]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/users.rs#L30
[j141]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SystemController.cs#L103
[b142]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/users.rs#L31
[j142]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SystemController.cs#L185
[b143]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/users.rs#L32
[j143]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/BrandingController.cs#L30
[b144]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/users.rs#L33
[j144]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/BrandingController.cs#L55
[b145]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/users.rs#L34
[j145]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/BrandingController.cs#L56
[b146]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/users.rs#L35
[j146]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/PluginsController.cs#L52
[b147]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/users.rs#L36
[j147]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/PackageController.cs#L86
[b148]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/users.rs#L37
[j148]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SyncPlayController.cs#L104
[b149]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/users.rs#L38
[j149]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/ConfigurationController.cs#L77
[b150]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/users.rs#L39
[j150]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/LocalizationController.cs#L35
[b151]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/users.rs#L40
[j151]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/UserController.cs#L107
[b152]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/users.rs#L41
[j152]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/UserController.cs#L581
[b153]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/users.rs#L42
[j153]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/UserController.cs#L91
[b154]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/users.rs#L43
[j154]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/UserController.cs#L127
[b155]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/users.rs#L44
[j155]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SessionController.cs#L427
[b156]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/users.rs#L45
[j156]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/DisplayPreferencesController.cs#L48
[b157]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/users.rs#L45
[j157]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/DisplayPreferencesController.cs#L112
[b158]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/users.rs#L53
[j158]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/UserController.cs#L209
[b159]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/users.rs#L54
[j159]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/UserController.cs#L270
[b160]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/users.rs#L55
[j160]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/UserController.cs#L330
[b161]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/users.rs#L62
[j161]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/ImageController.cs#L1475
[b162]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/users.rs#L63
[j162]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/ImageController.cs#L1554
[b163]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/users.rs#L64
[j163]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/UserController.cs#L467
[b164]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/users.rs#L65
[j164]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/UserController.cs#L500
[b165]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/watched.rs#L17
[j165]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/PlaystateController.cs#L72
[b166]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/watched.rs#L17
[j166]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/PlaystateController.cs#L139
[b167]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/watched.rs#L18
[j167]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/PlaystateController.cs#L120
[b168]: https://github.com/sibartlett/bosh/blob/fb613f690dc175a76e0e08a6ac9efcc349ceb565/crates/jellyfin/src/watched.rs#L18
[j168]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/PlaystateController.cs#L185

[b169]: ../crates/jellyfin/src/syncplay.rs
[j169]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/TimeSyncController.cs#L20
[b170]: ../crates/jellyfin/src/syncplay.rs
[j170]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SyncPlayController.cs#L120
[b171]: ../crates/jellyfin/src/syncplay.rs
[j171]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SyncPlayController.cs#L71
[b172]: ../crates/jellyfin/src/syncplay.rs
[j172]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SyncPlayController.cs#L430
[b173]: ../crates/jellyfin/src/syncplay.rs
[j173]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SyncPlayController.cs#L318
[b174]: ../crates/jellyfin/src/syncplay.rs
[j174]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SyncPlayController.cs#L296
[b175]: ../crates/jellyfin/src/syncplay.rs
[j175]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SyncPlayController.cs#L340
[b176]: ../crates/jellyfin/src/syncplay.rs
[j176]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SyncPlayController.cs#L245
[b177]: ../crates/jellyfin/src/syncplay.rs
[j177]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SyncPlayController.cs#L229
[b178]: ../crates/jellyfin/src/syncplay.rs
[j178]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SyncPlayController.cs#L278
[b179]: ../crates/jellyfin/src/syncplay.rs
[j179]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SyncPlayController.cs#L358
[b180]: ../crates/jellyfin/src/syncplay.rs
[j180]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SyncPlayController.cs#L376
[b181]: ../crates/jellyfin/src/syncplay.rs
[j181]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SyncPlayController.cs#L88
[b182]: ../crates/jellyfin/src/syncplay.rs
[j182]: https://github.com/jellyfin/jellyfin/blob/83d0d0e7f76e23e2e085c8ff67d28b772d35967d/Jellyfin.Api/Controllers/SyncPlayController.cs#L261
