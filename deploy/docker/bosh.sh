#!/bin/sh
# From Pley's deploy/docker/pley.sh (https://github.com/pley-media-server/pley,
# commit 3451249c2; the warning to the host's root from commit 8a060412d, #374),
# Copyright (c) 2026 the Pley authors; AGPL-3.0-only.
#
# `bosh` in the image (/usr/local/bin/bosh): runs Bosh, /usr/local/lib/bosh/bosh,
# as an ordinary user whoever starts the container, so `bosh health` and
# `docker exec bosh bosh reset-password` run as that user too.
#
# Started as an ordinary user (Docker Compose's `user:`, `docker run --user`),
# it runs Bosh as it is. Started as root, as Unraid, Synology and TrueNAS
# start containers, it runs Bosh as PUID:PGID (1000:1000 unless set; the
# Unraid template sets 99:100) instead: on the first start it gives that user
# the config folder, which Docker created as root's; it adds the groups that
# may open the GPUs passed in; and Bosh runs with no capabilities, unable to
# gain any. PUID=0 keeps root, for rootless Docker, where root in the
# container is the user who runs Docker; where it is the host's root and
# could change the host's kernel settings, the log says so.
set -eu

bosh=/usr/local/lib/bosh/bosh

say() { printf 'bosh: %s\n' "$*" >&2; }

# A blank line in Compose's .env (`BOSH_LOG_FORMAT=`) arrives as an empty
# value, which Bosh would refuse to start with: blank means not set.
for name in BOSH_LISTEN BOSH_DISCOVERY_PORT BOSH_LOG BOSH_LOG_FORMAT \
    BOSH_TRANSCODER BOSH_FFMPEG BOSH_FFPROBE BOSH_TAILSCALE_SOCKET; do
    eval "[ -n \"\${$name-}\" ]" || unset "$name"
done

# Root here is the host's root too, unless Docker or Podman is rootless or
# remaps users: /proc/self/uid_map then gives root another id outside, on
# the line whose range holds id 0. Where it can't be read, root is taken
# for the host's.
host_root() {
    {
        while read -r inside outside count; do
            if [ "$inside" -le 0 ] && [ $((inside + count)) -gt 0 ]; then
                [ $((outside - inside)) = 0 ]
                return
            fi
        done </proc/self/uid_map
    } 2>/dev/null || return 0
    return 0
}

# Docker mounts /proc/sys read-only, but not with systempaths=unconfined,
# which Rockchip's MPP needs, nor in a privileged container: the host's root
# can then write the kernel's settings from here. /proc/self/mountinfo tells:
# a mount's fifth field is where it is and its sixth its options, ro or rw
# first, and the last mount on /proc/sys is the one in force. Whether a
# setting opens for writing wouldn't tell: AppArmor's profile for Docker
# refuses most of them and leaves others open. Where the mounts can't be
# read, nothing is known and nothing is said.
kernel_settings_open() {
    mounts='' options=''
    {
        while read -r _ _ _ _ mounted_on mount_options _; do
            mounts=1
            [ "$mounted_on" != /proc/sys ] || options=$mount_options
        done </proc/self/mountinfo
    } 2>/dev/null || return 1
    [ -n "$mounts" ] || return 1
    case $options in
        ro | ro,*) return 1 ;;
    esac
}

# Said when the server starts: `bosh` or `bosh run`, with Bosh's options
# before or after the command (each takes a value, `--log info` or
# `--log=info`), but not another command (`bosh --data-dir /x health`), nor
# with those that only answer, wherever they are: the version, the help.
starting=true command='' value=false
for arg in "$@"; do
    if [ "$value" = true ]; then
        value=false
        continue
    fi
    case $arg in
        -V | --version | -h | --help) starting=false ;;
        # The options of Bosh's Flags (crates/bosh/src/config.rs), all taking a value.
        --data-dir | --listen | --discovery-port | --log | --log-format | --transcoder | --ffmpeg | --ffprobe | \
            --trusted-proxies | --tailscale-socket)
            value=true ;;
        -*) ;;
        *) [ -n "$command" ] || command=$arg ;;
    esac
done
[ "${command:-run}" = run ] || starting=false

[ "$(id -u)" = 0 ] || exec "$bosh" "$@"
uid=${PUID:-1000} gid=${PGID:-1000}
if [ "$uid" = 0 ]; then
    # A warning, not a refusal, since a privileged container looks the same
    # and may be meant; only as the server starts, so health checks stay
    # quiet. Where the log can't be written, Bosh starts all the same.
    if [ "$starting" = true ] && host_root && kernel_settings_open; then
        say "warning: running as the host's root (PUID=0) where Docker doesn't keep the kernel's settings read-only (systempaths=unconfined, or a privileged container), so root can change the host's from here; run Bosh as an ordinary user (PUID and PGID, or BOSH_UID and BOSH_GID), or use rootless Docker" || :
    fi
    exec "$bosh" "$@"
fi

# setuid, setgid and setpcap: to become PUID:PGID and drop every capability.
caps=$(sed -n 's/^CapEff:[[:space:]]*//p' /proc/self/status)
if [ $((0x$caps & 0x1c0)) != $((0x1c0)) ]; then
    say "started as root without the capabilities to become user $uid; start the container as that user (--user $uid:$gid) or with Docker's default capabilities"
    exit 1
fi

# The config folder is the only one Bosh writes. Docker creates a missing
# one as root's; one used before under another PUID or PGID is theirs.
# Whatever the command (flags alone run the server too), so it's never
# left unwritable.
data=${BOSH_DATA_DIR:-/config}
if [ -d "$data" ] && [ "$(stat -c %u:%g "$data")" != "$uid:$gid" ]; then
    say "giving $data to user $uid, group $gid"
    chown -R "$uid:$gid" "$data" || {
        say "can't give $data to user $uid: change its owner on the host, or set PUID and PGID to its owner"
        exit 1
    }
fi

if [ "$starting" = true ]; then
    # A render node only root's group may open stays out of reach: joining
    # root's group would give far more than the GPU.
    for node in /dev/dri/renderD*; do
        [ -c "$node" ] || continue
        mode=$(stat -c %a "$node")
        if [ "$(stat -c %g "$node")" = 0 ] && [ $((0$mode & 6)) != 6 ]; then
            say "can't use the GPU $node: only root may open it (mode $mode). On the host, run: chmod 666 $node"
        fi
    done
fi

# The groups of the GPUs passed in (/dev/dri for Intel and AMD, /dev/nvidia*
# for NVIDIA, MPP's and RGA's devices and the DMA heaps for Rockchip), but
# never root's.
groups=
for dev in /dev/dri/* /dev/nvidia* /dev/mpp_service /dev/rga /dev/dma_heap/*; do
    [ -c "$dev" ] || continue
    group=$(stat -c %g "$dev")
    [ "$group" != 0 ] && [ "$group" != "$gid" ] || continue
    case ",$groups," in
        *",$group,"*) ;;
        *) groups=${groups:+$groups,}$group ;;
    esac
done
if [ -n "$groups" ]; then groups=--groups=$groups; else groups=--clear-groups; fi

exec setpriv --reuid="$uid" --regid="$gid" "$groups" \
    --inh-caps=-all --bounding-set=-all --no-new-privs -- "$bosh" "$@"
