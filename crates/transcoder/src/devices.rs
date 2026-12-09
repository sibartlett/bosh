// SPDX-License-Identifier: AGPL-3.0-only
// From Pley's apps/transcoder/src/devices.rs (https://github.com/pley-media-server/pley, commit
// 3eb451cce; Rockchip from commit f1abe05b7, #361; the device tree from commits bd4ea9478, #371,
// and 8a060412d, #374), Copyright (c) 2026 the Pley authors.
//! The GPUs this computer (or container) shows FFmpeg: the render node VAAPI
//! uses, and what [`crate::ffmpeg`]'s cached detection depends on besides
//! FFmpeg, so that a GPU given later (a Docker add-on, a driver installed) is
//! tried.

use std::io::ErrorKind;
use std::path::Path;
use std::sync::OnceLock;

/// The render node when nothing better is known.
const DEFAULT_RENDER_NODE: &str = "/dev/dri/renderD128";

/// The kernel drivers of GPUs VAAPI encodes on: Intel's and AMD's.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const VAAPI_DRIVERS: [&str; 4] = ["i915", "xe", "amdgpu", "radeon"];

/// The render node VAAPI uses: `BOSH_VAAPI_DEVICE`, else the first Intel or
/// AMD one (a computer with an NVIDIA card or two GPUs has several), else the
/// first one.
pub fn vaapi_device() -> &'static str {
    static DEVICE: OnceLock<String> = OnceLock::new();
    DEVICE.get_or_init(|| match std::env::var("BOSH_VAAPI_DEVICE") {
        Ok(device) if !device.trim().is_empty() => device.trim().to_owned(),
        _ => pick_render_node(&render_nodes()),
    })
}

/// The kernel drivers of Intel's GPUs, the only ones Quick Sync runs on.
const INTEL_DRIVERS: [&str; 2] = ["i915", "xe"];

/// The render node Quick Sync uses on Linux: `BOSH_VAAPI_DEVICE` where it
/// isn't another maker's GPU, else the first Intel one, else VAAPI's.
/// FFmpeg's own pick is the first render node, which is an NVIDIA or AMD
/// GPU's on a computer that has one beside Intel's.
pub fn qsv_device() -> &'static str {
    static DEVICE: OnceLock<String> = OnceLock::new();
    DEVICE.get_or_init(|| {
        let wanted = std::env::var("BOSH_VAAPI_DEVICE").ok().filter(|d| !d.trim().is_empty());
        pick_qsv_node(&render_nodes(), wanted.as_deref().map(str::trim)).unwrap_or_else(|| vaapi_device().to_owned())
    })
}

/// `wanted` unless it is a render node whose driver isn't Intel's (VAAPI
/// pointed at an AMD card on a computer with Intel graphics too), else the
/// first Intel node.
fn pick_qsv_node(nodes: &[(String, Option<String>)], wanted: Option<&str>) -> Option<String> {
    let driver_of = |path: &str| {
        nodes
            .iter()
            .find(|(node, _)| path.strip_prefix("/dev/dri/") == Some(node.as_str()))
            .and_then(|(_, d)| d.as_deref())
    };
    wanted
        .filter(|path| driver_of(path).is_none_or(|d| INTEL_DRIVERS.contains(&d)))
        .map(str::to_owned)
        .or_else(|| pick_intel_node(nodes))
}

fn pick_intel_node(nodes: &[(String, Option<String>)]) -> Option<String> {
    nodes
        .iter()
        .find(|(_, driver)| driver.as_deref().is_some_and(|d| INTEL_DRIVERS.contains(&d)))
        .map(|(node, _)| format!("/dev/dri/{node}"))
}

/// Where Rockchip's MPP reads which chip it runs on, and so which codecs it
/// has. In a container it points into `/sys/firmware`, which Docker hides.
pub const DEVICE_TREE_CHIP: &str = "/proc/device-tree/compatible";

/// Why Rockchip's MPP can't read [`DEVICE_TREE_CHIP`].
pub use transcoder_api::ChipHidden;

/// Rockchip's video engines are here, but MPP can't read which chip they
/// are on ([`DEVICE_TREE_CHIP`]), and why: it then takes the chip for one
/// with H.264 and none of HEVC, VP9 or AV1.
pub fn rockchip_chip_hidden() -> Option<ChipHidden> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    chip_hidden(Path::new("/dev/mpp_service"), Path::new(DEVICE_TREE_CHIP))
}

/// [`rockchip_chip_hidden`] with MPP's device at `mpp` and the chip's name
/// in `tree`. An empty file tells MPP no more than a missing one.
fn chip_hidden(mpp: &Path, tree: &Path) -> Option<ChipHidden> {
    if !mpp.exists() {
        return None;
    }
    match std::fs::read(tree) {
        Ok(name) if !name.is_empty() => None,
        Ok(_) => Some(ChipHidden::Masked),
        Err(e) => Some(hidden_by(e.kind(), &std::fs::read_to_string(SECURITY_LABEL).unwrap_or_default())),
    }
}

