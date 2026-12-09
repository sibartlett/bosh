-- The `playback` part: converted downloads and the download queue
-- (specs/playback.md#converted-downloads). Times are milliseconds since
-- 1970. Nothing here is in backups' interest: files are made again on
-- request.

-- The devices of an account that say they keep downloads: a browser's
-- web client on a secure address with its service worker, later a native
-- app. Keyed by the account and the device's own id, the one it plays
-- with, so one account's word about a device never reaches another's.
CREATE TABLE download_devices (
    account_id BLOB NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    id BLOB NOT NULL,
    name TEXT NOT NULL,                    -- as the person sees it: "iPhone, Safari"
    keeps INTEGER NOT NULL,                -- 1 while it says it can keep downloads
    seen INTEGER NOT NULL,                 -- its last check-in, or when it said so
    PRIMARY KEY (account_id, id)
) WITHOUT ROWID;

-- A converted file, shared by every download of the same copy at the
-- same size with the same audio track and picture subtitle burned in.
-- Kept in `conversions/` as `{id}.mp4`, its text subtitles beside as
-- `{id}.{track}.vtt`.
CREATE TABLE download_files (
    id BLOB PRIMARY KEY NOT NULL,
    copy_id BLOB NOT NULL,                 -- no reference: a copy gone fails a conversion not yet made
    size TEXT NOT NULL,                    -- the ladder's rung: 1080p, 720p, 540p, 360p
    audio INTEGER NOT NULL,                -- the copy's audio stream, by index
    burned INTEGER NOT NULL,               -- the picture subtitle burned in, by index; -1 for none
    -- queued, converting, ready or failed.
    state TEXT NOT NULL,
    progress REAL NOT NULL DEFAULT 0,      -- 0 to 1, while converting
    bytes INTEGER,                         -- once ready
    chunks TEXT,                           -- once ready: a JSON array of each 8 MiB chunk's SHA-256, in hex
    subtitles TEXT NOT NULL DEFAULT '[]',  -- once ready: a JSON array of the text tracks beside it
    error TEXT,                            -- why it failed
    created INTEGER NOT NULL,
    ready INTEGER,
    -- The profile whose turn queued its conversion, as Upkeep
    -- (playback.md#converted-downloads); NULL for one queued as Waiting.
    turn_of BLOB,
    UNIQUE (copy_id, size, audio, burned)
);

-- A download: one profile's request for a converted file, for a device.
CREATE TABLE downloads (
    id BLOB PRIMARY KEY NOT NULL,
    account_id BLOB NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    profile_id BLOB NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    device_id BLOB,                        -- the device it's for; NULL for any of the account's
    collector BLOB,                        -- for any: the device that took it
    work_id BLOB NOT NULL,                 -- no reference: a work gone is removed from its device
    copy_id BLOB NOT NULL,
    size TEXT NOT NULL,
    audio INTEGER NOT NULL,
    burned INTEGER NOT NULL,
    subtitles TEXT NOT NULL DEFAULT '[]',  -- the text tracks asked for beside it, by index
    file_id BLOB REFERENCES download_files (id) ON DELETE SET NULL,
    -- queued, converting, ready, collecting, on_device, expired, waiting
    -- or failed.
    state TEXT NOT NULL,
    error TEXT,                            -- failed: conversion, copy_gone, not_allowed, device
    remove INTEGER NOT NULL DEFAULT 0,     -- 1 when its device is to remove it at its next check-in
    asked INTEGER NOT NULL,
    ready INTEGER,
    collected INTEGER,
    fetched INTEGER,                       -- when its device last asked for a chunk
    fetched_to INTEGER NOT NULL DEFAULT 0, -- the furthest byte its device has asked for
    seen INTEGER,                          -- last renewed by its device's check-in
    ended INTEGER,                         -- when it expired or failed
    bytes INTEGER                          -- the file's size, kept once it's on the device
);

CREATE INDEX downloads_by_profile ON downloads (profile_id, asked);
CREATE INDEX downloads_by_file ON downloads (file_id);

-- The keys a download's file is fetched at, one given at each check-in:
-- only each key's SHA-256, with when it ends. They open the file only
-- while the download is ready or being collected.
CREATE TABLE download_keys (
    hash BLOB PRIMARY KEY NOT NULL,
    download_id BLOB NOT NULL REFERENCES downloads (id) ON DELETE CASCADE,
    expires INTEGER NOT NULL
) WITHOUT ROWID;

CREATE INDEX download_keys_by_download ON download_keys (download_id);
