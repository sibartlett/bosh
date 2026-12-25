# Releasing Bosh

How a version of the server is made and published. What the versions mean
and what a release holds are in [practices.md](../specs/practices.md#versions).

A release comes from a release branch, `release/<major>.<minor>`, which every
version of that line shares: 0.1.0, 0.1.1 and 0.1.0's pre-releases all come
from `release/0.1`. The [Release workflow](../.github/workflows/release.yml)
builds the files from scratch, checks them, waits for approval and then
publishes them. It starts by hand only.

Contents: [Before the first release](#before-the-first-release) · [Making a
release](#making-a-release) · [Pre-releases](#pre-releases) · [Fixing an
older version](#fixing-an-older-version) · [When it
fails](#when-it-fails) · [Taking a release back](#taking-a-release-back) ·
[Checking a download](#checking-a-download) · [How it
works](#how-it-works)

## Before the first release

Set these up once, and again after the repository moves to another owner if
they didn't move with it. The workflow stops before building anything when the
first is missing.

1. **Approval.** Settings → Environments → New environment, named `release`.
   Tick **Required reviewers** and add who approves releases. Leave **Prevent
   self-review** off if the same person starts and approves them. Under
   **Deployment branches and tags** choose **Selected branches and tags** and
   add the branch pattern `release/*`.
2. **A public image.** GitHub starts a package private. Run the Packages
   workflow on `main` (Actions → Packages → Run workflow), open the `bosh`
   package it published, then **Package settings → Change visibility →
   Public**. The workflow finds out only once it's approved. It stops before
   anything is public.

Recommended: a ruleset for tags matching `v*` that restricts updates and
deletions (Settings → Rules → Rulesets), so a released tag can't be moved.
Leave creations alone, since the workflow makes the tag. Before giving anyone
else write access, add a ruleset for branches matching `release/*` too. Who can
push to one can change its workflow, approval included, and sign files that
pass [the check of a download](#checking-a-download).

A release needs no secrets, and carries no TMDB key: each server's owner adds
their own ([Project keys](../specs/scanning.md#project-keys)).

## Making a release

This releases 0.1.0. Run the commands from the repository's root.

1. **Move the Docker image's base images on.** The Dockerfile pins them by
   digest and has no step that upgrades the packages they came with, so those
   get no security fixes by themselves. On a branch from `main`, look up what
   each tag is now:

   ```sh
   bun scripts/pin-images.mjs
   ```

   It says what it moved in the Dockerfile, or that nothing is newer. It
   doesn't find a newer FFmpeg, whose tag names one build: change that tag by
   hand first if Pley has published another. Merge the change to `main`
   through a pull request, whose checks build the image for x86-64 and ARM64
   and start it.

2. **Make the release branch**, or bring what the version needs to the one
   there is with `git cherry-pick`, the change to the Dockerfile's images
   included:

   ```sh
   git fetch origin
   git switch -c release/0.1 origin/main
   ```

3. **Set the version.** This changes `Cargo.toml`, `Cargo.lock` and
   `crates/api/openapi.json`, and moves what's under Unreleased in
   [CHANGELOG.md](../CHANGELOG.md) beneath the new version:

   ```sh
   bun scripts/release.mjs prepare 0.1.0
   ```

   Read the changelog's new section: it becomes the release's notes. Write
   links in it in full, as a release's page has no folder to follow them
   from. Then commit and push:

   ```sh
   git commit -am "release: 0.1.0"
   git push -u origin release/0.1
   ```

4. **Wait for the checks on that commit** to pass. Pushing the version starts
   the Server, Web and Repository workflows:

   ```sh
   gh run list --commit "$(git rev-parse HEAD)"
   ```

   All three must pass on the branch's last commit. As on `main`, a push
   starts only those whose files it changes, so a later push without the
   version in it can start fewer. Start a missing one by hand, `server`,
   `web` or `repo`:

   ```sh
   gh workflow run server.yml --ref release/0.1
   ```

5. **Build it.** Actions → Release → Run workflow, with **Use workflow from**
   set to `release/0.1` and **Publish** on. The run's summary shows the tag,
   the image's tags, the files and the notes. With **Publish** off it's a dry
   run, which does the same and stops there: its warnings say what would stop
   the real one.
6. **Check it on devices** ([practices.md](../specs/practices.md#devices))
   while the run waits for approval, so what you check is what's released.
   Its artifacts have the files (`release-files`) and, for 7 days, the images
   (`image-amd64` and `image-arm64`, for `docker load --input image.tar`).
   GitHub gives up on a run 30 days after it started waiting.
7. **Release it.** On the run's page choose **Review deployments** and approve
   `release`. The rest takes a few minutes. To stop instead, reject it.
8. **Bring the version back to `main`**: a branch from `main` with the
   version's commit (`git cherry-pick`), and a pull request. Where `main` has
   new entries under Unreleased, keep them there. When `main` is already at a
   later version, bring only the changelog's section.

## Pre-releases

`0.1.0-beta.1` and `0.1.0-rc.1` are made the same way, from `release/0.1`,
with `bun scripts/release.mjs prepare 0.1.0-beta.1`. The changelog stays as it
is: a pre-release's notes are what's under Unreleased, so 0.1.0's own notes
have everything since the version before it. A pre-release is never the
repository's latest release, and of the image's shared tags moves only
`:beta`. A final version moves `:beta` too when it's newer than every other
version, so whoever follows `:beta` gets it.

## Fixing an older version

Once 0.2.0 is out, 0.1.5 still comes from `release/0.1`: bring the fix there
with `git cherry-pick`, add its changelog line, run
`bun scripts/pin-images.mjs` there and commit what it moved, then go on from
[step 3](#making-a-release). It moves the image's `:0.1`, and leaves
`:latest`, `:beta` and the repository's latest release on 0.2.0. While 0.2.0
has only betas, 0.1.5 is still the latest and moves `:latest` too, but
`:beta` stays on 0.2.0's.

## When it fails

- **Before the approval**, nothing has been signed or published. Fix the
  branch and run the workflow again. When a runner or the network was at
  fault, **Re-run failed jobs** goes on from there.
- **After the approval**, use **Re-run failed jobs**. The publish job first
  uploads everything to where only the project looks (a draft release, and an
  image with no tag), then makes the tag, publishes the draft and tags the
  image. A second try takes up what the first left.
- **"The version tags have changed"**: another version came out after the
  second plan, so the image's tags may no longer be right. On the run's page,
  re-run the job **Plan again, now it's approved**: publishing follows it,
  with the same files and no new approval. Do the same when GitHub canceled
  Publish because several releases were publishing at once. If that job says
  the version comes before one that's already a tag, it can't be released any
  more: give it up, as below. If it says the version is already released, only
  its image has no tag. Give it its own, and any other that still belongs to
  it, by the digest that **Check what was built** wrote in the run's summary:

  ```sh
  docker buildx imagetools create -t ghcr.io/<owner>/bosh:0.1.1 ghcr.io/<owner>/bosh@sha256:…
  ```

- **"The workflows here aren't main's"**: GitHub refuses a workflow's request
  to tag a commit whose workflow files differ from the default branch's. Push
  the tag yourself with the command the message gives, then run the workflow
  again, or after the approval re-run the failed jobs. It takes a tag that's
  already on its commit.
- **To give up** after a failed publish, delete the draft under Releases, and
  the tag if there is one (`git push origin :refs/tags/v0.1.0`). The image
  without a tag can be deleted from the package's page.

## Taking a release back

People may have installed it already, so release a fix as the next patch
rather than reusing the number. Until it's out:

1. Point each of the image's tags that moved at the version it had before.
   `:latest` and the numbered ones go back to a final version, and `:beta` to
   the newest version left, which may be a pre-release:

   ```sh
   docker buildx imagetools create -t ghcr.io/<owner>/bosh:latest ghcr.io/<owner>/bosh:0.1.0
   ```

2. On the release's page, choose **Edit**, tick **Set as a pre-release**, and
   say at the top of the notes what's wrong. Edit the release before it and
   tick **Set as the latest release**.

## Checking a download

Each release has a `SHA256SUMS` file. Put it in the folder with the files you
downloaded and run:

```sh
sha256sum --check --ignore-missing SHA256SUMS
```

On a Mac, use `shasum -a 256` in place of `sha256sum`. Each file you have
says `OK`.

The files and the Docker image also carry GitHub's signed build provenance,
which says which workflow built them and from which commit. Check it with the
[GitHub CLI](https://cli.github.com), signed in to any account:

```sh
gh attestation verify bosh-0.1.0-linux-x86_64.tar.gz --repo <owner>/bosh
gh attestation verify oci://ghcr.io/<owner>/bosh:0.1.0 --repo <owner>/bosh
```

It ends with "Verification succeeded" and names the release workflow. To
accept only that workflow on this release's branch, add
`--signer-workflow <owner>/bosh/.github/workflows/release.yml --source-ref
refs/heads/release/0.1`.

## How it works

| Job | What it does | What it may do |
|---|---|---|
| What would be released | Holds the branch, the manifests, the changelog and the tags to each other; before publishing, also the environment and the checks on the commit ([`release.mjs plan`](../scripts/release.mjs)) | Read the code and the Actions runs |
| Build | [Build packages](../.github/workflows/build-packages.yml), as the Packages workflow runs it, with no caches: each job says the SHA-256 of what it made | Read the code |
| Check what was built | Compares the files with those checksums, adds the API's document (`bosh-<version>-openapi.json`), writes `SHA256SUMS`, joins the two images into one and tries publishing it to a registry on the runner | Read the code |
| Approve and attest | Waits for the approval, then signs the checksums and the image's digest | Sign and store attestations |
| Plan again, now it's approved | The first job's work once more, since the approval may come weeks later | Read the code and the Actions runs |
| Publish | Compares the files, the image and the notes with what was approved, then publishes | Write releases, tags and packages |

- The jobs that sign and publish run none of the repository's code.
- The API's document is the commit's `crates/api/openapi.json`. The Server
  workflow, which must pass on that commit, checks that it's what the server
  serves.
- Two builds of one commit can still differ. They share the base images, Rust,
  Bun and the locked dependencies, but the Dockerfile installs the Debian
  packages of the day it runs (the GPU drivers and what FFmpeg needs), and
  the archives are built on GitHub's runners, which GitHub updates. So what's
  published is what the run built before the approval, never a second build.
- BuildKit, the registry on the runner and actionlint are pinned in the
  workflows. Move those by hand, on `main`, as with the actions: a release
  branch whose workflows differ from `main`'s [can't make its own
  tag](#when-it-fails).
- Any branch can have a dry run. Away from a release branch, the files are
  built as the next minor version's first beta (`0.1.0-beta.1` from 0.0.0). A
  pull request that changes the release's workflows or scripts gets one by
  itself, compiled from the usual caches and with a made-up TMDB key, to check
  that a key someone builds in reaches the server and nothing else.
- A run that waits for approval holds up no other. If another version is
  released meanwhile, the tags are worked out again after the approval.
- The owner's name comes from the repository, so moving it needs no change
  here. A few addresses elsewhere have it written out:
  `git grep -i "github.com.*/bosh"` finds them.