/// The security module's word on this process: AppArmor's profile
/// (`docker-default (enforce)`), or SELinux's label
/// (`system_u:system_r:container_t:s0:c1,c2`).
const SECURITY_LABEL: &str = "/proc/self/attr/current";

/// What kept the chip's name from being read, by the error and the
/// process's [`SECURITY_LABEL`]: a refusal is SELinux's where the process
/// has an SELinux label, else AppArmor's; anything else is taken for
/// Docker's mask, whose fix names both of Docker's options.
fn hidden_by(error: ErrorKind, label: &str) -> ChipHidden {
    match error {
        ErrorKind::PermissionDenied if is_selinux_label(label) => ChipHidden::Selinux,
        ErrorKind::PermissionDenied => ChipHidden::Apparmor,
        _ => ChipHidden::Masked,
    }
}

/// An SELinux label: user, role, type and level, split by colons
/// (`system_u:system_r:container_t:s0`). AppArmor's says its mode in
/// brackets, or is `unconfined`.
fn is_selinux_label(label: &str) -> bool {
    let label = label.trim_end_matches(['\0', '\n']);
    label.split(':').count() >= 4 && !label.contains(' ')
}

/// What detection's results depend on besides FFmpeg: the render nodes and
/// their drivers, NVIDIA's driver, WSL's GPU, and Rockchip's video engines
/// (MPP's and RGA's devices and the DMA heaps, which a Docker add-on hands
/// over, and whether MPP's and RGA's can be opened: their group joined
/// later changes what passes; and whether MPP can read the chip's name,
/// which a Docker option shows later).
pub fn stamp() -> String {
    let nodes: Vec<String> =
        render_nodes().iter().map(|(node, driver)| format!("{node}={}", driver.as_deref().unwrap_or("?"))).collect();
    let nvidia = std::fs::read_to_string("/proc/driver/nvidia/version")
        .ok()
        .and_then(|text| text.lines().next().map(str::to_owned))
        .unwrap_or_default();
    let present = |path: &str| if Path::new(path).exists() { "1" } else { "0" };
    // The DMA heaps: the best of them, as MPP takes any it may open.
    let best = |a: &'static str, b: &'static str| {
        let rank = |s: &str| ["0", "e", "p", "1", "2"].iter().position(|r| *r == s);
        if rank(b) > rank(a) { b } else { a }
    };
    let heaps = match std::fs::read_dir("/dev/dma_heap") {
        Ok(entries) => entries.filter_map(Result::ok).map(|e| opens(&e.path())).fold("0", best),
        Err(e) if e.kind() == ErrorKind::NotFound => "0",
        Err(_) => "1",
    };
    format!(
        "{}|vaapi={}|nvidia={}:{nvidia}|dxg={}|rkmpp={}{}{heaps}{}",
        nodes.join(","),
        vaapi_device(),
        present("/dev/nvidia0"),
        present("/dev/dxg"),
        opens(Path::new("/dev/mpp_service")),
        opens(Path::new("/dev/rga")),
        if rockchip_chip_hidden().is_some() { ":chip-hidden" } else { "" },
    )
}

/// Linux's `EPERM`: what opening a device the container wasn't given
/// says (its device rules leave it out), where a file's permissions say
/// `EACCES`. Both are [`ErrorKind::PermissionDenied`].
const EPERM: i32 = 1;

/// Whether a device opens: 2 where it does, 1 where this user may not open
/// it (its group not joined), p where the container wasn't given it (a
/// `/dev` shared without `--device`), e where it fails otherwise (its
/// driver not loaded), 0 where it isn't there. Opened and closed at once,
/// as FFmpeg opens them, with no buffers asked for.
fn opens(path: &Path) -> &'static str {
    match std::fs::OpenOptions::new().read(true).write(true).open(path) {
        Ok(_) => "2",
        Err(e) if e.kind() == ErrorKind::NotFound => "0",
        Err(e) => match closed_by(&e) {
            Some(Closed::Group) => "1",
            Some(Closed::NotPassed) => "p",
            None => "e",
        },
    }
}

/// Why a device that is there didn't open, where Bosh may not open it.
fn closed_by(e: &std::io::Error) -> Option<Closed> {
    match e.raw_os_error() {
        Some(EPERM) => Some(Closed::NotPassed),
        _ if e.kind() == ErrorKind::PermissionDenied => Some(Closed::Group),
        _ => None,
    }
}

