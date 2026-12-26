# Bosh public website deployment

The Astro build serves the public website. The separate Vite demo still builds from
`demo/` and mounts the real client from `web/`.

## Build locally

From the repository root:

```sh
bun install --cwd web --frozen-lockfile
bun install --cwd site --frozen-lockfile
cd site
bun run build
```

Astro builds the marketing pages, `/docs/` and the Pagefind search index in `site/dist/`. The build puts the compiled demo
under `site/dist/demo/` and excludes the separately hosted media. The homepage
uses its checked-in screenshots. Use `bun run dev` from `site/` to work on the
homepage or `bun run preview` after a build to exercise the combined routes
with Wrangler.

## Documentation

Add Markdown guides under `src/content/docs/docs/` in the appropriate topic.
Use MDX for Starlight components. The description becomes the opening
sentence on guides. Register new sidebar groups in `astro.config.mjs`.
See the [documentation spec](../specs/user-documentation.md) for URLs and checks.

The MDX override keeps Starlight compatible with Astro 7.4. Revisit it when
upgrading Astro. Search uses the production build. Run `bun run check:docs` from `site/` after
building. It uses Playwright’s Chromium and WebKit (install once with
`node node_modules/playwright-core/cli.js install chromium webkit`). The check
reads the built files locally without contacting the live site.

## Cloudflare

The [Wrangler configuration](wrangler.jsonc) keeps
the `bosh-site` Worker and the private `bosh-demo-media` R2 bucket. The Worker
serves `bosh.media` as its custom domain, and has no `workers.dev` address. Deploy
from an up-to-date `main`: `bun run build`, then `bun run deploy`, from `site/`.
Each deploy attaches the domain if it isn't already; it needs the `bosh.media`
zone in the same Cloudflare account and no other DNS record at `bosh.media`.

Prepare new media with `bun run media` in `demo/`. When media changes, upload
`demo/public/media/` to the existing bucket before deploying the site. Preserve
keys relative to that directory and the correct content types, including
`video/mp4`, `video/mp2t` and `image/webp`. The Worker streams those objects at
`/demo/media/` and supports byte ranges. It serves the demo shell for deep
links under `/demo/`.

Upload the original title logos as `*-logo.png` with `image/png` and
`*-logo.webp` with `image/webp`. These are served at their original size.

The client asks for a poster or backdrop at a width with `?width=`. The media
script makes a WebP copy of each beside it, named for the width:
`sintel-poster.w240.webp` for `sintel-poster.jpg?width=240`. Upload these
`*.w<width>.webp` files with `image/webp`. The Worker serves the copy at the width asked,
and the whole picture when there's none, so a deploy ahead of the copies still
works. To upload them with the site's Wrangler, run this from `site/` after
`bun run media`, once signed in:

```sh
(set -e; for file in ../demo/public/media/*.w*.webp; do
  bun x wrangler r2 object put "bosh-demo-media/${file##*/}" --file "$file" \
    --content-type image/webp --remote
done)
```

It stops at the first failed upload; run it again to finish. A copy is made
again only when its picture is newer, so delete the copies before
`bun run media` after changing how they're encoded.

The zone redirects plain HTTP and `www.bosh.media` to `https://bosh.media`: **Always
Use HTTPS** is on, `www` has a proxied `AAAA 100::` record, and a redirect rule sends
it to the apex with a 301. Static responses carry HSTS, `X-Content-Type-Options: nosniff`
and `Referrer-Policy: strict-origin-when-cross-origin` from
[`public/_headers`](public/_headers), and the Worker adds the same three to its own,
including the empty 502 it answers when R2 fails.
The content-hashed files under `/_astro/` and `/demo/assets/` are cached for a year
as immutable, and demo media from R2 for a day (its `.json` files revalidate);
everything else keeps Cloudflare's default of revalidating. Demo deep
links canonicalize to `/demo/`, so only `/demo/` itself is indexed.

[`public/robots.txt`](public/robots.txt) sets the content signals: search and AI
answers yes, AI training no. It points to `/sitemap.xml`, which the build writes from
[`src/pages/sitemap.xml.js`](src/pages/sitemap.xml.js): the homepage, `/features/`, `/features/checklist/`, and `/demo/`,
each with the date of the newest commit to its sources as `<lastmod>`, left out
without a full git clone.
[`public/llms.txt`](public/llms.txt) describes the site for language models.

## Screenshot refresh

Run `bun run screenshots` from `site/` on a machine with Chrome and `cwebp`.
Build the web client first with `bun run --cwd ../web build` for the phone's
offline Downloads screen. Pass `--url http://localhost:5174/demo/` to capture a
running demo, or use `bun run --cwd ../demo build` to prepare the local demo and
its media. The homepage capture fixture uses the same sample season for both
Downloads screens. Pass `--features` to refresh only the Features page screenshots
from the demo. This skips the homepage fixture and the offline client build.
The full run writes sixteen WebPs and `social.jpg` under `site/public/assets/`.

For guide illustrations, build the demo with its media as above, then run
`bun run screenshots --docs` from `site/`. This separate command only uses
the local demo. It checks why Maya can’t watch *Tears of Steel* and which
device she can download to. It also highlights the session details, a ready
download, quiet hours and the player’s video row. For the Tailscale, Caddy and
Authentik guides it fills in Bosh’s own settings, in the light theme. It writes
the crops under `site/src/assets/docs/`. The pictures of Authentik’s redirect
entry and Nginx Proxy Manager show those programs, so take them there by hand.
Add new examples to `guides` in `capture/screenshots.mjs`. Wait for the
sample result and return the control or section to show in the guide. Use
`replies` where the demo has no sample answer for the page.

Review the screenshots before committing them. The normal site build uses the
published WebPs. The original install call to action is saved under `site/reference/`.
