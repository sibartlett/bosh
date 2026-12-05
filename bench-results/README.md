# Bench results

Results of runs on real machines: the hand checks in
[specs/hand-checks.md](../specs/hand-checks.md), and measurements such as
iroh's.

A hand-check run is one file per machine and day, named
`<date>-<platform>.md` (`2026-12-01-synology.md`, `2026-12-01-windows-arm64.md`);
a second run that day, after a fix, adds `-2`. Copy the template below.
Record no addresses, host names, user names or keys.

```markdown
# Hand checks: <platform>, <date>

- **Commit**: `<sha>` (<branch or pull request>)
- **Installed as**: <Docker image, release archive, Synology package, local build>
- **Machine**: <kind and model>, <system and version>, <processor>, <memory>
- **Media**: <disk, USB disk or share, and its file system>
- **Clients**: <app and version, browser and version>, if any

| Check | Result | Notes |
|---|---|---|
| SYN-2 | Pass | 412 folders, 412 watches |
| SYN-3 | Fail | The `.part` file was listed: #<issue> |
| SYN-4 | Not run | Snapshots off on this volume |

## Notes

What else was seen: times, warnings in the log, what a client showed.
```

## First impression timings

[tools/first-impression](../tools/first-impression/README.md) writes
`<date>-first-impression-<label>.md` here, with a `.json` beside it holding
every sample and the conditions it was taken in. Commit both: `run.py
compare` reads two JSON files, so a later version is compared with an
earlier one. The script records no addresses, user names or folder paths.