/// Why Bosh may not open one of Rockchip's devices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Closed {
    /// The user Bosh runs as isn't in the group that may open it.
    Group,
    /// The container wasn't given it: it's in `/dev`, but the container's
    /// device rules leave it out.
    NotPassed,
}

/// Rockchip's devices that are here but that Bosh may not open, and why:
/// MPP's, without which nothing is decoded or encoded on the chip, and
/// RGA's, without which nothing is decoded on it (jobs send every frame
/// from its decoder through RGA) while MPP still encodes.
pub fn rockchip_devices_closed() -> Vec<(&'static str, Closed)> {
    if !cfg!(target_os = "linux") {
        return Vec::new();
    }
    ["/dev/mpp_service", "/dev/rga"]
        .into_iter()
        .filter_map(|device| {
            let refused = std::fs::OpenOptions::new().read(true).write(true).open(device).err()?;
            Some((device, closed_by(&refused)?))
        })
        .collect()
}

fn pick_render_node(nodes: &[(String, Option<String>)]) -> String {
    nodes
        .iter()
        .find(|(_, driver)| driver.as_deref().is_some_and(|d| VAAPI_DRIVERS.contains(&d)))
        .or(nodes.first())
        .map(|(node, _)| format!("/dev/dri/{node}"))
        .unwrap_or_else(|| DEFAULT_RENDER_NODE.to_owned())
}

/// `/dev/dri`'s render nodes in order (`renderD128`, …), each with its
/// kernel driver. The driver is found by the node's device number, which
/// is the host's in a container too, where the node's name may not be.
#[cfg(target_os = "linux")]
fn render_nodes() -> Vec<(String, Option<String>)> {
    use std::os::unix::fs::MetadataExt;

    let Ok(entries) = std::fs::read_dir("/dev/dri") else {
        return Vec::new();
    };
    let mut nodes: Vec<(u32, String, Option<String>)> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let number = name.strip_prefix("renderD")?.parse().ok()?;
            let rdev = std::fs::metadata(entry.path()).ok()?.rdev();
            let driver = std::fs::read_link(format!("/sys/dev/char/{}:{}/device/driver", major(rdev), minor(rdev)))
                .ok()
                .and_then(|link| link.file_name().map(|n| n.to_string_lossy().into_owned()));
            Some((number, name, driver))
        })
        .collect();
    nodes.sort();
    nodes.into_iter().map(|(_, name, driver)| (name, driver)).collect()
}

#[cfg(not(target_os = "linux"))]
fn render_nodes() -> Vec<(String, Option<String>)> {
    Vec::new()
}

/// Linux's device number halves (glibc's `gnu_dev_major` and `gnu_dev_minor`).
#[cfg(target_os = "linux")]
fn major(dev: u64) -> u64 {
    ((dev & 0x0000_0000_000f_ff00) >> 8) | ((dev & 0xffff_f000_0000_0000) >> 32)
}

