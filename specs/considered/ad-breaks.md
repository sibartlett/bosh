# Ad breaks

Status: **under consideration** ([PLAN.md](../../PLAN.md#under-consideration)).
Not committed; kept as a design so the decision to take it on starts from
something. Ad breaks are markers ([playback.md](../playback.md#ad-breaks)),
found in recordings ([live.md](../live.md#recordings)).

Recordings from commercial channels carry their ads. The server finds the
breaks and marks them, and never cuts the file: a wrong mark costs a
press of a button, a wrong cut costs the program.

- **Finding them**: after a recording is imported, a job in the New class
  asks the transcoder for the recording's black frames, silences and scene
  changes (FFmpeg's own filters), and where the channel's logo is missing
  (a mask of the corner pixels that stay still across the recording). The
  server scores stretches between black-and-silent boundaries: breaks run
  1 to 6 minutes, are made of spots of 10, 15, 20, 30 or 60 seconds, and
  have no logo. Only stretches that score high become markers.
- **No copyleft**: Comskip is GPL, so it isn't used, by the rule in
  [overview.md](../overview.md#rules-for-every-part); the detection is the
  server's own, on what the transcoder measures.
- **Where**: on by default for recordings of channels the administrator
  hasn't marked ad-free (public broadcasters), off for library files; a
  library of shows recorded elsewhere can turn it on.
- **Watching a recording still in progress**: breaks are found once it
  finishes; until then, none are offered.
- **Fixing**: the owner can move, add or remove a break from the player,
  and the change is an owner's edit, kept whatever detection finds later.
- **Measured**: a set of recordings with breaks marked by hand, in CI, with
  the share of break time found and of program time wrongly marked; a
  change that marks more program time doesn't merge.
