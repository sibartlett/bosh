# bosh-transcoder

The FFmpeg media engine of the [Bosh](../../README.md) media server, brought
over from Pley: a standalone HTTP service that does

- probing,
- HLS transcoding and remuxing, and converted downloads,
- HDR10, HLG and Dolby Vision tone mapping,
- subtitle burn-in and extraction,
- thumbnails and cover art,
- metrics in JSON and Prometheus formats.

It is under the AGPL-3.0, as all of Bosh is ([LICENSE](../../LICENSE)), and
the server talks to it only over HTTP ([LICENSING.md](../../LICENSING.md)).

## Run it

```sh
export BOSH_TRANSCODER_TOKEN=$(openssl rand -hex 16)
cargo run -p transcoder -- --listen 127.0.0.1:7540
curl -H "Authorization: Bearer $BOSH_TRANSCODER_TOKEN" http://127.0.0.1:7540/v1/info
```

Pass the token in the environment, not with `--token`: every account on the
computer can read a command line in the list of processes.
`bosh-transcoder --help` lists the other options.

[docs/TRANSCODER.md](../../docs/TRANSCODER.md) documents the protocol, the
HLS job model and the features.