#[cfg(target_os = "linux")]
fn minor(dev: u64) -> u64 {
    (dev & 0x0000_0000_0000_00ff) | ((dev & 0x0000_0fff_fff0_0000) >> 12)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nodes(list: &[(&str, Option<&str>)]) -> Vec<(String, Option<String>)> {
        list.iter().map(|(n, d)| ((*n).to_owned(), d.map(str::to_owned))).collect()
    }

    #[test]
    fn a_chip_is_hidden_where_mpp_cant_read_its_name() {
        let dir = tempfile::tempdir().unwrap();
        let (mpp, tree) = (dir.path().join("mpp_service"), dir.path().join("compatible"));
        // No MPP, so no Rockchip engines to name, whatever the device tree.
        assert_eq!(chip_hidden(&mpp, &tree), None);
        std::fs::write(&tree, b"").unwrap();
        assert_eq!(chip_hidden(&mpp, &tree), None);
        std::fs::write(&tree, b"radxa,rock-5b\0rockchip,rk3588\0").unwrap();
        assert_eq!(chip_hidden(&mpp, &tree), None);

        // MPP's device, and the name it reads.
        std::fs::write(&mpp, b"").unwrap();
        assert_eq!(chip_hidden(&mpp, &tree), None);
        // Nothing in it: MPP learns no chip from that.
        std::fs::write(&tree, b"").unwrap();
        assert_eq!(chip_hidden(&mpp, &tree), Some(ChipHidden::Masked));
        // Docker's mask leaves /sys/firmware empty: the file isn't there.
        std::fs::remove_file(&tree).unwrap();
        assert_eq!(chip_hidden(&mpp, &tree), Some(ChipHidden::Masked));
    }

    /// Linux's numbers: Windows' 13 is another error.
    #[cfg(unix)]
    #[test]
    fn a_device_not_passed_is_told_from_one_whose_group_isnt_joined() {
        assert_eq!(closed_by(&std::io::Error::from_raw_os_error(EPERM)), Some(Closed::NotPassed));
        // EACCES, 13 on Linux and macOS.
        assert_eq!(closed_by(&std::io::Error::from_raw_os_error(13)), Some(Closed::Group));
        assert_eq!(closed_by(&std::io::Error::other("no driver")), None);
    }

    #[test]
    fn a_refused_read_is_told_from_a_masked_file() {
        // AppArmor refuses the read of a file that is there…
        for label in ["docker-default (enforce)\n", "", "unconfined\n"] {
            assert_eq!(hidden_by(ErrorKind::PermissionDenied, label), ChipHidden::Apparmor, "{label:?}");
        }
        // …or SELinux, where the process has its label.
        let selinux = "system_u:system_r:container_t:s0:c123,c456\0";
        assert_eq!(hidden_by(ErrorKind::PermissionDenied, selinux), ChipHidden::Selinux);
        // Anything else is taken for the mask.
        for other in [ErrorKind::NotFound, ErrorKind::InvalidInput, ErrorKind::Other] {
            assert_eq!(hidden_by(other, selinux), ChipHidden::Masked, "{other:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_chip_whose_name_may_not_be_read_is_denied() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let (mpp, tree) = (dir.path().join("mpp_service"), dir.path().join("compatible"));
        std::fs::write(&mpp, b"").unwrap();
        std::fs::write(&tree, b"radxa,rock-5b\0rockchip,rk3588\0").unwrap();
        std::fs::set_permissions(&tree, std::fs::Permissions::from_mode(0o000)).unwrap();
        // Root reads a file whatever its mode, so nothing is refused where
        // the tests run as root, as in Docker.
        if std::fs::read(&tree).is_ok() {
            return;
        }
        assert!(matches!(chip_hidden(&mpp, &tree), Some(ChipHidden::Apparmor | ChipHidden::Selinux)));
    }

    #[test]
    fn vaapi_takes_the_intel_or_amd_gpu() {
        // An NVIDIA card first, the processor's Intel graphics second.
        assert_eq!(
            pick_render_node(&nodes(&[("renderD128", Some("nvidia")), ("renderD129", Some("i915"))])),
            "/dev/dri/renderD129"
        );
        assert_eq!(
            pick_render_node(&nodes(&[("renderD128", Some("amdgpu")), ("renderD129", Some("xe"))])),
            "/dev/dri/renderD128"
        );
        // A container's one node, whatever its driver reads as.
        assert_eq!(pick_render_node(&nodes(&[("renderD128", None)])), "/dev/dri/renderD128");
        assert_eq!(pick_render_node(&[]), DEFAULT_RENDER_NODE);
    }

    #[test]
    fn quick_sync_takes_the_intel_gpu() {
        // AMD's first: VAAPI takes it, Quick Sync Intel's.
        let both = nodes(&[("renderD128", Some("amdgpu")), ("renderD129", Some("i915"))]);
        assert_eq!(pick_render_node(&both), "/dev/dri/renderD128");
        assert_eq!(pick_intel_node(&both).as_deref(), Some("/dev/dri/renderD129"));
        assert_eq!(pick_intel_node(&nodes(&[("renderD128", Some("xe"))])).as_deref(), Some("/dev/dri/renderD128"));
        // None known: VAAPI's node.
        assert_eq!(pick_intel_node(&nodes(&[("renderD128", None)])), None);

        // BOSH_VAAPI_DEVICE: taken where it is Intel's or its driver isn't
        // known (a container, a path of another form)…
        let pick = |wanted| pick_qsv_node(&both, Some(wanted));
        assert_eq!(pick("/dev/dri/renderD129").as_deref(), Some("/dev/dri/renderD129"));
        assert_eq!(
            pick("/dev/dri/by-path/pci-0000:00:02.0-render").as_deref(),
            Some("/dev/dri/by-path/pci-0000:00:02.0-render")
        );
        // …not where it is the AMD card VAAPI was pointed at.
        assert_eq!(pick("/dev/dri/renderD128").as_deref(), Some("/dev/dri/renderD129"));
        assert_eq!(pick_qsv_node(&both, None).as_deref(), Some("/dev/dri/renderD129"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn device_numbers_split_as_glibc_does() {
        // glibc's gnu_dev_makedev.
        let makedev = |major: u64, minor: u64| {
            ((major & 0xfff) << 8) | ((major & !0xfff) << 32) | (minor & 0xff) | ((minor & !0xff) << 12)
        };
        for (ma, mi) in [(226, 128), (226, 129), (0x1234, 0x56789)] {
            let dev = makedev(ma, mi);
            assert_eq!((major(dev), minor(dev)), (ma, mi));
        }
    }
}
