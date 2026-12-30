"""Probe the disposable Rust fixture with Home Assistant Core. See docs/jellyfin-clients.md."""

import asyncio
from contextlib import redirect_stderr, redirect_stdout
import json
import logging
import os
import sys
from tempfile import TemporaryDirectory
import traceback
from types import SimpleNamespace

from clients import LOCAL, configure, port, report


async def step(name):
    report(name)
    if await asyncio.to_thread(sys.stdin.readline) != "ok\n":
        raise RuntimeError("fixture stopped")


async def exercise(hass, fixture):
    from homeassistant.components.media_player import DATA_COMPONENT, MediaPlayerEntityFeature
    from homeassistant.helpers import entity_registry

    user = SimpleNamespace(port=fixture["port"], name="sam")
    result = await configure(hass, user, fixture["password"])
    assert result["type"] == "create_entry"
    entry = result["result"]
    await hass.async_block_till_done()
    assert entry.state.value == "loaded"
    sid = fixture["id"]
    registry = entity_registry.async_get(hass)
    unique = f"{entry.runtime_data.server_id}-{sid}"
    entity = registry.async_get_entity_id("media_player", "jellyfin", unique)
    assert entity

    async def poll(state):
        await entry.runtime_data.async_refresh()
        assert entry.runtime_data.last_update_success
        current = hass.states.get(entity)
        assert current.state == state
        return current.attributes

    async def command(name, **data):
        await hass.services.async_call("media_player", name, {"entity_id": entity, **data}, blocking=True)

    await poll("idle")
    player = hass.data[DATA_COMPONENT].get_entity(entity)
    assert player.supported_features & MediaPlayerEntityFeature.PLAY_MEDIA
    assert not player.supported_features & MediaPlayerEntityFeature.VOLUME_SET
    await command("play_media", media_content_id=fixture["work"], media_content_type="movie")
    await step("load")
    attrs = await poll("playing")
    assert attrs["media_title"] == "Heat"
    image, mime = await player.async_get_media_image()
    assert image and mime == "image/jpeg"
    await command("media_pause")
    await poll("paused")
    await command("media_seek", seek_position=37)
    assert (await poll("paused"))["media_position"] == 37
    await command("media_play")
    await poll("playing")
    await command("play_media", media_content_id=fixture["episode"], media_content_type="episode", enqueue="next")
    await poll("playing")
    assert entry.runtime_data.data[sid]["NowPlayingQueue"][1]["Id"] == fixture["episode"]
    await command("media_stop")
    await poll("idle")
    await step("rename")
    await poll("idle")
    assert entry.runtime_data.data[sid]["DeviceName"] == "Two screens"
    await step("restart")
    await poll("idle")
    assert not player.supported_features & MediaPlayerEntityFeature.PLAY_MEDIA
    await step("reconnect")
    await poll("idle")
    assert player.supported_features & MediaPlayerEntityFeature.PLAY_MEDIA
    await command("play_media", media_content_id=fixture["work"], media_content_type="movie")
    await poll("playing")
    await step("restrict")
    attrs = await poll("idle")
    assert "media_title" not in attrs and "media_position" not in attrs
    assert not player.supported_features
    await step("delete")
    await poll("unavailable")
    assert sid not in entry.runtime_data.data


async def run(root):
    from homeassistant import bootstrap, core, loader

    hass = core.HomeAssistant(root)
    loader.async_setup(hass)
    hass.config.skip_pip = True
    config = {
        "homeassistant": {
            "name": "Audit",
            "time_zone": "UTC",
            "country": "US",
            "language": "en",
            "latitude": 0,
            "longitude": 0,
            "elevation": 0,
        },
        "http": {"server_host": LOCAL, "server_port": port()},
    }
    try:
        assert await bootstrap.async_from_config_dict(config, hass)
        await hass.async_start()
        await exercise(hass, json.loads(sys.stdin.readline()))
    finally:
        await hass.async_stop(force=True)


if __name__ == "__main__":
    logging.disable(logging.CRITICAL)
    with TemporaryDirectory() as root, open(os.devnull, "w") as sink, redirect_stdout(sink), redirect_stderr(sink):
        os.environ.update(HOME=root, NO_PROXY=LOCAL, no_proxy=LOCAL)
        try:
            asyncio.run(run(root))
        except Exception as err:
            # Never print a URL, credentials or the config entry.
            report("failed", type(err).__name__, [frame.lineno for frame in traceback.extract_tb(err.__traceback__)])
            sys.exit(1)
