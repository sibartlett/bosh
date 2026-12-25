// SPDX-License-Identifier: AGPL-3.0-only
// From Pley's apps/transcoder/src/ffmpeg.rs (https://github.com/pley-media-server/pley, commit
// 58a033afd; Rockchip from commit f1abe05b7, #361; the device tree from commits bd4ea9478, #371, and
// 8a060412d, #374; the automatic preset's rework from commit b1699ddf1, #301; Rockchip's Dolby Vision
// and turning tests from commit 20334b9a7, #498; CUDA and Metal from commit 280997b26, #468), Copyright
// (c) 2026 the Pley authors.
//! Discovery of the local FFmpeg installation: version, working encoders
//! (test-encodes, not just "compiled in"), tone mappers, throttling support and
//! segment muxer semantics. Results are cached on disk keyed by the binaries'
//! size and modification time, and the GPUs the system shows
//! ([`crate::devices`]), because FFmpeg start-up can be slow (antivirus
//! scanning of large static builds).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant, UNIX_EPOCH};

use futures::future::Either;
use serde::{Deserialize, Serialize};
use tokio::process::Command;
use tokio::sync::Semaphore;
use transcoder_api::{
    Capabilities, EncoderInfo, GpuPipeline, HwAccel, TonemapMode, TonemapQuality, TonemapSpeed, Tonemapper, VideoCodec,
};

use crate::devices::{self, ChipHidden};
use crate::fingerprint::{is_key, time_base};
use crate::util::{self, resolve_executable};

/// Bump when detection logic changes so stale caches are ignored.
const DETECTION_REVISION: u32 = 39;

/// Why Dolby Vision profile 5 plays with off colors: no tone mapper chosen
/// applies its reshaping.
pub const DOLBY_VISION_P5_OFF_COLORS: &str = "Dolby Vision P5 needs libplacebo or Pley's FFmpeg";

pub struct Ffmpeg {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
    pub caps: Capabilities,
    /// `-segment_times` are measured from the first output packet rather than as
    /// absolute timestamps (true for every FFmpeg version tested so far).
    pub segment_times_relative: bool,
}

#[derive(Serialize, Deserialize)]
struct CacheFile {
    key: String,
    caps: Capabilities,
    segment_times_relative: bool,
}

impl Ffmpeg {
    pub async fn detect(ffmpeg: &Path, ffprobe: &Path, cache_path: &Path, force: bool) -> Self {
        let ffmpeg = resolve_executable(ffmpeg).unwrap_or_else(|| ffmpeg.to_path_buf());
        let ffprobe = resolve_executable(ffprobe).unwrap_or_else(|| ffprobe.to_path_buf());
        let key = cache_key(&ffmpeg, &ffprobe);

        if !force && let Some(mut cached) = read_cache(cache_path, &key) {
            cached.caps.rockchip_chip_hidden = chip_hidden_now(&cached.caps);
            tracing::info!(
                "ffmpeg {} (cached capabilities): encoders [{}], tone mapping [{}]{}",
                cached.caps.ffmpeg_version.as_deref().unwrap_or("?"),
                encoder_names(&cached.caps),
                tonemapper_names(&cached.caps),
                gpu_summary(&cached.caps),
            );
            warn_of_unknown_chip(&cached.caps);
            warn_of_closed_rockchip_devices(&cached.caps);
            return Self { ffmpeg, ffprobe, caps: cached.caps, segment_times_relative: cached.segment_times_relative };
        }

        let started = Instant::now();
        let (mut caps, relative) = detect_capabilities(&ffmpeg, &ffprobe).await;
        caps.rockchip_chip_hidden = chip_hidden_now(&caps);
        if caps.ffmpeg_available {
            tracing::info!(
                "ffmpeg {} detected in {:.1}s: encoders [{}], tone mapping [{}], dolby vision: {}{}",
                caps.ffmpeg_version.as_deref().unwrap_or("?"),
                started.elapsed().as_secs_f32(),
                encoder_names(&caps),
                tonemapper_names(&caps),
                caps.dolby_vision,
                gpu_summary(&caps),
            );
            warn_of_unknown_chip(&caps);
            warn_of_closed_rockchip_devices(&caps);
            let file = CacheFile { key, caps: caps.clone(), segment_times_relative: relative };
            if let Ok(json) = serde_json::to_vec_pretty(&file) {
                let _ = std::fs::write(cache_path, json);
            }
        } else {
            tracing::error!("ffmpeg not found or not working at {}", ffmpeg.display());
        }
        Self { ffmpeg, ffprobe, caps, segment_times_relative: relative }
    }

    /// An ffmpeg command with the common flags applied.
    pub fn command(&self) -> Command {
        let mut cmd = util::command(&self.ffmpeg);
        cmd.arg("-hide_banner").arg("-nostdin");
        cmd
    }

    pub fn probe_command(&self) -> Command {
        let mut cmd = util::command(&self.ffprobe);
        cmd.arg("-hide_banner");
        cmd
    }

    /// The software encoder for `codec`; with `main10`, one that encodes
    /// HEVC Main 10.
    pub fn software_encoder_for(&self, codec: VideoCodec, main10: bool) -> Option<&EncoderInfo> {
        self.caps.encoders.iter().find(|e| e.codec == codec && !e.hardware && (e.main10 || !main10))
    }

    /// Choose an encoder for `codec` honoring the requested acceleration.
    /// Returns the encoder plus a warning when the request could not be met.
    pub fn pick_encoder(&self, codec: VideoCodec, accel: HwAccel) -> (Option<&EncoderInfo>, Option<String>) {
        self.pick(codec, accel, false)
    }

    /// [`Ffmpeg::pick_encoder`] among the HEVC encoders that encode Main 10
    /// (transcodes that keep HDR): a hardware one, else the software one.
    pub fn pick_main10_encoder(&self, accel: HwAccel) -> (Option<&EncoderInfo>, Option<String>) {
        self.pick(VideoCodec::Hevc, accel, true)
    }

    fn pick(&self, codec: VideoCodec, accel: HwAccel, main10: bool) -> (Option<&EncoderInfo>, Option<String>) {
        // Vulkan's encoder makes H.264 only: HEVC is encoded as if nothing was asked.
        let accel = if main10 && accel == HwAccel::Vulkan { HwAccel::Auto } else { accel };
        let hardware = |a: Option<HwAccel>| {
            self.caps
                .encoders
                .iter()
                .find(|e| e.codec == codec && e.hardware && (e.main10 || !main10) && a.is_none_or(|a| e.accel == a))
        };
        let software = || self.software_encoder_for(codec, main10);
        match accel {
            HwAccel::None => (software(), None),
            HwAccel::Auto => (hardware(None).or_else(software), None),
            wanted => match hardware(Some(wanted)) {
                Some(enc) => (Some(enc), None),
                None => (
                    software(),
                    Some(format!("hardware encoder for {wanted:?} is not available, using software encoding")),
                ),
            },
        }
    }

    /// The tone mapper of `accel`'s own GPU, where its start-up test passed:
    /// CUDA's on NVIDIA's, Metal's on the Mac's.
    pub fn own_tonemapper(&self, accel: HwAccel) -> Option<Tonemapper> {
        match accel {
            HwAccel::Nvenc if self.caps.cuda_tonemap => Some(Tonemapper::Cuda),
            HwAccel::Videotoolbox if self.caps.vt_tonemap => Some(Tonemapper::Videotoolbox),
            _ => None,
        }
    }

    /// Whether `mapper` applies Dolby Vision's reshaping, without which
    /// profile 5 has no picture: libplacebo, OpenCL with BT.2390 (Pley's
    /// FFmpeg), NVIDIA's and the Mac's own tone mappers, and the CPU's where
    /// `tonemapx` does ([`reshapes_on_the_cpu`]).
    pub fn reshapes_dolby_vision(&self, mapper: Tonemapper) -> bool {
        match mapper {
            Tonemapper::Libplacebo | Tonemapper::Cuda | Tonemapper::Videotoolbox => true,
            Tonemapper::Opencl => self.caps.opencl_bt2390,
            Tonemapper::Zscale | Tonemapper::Tonemapx => reshapes_on_the_cpu(&self.caps),
            Tonemapper::QuickSync | Tonemapper::TonemapLut => false,
        }
    }

    /// Choose a tone mapper. `dolby_vision_p5` requests a mapper that applies
    /// the Dolby Vision RPU ([`Ffmpeg::reshapes_dolby_vision`]): the first
    /// that does, so libplacebo on a GPU, and on a CPU's Vulkan only where no
    /// other does. With `vaapi` (a VAAPI encoder takes the frames) only those
    /// whose frames reach it are chosen ([`Capabilities::vaapi_tonemappers`],
    /// and the CPU's).
    pub fn pick_tonemapper(
        &self,
        mode: TonemapMode,
        dolby_vision_p5: bool,
        vaapi: bool,
    ) -> (Option<Tonemapper>, Vec<String>) {
        let reaches_encoder =
            |m: &Tonemapper| !vaapi || *m == Tonemapper::Zscale || self.caps.vaapi_tonemappers.contains(m);
        let available: &Vec<Tonemapper> = &self.caps.tonemappers.iter().copied().filter(reaches_encoder).collect();
        let mut warnings = Vec::new();
        let auto = || {
            let reshaping = available.iter().copied().find(|t| self.reshapes_dolby_vision(*t));
            reshaping.filter(|_| dolby_vision_p5).or_else(|| available.first().copied())
        };
        let choice = match mode {
            TonemapMode::None => {
                warnings.push("tone mapping off".into());
                None
            }
            TonemapMode::Auto => auto(),
            specific => {
                let wanted = match specific {
                    TonemapMode::Libplacebo => Tonemapper::Libplacebo,
                    TonemapMode::Opencl => Tonemapper::Opencl,
                    _ => Tonemapper::Zscale,
                };
                if available.contains(&wanted) {
                    Some(wanted)
                } else if self.caps.tonemappers.contains(&wanted) {
                    warnings
                        .push(format!("tone mapper {} can't hand its frames to the VAAPI encoder", wanted.as_str()));
                    auto()
                } else {
                    warnings.push(format!("tone mapper {} is not available", wanted.as_str()));
                    auto()
                }
            }
        };
        if choice.is_none() && mode != TonemapMode::None {
            warnings.push("no tone mapper available".into());
        }
        if dolby_vision_p5 && choice.is_some_and(|t| !self.reshapes_dolby_vision(t)) {
            warnings.push(DOLBY_VISION_P5_OFF_COLORS.into());
        }
        (choice, warnings)
    }
}

fn encoder_names(caps: &Capabilities) -> String {
    caps.encoders
        .iter()
        .map(|e| match (e.main10, e.sizes()) {
            (_, Some(sizes)) => format!("{} (up to {sizes})", e.name),
            (true, None) => format!("{} (main10)", e.name),
            (false, None) => e.name.clone(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// libplacebo's measured speed, the AMD paths and what Rockchip's decoder
/// takes, for the log.
fn gpu_summary(caps: &Capabilities) -> String {
    let mut parts = Vec::new();
    if let Some(s) = caps.tonemap_speed {
        parts.push(format!("libplacebo 4K at {:.0}/{:.0}/{:.0} fps (high/balanced/fast)", s.high, s.balanced, s.fast));
    }
    if caps.amf_upload {
        parts.push("AMF fed from the GPU".to_owned());
    }
    if caps.qsv_opencl_dovi {
        parts.push("Dolby Vision on OpenCL".to_owned());
    }
    if caps.qsv_opencl_hdr10 {
        parts.push("HDR10 on OpenCL".to_owned());
    }
    // What Rockchip's decoder takes, which nothing else says: a codec
    // missing here is decoded on the CPU, and HDR in 10 bits is tone mapped
    // from its decoder only where RGA brings it in P010.
    // Frames straight into its encoder alone aren't decoding it does: the
    // planner takes none of them where none reach memory.
    let rkmpp = caps.gpu_pipelines.iter().find(|p| p.accel == HwAccel::Rkmpp);
    if let Some(p) = rkmpp.filter(|p| !p.to_memory.is_empty()) {
        // Straight into its encoder only what reaches memory too, as the
        // planner has it (a software encoder standing in gets it that way).
        let zero_copy: Vec<&str> = p.codecs.iter().filter(|c| p.to_memory.contains(c)).map(String::as_str).collect();
        parts.push(format!(
            "Rockchip decodes [{}], straight into its encoder [{}], in 10 bits for tone mapping [{}]",
            p.to_memory.join(", "),
            zero_copy.join(", "),
            p.p010.join(", ")
        ));
    } else if caps.encoders.iter().any(|e| e.hardware && e.accel == HwAccel::Rkmpp) {
        // Its decoder is tested only where FFmpeg has it and RGA's scaler.
        let why = if !caps.encoders.iter().any(|e| e.name == "h264_rkmpp") {
            "its H.264 encoder, which its decoder's tests end in, isn't working (missing, or failed its test)"
        } else if !caps.hwaccels.iter().any(|h| h == "rkmpp") {
            "FFmpeg lacks its decoder (`-hwaccel rkmpp`)"
        } else if !caps.scale_rkrga {
            "FFmpeg lacks RGA's scaler (`scale_rkrga`), which its decoder sends frames through"
        } else if rkmpp.is_some() {
            "no start-up test showed RGA bringing its frames to memory"
        } else {
            "no start-up test showed its decoder working"
        };
        parts.push(format!("Rockchip decodes nothing: {why}"));
    }
    if caps.rkmpp_dovi {
        parts.push("Dolby Vision's metadata from Rockchip's decoder".to_owned());
    }
    if caps.rga_turns {
        parts.push("turned pictures turned by RGA".to_owned());
    }
    parts.iter().map(|p| format!(", {p}")).collect()
}

/// What hides the chip from MPP, where it can't tell it
/// ([`Capabilities::rockchip_chip_hidden`]). Asked at every start, not kept
/// with the capabilities: it changes once one of the options is given, and
/// the cache's key doesn't.
fn chip_hidden_now(caps: &Capabilities) -> Option<ChipHidden> {
    caps.rockchip_chip_unknown.then(devices::rockchip_chip_hidden).flatten()
}

/// At every start, as long as Rockchip's MPP can't tell the chip
/// ([`Capabilities::rockchip_chip_unknown`]), what that costs and the fix.
fn warn_of_unknown_chip(caps: &Capabilities) {
    if let Some(cause) = caps.rockchip_chip_hidden {
        tracing::warn!("{}", unknown_chip_warning(cause));
    }
}

/// Rockchip's devices that Bosh may not open, said at every start where
/// FFmpeg has Rockchip's decoder: a test by hand as root opens them, and
/// nothing else would say why the CPU decodes
/// ([`devices::rockchip_devices_closed`]).
fn warn_of_closed_rockchip_devices(caps: &Capabilities) {
    if !caps.hwaccels.iter().any(|h| h == "rkmpp") {
        return;
    }
    for (device, why) in devices::rockchip_devices_closed() {
        tracing::warn!("{}", closed_device_warning(device, why));
    }
}

/// [`warn_of_closed_rockchip_devices`]' words for one device: what it
/// keeps from the chip, and how Bosh gets it.
fn closed_device_warning(device: &str, why: devices::Closed) -> String {
    const HELP: &str = "(deploy/docker/README.md, Hardware transcoding)";
    let (engine, lost) = if device == "/dev/rga" {
        ("RGA", "the CPU decodes video for Rockchip's encoder")
    } else {
        ("MPP", "nothing is decoded or encoded on the chip")
    };
    let fix = match why {
        devices::Closed::Group => {
            "give the user Bosh runs as its group; one in root's group needs a group of its own on the host"
        }
        // A group wouldn't help: the container's device rules refuse it
        // whoever opens it.
        devices::Closed::NotPassed => {
            "the container wasn't given it: pass it to the container (`devices:` in Compose, `--device` with docker \
             run)"
        }
    };
    format!("Bosh may not open {device}, Rockchip's {engine}, so {lost}: {fix} {HELP}")
}

/// [`Capabilities::rockchip_chip_unknown`]: FFmpeg has MPP, MPP can't read
/// the chip's name (`chip_hidden`), and HEVC failed its test for it. An MPP
/// that tells the chip some other way passes HEVC and isn't said to lack
/// it; one that fails H.264 too for another reason (its device's group not
/// joined) still has the chip hidden, which is said, so it's fixed with
/// the rest.
fn chip_unknown(caps: &Capabilities, chip_hidden: bool) -> bool {
    chip_hidden && caps.hwaccels.iter().any(|h| h == "rkmpp") && !caps.encoders.iter().any(|e| e.name == "hevc_rkmpp")
}

/// [`warn_of_unknown_chip`]'s words: the Docker option that is missing, by
/// what hides the chip, and the Compose add-on that has it.
fn unknown_chip_warning(cause: ChipHidden) -> String {
    let fix = match cause {
        // Docker's mask hides AppArmor's refusal too: naming both options
        // spares a host with AppArmor a second round.
        ChipHidden::Masked => {
            "The file is missing or empty, as where Docker hides it: give the container `security_opt: \
             systempaths=unconfined` (compose.rockchip.yaml; `--security-opt systempaths=unconfined` with docker \
             run), and `apparmor=unconfined` too on a host with AppArmor (compose.rockchip.apparmor.yaml)"
        }
        ChipHidden::Apparmor => {
            "The file is there but reading it is refused, as AppArmor's profile for Docker does: give the container \
             `security_opt: apparmor=unconfined` (compose.rockchip.apparmor.yaml; `--security-opt \
             apparmor=unconfined` with docker run)"
        }
        // AppArmor's option does nothing under SELinux: its label is what
        // refuses.
        ChipHidden::Selinux => {
            "The file is there but SELinux refuses reading it: give the container `security_opt: label=disable` \
             (`--security-opt label=disable` with docker run or podman run)"
        }
    };
    format!(
        "Rockchip's MPP can't read the device tree ({}), so it decodes and encodes H.264 but not HEVC, VP9 or AV1. \
         {fix}",
        devices::DEVICE_TREE_CHIP
    )
}

/// Whether `tonemapx` reshapes Dolby Vision profile 5: Pley's FFmpeg's
/// (version `…-pley`), which keeps one buffer for the metadata (its patch
/// 1003). jellyfin-ffmpeg's takes a new one at every frame and keeps them
/// all, some 240 MB an hour: it is told to leave the metadata unread, and
/// profile 5 goes to another tone mapper that reshapes it, else plays with
/// off colors, as with zimg's chain.
pub fn reshapes_on_the_cpu(caps: &Capabilities) -> bool {
    caps.tonemapx && caps.ffmpeg_version.as_deref().is_some_and(|v| v.ends_with("-pley"))
}

/// The tone mappers, best first, for the log: the CPU's by each filter it
/// tone maps with ([`crate::plan::CpuTonemap`]).
fn tonemapper_names(caps: &Capabilities) -> String {
    let own = [
        caps.qsv_tonemap.then_some(Tonemapper::QuickSync),
        caps.cuda_tonemap.then_some(Tonemapper::Cuda),
        caps.vt_tonemap.then_some(Tonemapper::Videotoolbox),
    ];
    let cpu = [
        (caps.tonemap_lut && caps.vt_tonemap).then_some(Tonemapper::TonemapLut),
        caps.tonemapx.then_some(Tonemapper::Tonemapx),
        Some(Tonemapper::Zscale),
    ];
    caps.tonemappers
        .iter()
        .flat_map(|t| if *t == Tonemapper::Zscale { cpu } else { [Some(*t), None, None] })
        .chain(own)
        .flatten()
        .map(|t| t.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

fn cache_key(ffmpeg: &Path, ffprobe: &Path) -> String {
    let stamp = |p: &Path| {
        std::fs::metadata(p)
            .map(|m| {
                let mtime =
                    m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
                format!("{}:{}:{}", p.display(), m.len(), mtime)
            })
            .unwrap_or_else(|_| format!("{}:missing", p.display()))
    };
    format!(
        "rev{DETECTION_REVISION}|{}|{}|{}|{}",
        env!("CARGO_PKG_VERSION"),
        stamp(ffmpeg),
        stamp(ffprobe),
        devices::stamp()
    )
}

fn read_cache(path: &Path, key: &str) -> Option<CacheFile> {
    let bytes = std::fs::read(path).ok()?;
    let file: CacheFile = serde_json::from_slice(&bytes).ok()?;
    (file.key == key && file.caps.ffmpeg_available).then_some(file)
}

struct Output {
    success: bool,
    text: String,
}

async fn run(program: &Path, args: &[&str], timeout: Duration) -> Option<Output> {
    let mut cmd = util::command(program);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let child = cmd.spawn().ok()?;
    let output = tokio::time::timeout(timeout, child.wait_with_output()).await.ok()?.ok()?;
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    Some(Output { success: output.status.success(), text })
}

/// What a failed test's FFmpeg said, for the log: its first line, which
/// is usually the cause, and its last two, or that it didn't finish. The
/// test folder (`dir`) is left out of it, and each line cut at 200
/// characters.
fn ffmpeg_said(output: Option<&Output>, dir: &Path) -> String {
    let Some(output) = output else { return "it didn't start or didn't finish in time".to_owned() };
    let dir = dir.to_string_lossy();
    let text = if dir.is_empty() { output.text.clone() } else { output.text.replace(&*dir, "…") };
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| l.char_indices().nth(200).map_or(l, |(i, _)| &l[..i]))
        .collect();
    match lines.as_slice() {
        [] => "FFmpeg said nothing".to_owned(),
        [first, .., before_last, last] if lines.len() > 4 => format!("{first} | … | {before_last} | {last}"),
        _ => lines.join(" | "),
    }
}

/// Encoder candidates in order of preference, with the extra arguments needed
/// to drive a test encode.
fn encoder_candidates() -> Vec<(&'static str, VideoCodec, HwAccel)> {
    let mut list = Vec::new();
    for (codec, prefix, sw) in [(VideoCodec::H264, "h264", "libx264"), (VideoCodec::Hevc, "hevc", "libx265")] {
        if cfg!(any(windows, target_os = "linux")) {
            list.push((leak(format!("{prefix}_nvenc")), codec, HwAccel::Nvenc));
            list.push((leak(format!("{prefix}_qsv")), codec, HwAccel::Qsv));
            list.push((leak(format!("{prefix}_amf")), codec, HwAccel::Amf));
        }
        if cfg!(target_os = "linux") {
            list.push((leak(format!("{prefix}_vaapi")), codec, HwAccel::Vaapi));
            list.push((leak(format!("{prefix}_rkmpp")), codec, HwAccel::Rkmpp));
        }
        if cfg!(target_os = "macos") {
            list.push((leak(format!("{prefix}_videotoolbox")), codec, HwAccel::Videotoolbox));
        }
        list.push((sw, codec, HwAccel::None));
    }
    list
}

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

/// What a start-up encode with an encoder of `accel` reads, before its own
/// options: `frames` frames of lavfi's `input`, in 10 bits for `main10`,
/// on the device of the encoder's GPU (uploaded to VAAPI's), as jobs give
/// it its frames.
fn encoder_input(accel: HwAccel, main10: bool, input: &str, frames: u32) -> Vec<String> {
    let mut args: Vec<&str> = vec!["-hide_banner", "-nostdin", "-loglevel", "error"];
    if accel == HwAccel::Vaapi {
        args.extend(["-vaapi_device", devices::vaapi_device()]);
    }
    // On Intel's GPU, as jobs encode.
    let qsv = crate::plan::qsv_vaapi_devices(devices::qsv_device());
    if accel == HwAccel::Qsv && crate::plan::QSV_ON_VAAPI {
        args.extend(qsv.iter().map(String::as_str));
    }
    let frames = frames.to_string();
    args.extend(["-f", "lavfi", "-i", input, "-frames:v", &frames]);
    match (accel, main10) {
        (HwAccel::Vaapi, false) => args.extend(["-vf", "format=nv12,hwupload"]),
        (HwAccel::Vaapi, true) => args.extend(["-vf", "format=p010,hwupload"]),
        (HwAccel::Rkmpp, _) => args.extend(["-pix_fmt", "nv12"]),
        (_, false) => args.extend(["-pix_fmt", "yuv420p"]),
        (_, true) => args.extend(["-pix_fmt", crate::plan::ten_bit_format(accel)]),
    }
    args.into_iter().map(str::to_owned).collect()
}

/// A test encode with `name`; `main10`: 10-bit HEVC (Main 10), as
/// transcodes that keep HDR encode it ([`crate::plan`]'s encoder arguments);
/// `low_power`: Quick Sync's low-power mode, which older Intel GPUs lack.
async fn test_encoder(ffmpeg: &Path, name: &str, accel: HwAccel, main10: bool, low_power: bool) -> bool {
    test_encoder_at(ffmpeg, name, accel, main10, low_power, (320, 240)).await
}

/// 4K, which Rockchip's encoders are tried at after their small test
/// passed ([`rkmpp_max_sizes`]).
const UHD: (u32, u32) = (3840, 2160);

/// 4K on its side, tried where 4K passed: a phone's portrait video.
const UHD_PORTRAIT: (u32, u32) = (2160, 3840);

/// 1080p, which those that don't encode 4K are tried at, in landscape and
/// portrait.
const FULL_HD: [(u32, u32); 2] = [(1920, 1080), (1080, 1920)];

/// The sizes Rockchip's encoder `name` encodes frames within, which its
/// SoC sets (RK3568's stop at 1080p, RK3588's go past 4K), when it doesn't
/// encode 4K each way round: 4K in landscape with portrait up to 1080p
/// where 4K on its side fails, else 1080p in landscape and in portrait
/// where each passes, else the small test's (#306). A job's output that
/// fits none is encoded in software, rather than fail on the GPU twice
/// first.
///
/// A size failing is tried again before it's given up (4K only where
/// 1080p passed, as a chip that stops at 1080p fails it every time): the
/// capabilities are kept until FFmpeg or the devices change, and a test
/// failing once (MPP short of memory at boot, the other tests running
/// alongside) would leave large output to the CPU until then.
async fn rkmpp_max_sizes(ffmpeg: &Path, name: &str) -> Vec<(u32, u32)> {
    let test = |size| test_encoder_at(ffmpeg, name, HwAccel::Rkmpp, false, false, size);
    // A size failing once may be MPP short of memory: tried again.
    let passes = async |size| test(size).await || test(size).await;
    let mut sizes = Vec::new();
    let mut uhd = test(UHD).await;
    if !uhd {
        for size in FULL_HD {
            if passes(size).await {
                sizes.push(size);
            }
        }
        uhd = sizes.first() == Some(&FULL_HD[0]) && test(UHD).await;
    }
    if uhd {
        if passes(UHD_PORTRAIT).await {
            return Vec::new();
        }
        // 1080p on its side, unless it was tried already.
        let portrait = if sizes.is_empty() { passes(FULL_HD[1]).await } else { sizes.contains(&FULL_HD[1]) };
        return [UHD].into_iter().chain(portrait.then_some(FULL_HD[1])).collect();
    }
    if sizes.is_empty() {
        sizes.push((320, 240));
    }
    sizes
}

/// [`test_encoder`] at `size`, width by height.
async fn test_encoder_at(
    ffmpeg: &Path,
    name: &str,
    accel: HwAccel,
    main10: bool,
    low_power: bool,
    size: (u32, u32),
) -> bool {
    let source = format!("color=black:s={}x{}:r=25:d=0.2", size.0, size.1);
    let input = encoder_input(accel, main10, &source, 3);
    let mut args: Vec<&str> = input.iter().map(String::as_str).collect();
    args.extend(["-c:v", name]);
    if low_power {
        args.extend(crate::plan::QSV_LOW_POWER);
    }
    // Rate control as jobs ask for it: Quick Sync's H.264 in low power
    // without bitrate control per macroblock (see `plan::QSV_VBR`).
    match accel {
        HwAccel::Qsv if low_power && !main10 && name.starts_with("h264") => {
            args.extend(["-b:v", "1000k", "-maxrate", "1000001"]);
        }
        HwAccel::Qsv => args.extend(crate::plan::QSV_VBR.iter().chain(&["-b:v", "1000k", "-maxrate", "1000001"])),
        HwAccel::Vaapi => args.extend(crate::plan::VAAPI_VBR.iter().chain(&["-b:v", "1000k", "-maxrate", "1000k"])),
        HwAccel::Rkmpp => {
            args.extend(crate::plan::RKMPP_VBR.iter().chain(&["-b:v", "1000k", "-maxrate", "1000k"]));
            args.extend(crate::plan::RKMPP_IN_ORDER);
        }
        _ => {}
    }
    if main10 {
        args.extend(["-profile:v", "main10"]);
        // libx265 would write a source's Dolby Vision metadata, which
        // transcodes leave out (FFmpeg 7.1 and later have the option).
        if accel == HwAccel::None {
            args.extend(["-dolbyvision", "0"]);
        }
    }
    if accel == HwAccel::Rkmpp {
        // Into both of the jobs' segment formats, each process's keyframes
        // forced: Rockchip's encoder writes its parameter sets with each
        // keyframe for MPEG-TS, and once, as fMP4's init segment, for fMP4.
        args.extend(["-force_key_frames", "expr:gte(t,n_forced*0.04)"]);
        let fmp4 = [args.as_slice(), &["-f", "mp4", "-movflags", crate::plan::FMP4_MOVFLAGS, "-"]].concat();
        args.extend(["-f", "mpegts", "-"]);
        return passes(ffmpeg, &args).await && passes(ffmpeg, &fmp4).await;
    }
    args.extend(["-f", "null", "-"]);
    passes(ffmpeg, &args).await
}

/// The frame rate of [`measure_reorder`]'s frames.
const REORDER_TEST_RATE: f64 = 25.0;

/// The most frames [`measure_reorder`] believes an encoder holds back:
/// x264's and x265's deepest B-frame pyramids hold back fewer.
const MAX_REORDER_FRAMES: f64 = 8.0;

/// How many frames the encoder that `options` set up (as jobs give them,
/// `-c:v` first) shows a keyframe after it decodes it, with its frames on
/// the device of `accel`: ten frames of a moving picture, a keyframe forced
/// at the start and halfway, as segments force them, timed by FFmpeg's
/// `framecrc`. The segment muxer cuts where a keyframe comes in decoding
/// order, which is where a process restarted there starts its sound
/// ([`crate::plan`]'s reorder delay). `None` where the encode fails, or
/// its times make no sense.
async fn measure_reorder(ffmpeg: &Path, accel: HwAccel, options: &[String]) -> Option<u8> {
    let mut args = encoder_input(accel, false, &format!("testsrc2=s=320x240:r={REORDER_TEST_RATE}"), 10);
    args.extend(options.iter().cloned());
    args.extend(["-force_key_frames", "expr:gte(t,n_forced*0.2)", "-f", "framecrc", "-"].map(String::from));
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = run(ffmpeg, &refs, Duration::from_secs(30)).await.filter(|out| out.success)?;
    reorder_frames(&out.text, REORDER_TEST_RATE)
}

/// The most frames a keyframe of a `framecrc` listing of video at `fps`
/// frames a second is shown after it is decoded. `None` without a time
/// base or a keyframe, where a packet has no time or is decoded after it
/// is shown, and past [`MAX_REORDER_FRAMES`].
fn reorder_frames(listing: &str, fps: f64) -> Option<u8> {
    let mut base = None;
    let mut most = None::<f64>;
    for line in listing.lines().map(str::trim) {
        if let Some((num, den)) = time_base(line) {
            base = Some((num as f64, den as f64));
            continue;
        }
        // The stream, decoding and presentation times, duration, size and
        // checksum; then the flags.
        let fields: Vec<&str> = line.split(',').map(str::trim).collect();
        let ["0", dts, pts, _, _, _, ref rest @ ..] = fields[..] else { continue };
        let (Ok(dts), Ok(pts)) = (dts.parse::<i64>(), pts.parse::<i64>()) else { continue };
        // FFmpeg writes no time as the least number there is.
        if dts == i64::MIN || pts == i64::MIN || dts > pts {
            return None;
        }
        if !is_key(rest.iter().copied())? {
            continue;
        }
        let (num, den) = base?;
        let frames = pts.checked_sub(dts)? as f64 * num / den * fps;
        most = Some(most.map_or(frames, |most| most.max(frames)));
    }
    let frames = most?.round();
    (frames <= MAX_REORDER_FRAMES).then_some(frames as u8)
}

/// Whether `filter` (`h264_metadata`, `hevc_metadata`) writes a sample
/// aspect ratio into the stream of Rockchip's encoder `name`, as jobs have
/// it written ([`crate::plan::VideoOut::rkmpp_sample_aspect`]): in both
/// segment formats, each frame a forced keyframe.
async fn test_rkmpp_sample_aspect(ffmpeg: &Path, name: &str, filter: &str) -> bool {
    let bsf = format!("{filter}=sample_aspect_ratio=64/45");
    let mut args = vec!["-hide_banner", "-nostdin", "-loglevel", "error", "-f", "lavfi", "-i"];
    args.extend(["color=black:s=320x240:r=25:d=0.2", "-frames:v", "3", "-pix_fmt", "nv12", "-c:v", name]);
    args.extend(crate::plan::RKMPP_VBR);
    args.extend(["-b:v", "1000k", "-maxrate", "1000k"]);
    args.extend(crate::plan::RKMPP_IN_ORDER);
    args.extend(["-force_key_frames", "expr:gte(t,n_forced*0.04)", "-bsf:v", &bsf]);
    let fmp4 = [args.as_slice(), &["-f", "mp4", "-movflags", crate::plan::FMP4_MOVFLAGS, "-"]].concat();
    args.extend(["-f", "mpegts", "-"]);
    passes(ffmpeg, &args).await && passes(ffmpeg, &fmp4).await
}

async fn passes(ffmpeg: &Path, args: &[&str]) -> bool {
    matches!(run(ffmpeg, args, Duration::from_secs(30)).await, Some(Output { success: true, .. }))
}

const HDR_TAGS: &str = "setparams=color_trc=smpte2084:color_primaries=bt2020:colorspace=bt2020nc";

/// Frames without color properties, as Dolby Vision profile 5's come:
/// what tone maps them goes by their metadata, or fails.
const UNTAGGED: &str = "setparams=color_trc=unknown:color_primaries=unknown:colorspace=unknown";

/// The tone mappers' start-up tests, on HDR-tagged frames.
fn libplacebo_test_graph() -> String {
    format!(
        "{HDR_TAGS},libplacebo=w=160:h=120:format=yuv420p:colorspace=bt709:color_primaries=bt709:color_trc=bt709:{}:{}",
        crate::plan::PLACEBO_CURVE,
        crate::plan::PLACEBO_STATIC_PEAK
    )
}

/// Whether `tonemapx` (Pley's FFmpeg, jellyfin-ffmpeg) tone maps as
/// transcodes run it, from planar frames and from P010: it picks its loops
/// by what the CPU has (AVX2, SSE 4.2 or none, NEON on ARM), and a build
/// whose own don't run here fails here rather than in a job.
async fn test_tonemapx(ffmpeg: &Path) -> bool {
    let planar = format!("{HDR_TAGS},format=yuv420p10le,{}", crate::plan::tonemapx(Some(4000), false, false));
    let p010 = format!("{HDR_TAGS},format=p010le,{}", crate::plan::tonemapx(None, false, true));
    let (planar, p010) = tokio::join!(test_filter(ffmpeg, &[], &planar), test_filter(ffmpeg, &[], &p010));
    planar && p010
}

/// Whether Pley's FFmpeg's `tonemap_lut` tone maps as transcodes run it:
/// from planar frames at their size, and from P010 into NV12, scaled.
async fn test_tonemap_lut(ffmpeg: &Path) -> bool {
    let planar = format!("{HDR_TAGS},format=yuv420p10le,{}", crate::plan::tonemap_lut(None, false));
    let p010 = format!("{HDR_TAGS},format=p010le,{}", crate::plan::tonemap_lut(Some((80, 60)), true));
    let (planar, p010) = tokio::join!(test_filter(ffmpeg, &[], &planar), test_filter(ffmpeg, &[], &p010));
    planar && p010
}

fn opencl_test_graph() -> String {
    format!(
        "{HDR_TAGS},format=p010,hwupload,tonemap_opencl=tonemap=hable:desat=0:t=bt709:m=bt709:p=bt709:format=nv12,hwdownload,format=nv12"
    )
}

/// Whether a tone mapper's frames reach a VAAPI encoder as transcodes hand
/// them over: the mapper's device (`vulkan=vk`, `opencl=ocl`, named `name`)
/// made from VAAPI's, the frames uploaded back to VAAPI's at the end
/// ([`crate::plan::VAAPI_UPLOAD`]). A plain `hwupload` there would upload
/// to the mapper's device, which the encoder can't take.
async fn test_vaapi_chain(ffmpeg: &Path, device: &str, name: &str, graph: &str) -> bool {
    let vf = format!("{graph},format=nv12,{}", crate::plan::VAAPI_UPLOAD);
    let mut args: Vec<String> = ["-hide_banner", "-nostdin", "-loglevel", "error"].map(String::from).to_vec();
    args.extend(crate::plan::vaapi_filter_devices(device, devices::vaapi_device()));
    args.extend(
        [
            "-filter_hw_device",
            name,
            "-f",
            "lavfi",
            "-i",
            "color=gray:s=320x240:r=25:d=0.2",
            "-vf",
            &vf,
            "-frames:v",
            "3",
        ]
        .map(String::from),
    );
    args.extend(["-c:v", "h264_vaapi", "-f", "null", "-"].map(String::from));
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    matches!(run(ffmpeg, &refs, Duration::from_secs(30)).await, Some(Output { success: true, .. }))
}

/// Whether FFmpeg's Vulkan device is a GPU, as far as it says: Mesa's
/// llvmpipe (in every Mesa install, and in the Docker image) is Vulkan on
/// the CPU.
async fn vulkan_on_gpu(ffmpeg: &Path) -> bool {
    let args = [
        "-hide_banner",
        "-nostdin",
        "-loglevel",
        "verbose",
        "-init_hw_device",
        "vulkan=vk",
        "-f",
        "lavfi",
        "-i",
        "nullsrc=s=16x16:d=0.04",
        "-frames:v",
        "1",
        "-f",
        "null",
        "-",
    ];
    run(ffmpeg, &args, Duration::from_secs(30)).await.is_none_or(|out| !software_vulkan(&out.text))
}

/// FFmpeg's verbose log choosing a CPU device: "Device 0 selected: llvmpipe
/// (LLVM 19.1.7, 256 bits) (software) (0x0)".
fn software_vulkan(log: &str) -> bool {
    log.lines().any(|line| line.contains(" selected: ") && line.contains("(software)"))
}

/// Whether AMF encodes frames FFmpeg uploads to the AMD GPU (Direct3D 11),
/// as transcodes that filter in memory send them ([`crate::plan`]).
async fn test_amf_upload(ffmpeg: &Path) -> bool {
    let args = [
        "-hide_banner",
        "-nostdin",
        "-loglevel",
        "error",
        "-init_hw_device",
        crate::plan::AMF_D3D11_DEVICE,
        "-filter_hw_device",
        "dx",
        "-f",
        "lavfi",
        "-i",
        "color=black:s=320x240:r=25:d=0.2",
        "-frames:v",
        "3",
        "-vf",
        "format=nv12,hwupload",
        "-c:v",
        "h264_amf",
        "-f",
        "null",
        "-",
    ];
    matches!(run(ffmpeg, &args, Duration::from_secs(30)).await, Some(Output { success: true, .. }))
}

/// How long measuring libplacebo may take at most: the server waits two
/// minutes for the transcoder to start.
const TONEMAP_MEASURE_BUDGET: Duration = Duration::from_secs(20);

/// libplacebo's speed at each quality ([`TonemapSpeed`]): synthetic 4K PQ
/// frames from memory tone mapped to 4K SDR and back, as transcodes without
/// Vulkan decoding do, timed over 6 and 42 frames so that FFmpeg's and
/// Vulkan's start drop out (fewer frames gave speeds 40 % apart from one run
/// to the next). Measured alone, after the other tests, the cheapest quality
/// first: where a slow GPU runs out of time, the qualities left unmeasured
/// are never taken.
async fn measure_tonemap_speed(ffmpeg: &Path) -> Option<TonemapSpeed> {
    let time = |quality: TonemapQuality, frames: u32| async move {
        let vf = format!(
            "{HDR_TAGS},libplacebo=w=3840:h=2160:format=nv12:colorspace=bt709:color_primaries=bt709:color_trc=bt709:range=tv:{}:{}{}",
            crate::plan::PLACEBO_CURVE,
            crate::plan::PLACEBO_STATIC_PEAK,
            crate::plan::placebo_quality_options(quality, (3840, 2160), (3840, 2160), true)
        );
        let frames = frames.to_string();
        let args = [
            "-hide_banner",
            "-nostdin",
            "-loglevel",
            "error",
            "-init_hw_device",
            "vulkan=vk",
            "-filter_hw_device",
            "vk",
            "-f",
            "lavfi",
            "-i",
            "color=gray:s=3840x2160:r=24,format=p010le",
            "-vf",
            &vf,
            "-frames:v",
            &frames,
            "-f",
            "null",
            "-",
        ];
        let started = Instant::now();
        let ok = matches!(run(ffmpeg, &args, Duration::from_secs(60)).await, Some(Output { success: true, .. }));
        ok.then(|| started.elapsed().as_secs_f64())
    };
    let started = Instant::now();
    // The first libplacebo process starts slower than the rest (Vulkan's
    // and the driver's first start, shaders compiled): timed, its 6 frames
    // took as long as 42 after it, and `fast` read 720 frames a second on an
    // Iris Xe that makes 150. It warms up untimed.
    let _ = time(TonemapQuality::Fast, 6).await;
    let mut speed = TonemapSpeed::default();
    // The qualities whose runs finished, though maybe too fast to time.
    let (mut fast_ran, mut balanced_ran) = (false, false);
    for quality in [TonemapQuality::Fast, TonemapQuality::Balanced, TonemapQuality::High] {
        // Twice where the time allows, the faster short and the faster long
        // run counting, each on its own: other work on the GPU (seek
        // previews being made, say) and a process's start only ever slow a
        // run down. Measured alone, balanced read 37 frames a second beside a
        // library's seek previews against 53 to 56 without. Pairing the runs
        // instead, a slow short run read as a fast quality: `high` at 172
        // and 283 frames a second where it makes 52.
        let (mut short, mut long) = (f64::INFINITY, f64::INFINITY);
        for attempt in 0..2 {
            let limit = if attempt == 0 { TONEMAP_MEASURE_BUDGET } else { TONEMAP_MEASURE_BUDGET * 3 / 4 };
            if started.elapsed() > limit {
                break;
            }
            if let (Some(s), Some(l)) = (time(quality, 6).await, time(quality, 42).await) {
                (short, long) = (short.min(s), long.min(l));
            }
        }
        let ran = short.is_finite() && long.is_finite();
        match quality {
            TonemapQuality::Fast => fast_ran = ran,
            TonemapQuality::Balanced => balanced_ran = ran,
            TonemapQuality::High => {}
        }
        if let Some(fps) = frames_a_second(short, long) {
            let measured = match quality {
                TonemapQuality::Fast => &mut speed.fast,
                TonemapQuality::Balanced => &mut speed.balanced,
                TonemapQuality::High => &mut speed.high,
            };
            *measured = fps;
        }
    }
    // Each quality does less than the one above it: one that read slower was
    // slowed by something else (`fast` read 51 frames a second where
    // `balanced` read 97, the first runs of a start on an Iris Xe). One that
    // ran but measured nothing (too fast to time) is as fast as the one
    // above; one whose runs failed, or that the time left no room for, stays
    // unmeasured and is never used.
    speed.balanced = clamp_to_dearer(speed.balanced, speed.high, balanced_ran);
    speed.fast = clamp_to_dearer(speed.fast, speed.balanced, fast_ran);
    (speed.fast > 0.0 || speed.balanced > 0.0 || speed.high > 0.0).then_some(speed)
}

/// A quality's speed, at least that of the dearer one above it where its
/// own runs finished (`ran`); unmeasured otherwise.
fn clamp_to_dearer(measured: f64, dearer: f64, ran: bool) -> f64 {
    if ran { measured.max(dearer) } else { measured }
}

/// The frames a second the 36 frames between a 6-frame run of `short`
/// seconds and a 42-frame one of `long` show; none where the long run was
/// no slower than the short one, which measured nothing.
fn frames_a_second(short: f64, long: f64) -> Option<f64> {
    (short.is_finite() && long.is_finite() && long > short + 0.05).then(|| 36.0 / (long - short))
}

async fn test_filter(ffmpeg: &Path, pre: &[&str], vf: &str) -> bool {
    let mut args: Vec<&str> = vec!["-hide_banner", "-nostdin", "-loglevel", "error"];
    args.extend_from_slice(pre);
    args.extend([
        "-f",
        "lavfi",
        "-i",
        "color=gray:s=320x240:r=25:d=0.1",
        "-vf",
        vf,
        "-frames:v",
        "1",
        "-f",
        "null",
        "-",
    ]);
    matches!(run(ffmpeg, &args, Duration::from_secs(30)).await, Some(Output { success: true, .. }))
}

/// Determine whether `-segment_times` are relative to the first packet. A 6 s
/// source is cut from 2 s with a single split at 2.5: relative semantics end
/// the first segment around 5 s, absolute semantics around 3 s.
async fn test_segment_semantics(ffmpeg: &Path) -> bool {
    let dir = std::env::temp_dir().join(format!("bosh-selftest-{}", uuid::Uuid::new_v4().simple()));
    if std::fs::create_dir_all(&dir).is_err() {
        return true;
    }
    let pattern = dir.join("%d.ts");
    let pattern = pattern.to_string_lossy();
    let args = [
        "-hide_banner",
        "-nostdin",
        "-loglevel",
        "error",
        "-ss",
        "2",
        "-f",
        "lavfi",
        "-i",
        "testsrc=size=64x64:rate=10:duration=6",
        "-output_ts_offset",
        "2",
        "-c:v",
        "mpeg2video",
        "-g",
        "1000",
        "-force_key_frames",
        "expr:gte(t,n_forced*1)",
        "-f",
        "segment",
        "-segment_format",
        "mpegts",
        "-segment_times",
        "2.5",
        "-segment_list",
        "pipe:1",
        "-segment_list_type",
        "csv",
        &pattern,
    ];
    let result = run(ffmpeg, &args, Duration::from_secs(30)).await;
    let _ = std::fs::remove_dir_all(&dir);
    let Some(out) = result.filter(|o| o.success) else {
        tracing::warn!("segment muxer self-test failed; assuming relative segment times");
        return true;
    };
    let first_end = out
        .text
        .lines()
        .find(|l| crate::job::parse_list_line(l) == Some(0))
        .and_then(|l| l.split(',').nth(2))
        .and_then(|v| v.trim().parse::<f64>().ok());
    match first_end {
        Some(end) => end > 4.0,
        None => true,
    }
}

async fn detect_capabilities(ffmpeg: &Path, ffprobe: &Path) -> (Capabilities, bool) {
    let mut caps = Capabilities {
        ffmpeg_path: ffmpeg.display().to_string(),
        ffprobe_path: ffprobe.display().to_string(),
        ..Default::default()
    };
    let timeout = Duration::from_secs(30);
    let (version, probe, encoders, hwaccels, filters, muxers, bsfs, placebo_help, opencl_help, noise_help) = tokio::join!(
        run(ffmpeg, &["-hide_banner", "-version"], timeout),
        run(ffprobe, &["-hide_banner", "-version"], timeout),
        run(ffmpeg, &["-hide_banner", "-encoders"], timeout),
        run(ffmpeg, &["-hide_banner", "-hwaccels"], timeout),
        run(ffmpeg, &["-hide_banner", "-filters"], timeout),
        run(ffmpeg, &["-hide_banner", "-muxers"], timeout),
        run(ffmpeg, &["-hide_banner", "-bsfs"], timeout),
        run(ffmpeg, &["-hide_banner", "-h", "filter=libplacebo"], timeout),
        run(ffmpeg, &["-hide_banner", "-h", "filter=tonemap_opencl"], timeout),
        run(ffmpeg, &["-hide_banner", "-h", "bsf=noise"], timeout),
    );
    let Some(version) = version.filter(|o| o.success) else {
        return (caps, true);
    };
    caps.ffmpeg_available = true;
    caps.ffprobe_available = probe.is_some_and(|o| o.success);
    caps.ffmpeg_version = version
        .text
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("ffmpeg version "))
        .and_then(|rest| rest.split_whitespace().next())
        .map(str::to_owned);

    let encoder_names = second_column(encoders.map(|o| o.text).unwrap_or_default());
    let filter_names = second_column(filters.map(|o| o.text).unwrap_or_default());
    caps.chromaprint = second_column(muxers.map(|o| o.text).unwrap_or_default()).contains("chromaprint");
    // `-bsfs` lists one name a line.
    let has_bsf = |name: &str| bsfs.as_ref().is_some_and(|o| o.text.lines().any(|l| l.trim() == name));
    caps.h264_metadata = has_bsf("h264_metadata");
    caps.hevc_metadata = has_bsf("hevc_metadata");
    caps.hwaccels = hwaccels
        .map(|o| o.text)
        .unwrap_or_default()
        .lines()
        .skip_while(|l| !l.starts_with("Hardware acceleration methods"))
        .skip(1)
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect();

    // Run the (slow) test encodes concurrently, a few at a time.
    let limiter = Arc::new(Semaphore::new(6));
    let candidates: Vec<_> =
        encoder_candidates().into_iter().filter(|(name, ..)| encoder_names.contains(*name)).collect();
    let encoder_tests = futures::future::join_all(candidates.iter().map(|(name, codec, accel)| {
        let limiter = limiter.clone();
        async move {
            let _permit = limiter.acquire().await.ok();
            let ok = test_encoder(ffmpeg, name, *accel, false, false).await;
            // Rockchip's encoders take 8 bits only: FFmpeg would convert a
            // test's 10-bit frames for them, and the test pass in 8 bits.
            let main10 = ok
                && *codec == VideoCodec::Hevc
                && *accel != HwAccel::Rkmpp
                && test_encoder(ffmpeg, name, *accel, true, false).await;
            // Low power where every mode jobs use passes in it, Main 10 included.
            let low_power = ok
                && *accel == HwAccel::Qsv
                && test_encoder(ffmpeg, name, *accel, false, true).await
                && (!main10 || test_encoder(ffmpeg, name, *accel, true, true).await);
            let max_sizes =
                if ok && *accel == HwAccel::Rkmpp { rkmpp_max_sizes(ffmpeg, name).await } else { Vec::new() };
            let info = EncoderInfo {
                name: (*name).to_owned(),
                codec: *codec,
                hardware: *accel != HwAccel::None,
                accel: *accel,
                main10,
                low_power,
                max_sizes,
                reorder_frames: None,
            };
            // The frames a hardware encoder holds back, which its driver
            // decides, with the options jobs give it (low power included);
            // the software encoders' are known.
            let reorder_frames = if ok && info.hardware {
                let options = crate::plan::encoder_options(&info, *codec, 1000, None, "veryfast", false);
                let frames = measure_reorder(ffmpeg, *accel, &options).await;
                if frames.is_none() {
                    tracing::debug!("{name}'s reorder delay couldn't be measured: counted as none");
                }
                frames
            } else {
                None
            };
            (EncoderInfo { reorder_frames, ..info }, ok)
        }
    }));

    let has = |f: &str| filter_names.contains(f);
    // Whether libplacebo works, and on a GPU.
    let libplacebo_test = async {
        if !has("libplacebo") {
            return (false, false);
        }
        let vf = libplacebo_test_graph();
        tokio::join!(
            test_filter(ffmpeg, &["-init_hw_device", "vulkan=vk", "-filter_hw_device", "vk"], &vf),
            vulkan_on_gpu(ffmpeg)
        )
    };
    let opencl_test = async {
        if !has("tonemap_opencl") {
            return false;
        }
        test_filter(ffmpeg, &["-init_hw_device", "opencl=ocl", "-filter_hw_device", "ocl"], &opencl_test_graph()).await
    };
    let zscale_test = async {
        if !(has("zscale") && has("tonemap")) {
            return false;
        }
        let vf = format!("{HDR_TAGS},{}", crate::plan::ZSCALE_TONEMAP);
        test_filter(ffmpeg, &[], &vf).await
    };
    let tonemapx_test = async { has("tonemapx") && test_tonemapx(ffmpeg).await };
    let tonemap_lut_test = async { has("tonemap_lut") && test_tonemap_lut(ffmpeg).await };
    // Whether -readrate works, and -readrate_catchup with it (FFmpeg 8).
    let readrate_test = async {
        let reads = |catchup: &'static [&'static str]| {
            let mut args = vec!["-hide_banner", "-nostdin", "-loglevel", "error", "-readrate", "50"];
            args.extend_from_slice(catchup);
            args.extend_from_slice(&[
                "-readrate_initial_burst",
                "1",
                "-f",
                "lavfi",
                "-i",
                "color=black:s=64x64:r=25:d=0.1",
                "-frames:v",
                "1",
                "-f",
                "null",
                "-",
            ]);
            async move { matches!(run(ffmpeg, &args, timeout).await, Some(Output { success: true, .. })) }
        };
        let readrate = reads(&[]).await;
        (readrate, readrate && reads(&["-readrate_catchup", "60"]).await)
    };
    let amf_upload_test = async {
        cfg!(windows) && encoder_names.contains("h264_amf") && hwaccel_listed(&caps, "d3d11va") && {
            test_amf_upload(ffmpeg).await
        }
    };

    let (
        encoder_results,
        (libplacebo, libplacebo_on_gpu),
        opencl,
        (zscale, tonemapx, tonemap_lut),
        (readrate, catchup),
        relative,
        amf_upload,
    ) = tokio::join!(
        encoder_tests,
        libplacebo_test,
        opencl_test,
        async { tokio::join!(zscale_test, tonemapx_test, tonemap_lut_test) },
        readrate_test,
        test_segment_semantics(ffmpeg),
        amf_upload_test,
    );

    // Hardware encoders first (in candidate order), then software.
    let working: Vec<EncoderInfo> = encoder_results.into_iter().filter(|(_, ok)| *ok).map(|(e, _)| e).collect();
    caps.encoders =
        working.iter().filter(|e| e.hardware).cloned().chain(working.iter().filter(|e| !e.hardware).cloned()).collect();
    caps.hdr_transcode = caps.encoders.iter().any(|e| e.main10);
    caps.rockchip_chip_unknown = chip_unknown(&caps, devices::rockchip_chip_hidden().is_some());

    // Rockchip's encoders write no sample aspect ratio: FFmpeg's metadata
    // filters write it after them, where they rewrote their stream here.
    // Other computers keep what FFmpeg lists.
    let rkmpp = |name: &str| caps.encoders.iter().any(|e| e.name == name);
    let (try_h264, try_hevc) = (caps.h264_metadata && rkmpp("h264_rkmpp"), caps.hevc_metadata && rkmpp("hevc_rkmpp"));
    let (h264_writes, hevc_writes) = tokio::join!(
        async { !try_h264 || test_rkmpp_sample_aspect(ffmpeg, "h264_rkmpp", "h264_metadata").await },
        async { !try_hevc || test_rkmpp_sample_aspect(ffmpeg, "hevc_rkmpp", "hevc_metadata").await },
    );
    caps.h264_metadata &= h264_writes;
    caps.hevc_metadata &= hevc_writes;

    // libplacebo on a CPU's Vulkan (Mesa's llvmpipe) tone maps several
    // times slower than the CPU's tone mappers: it comes last then, for
    // Dolby Vision profile 5 where nothing else reshapes it.
    let mappers = if libplacebo_on_gpu {
        [(libplacebo, Tonemapper::Libplacebo), (opencl, Tonemapper::Opencl), (zscale, Tonemapper::Zscale)]
    } else {
        [(opencl, Tonemapper::Opencl), (zscale, Tonemapper::Zscale), (libplacebo, Tonemapper::Libplacebo)]
    };
    for (ok, mapper) in mappers {
        if ok {
            caps.tonemappers.push(mapper);
        }
    }
    // In place of zimg's chain, which still makes what they don't
    // (`CpuTonemap::of`).
    caps.tonemapx = zscale && tonemapx;
    caps.tonemap_lut = zscale && tonemap_lut;
    caps.dolby_vision = libplacebo || reshapes_on_the_cpu(&caps);
    caps.placebo_software = libplacebo && !libplacebo_on_gpu;
    // FFmpeg 7.1 (Debian 13's) has no `shader_cache`, and a graph naming
    // it fails: the tests above leave it out, so they can't tell.
    caps.placebo_shader_cache =
        libplacebo && placebo_help.as_ref().is_some_and(|o| lists_option(&o.text, "shader_cache"));
    // Pley's FFmpeg (patch 1002): a peak for HDR10 that says none.
    caps.placebo_fallback_peak =
        libplacebo && placebo_help.as_ref().is_some_and(|o| lists_option(&o.text, "fallback_peak"));
    // jellyfin-ffmpeg's tonemap_opencl (Pley's FFmpeg carries it) lists
    // BT.2390 among its curves; FFmpeg's own doesn't.
    caps.opencl_bt2390 = opencl_help.is_some_and(|o| lists_option(&o.text, "bt2390"));
    caps.subtitle_burn_image = has("overlay");
    caps.subtitle_burn_text = has("subtitles");
    caps.readrate = readrate;
    caps.readrate_catchup = catchup;
    // The `noise` filter's `drop` expression (FFmpeg 5.1), which copied
    // sound read apart from the video is cut with.
    caps.noise_drop = noise_help.is_some_and(|o| lists_option(&o.text, "-drop"));
    caps.amf_upload = amf_upload && caps.encoders.iter().any(|e| e.name == "h264_amf");

    // The GPU tone mappers whose frames reach VAAPI's encoder (Linux).
    if caps.encoders.iter().any(|e| e.name == "h264_vaapi") {
        let (placebo, ocl) = tokio::join!(
            async { libplacebo && test_vaapi_chain(ffmpeg, "vulkan=vk", "vk", &libplacebo_test_graph()).await },
            async { opencl && test_vaapi_chain(ffmpeg, "opencl=ocl", "ocl", &opencl_test_graph()).await },
        );
        caps.vaapi_tonemappers = caps
            .tonemappers
            .iter()
            .copied()
            .filter(|m| match m {
                Tonemapper::Libplacebo => placebo,
                Tonemapper::Opencl => ocl,
                Tonemapper::Zscale => true,
                Tonemapper::Tonemapx
                | Tonemapper::TonemapLut
                | Tonemapper::QuickSync
                | Tonemapper::Cuda
                | Tonemapper::Videotoolbox => false,
            })
            .collect();
    }

    caps.scale_rkrga = filter_names.contains("scale_rkrga");
    let gpu = detect_gpu_pipelines(ffmpeg, &encoder_names, &filter_names, &caps, libplacebo && libplacebo_on_gpu).await;
    caps.vulkan_decode = gpu.vulkan_decode;
    caps.vaapi_vulkan_decode = gpu.vaapi_vulkan_decode;
    caps.vulkan_encode = gpu.vulkan_encode;
    caps.gpu_pipelines = gpu.pipelines;
    caps.qsv_tonemap = gpu.qsv_tonemap;
    caps.qsv_overlay = gpu.qsv_overlay;
    caps.cuda_tonemap = gpu.cuda_tonemap;
    caps.cuda_overlay = gpu.cuda_overlay;
    caps.cuda_subtitles = gpu.cuda_subtitles;
    caps.vt_tonemap = gpu.vt_tonemap;
    caps.vt_overlay = gpu.vt_overlay;
    caps.vt_subtitles = gpu.vt_subtitles;
    caps.qsv_opencl_dovi = gpu.qsv_opencl_dovi;
    caps.qsv_opencl_hdr10 = gpu.qsv_opencl_hdr10;
    caps.rkmpp_dovi = gpu.rkmpp_dovi;
    caps.rga_turns = gpu.rga_turns;
    if libplacebo && libplacebo_on_gpu {
        caps.tonemap_speed = measure_tonemap_speed(ffmpeg).await;
    }
    (caps, relative)
}

fn hwaccel_listed(caps: &Capabilities, name: &str) -> bool {
    caps.hwaccels.iter().any(|h| h == name)
}

#[derive(Default)]
struct GpuDetection {
    vulkan_decode: Vec<String>,
    vaapi_vulkan_decode: Vec<String>,
    vulkan_encode: bool,
    pipelines: Vec<GpuPipeline>,
    qsv_tonemap: bool,
    qsv_overlay: bool,
    qsv_opencl_dovi: bool,
    qsv_opencl_hdr10: bool,
    cuda_tonemap: bool,
    cuda_overlay: bool,
    cuda_subtitles: bool,
    vt_tonemap: bool,
    vt_overlay: bool,
    vt_subtitles: bool,
    rkmpp_dovi: bool,
    rga_turns: bool,
}

/// The test clips' size on a Rockchip board, and the size its tests scale
/// them to: 720p made 360p, as jobs ask of MPP's decoder, RGA and MPP's
/// encoder, rather than the others' 320x240 made 160x120, which none does.
const RK_CLIP_SIZE: &str = "1280x720";
const RK_TEST_SIZE: (i64, i64) = (640, 360);

/// GPU tests run at once at start-up, and how long each may take.
const AT_ONCE: u32 = 6;
const TEST_TIMEOUT: Duration = Duration::from_secs(30);

/// A Rockchip start-up test that fails is tried once more alone, nothing
/// else running, and what FFmpeg said is logged where it fails again: what
/// these pass decides whether jobs decode a codec on the chip or on the
/// CPU, which can't keep up with 4K HDR, and nothing else would say why.
/// Not one that didn't finish: tried alone, each that hangs would hold the
/// start up for its whole timeout. Nor where Bosh may not open MPP's or
/// RGA's device (`closed`), which the start-up log names: every test fails
/// again.
struct RockchipTest<'a> {
    ffmpeg: &'a Path,
    /// The tests' permits, [`AT_ONCE`] of them.
    limiter: &'a Semaphore,
    closed: bool,
    /// The test clips' folder, left out of what's logged.
    dir: &'a Path,
    timeout: Duration,
}

impl RockchipTest<'_> {
    /// Whether the test passed: FFmpeg ran through, and `check` found what
    /// it looks for in FFmpeg's log (most tests look for nothing).
    async fn run(&self, args: &[String], what: &str, check: fn(&str) -> bool) -> bool {
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let first = {
            let _permit = self.limiter.acquire().await.ok();
            run(self.ffmpeg, &refs, self.timeout).await
        };
        let passed = |output: &Option<Output>| output.as_ref().is_some_and(|o| o.success && check(&o.text));
        if passed(&first) {
            return true;
        }
        let failed = if first.is_none() || self.closed {
            first
        } else {
            let again = {
                let _alone = self.limiter.acquire_many(AT_ONCE).await.ok();
                run(self.ffmpeg, &refs, self.timeout).await
            };
            if passed(&again) {
                tracing::info!("Rockchip's test of {what} passed when tried again alone");
                return true;
            }
            again
        };
        let said = match &failed {
            Some(o) if o.success => "FFmpeg's log didn't show what the test looks for".to_owned(),
            other => ffmpeg_said(other.as_ref(), self.dir),
        };
        tracing::info!("Rockchip's test of {what} failed: {said}");
        false
    }
}

/// x265's options for the 10-bit test clip: a 1000-nit P3 mastering display
/// and the content's light levels, HDR10's static metadata.
const HDR10_TEST_PARAMS: &str = "log-level=error:max-cll=1000,400:\
    master-display=G(13250,34500)B(7500,3000)R(34000,16000)WP(15635,16450)L(10000000,1)";

/// Encoder arguments for the tiny clips used to probe hardware decoding,
/// keyed like [`transcoder_api::decode_key`].
fn test_clip_specs(encoders: &HashSet<String>) -> Vec<(&'static str, Vec<&'static str>)> {
    let mut specs = Vec::new();
    if encoders.contains("libx264") {
        specs.push(("h264", vec!["-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p"]));
    }
    if encoders.contains("libx265") {
        let x265 = ["-c:v", "libx265", "-preset", "ultrafast", "-x265-params", "log-level=error"];
        specs.push(("hevc", [x265.as_slice(), &["-pix_fmt", "yuv420p"]].concat()));
        // With HDR10's static metadata, as HDR10 video carries it: Quick
        // Sync's scaler tone maps only frames that have it, and passes the
        // others through, which would test nothing.
        let hdr10 = ["-c:v", "libx265", "-preset", "ultrafast", "-x265-params", HDR10_TEST_PARAMS];
        specs.push(("hevc10", [hdr10.as_slice(), &["-pix_fmt", "yuv420p10le"]].concat()));
        // What cameras record: some GPUs decode it (Intel's), others don't.
        specs.push(("hevc10-yuv422p10le", [x265.as_slice(), &["-pix_fmt", "yuv422p10le"]].concat()));
    }
    if encoders.contains("libsvtav1") {
        specs.push(("av1", vec!["-c:v", "libsvtav1", "-preset", "12", "-pix_fmt", "yuv420p10le"]));
    } else if encoders.contains("libaom-av1") {
        specs.push(("av1", vec!["-c:v", "libaom-av1", "-cpu-used", "8", "-pix_fmt", "yuv420p"]));
    }
    if encoders.contains("libvpx-vp9") {
        specs.push((
            "vp9",
            vec!["-c:v", "libvpx-vp9", "-deadline", "realtime", "-cpu-used", "8", "-pix_fmt", "yuv420p"],
        ));
    }
    specs.push(("mpeg2video", vec!["-c:v", "mpeg2video", "-pix_fmt", "yuv420p"]));
    specs
}

/// Self-test zero-copy GPU pipelines per input codec. A pipeline only counts
/// for a codec if decoding, filtering and encoding all stay on the GPU; when
/// the decoder cannot handle a codec, ffmpeg falls back to system-memory
/// frames and the GPU-only filter fails, so the test is conservative.
/// libplacebo takes frames from memory too: Vulkan decoding counts only when
/// FFmpeg says the frames reached it in Vulkan's.
async fn detect_gpu_pipelines(
    ffmpeg: &Path,
    encoders: &HashSet<String>,
    filters: &HashSet<String>,
    caps: &Capabilities,
    libplacebo: bool,
) -> GpuDetection {
    let working = |name: &str| caps.encoders.iter().any(|e| e.name == name);
    let hwaccel = |name: &str| caps.hwaccels.iter().any(|h| h == name);
    // Quick Sync's frames on the GPU: on Linux on Intel's render node, its
    // device made from VAAPI's, as jobs make it.
    let qsv_gpu = crate::plan::qsv_gpu_devices(&crate::plan::QSV_DECODE, devices::qsv_device());
    let qsv_gpu: Vec<&str> = qsv_gpu.iter().map(String::as_str).collect();
    let qsv_overlay_devices = crate::plan::qsv_gpu_devices(&crate::plan::QSV_D3D11_DEVICES, devices::qsv_device());
    let qsv_overlay_devices: Vec<&str> = qsv_overlay_devices.iter().map(String::as_str).collect();
    let mut candidates: Vec<(HwAccel, Vec<&str>, &str, Vec<&str>)> = Vec::new();
    if working("h264_nvenc") && hwaccel("cuda") && filters.contains("scale_cuda") {
        candidates.push((
            HwAccel::Nvenc,
            vec!["-hwaccel", "cuda", "-hwaccel_output_format", "cuda", "-extra_hw_frames", "4"],
            "scale_cuda=160:120:format=nv12",
            vec!["-c:v", "h264_nvenc"],
        ));
    }
    if cfg!(target_os = "linux") && working("h264_vaapi") && hwaccel("vaapi") && filters.contains("scale_vaapi") {
        candidates.push((
            HwAccel::Vaapi,
            vec!["-hwaccel", "vaapi", "-hwaccel_device", devices::vaapi_device(), "-hwaccel_output_format", "vaapi"],
            "scale_vaapi=w=160:h=120:format=nv12",
            vec!["-c:v", "h264_vaapi"],
        ));
    }
    if working("h264_qsv") && hwaccel("qsv") && filters.contains("vpp_qsv") {
        candidates.push((HwAccel::Qsv, qsv_gpu.clone(), "vpp_qsv=w=160:h=120:format=nv12", vec!["-c:v", "h264_qsv"]));
    }
    // Rockchip: MPP's decoder into RGA's scaler into MPP's encoder, at a
    // size its jobs have (RK_TEST_SIZE).
    let (rk_w, rk_h) = RK_TEST_SIZE;
    let rkmpp_nv12 = crate::plan::rkmpp_scale(rk_w, rk_h, "nv12");
    let rkmpp =
        cfg!(target_os = "linux") && working("h264_rkmpp") && hwaccel("rkmpp") && filters.contains("scale_rkrga");
    if rkmpp {
        candidates.push((
            HwAccel::Rkmpp,
            crate::plan::RKMPP_DECODE.to_vec(),
            rkmpp_nv12.as_str(),
            vec!["-c:v", "h264_rkmpp"],
        ));
    }
    if cfg!(target_os = "macos")
        && working("h264_videotoolbox")
        && hwaccel("videotoolbox")
        && filters.contains("scale_vt")
    {
        candidates.push((
            HwAccel::Videotoolbox,
            vec!["-hwaccel", "videotoolbox", "-hwaccel_output_format", "videotoolbox_vld"],
            "scale_vt=w=160:h=120",
            vec!["-c:v", "h264_videotoolbox"],
        ));
    }
    // AMD on Windows: Direct3D 11 frames from the decoder to AMF. Upstream
    // FFmpeg 9.0's scale_d3d11 makes no textures AMF takes on Vega; patched
    // builds' does, for 8-bit video.
    const D3D11: [&str; 12] = [
        "-init_hw_device",
        crate::plan::AMF_D3D11_DEVICE,
        "-filter_hw_device",
        "dx",
        "-hwaccel",
        "d3d11va",
        "-hwaccel_device",
        "dx",
        "-hwaccel_output_format",
        "d3d11",
        "-extra_hw_frames",
        "8",
    ];
    let amf = cfg!(windows) && working("h264_amf") && hwaccel("d3d11va") && filters.contains("scale_d3d11");
    if amf {
        candidates.push((
            HwAccel::Amf,
            D3D11.to_vec(),
            "scale_d3d11=width=160:height=120:format=nv12",
            vec!["-c:v", "h264_amf"],
        ));
    }
    let vulkan = libplacebo && hwaccel("vulkan");
    if candidates.is_empty() && !vulkan {
        return GpuDetection::default();
    }

    let dir = std::env::temp_dir().join(format!("bosh-gpu-selftest-{}", uuid::Uuid::new_v4().simple()));
    if let Err(err) = std::fs::create_dir_all(&dir) {
        tracing::warn!("no GPU pipeline tested: a folder for the test clips can't be made ({err})");
        return GpuDetection::default();
    }
    // The test clips: on a Rockchip board at a size like a job's, as MPP
    // and RGA see few videos as small as the others' clips.
    let clip_size = if rkmpp { RK_CLIP_SIZE } else { "320x240" };
    let limiter = Arc::new(Semaphore::new(AT_ONCE as usize));
    let passed = |output: &Option<Output>| matches!(output, Some(Output { success: true, .. }));
    let source = format!("testsrc2=size={clip_size}:rate=25:duration=0.4");
    let clips: Vec<(&str, PathBuf)> =
        futures::future::join_all(test_clip_specs(encoders).into_iter().map(|(key, args)| {
            let dir = dir.clone();
            let limiter = limiter.clone();
            let source = &source;
            async move {
                let _permit = limiter.acquire().await.ok();
                let out = dir.join(format!("{key}.mkv"));
                let out_arg = out.to_string_lossy().into_owned();
                let mut cmd = vec!["-hide_banner", "-nostdin", "-loglevel", "error", "-y", "-f", "lavfi", "-i", source];
                cmd.extend(args);
                cmd.push(&out_arg);
                let output = run(ffmpeg, &cmd, Duration::from_secs(60)).await;
                let ok = passed(&output);
                if !ok {
                    // Its codec then goes untested, which would leave a GPU
                    // that decodes it unused without a word.
                    tracing::info!(
                        "no {key} test clip, so no GPU is tested decoding it: {}",
                        ffmpeg_said(output.as_ref(), &dir)
                    );
                }
                ok.then_some((key, out))
            }
        }))
        .await
        .into_iter()
        .flatten()
        .collect();

    let run_logged = |args: Vec<String>| {
        let limiter = limiter.clone();
        async move {
            let _permit = limiter.acquire().await.ok();
            let refs: Vec<&str> = args.iter().map(String::as_str).collect();
            run(ffmpeg, &refs, TEST_TIMEOUT).await
        }
    };
    let run_test = |args: Vec<String>| {
        let output = run_logged(args);
        async move { passed(&output.await) }
    };
    // Rockchip's tests, tried again alone where they fail ([`RockchipTest`]).
    let rockchip_closed = rkmpp && !devices::rockchip_devices_closed().is_empty();
    // One that runs through passes where `check` finds what it looks for
    // in FFmpeg's log.
    let run_rockchip_check = |args: Vec<String>, what: String, check: fn(&str) -> bool| {
        let limiter = limiter.clone();
        let dir = &dir;
        async move {
            let test = RockchipTest { ffmpeg, limiter: &limiter, closed: rockchip_closed, dir, timeout: TEST_TIMEOUT };
            test.run(&args, &what, check).await
        }
    };
    let run_rockchip_test = |args: Vec<String>, what: String| run_rockchip_check(args, what, |_| true);
    let base = |loglevel: &str, pre: &[&str], clip: &Path| -> Vec<String> {
        let mut v: Vec<String> =
            ["-hide_banner", "-nostdin", "-loglevel", loglevel].iter().map(|s| s.to_string()).collect();
        v.extend(pre.iter().map(|s| s.to_string()));
        v.push("-i".into());
        v.push(clip.to_string_lossy().into_owned());
        v
    };

    // Vulkan decode → libplacebo (HDR/Dolby Vision tone mapping path).
    const VK: [&str; 10] = [
        "-init_hw_device",
        "vulkan=vk",
        "-filter_hw_device",
        "vk",
        "-hwaccel",
        "vulkan",
        "-hwaccel_device",
        "vk",
        "-hwaccel_output_format",
        "vulkan",
    ];
    let vulkan_tests = futures::future::join_all(clips.iter().filter(|_| vulkan).map(|(key, clip)| {
        let mut args = base("verbose", &VK, clip);
        args.extend(
            ["-vf", "libplacebo=w=160:h=120:format=nv12,hwdownload,format=nv12", "-f", "null", "-"].map(String::from),
        );
        let test = run_logged(args);
        async move {
            let ok = test.await.is_some_and(|o| o.success && frames_arrive_in(&o.text, "vulkan"));
            (key.to_string(), ok)
        }
    }));
    // The same before a VAAPI encoder: Vulkan's device made from VAAPI's,
    // the frames uploaded back to VAAPI's.
    let mut vk_va: Vec<String> = crate::plan::vaapi_filter_devices("vulkan=vk", devices::vaapi_device()).to_vec();
    vk_va.extend(VK[2..].iter().map(|s| s.to_string()));
    let vk_va: Vec<&str> = vk_va.iter().map(String::as_str).collect();
    let vaapi_vulkan = vulkan && working("h264_vaapi");
    let vaapi_vulkan_tests = futures::future::join_all(clips.iter().filter(|_| vaapi_vulkan).map(|(key, clip)| {
        let mut args = base("verbose", &vk_va, clip);
        let vf = format!("libplacebo=w=160:h=120:format=nv12,hwdownload,format=nv12,{}", crate::plan::VAAPI_UPLOAD);
        args.extend(["-vf".to_string(), vf]);
        args.extend(["-c:v", "h264_vaapi", "-f", "null", "-"].map(String::from));
        let test = run_logged(args);
        async move {
            let ok = test.await.is_some_and(|o| o.success && frames_arrive_in(&o.text, "vulkan"));
            (key.to_string(), ok)
        }
    }));
    let vulkan_encode_test = async {
        let Some((_, clip)) = clips.iter().find(|(k, _)| *k == "hevc10").or(clips.first()) else { return false };
        if !(vulkan && encoders.contains("h264_vulkan")) {
            return false;
        }
        let mut args = base("error", &VK, clip);
        args.extend(
            [
                "-vf",
                "libplacebo=w=160:h=120:format=nv12",
                "-c:v",
                "h264_vulkan",
                "-rc_mode",
                "vbr",
                "-b:v",
                "1M",
                "-force_key_frames",
                "expr:gte(t,n_forced*0.2)",
                "-f",
                "null",
                "-",
            ]
            .map(String::from),
        );
        run_test(args).await
    };
    let pipeline_tests = futures::future::join_all(candidates.iter().map(|(accel, pre, vf, enc)| {
        let tests = futures::future::join_all(clips.iter().map(|(key, clip)| {
            let mut args = base("error", pre, clip);
            args.extend(["-vf".to_string(), vf.to_string()]);
            args.extend(enc.iter().map(|s| s.to_string()));
            args.extend(["-f", "null", "-"].map(String::from));
            let test = match accel {
                HwAccel::Rkmpp => Either::Left(run_rockchip_test(args, format!("{key} into its encoder"))),
                _ => Either::Right(run_test(args)),
            };
            async move { (key.to_string(), test.await) }
        }));
        async move { (*accel, tests.await) }
    }));
    // HDR kept on Quick Sync: the 10-bit sources' frames stay in 10 bits
    // from its decoder through its scaler into its HEVC Main 10 encoder.
    let qsv_main10 = candidates.iter().any(|(accel, ..)| *accel == HwAccel::Qsv)
        && caps.encoders.iter().any(|e| e.name == "hevc_qsv" && e.main10);
    let main10_tests = futures::future::join_all(
        clips.iter().filter(|(key, _)| qsv_main10 && MAIN10_KEYS.contains(key)).map(|(key, clip)| {
            let mut args = base("error", &qsv_gpu, clip);
            args.extend(
                [
                    "-vf",
                    "vpp_qsv=w=160:h=120:format=p010le",
                    "-c:v",
                    "hevc_qsv",
                    "-profile:v",
                    "main10",
                    "-f",
                    "null",
                    "-",
                ]
                .map(String::from),
            );
            let test = run_test(args);
            async move { (key.to_string(), test.await) }
        }),
    );
    // Rockchip's frames brought to memory by RGA, as jobs bring them for
    // the CPU's filters and encoders: in 8 bits, and in 10 (P010, RGA3's
    // alone) for the tone mapper, from every clip, as HDR comes in 8 bits
    // too.
    let rkmpp_memory_tests = futures::future::join_all(clips.iter().filter(|_| rkmpp).map(|(key, clip)| {
        let download = |format: &str| {
            let mut args = base("error", &crate::plan::RKMPP_DECODE, clip);
            let vf = format!("{},hwdownload,format={format}", crate::plan::rkmpp_scale(rk_w, rk_h, format));
            args.extend(["-vf".to_string(), vf, "-f".into(), "null".into(), "-".into()]);
            args
        };
        let nv12 = run_rockchip_test(download("nv12"), format!("{key} to memory in nv12"));
        // An 8-bit clip's P010, for the little HDR stored in 8 bits, is
        // tried once and not logged: RGA2 refuses every clip's.
        let p010 = if MAIN10_KEYS.contains(key) {
            Either::Left(run_rockchip_test(download("p010le"), format!("{key} to memory in p010le")))
        } else {
            Either::Right(run_test(download("p010le")))
        };
        async move {
            let nv12 = nv12.await;
            (key.to_string(), nv12, nv12 && p010.await)
        }
    }));
    // A picture shown turned, turned by RGA as it scales (`vpp_rkrga`'s
    // `transpose`), the stream's display matrix set aside as jobs set it
    // aside, so that FFmpeg doesn't turn the frames again: from H.264 in 8
    // bits, and from 10-bit HEVC in P010 for the tone mapper, into memory,
    // by each turn jobs ask for.
    let rga_turns_tests = futures::future::join_all(
        [("h264", "nv12"), ("hevc10", "p010le")]
            .into_iter()
            .flat_map(|(key, format)| ["clock", "cclock", "reversal"].map(|transpose| (key, format, transpose)))
            .filter(|_| rkmpp && filters.contains("vpp_rkrga"))
            .filter_map(|(key, format, transpose)| {
                clips.iter().find(|(k, _)| *k == key).map(|(_, clip)| (key, format, transpose, clip))
            })
            .map(|(key, format, transpose, clip)| {
                let unturned = crate::plan::unturned(0);
                let pre: Vec<&str> =
                    crate::plan::RKMPP_DECODE.iter().copied().chain(unturned.iter().map(String::as_str)).collect();
                let mut args = base("error", &pre, clip);
                // A landscape clip shown as portrait, or upside down.
                let (w, h) = if transpose == "reversal" { (rk_w, rk_h) } else { (rk_h, rk_w) };
                let vf = format!("{},hwdownload,format={format}", crate::plan::rga_turn(w, h, format, transpose));
                args.extend(["-vf".to_string(), vf, "-f".into(), "null".into(), "-".into()]);
                let test = run_rockchip_test(args, format!("{key} turned {transpose} to memory in {format}"));
                async move { (key, test.await) }
            }),
    );
    // Dolby Vision from Rockchip's decoder, which reads its metadata from
    // HEVC's RPUs: that RGA brings every frame to memory with it
    // (`showinfo` names it), for OpenCL's tone mapper and `tonemapx`, which
    // read it from there: only where one of them tone maps.
    let rkmpp_dovi_test = async {
        let Some((_, clip)) = clips.iter().find(|(k, _)| *k == "hevc10") else { return false };
        let read = caps.tonemappers.contains(&Tonemapper::Opencl) || reshapes_on_the_cpu(caps);
        if !(rkmpp && filters.contains("showinfo") && read) {
            return false;
        }
        let Some(clip) = rockchip_dolby_vision_clip(ffmpeg, clip, &dir).await else {
            tracing::info!("Rockchip's Dolby Vision test didn't run: its clip couldn't be made (libx265)");
            return false;
        };
        let mut args = base("info", &crate::plan::RKMPP_DECODE, &clip);
        let vf = format!("{},hwdownload,format=p010le,showinfo", crate::plan::rkmpp_scale(rk_w, rk_h, "p010le"));
        args.extend(["-vf".to_string(), vf, "-f".into(), "null".into(), "-".into()]);
        run_rockchip_check(args, "Dolby Vision's metadata to memory".to_owned(), dovi_on_every_frame).await
    };
    // Quick Sync into its H.264 encoder: what the next three tests need.
    let qsv_h264 = candidates.iter().any(|(accel, ..)| *accel == HwAccel::Qsv) && working("h264_qsv");
    // HDR10 tone mapped by Quick Sync's scaler (VAAPI's on Linux), from its
    // decoder into its H.264 encoder (see `Tonemapper::QuickSync`).
    let qsv_tonemap_test = async {
        let Some((_, clip)) = clips.iter().find(|(k, _)| *k == "hevc10") else { return false };
        if !qsv_h264 {
            return false;
        }
        let mut args = base("error", &qsv_gpu, clip);
        let vf = format!("{HDR_TAGS},{}", crate::plan::qsv_tonemap(160, 120));
        args.extend(["-vf".to_string(), vf]);
        args.extend(["-c:v", "h264_qsv", "-f", "null", "-"].map(String::from));
        run_test(args).await
    };
    // Picture subtitles laid on by Quick Sync: a translucent picture
    // uploaded to its device, made from Direct3D 11's (VAAPI's on Linux).
    let qsv_overlay_test = async {
        let Some((_, clip)) = clips.iter().find(|(k, _)| *k == "h264") else { return false };
        if !qsv_h264 {
            return false;
        }
        let mut args = base("error", &qsv_overlay_devices, clip);
        args.extend(
            [
                "-f",
                "lavfi",
                "-i",
                "color=c=white@0.5:s=160x40:r=25:d=0.4",
                "-filter_complex",
                "[1:0]format=bgra,hwupload=extra_hw_frames=16[subs];[0:0][subs]overlay_qsv=y=main_h-overlay_h[v]",
                "-map",
                "[v]",
                "-c:v",
                "h264_qsv",
                "-f",
                "null",
                "-",
            ]
            .map(String::from),
        );
        run_test(args).await
    };
    // Dolby Vision tone mapped by OpenCL between FFmpeg's decoder on
    // Direct3D 11 and Quick Sync's encoder, the frames mapped all the way
    // (Windows; see `plan::qsv_opencl_tonemap`). Its clip carries a profile
    // 5 RPU on every frame, and its frames come untagged, as profile 5's
    // do: OpenCL's tone mapper refuses such frames without the metadata, so
    // the test passes only where it arrives. FFmpeg's own builds aren't
    // tried: their tone mapper has no BT.2390 and reads no Dolby Vision, and
    // they map no 10-bit Quick Sync frames to OpenCL. HDR10 on the same
    // route with its own curve, on ICtCp's intensity (a kernel of its own),
    // is tried apart on the plain clip tagged HDR10, as jobs pass it, so
    // that one failing leaves the other.
    let qsv_opencl_tests = async {
        let Some((_, clip)) = clips.iter().find(|(k, _)| *k == "hevc10") else { return (false, false) };
        if !(cfg!(windows) && qsv_h264 && caps.opencl_bt2390 && hwaccel("d3d11va")) {
            return (false, false);
        }
        let route = |input: &Path, tags: &str, curve: &str| {
            let mut args = base("error", &crate::plan::QSV_OPENCL_DEVICES, input);
            let vf = format!("{tags},{}", crate::plan::qsv_opencl_tonemap(160, 120, curve, true));
            args.extend(["-vf".to_string(), vf]);
            args.extend(["-c:v", "h264_qsv", "-f", "null", "-"].map(String::from));
            args
        };
        let hdr10_curve = format!("{}:apply_dovi=0", crate::plan::OPENCL_BT2390_HDR10);
        let dovi = async {
            match dolby_vision_clip(ffmpeg, clip, &dir).await {
                Some(dovi) => run_test(route(&dovi, UNTAGGED, crate::plan::OPENCL_BT2390)).await,
                None => false,
            }
        };
        tokio::join!(dovi, run_test(route(clip, HDR_TAGS, &hdr10_curve)))
    };
    // NVIDIA's GPU and the Mac's on their own, from their decoders into
    // their H.264 encoders as jobs go (see `Plan::filter_graph`): HDR10 tone
    // mapped, a translucent picture laid on, and text drawn.
    let has_pipeline = |accel: HwAccel| candidates.iter().any(|(a, ..)| *a == accel);
    let nvenc = has_pipeline(HwAccel::Nvenc) && working("h264_nvenc");
    let vt = has_pipeline(HwAccel::Videotoolbox) && working("h264_videotoolbox");
    let subtitles_file = dir.join("test.ass");
    let subtitles_ok = std::fs::write(&subtitles_file, TEST_SUBTITLES).is_ok();
    let subtitles_path = crate::plan::filter_path(&subtitles_file);
    // Each where FFmpeg has its filters (`with`).
    let own_gpu_test =
        |accel: HwAccel, with: &[&str], clip_key: &str, pre: &[&str], extra_input: Option<&str>, graph: String| {
            let clip = clips.iter().find(|(k, _)| *k == clip_key).map(|(_, c)| c.clone());
            let enabled = with.iter().all(|f| filters.contains(*f))
                && match accel {
                    HwAccel::Nvenc => nvenc,
                    _ => vt,
                };
            let encoder = if accel == HwAccel::Nvenc { "h264_nvenc" } else { "h264_videotoolbox" };
            let args = clip.filter(|_| enabled).map(|clip| {
                let mut args = base("error", pre, &clip);
                if let Some(input) = extra_input {
                    args.extend(["-f", "lavfi", "-i", input].map(String::from));
                }
                args.extend(["-filter_complex".to_string(), graph, "-map".into(), "[vout]".into()]);
                args.extend(["-c:v", encoder, "-f", "null", "-"].map(String::from));
                args
            });
            async move {
                match args {
                    Some(args) => run_test(args).await,
                    None => false,
                }
            }
        };
    const CUDA_DECODE: [&str; 6] = ["-hwaccel", "cuda", "-hwaccel_output_format", "cuda", "-extra_hw_frames", "4"];
    const VT_DECODE: [&str; 4] = ["-hwaccel", "videotoolbox", "-hwaccel_output_format", "videotoolbox_vld"];
    let vt_upload: Vec<&str> =
        ["-init_hw_device", "videotoolbox=vt", "-filter_hw_device", "vt"].into_iter().chain(VT_DECODE).collect();
    // Translucent, as subtitles' outlines are.
    const PICTURE: &str = "color=c=white@0.5:s=160x40:r=25:d=0.4,format=rgba";
    let curve = "tonemap=bt2390:tonemap_mode=max:desat=0";
    let cuda_tonemap_test = own_gpu_test(
        HwAccel::Nvenc,
        &["tonemap_cuda"],
        "hevc10",
        &CUDA_DECODE,
        None,
        format!("[0:0]{HDR_TAGS},{}[vout]", crate::plan::cuda_tonemap(160, 120, curve)),
    );
    let cuda_overlay_test = own_gpu_test(
        HwAccel::Nvenc,
        &["overlay_cuda"],
        "h264",
        &crate::plan::CUDA_UPLOAD_DECODE,
        Some(PICTURE),
        "[1:0]format=yuva420p,hwupload=extra_hw_frames=16[subs];[0:0]scale_cuda=w=160:h=120:format=nv12[base];\
         [base][subs]overlay_cuda=x=0:y=main_h-overlay_h:eof_action=pass:repeatlast=0[vout]"
            .to_owned(),
    );
    let cuda_subtitles_test = own_gpu_test(
        HwAccel::Nvenc,
        if subtitles_ok { &["subtitles_cuda"] } else { &["no subtitles file"] },
        "h264",
        &CUDA_DECODE,
        None,
        format!("[0:0]scale_cuda=w=160:h=120:format=nv12,subtitles_cuda=filename={subtitles_path}[vout]"),
    );
    let vt_tonemap_test = own_gpu_test(
        HwAccel::Videotoolbox,
        &["tonemap_videotoolbox"],
        "hevc10",
        &VT_DECODE,
        None,
        format!("[0:0]{HDR_TAGS},{}[vout]", crate::plan::vt_tonemap(160, 120, crate::plan::VT_LUT)),
    );
    let vt_overlay_test = own_gpu_test(
        HwAccel::Videotoolbox,
        &["overlay_videotoolbox"],
        "h264",
        &vt_upload,
        Some(PICTURE),
        "[1:0]format=bgra,pad=160:120:0:'oh-ih':color=black@0,hwupload[subs];\
         [0:0]scale_vt=w=160:h=120:format=nv12[base];[base][subs]overlay_videotoolbox=eof_action=pass:repeatlast=0[vout]"
            .to_owned(),
    );
    let vt_subtitles_test = own_gpu_test(
        HwAccel::Videotoolbox,
        if subtitles_ok { &["subtitles_videotoolbox"] } else { &["no subtitles file"] },
        "h264",
        &VT_DECODE,
        None,
        format!("[0:0]scale_vt=w=160:h=120:format=nv12,subtitles_videotoolbox=filename={subtitles_path}[vout]"),
    );
    let (cuda_tonemap, cuda_overlay, cuda_subtitles, vt_tonemap, vt_overlay, vt_subtitles) = tokio::join!(
        cuda_tonemap_test,
        cuda_overlay_test,
        cuda_subtitles_test,
        vt_tonemap_test,
        vt_overlay_test,
        vt_subtitles_test,
    );
    let (
        vulkan_results,
        vaapi_vulkan_results,
        vulkan_encode,
        pipeline_results,
        main10_results,
        rkmpp_memory_results,
        rga_turns_results,
        qsv_tonemap,
        qsv_overlay,
        (qsv_opencl_dovi, qsv_opencl_hdr10),
        rkmpp_dovi,
    ) = tokio::join!(
        vulkan_tests,
        vaapi_vulkan_tests,
        vulkan_encode_test,
        pipeline_tests,
        main10_tests,
        rkmpp_memory_tests,
        rga_turns_tests,
        qsv_tonemap_test,
        qsv_overlay_test,
        qsv_opencl_tests,
        rkmpp_dovi_test
    );
    let _ = std::fs::remove_dir_all(&dir);

    let ok_keys =
        |results: Vec<(String, bool)>| results.into_iter().filter(|(_, ok)| *ok).map(|(k, _)| k).collect::<Vec<_>>();
    let main10 = ok_keys(main10_results);
    let rkmpp_memory: Vec<String> =
        rkmpp_memory_results.iter().filter(|(_, nv12, _)| *nv12).map(|r| r.0.clone()).collect();
    let rkmpp_p010: Vec<String> = rkmpp_memory_results.iter().filter(|(.., p010)| *p010).map(|r| r.0.clone()).collect();
    // Turned by RGA where every turn passed, in P010 too where RGA brings
    // 10-bit HEVC to memory in it (a board whose HEVC MPP doesn't decode,
    // or without the clip, still turns H.264; a P010 turn that fails in a
    // job falls back to the CPU).
    let turned = |key: &str| {
        let tried: Vec<bool> = rga_turns_results.iter().filter(|(k, _)| *k == key).map(|(_, ok)| *ok).collect();
        !tried.is_empty() && tried.iter().all(|ok| *ok)
    };
    let rga_turns = turned("h264") && (turned("hevc10") || !rkmpp_p010.iter().any(|k| k == "hevc10"));
    GpuDetection {
        vulkan_decode: ok_keys(vulkan_results),
        vaapi_vulkan_decode: ok_keys(vaapi_vulkan_results),
        vulkan_encode,
        pipelines: pipeline_results
            .into_iter()
            .map(|(accel, results)| {
                let codecs = ok_keys(results);
                let main10 = match accel {
                    HwAccel::Qsv => main10.iter().filter(|k| codecs.contains(k)).cloned().collect(),
                    _ => Vec::new(),
                };
                // Rockchip's frames come to memory through RGA for every job
                // that isn't zero-copy, the CPU's tone mapping and OpenCL's
                // among them: tested apart, so that a codec its decoder
                // takes to memory is decoded on the chip even where it
                // failed the test straight into the encoder. The planner
                // counts zero-copy only where they come to memory too, for
                // a software encoder standing in for MPP's.
                let (to_memory, p010) = match accel {
                    HwAccel::Rkmpp => (rkmpp_memory.clone(), rkmpp_p010.clone()),
                    _ => (Vec::new(), Vec::new()),
                };
                GpuPipeline { accel, codecs, main10, p010, to_memory }
            })
            .filter(|p| !p.codecs.is_empty() || !p.to_memory.is_empty())
            .collect(),
        qsv_tonemap,
        qsv_overlay,
        qsv_opencl_dovi,
        qsv_opencl_hdr10,
        cuda_tonemap,
        cuda_overlay,
        cuda_subtitles,
        vt_tonemap,
        vt_overlay,
        vt_subtitles,
        rkmpp_dovi,
        rga_turns,
    }
}

/// The subtitles the start-up tests draw: one line over the whole clip.
const TEST_SUBTITLES: &str = "[Script Info]\nScriptType: v4.00+\nPlayResX: 160\nPlayResY: 120\n\n[V4+ Styles]\n\
    Format: Name, Fontsize, PrimaryColour, Outline, Alignment\nStyle: Default,16,&H00FFFFFF,1,2\n\n[Events]\n\
    Format: Layer, Start, End, Style, Text\nDialogue: 0,0:00:00.00,0:00:01.00,Default,Bosh\n";

/// `clip` (HEVC in Matroska) as a bare stream in `dir`, a Dolby Vision
/// profile 5 RPU after each of its frames ([`crate::dovi::test_rpu`]):
/// FFmpeg's encoders write RPUs only from metadata a decoder read, so a
/// clip made from nothing gets its own. FFmpeg tells the profile from the
/// RPUs where a stream has no Dolby Vision configuration.
async fn dolby_vision_clip(ffmpeg: &Path, clip: &Path, dir: &Path) -> Option<PathBuf> {
    with_test_rpus(ffmpeg, clip, dir, "dolby-vision", &["-c:v", "copy"]).await
}

/// [`dolby_vision_clip`] for Rockchip's decoder, encoded anew without
/// B-frames. A bare stream has no timestamps, and MPP's decoder, which
/// matches each frame's metadata to it by timestamp, makes them up in
/// decoding order: frames shown out of that order would lose theirs.
async fn rockchip_dolby_vision_clip(ffmpeg: &Path, clip: &Path, dir: &Path) -> Option<PathBuf> {
    let params = format!("{HDR10_TEST_PARAMS}:bframes=0");
    let encode = ["-c:v", "libx265", "-preset", "ultrafast", "-x265-params", &params, "-pix_fmt", "yuv420p10le"];
    with_test_rpus(ffmpeg, clip, dir, "rockchip-dolby-vision", &encode).await
}

/// `clip`'s video, copied or encoded by `video`'s options, as a bare HEVC
/// stream `name`.hevc in `dir` with [`crate::dovi::test_rpu`] after each
/// frame.
async fn with_test_rpus(ffmpeg: &Path, clip: &Path, dir: &Path, name: &str, video: &[&str]) -> Option<PathBuf> {
    let (plain, out) = (dir.join(format!("{name}-plain.hevc")), dir.join(format!("{name}.hevc")));
    let (from, to) = (clip.to_string_lossy(), plain.to_string_lossy());
    let mut args = vec!["-hide_banner", "-nostdin", "-loglevel", "error", "-y", "-i", &from];
    args.extend(video);
    args.extend(["-f", "hevc", &to]);
    run(ffmpeg, &args, Duration::from_secs(30)).await.filter(|o| o.success)?;
    let stream = tokio::fs::read(&plain).await.ok()?;
    let rpu = crate::dovi::test_rpu().ok()?;
    tokio::fs::write(&out, crate::dovi::with_rpus(&stream, &rpu)).await.ok()?;
    Some(out)
}

/// Whether every frame `showinfo` logged came with Dolby Vision's
/// metadata, and one came.
fn dovi_on_every_frame(log: &str) -> bool {
    let frames = log.lines().filter(|l| l.contains("Parsed_showinfo") && l.contains(" pts_time:")).count();
    let metadata = log.lines().filter(|l| l.contains("Dolby Vision Metadata")).count();
    frames > 0 && metadata == frames
}

/// The test clips HDR comes in: 10-bit HEVC and AV1 (10 bits from SVT-AV1).
pub(crate) const MAIN10_KEYS: [&str; 2] = ["hevc10", "av1"];

/// Whether every frame came to the filters in `format`, by an FFmpeg log at
/// `-loglevel verbose` (each filter graph input names its frames' format as
/// it is set up). FFmpeg decodes in software when the hardware decoder asked
/// for can't, saying so for one that fails to start ([`hardware_decoder_failed`])
/// and nothing for a codec it has none for.
fn frames_arrive_in(log: &str, format: &str) -> bool {
    let formats: Vec<&str> = log
        .lines()
        .filter_map(|line| line.split_whitespace().find_map(|w| w.strip_prefix("pixfmt:")))
        .filter(|f| !f.is_empty())
        .collect();
    !formats.is_empty() && formats.iter().all(|f| *f == format)
}

/// An FFmpeg error line saying a hardware decoder couldn't start: FFmpeg
/// goes on, decoding in software.
pub fn hardware_decoder_failed(line: &str) -> bool {
    line.contains("Failed setup for format") || line.contains("Invalid setup for format")
}

/// Names in the second whitespace-separated column of `ffmpeg -encoders` /
/// `-filters` / `-muxers` output.
fn second_column(text: String) -> HashSet<String> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let flags = parts.next()?;
            let name = parts.next()?;
            (flags.len() <= 7 && flags.chars().all(|c| c == '.' || c.is_ascii_uppercase())).then(|| name.to_owned())
        })
        .collect()
}

/// Whether `ffmpeg -h filter=…` output lists the option `name`: one line
/// an option, its name first.
fn lists_option(help: &str, name: &str) -> bool {
    help.lines().any(|line| line.split_whitespace().next() == Some(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rockchip_device_bosh_may_not_open_says_what_it_keeps_from_the_chip() {
        use devices::Closed;
        let rga = closed_device_warning("/dev/rga", Closed::Group);
        assert!(rga.starts_with("Bosh may not open /dev/rga, Rockchip's RGA, so the CPU decodes video"), "{rga}");
        let mpp = closed_device_warning("/dev/mpp_service", Closed::Group);
        assert!(mpp.contains("Rockchip's MPP, so nothing is decoded or encoded on the chip"), "{mpp}");
        for warning in [&rga, &mpp] {
            // deploy/docker/README.md's section is named.
            assert!(warning.contains("root's group") && warning.contains("Hardware transcoding"), "{warning}");
        }
        // Not given to the container: a group wouldn't help.
        let not_passed = closed_device_warning("/dev/rga", Closed::NotPassed);
        assert!(not_passed.contains("the container wasn't given it: pass it to the container"), "{not_passed}");
        assert!(not_passed.contains("`--device`") && !not_passed.contains("group"), "{not_passed}");
    }

    #[test]
    fn the_start_says_what_rockchips_decoder_takes() {
        let hevc_only = Capabilities { encoders: vec![enc("hevc_rkmpp", HwAccel::Rkmpp)], ..Default::default() };
        assert!(gpu_summary(&hevc_only).contains("its H.264 encoder"), "{}", gpu_summary(&hevc_only));
        let mut caps = Capabilities { encoders: vec![enc("h264_rkmpp", HwAccel::Rkmpp)], ..Default::default() };
        // No test of its decoder ran: FFmpeg lacks it, or RGA's scaler.
        assert_eq!(gpu_summary(&caps), ", Rockchip decodes nothing: FFmpeg lacks its decoder (`-hwaccel rkmpp`)");
        caps.hwaccels = vec!["rkmpp".into()];
        assert_eq!(
            gpu_summary(&caps),
            ", Rockchip decodes nothing: FFmpeg lacks RGA's scaler (`scale_rkrga`), which its decoder sends frames \
             through"
        );
        // Every test of its decoder failed: said, rather than left out.
        caps.scale_rkrga = true;
        assert_eq!(gpu_summary(&caps), ", Rockchip decodes nothing: no start-up test showed its decoder working");
        // Straight into its encoder alone: nothing the planner takes.
        caps.gpu_pipelines =
            vec![GpuPipeline { accel: HwAccel::Rkmpp, codecs: vec!["hevc".into()], ..Default::default() }];
        assert_eq!(
            gpu_summary(&caps),
            ", Rockchip decodes nothing: no start-up test showed RGA bringing its frames to memory"
        );
        caps.gpu_pipelines = vec![GpuPipeline {
            accel: HwAccel::Rkmpp,
            codecs: vec!["hevc".into()],
            p010: vec!["hevc10".into()],
            to_memory: vec!["hevc".into(), "hevc10".into()],
            ..Default::default()
        }];
        assert_eq!(
            gpu_summary(&caps),
            ", Rockchip decodes [hevc, hevc10], straight into its encoder [hevc], in 10 bits for tone mapping \
             [hevc10]"
        );
        // A codec that reached its encoder and not memory isn't listed.
        caps.gpu_pipelines[0].codecs.push("vp9".into());
        assert!(gpu_summary(&caps).contains("straight into its encoder [hevc],"));
        caps.gpu_pipelines[0].codecs.pop();
        // RGA2 makes no P010.
        caps.gpu_pipelines[0].p010.clear();
        assert_eq!(
            gpu_summary(&caps),
            ", Rockchip decodes [hevc, hevc10], straight into its encoder [hevc], in 10 bits for tone mapping []"
        );
        // Dolby Vision from its decoder, and pictures RGA turns.
        caps.rkmpp_dovi = true;
        caps.rga_turns = true;
        assert!(
            gpu_summary(&caps)
                .ends_with(", Dolby Vision's metadata from Rockchip's decoder, turned pictures turned by RGA")
        );
        // Elsewhere, nothing of it.
        assert_eq!(gpu_summary(&Capabilities::default()), "");
    }

    #[test]
    fn dolby_visions_test_finds_its_metadata_on_every_frame() {
        let frame = |n: u32| {
            format!("[Parsed_showinfo_3 @ 0x1] n:   {n} pts:      0 pts_time:0       duration:  48000 fmt:p010le\n")
        };
        let metadata = "[Parsed_showinfo_3 @ 0x1]   side data - Dolby Vision Metadata: rpu_type=2\n";
        let config = "[Parsed_showinfo_3 @ 0x1] config in time_base: 1/1200000, frame_rate: 25/1\n";
        let every = format!("{config}{}{metadata}{}{metadata}", frame(0), frame(1));
        assert!(dovi_on_every_frame(&every));
        // A frame without it, or no frame at all, isn't.
        assert!(!dovi_on_every_frame(&format!("{config}{}{metadata}{}", frame(0), frame(1))));
        assert!(!dovi_on_every_frame(config));
    }

    #[test]
    fn a_failed_test_quotes_ffmpegs_first_and_last_lines() {
        let dir = Path::new("/tmp/bosh-gpu-selftest-1");
        let said = |text: &str| ffmpeg_said(Some(&Output { success: false, text: text.into() }), dir);
        assert_eq!(said("a\nb\n\nc\nd\n"), "a | b | c | d");
        // The first line, usually the cause, and the last two.
        assert_eq!(said("cause\nb\nc\nd\nend\n"), "cause | … | d | end");
        assert_eq!(said("  only  \n"), "only");
        assert_eq!(said(""), "FFmpeg said nothing");
        assert_eq!(ffmpeg_said(None, dir), "it didn't start or didn't finish in time");
        // The test folder left out, and a long line cut.
        assert_eq!(said("/tmp/bosh-gpu-selftest-1/hevc.mkv: Invalid data"), "…/hevc.mkv: Invalid data");
        assert_eq!(said(&"é".repeat(300)).chars().count(), 200);
    }

    #[test]
    fn the_chip_is_unknown_where_mpp_cant_read_it_and_hevc_failed() {
        let encoder = |name: &str| enc(name, HwAccel::None);
        let caps = |hwaccels: &[&str], encoders: &[&str]| Capabilities {
            hwaccels: hwaccels.iter().map(|&h| h.to_owned()).collect(),
            encoders: encoders.iter().map(|&e| encoder(e)).collect(),
            ..Default::default()
        };
        // MPP took the chip for one with H.264 alone.
        assert!(chip_unknown(&caps(&["rkmpp"], &["h264_rkmpp", "libx264"]), true));
        // MPP failing altogether still has the chip hidden.
        assert!(chip_unknown(&caps(&["rkmpp"], &["libx264"]), true));
        // The chip's name read, or HEVC passing all the same: nothing to say.
        assert!(!chip_unknown(&caps(&["rkmpp"], &["h264_rkmpp", "libx264"]), false));
        assert!(!chip_unknown(&caps(&["rkmpp"], &["h264_rkmpp", "hevc_rkmpp", "libx264"]), true));
        // An FFmpeg without MPP.
        assert!(!chip_unknown(&caps(&["vaapi"], &["libx264"]), true));
    }

    #[test]
    fn the_unknown_chip_warning_names_the_option_that_is_missing() {
        let masked = unknown_chip_warning(ChipHidden::Masked);
        let denied = unknown_chip_warning(ChipHidden::Apparmor);
        for warning in [&masked, &denied] {
            // deploy/docker/README.md's troubleshooting quotes these words.
            assert!(warning.starts_with("Rockchip's MPP can't read the device tree (/proc/device-tree/compatible)"));
            assert!(warning.contains("apparmor=unconfined"), "{warning}");
            assert!(warning.contains("(compose.rockchip.apparmor.yaml"), "{warning}");
        }
        // Docker's mask hides whether AppArmor refuses too: both options.
        assert!(masked.contains("`security_opt: systempaths=unconfined` (compose.rockchip.yaml;"), "{masked}");
        assert!(masked.contains("`--security-opt systempaths=unconfined` with docker run"), "{masked}");
        // The file is shown already: AppArmor's option alone.
        assert!(!denied.contains("systempaths") && !denied.contains("compose.rockchip.yaml"), "{denied}");
        // Refused by SELinux: its option, not AppArmor's.
        let selinux = unknown_chip_warning(ChipHidden::Selinux);
        assert!(selinux.contains("SELinux") && selinux.contains("`security_opt: label=disable`"), "{selinux}");
        assert!(!selinux.contains("apparmor") && !selinux.contains("systempaths"), "{selinux}");
    }

    /// A stand-in FFmpeg in `dir` that fails what `fails` (a shell
    /// pattern) matches in its arguments.
    #[cfg(unix)]
    fn ffmpeg_failing(dir: &Path, fails: &str) -> PathBuf {
        let path = dir.join(format!("ffmpeg-{}", uuid::Uuid::new_v4().simple()));
        crate::testing::write_program(
            &path,
            &format!("#!/bin/sh\ncase \"$*\" in\n  {fails}) exit 1 ;;\nesac\nexit 0\n"),
        );
        path
    }

    /// Rockchip's encoders are tried at 4K each way round, then 1080p each
    /// way round: none where 4K passes both ways, else the sizes that pass
    /// (#306).
    #[cfg(unix)]
    #[tokio::test]
    async fn rockchip_encoders_say_the_sizes_they_encode() {
        let dir = crate::testing::tempdir();
        let sizes = |fails: &str| {
            let ffmpeg = ffmpeg_failing(dir.path(), fails);
            async move { rkmpp_max_sizes(&ffmpeg, "h264_rkmpp").await }
        };
        assert_eq!(sizes("*s=7680x4320*").await, []);
        assert_eq!(sizes("*s=3840x2160*").await, [(1920, 1080), (1080, 1920)]);
        assert_eq!(sizes("*s=3840x2160*|*s=1080x1920*").await, [(1920, 1080)]);
        assert_eq!(sizes("*s=3840x2160*|*s=1920x1080*|*s=1080x1920*").await, [(320, 240)]);
        // 4K, but not on its side: portrait up to 1080p.
        assert_eq!(sizes("*s=2160x3840*").await, [(3840, 2160), (1080, 1920)]);
        assert_eq!(sizes("*s=2160x3840*|*s=1080x1920*").await, [(3840, 2160)]);
    }

    /// A Rockchip test failing once is tried again alone, but not one that
    /// hung, nor where a device is closed.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_rockchip_test_that_fails_is_tried_once_more_alone() {
        let dir = crate::testing::tempdir();
        let limiter = Semaphore::new(AT_ONCE as usize);
        let count = dir.path().join("count");
        // Fails `fails` times, then passes; counts its runs.
        let program = |name: &str, body: &str| {
            let path = dir.path().join(name);
            crate::testing::write_program(&path, &format!("#!/bin/sh\necho x >> '{}'\n{body}", count.display()));
            path
        };
        let runs = || std::fs::read_to_string(&count).map_or(0, |t| t.lines().count());
        let mark = dir.path().join("failed");
        let flaky = program("flaky", &format!("[ -e '{0}' ] && exit 0\ntouch '{0}'\nexit 1\n", mark.display()));
        let broken = program("broken", "echo 'Cannot open /dev/rga' >&2\nexit 1\n");
        let hangs = program("hangs", "exec sleep 5\n");
        let test = |ffmpeg, closed, timeout| RockchipTest {
            ffmpeg,
            limiter: &limiter,
            closed,
            dir: dir.path(),
            timeout: Duration::from_millis(timeout),
        };
        // Passes when tried again.
        assert!(test(&flaky, false, 5000).run(&[], "h264", |_| true).await);
        assert_eq!(runs(), 2);
        // Fails twice.
        std::fs::remove_file(&count).unwrap();
        assert!(!test(&broken, false, 5000).run(&[], "h264", |_| true).await);
        assert_eq!(runs(), 2);
        // One that runs through without what its check looks for in the
        // log fails, and is tried again; one whose log has it passes.
        let dovi = |log: &str| log.contains("Dolby Vision Metadata");
        let quiet = program("quiet", "exit 0\n");
        std::fs::remove_file(&count).unwrap();
        assert!(!test(&quiet, false, 5000).run(&[], "dv", dovi).await);
        assert_eq!(runs(), 2);
        let says = program("says", "echo 'side data - Dolby Vision Metadata' >&2\nexit 0\n");
        std::fs::remove_file(&count).unwrap();
        assert!(test(&says, false, 5000).run(&[], "dv", dovi).await);
        assert_eq!(runs(), 1);
        // Not tried again where Bosh may not open a device…
        std::fs::remove_file(&count).unwrap();
        assert!(!test(&broken, true, 5000).run(&[], "h264", |_| true).await);
        assert_eq!(runs(), 1);
        // …nor where it didn't finish.
        std::fs::remove_file(&count).unwrap();
        assert!(!test(&hangs, false, 2000).run(&[], "h264", |_| true).await);
        assert_eq!(runs(), 1);
        // Every permit given back.
        assert_eq!(limiter.available_permits(), AT_ONCE as usize);
    }

    /// A size's test failing once, as MPP short of memory at boot may, is
    /// tried again before the size is given up.
    #[cfg(unix)]
    #[tokio::test]
    async fn rockchip_size_tests_failing_once_are_tried_again() {
        let dir = crate::testing::tempdir();
        // Fails at `size` the first time, and every time at what `always`
        // matches.
        let once = |size: &str, always: &str, name: &str| {
            let (path, mark) = (dir.path().join(format!("ffmpeg-{name}")), dir.path().join(format!("failed-{name}")));
            let script = format!(
                "#!/bin/sh\ncase \"$*\" in\n  *s={size}*) [ -e '{0}' ] || {{ touch '{0}'; exit 1; }} ;;\n{always}esac\nexit 0\n",
                mark.display()
            );
            crate::testing::write_program(&path, &script);
            (path, mark)
        };
        let (ffmpeg, mark) = once("3840x2160", "", "uhd");
        assert_eq!(rkmpp_max_sizes(&ffmpeg, "hevc_rkmpp").await, [], "4K, at the second try");
        assert!(mark.exists());
        // 4K failing every time, portrait once.
        let (ffmpeg, _) = once("1080x1920", "  *s=3840x2160*) exit 1 ;;\n", "portrait");
        assert_eq!(rkmpp_max_sizes(&ffmpeg, "hevc_rkmpp").await, [(1920, 1080), (1080, 1920)]);
    }

    #[test]
    fn auto_picks_rockchip_and_main10_goes_to_the_cpu() {
        let encoder = |name: &str, codec: VideoCodec, accel: HwAccel, main10: bool| EncoderInfo {
            name: name.into(),
            codec,
            hardware: accel != HwAccel::None,
            accel,
            main10,
            low_power: false,
            max_sizes: Vec::new(),
            reorder_frames: None,
        };
        // As detection lists them: hardware first, Rockchip's HEVC 8-bit only.
        let ff = Ffmpeg {
            ffmpeg: "ffmpeg".into(),
            ffprobe: "ffprobe".into(),
            caps: Capabilities {
                encoders: vec![
                    encoder("h264_rkmpp", VideoCodec::H264, HwAccel::Rkmpp, false),
                    encoder("hevc_rkmpp", VideoCodec::Hevc, HwAccel::Rkmpp, false),
                    encoder("libx264", VideoCodec::H264, HwAccel::None, false),
                    encoder("libx265", VideoCodec::Hevc, HwAccel::None, true),
                ],
                ..Default::default()
            },
            segment_times_relative: true,
        };
        let name = |picked: (Option<&EncoderInfo>, Option<String>)| picked.0.map(|e| e.name.clone());
        assert_eq!(name(ff.pick_encoder(VideoCodec::H264, HwAccel::Auto)).as_deref(), Some("h264_rkmpp"));
        assert_eq!(name(ff.pick_encoder(VideoCodec::Hevc, HwAccel::Auto)).as_deref(), Some("hevc_rkmpp"));
        assert_eq!(ff.pick_encoder(VideoCodec::H264, HwAccel::Rkmpp).1, None);
        assert_eq!(name(ff.pick_encoder(VideoCodec::H264, HwAccel::None)).as_deref(), Some("libx264"));
        // Its encoders take 8 bits: HDR kept is x265's, asked for or not.
        assert_eq!(name(ff.pick_main10_encoder(HwAccel::Auto)).as_deref(), Some("libx265"));
        let (enc, warning) = ff.pick_main10_encoder(HwAccel::Rkmpp);
        assert_eq!(enc.map(|e| e.name.as_str()), Some("libx265"));
        assert!(warning.is_some_and(|w| w.contains("Rkmpp")));
        // Elsewhere, asking for it falls back to software and says so.
        let elsewhere =
            Ffmpeg { caps: Capabilities { encoders: ff.caps.encoders[2..].to_vec(), ..Default::default() }, ..ff };
        let (enc, warning) = elsewhere.pick_encoder(VideoCodec::H264, HwAccel::Rkmpp);
        assert_eq!(enc.map(|e| e.name.as_str()), Some("libx264"));
        assert!(warning.is_some());
    }

    #[test]
    fn a_quality_whose_runs_failed_stays_unmeasured() {
        // Slowed by something else: as fast as the dearer one.
        assert_eq!(clamp_to_dearer(51.0, 97.0, true), 97.0);
        // Too fast to time, its runs finished: as fast as the dearer one.
        assert_eq!(clamp_to_dearer(0.0, 97.0, true), 97.0);
        // Its runs failed, or weren't made: never used.
        assert_eq!(clamp_to_dearer(0.0, 97.0, false), 0.0);
    }

    #[test]
    fn tone_mapping_speed_takes_the_fastest_short_and_long_runs() {
        // Runs paired as they came, the slow short one would read 36 / 0.2.
        let (shorts, longs) = ([0.9_f64, 0.6], [1.1_f64, 1.3]);
        let short = shorts.iter().copied().fold(f64::INFINITY, f64::min);
        let long = longs.iter().copied().fold(f64::INFINITY, f64::min);
        let fps = frames_a_second(short, long).unwrap();
        assert!((fps - 72.0).abs() < 1e-9, "{fps}");
        // A long run no slower than the short one, or none at all: nothing.
        assert_eq!(frames_a_second(0.6, 0.62), None);
        assert_eq!(frames_a_second(f64::INFINITY, f64::INFINITY), None);
    }

    #[test]
    fn tells_a_tonemap_opencl_with_bt2390() {
        // jellyfin-ffmpeg's (and Pley's) `-h filter=tonemap_opencl`, cut down.
        let patched = "tonemap_opencl AVOptions:\n   tonemap           <int>        ..FV....... Tonemap algorithm selection (from 0 to 7) (default bt2390)\n     \
            mobius          6            ..FV.......\n     bt2390          7            ..FV.......\n";
        assert!(lists_option(patched, "bt2390"));
        let own = "tonemap_opencl AVOptions:\n   tonemap           <int>        ..FV....... tonemap algorithm selection (from 0 to 6) (default none)\n     \
            mobius          6            ..FV.......\n";
        assert!(!lists_option(own, "bt2390"));
    }

    #[test]
    fn finds_libplacebo_options() {
        // FFmpeg 8's `-h filter=libplacebo`, cut down.
        let eight = "Filter libplacebo\n  Apply various GPU filters from libplacebo\n\
            libplacebo AVOptions:\n   extra_opts        <dictionary> ..FV....... Pass extra libplacebo-specific options\n   \
            shader_cache      <string>     ..FV....... Set shader cache path\n   peak_detect       <boolean>    ..FV.......\n";
        assert!(lists_option(eight, "shader_cache"));
        assert!(lists_option(eight, "peak_detect"));
        // FFmpeg 7.1's has none, though another option's help may name it.
        let seven = "libplacebo AVOptions:\n   extra_opts        <dictionary> ..FV....... unlike shader_cache\n";
        assert!(!lists_option(seven, "shader_cache"));
        assert!(!lists_option("Unknown filter 'libplacebo'.\n", "shader_cache"));
    }

    #[test]
    fn parses_encoder_list() {
        let text = " V....D libx264              libx264 H.264\n V....D h264_nvenc           NVIDIA NVENC\n ------\n A....D aac  AAC\n".to_owned();
        let names = second_column(text);
        assert!(names.contains("libx264"));
        assert!(names.contains("h264_nvenc"));
        assert!(names.contains("aac"));
    }

    #[test]
    fn vulkan_decoding_counts_only_with_frames_in_vulkan_memory() {
        // FFmpeg 9's verbose log, cut down: the decoder's line, then the graph's.
        let on_gpu = "[hevc @ 0000011743e6fe40] Chosen frame pixfmt: p010le (Vulkan ID: 1000156013)\n\
            [graph -1 input from stream 0:0 @ 000001174404c480] w:320 h:240 pixfmt:vulkan tb:1/1000 fr:25/1 sar:1/1 csp:unknown\n";
        assert!(frames_arrive_in(on_gpu, "vulkan"));
        // A GPU without Vulkan video decoding.
        let fell_back = "[hevc @ 000001c1] Failed setup for format vulkan: hwaccel initialisation returned error.\n\
            [graph -1 input from stream 0:0 @ 000001c2] w:320 h:240 pixfmt:p010le tb:1/1000 fr:25/1 sar:1/1 csp:unknown\n";
        assert!(!frames_arrive_in(fell_back, "vulkan"));
        assert!(fell_back.lines().any(hardware_decoder_failed));
        // A codec FFmpeg has no Vulkan decoder for: silently in software.
        let none = "[graph -1 input from stream 0:0 @ 000001fc] w:320 h:240 pixfmt:yuv420p tb:1/1000 fr:25/1 sar:1/1\n";
        assert!(!frames_arrive_in(none, "vulkan"));
        assert!(!none.lines().any(hardware_decoder_failed));
        // Nothing said: not counted.
        assert!(!frames_arrive_in("", "vulkan"));
    }

    #[test]
    fn parses_muxer_list() {
        let text = "File formats:\n D. = Demuxing supported\n .E = Muxing supported\n ---\n  E chromaprint     Chromaprint\n  E mp4             MP4 (MPEG-4 Part 14)\n".to_owned();
        let names = second_column(text);
        assert!(names.contains("chromaprint"));
        assert!(names.contains("mp4"));
    }

    #[test]
    fn parses_filter_list() {
        let text = " ... libplacebo        N->N       Apply various GPU filters\n TSC zscale            V->V       Apply resizing\n".to_owned();
        let names = second_column(text);
        assert!(names.contains("libplacebo"));
        assert!(names.contains("zscale"));
    }

    fn fake(encoders: Vec<EncoderInfo>, tonemappers: Vec<Tonemapper>) -> Ffmpeg {
        Ffmpeg {
            ffmpeg: "ffmpeg".into(),
            ffprobe: "ffprobe".into(),
            caps: Capabilities { encoders, tonemappers, ..Default::default() },
            segment_times_relative: true,
        }
    }

    /// What FFmpeg 9.0's `framecrc` lists of x264's ten frames at 25 a
    /// second, keyframes forced at 0 and 5 (they say no `F=`), with its
    /// B-frames two deep.
    const X264_FRAMECRC: &str = "#software: Lavf63.1.102\n#tb 0: 1/25\n#media_type 0: video\n#codec_id 0: h264\n\
        #dimensions 0: 320x240\n#sar 0: 1/1\n\
        0,         -2,          0,        1,     5254, 0x3951c295, S=1, Quality stats,        8, 0x08310108\n\
        0,         -1,          4,        1,     2404, 0x94a8aaef, F=0x0, S=1, Quality stats,        8, 0x08350109\n\
        0,          0,          2,        1,     1504, 0x5e90e704, F=0x0, S=1, Quality stats,        8, 0x0839010a\n\
        0,          1,          1,        1,     1049, 0xa1ca0ef4, F=0x0, S=1, Quality stats,        8, 0x0839010a\n\
        0,          2,          3,        1,     1114, 0x2b992290, F=0x0, S=1, Quality stats,        8, 0x164a038a\n\
        0,          3,          5,        1,     5352, 0xbc9d4cc9, S=1, Quality stats,        8, 0x16420388\n\
        0,          4,          9,        1,     1853, 0x33dcaf83, F=0x0, S=1, Quality stats,        8, 0x16460389\n";

    #[test]
    fn a_keyframes_reorder_delay_is_read_from_framecrc() {
        assert_eq!(reorder_frames(X264_FRAMECRC, 25.0), Some(2));
        // In a time base of its own; the larger keyframe's counts.
        let listing = "#tb 0: 1/90000\n0, 0, 3600, 3600, 10, 0x1\n0, 3600, 14400, 3600, 10, 0x2, F=0x5\n\
            0, 7200, 7200, 3600, 10, 0x3, F=0x10\n";
        assert_eq!(reorder_frames(listing, 25.0), Some(3));
        // None held back.
        assert_eq!(reorder_frames("#tb 0: 1/25\n0, 0, 0, 1, 10, 0x1\n0, 1, 1, 1, 10, 0x2, F=0x0\n", 25.0), Some(0));
        // A frame decoded after it is shown, a packet without a time, more
        // than is believed, no keyframe, no time base, nothing.
        for listing in [
            "#tb 0: 1/25\n0, 0, 0, 1, 10, 0x1\n0, 2, 1, 1, 10, 0x2, F=0x0\n",
            "#tb 0: 1/25\n0, -9223372036854775808, 0, 1, 10, 0x1\n",
            "#tb 0: 1/25\n0, -9, 0, 1, 10, 0x1\n",
            "#tb 0: 1/25\n0, 0, 1, 1, 10, 0x1, F=0x0\n",
            "0, -2, 0, 1, 10, 0x1\n",
            "",
        ] {
            assert_eq!(reorder_frames(listing, 25.0), None, "{listing}");
        }
    }

    /// The measurement of a hardware encoder's delay, run on x264, whose
    /// delay the transcoder knows ([`crate::plan`]'s reorder delay): its
    /// usual two frames, the automatic preset's quickest rung's too, none
    /// for its own `ultrafast`, and as many as its B-frames without a
    /// pyramid.
    #[tokio::test]
    async fn an_encoders_reorder_delay_is_measured_with_the_jobs_options() {
        if !crate::testing::has_encoder("libx264") {
            return;
        }
        let x264 = enc("libx264", HwAccel::None);
        let measured = |preset: &'static str, auto: bool, extra: &'static [&'static str]| {
            let mut options = crate::plan::encoder_options(&x264, VideoCodec::H264, 1000, None, preset, auto);
            options.extend(extra.iter().map(|o| o.to_string()));
            async move { measure_reorder(Path::new("ffmpeg"), HwAccel::None, &options).await }
        };
        assert_eq!(measured("veryfast", false, &[]).await, Some(2));
        assert_eq!(measured("ultrafast", true, &[]).await, Some(2));
        assert_eq!(measured("ultrafast", false, &[]).await, Some(0));
        assert_eq!(measured("veryfast", false, &["-bf", "1"]).await, Some(1));
        assert_eq!(measured("veryfast", false, &["-bf", "0"]).await, Some(0));
        // An encode that fails.
        assert_eq!(measured("veryfast", false, &["-profile:v", "nonsense"]).await, None);
    }

    fn enc(name: &str, accel: HwAccel) -> EncoderInfo {
        EncoderInfo {
            name: name.into(),
            codec: VideoCodec::H264,
            hardware: accel != HwAccel::None,
            accel,
            main10: false,
            low_power: false,
            max_sizes: Vec::new(),
            reorder_frames: None,
        }
    }

    fn hevc(name: &str, accel: HwAccel, main10: bool) -> EncoderInfo {
        EncoderInfo { codec: VideoCodec::Hevc, main10, ..enc(name, accel) }
    }

    #[test]
    fn encoder_selection() {
        let ff = fake(vec![enc("h264_nvenc", HwAccel::Nvenc), enc("libx264", HwAccel::None)], vec![]);
        assert_eq!(ff.pick_encoder(VideoCodec::H264, HwAccel::Auto).0.unwrap().name, "h264_nvenc");
        assert_eq!(ff.pick_encoder(VideoCodec::H264, HwAccel::None).0.unwrap().name, "libx264");
        let (enc, warning) = ff.pick_encoder(VideoCodec::H264, HwAccel::Qsv);
        assert_eq!(enc.unwrap().name, "libx264");
        assert!(warning.is_some());
    }

    #[test]
    fn main10_encoders_for_hdr() {
        // An 8-bit only hardware encoder doesn't count: x265 does.
        let ff = fake(vec![hevc("hevc_qsv", HwAccel::Qsv, false), hevc("libx265", HwAccel::None, true)], vec![]);
        assert_eq!(ff.pick_main10_encoder(HwAccel::Auto).0.unwrap().name, "libx265");
        assert_eq!(ff.pick_encoder(VideoCodec::Hevc, HwAccel::Auto).0.unwrap().name, "hevc_qsv");
        let ff = fake(vec![hevc("hevc_nvenc", HwAccel::Nvenc, true), hevc("libx265", HwAccel::None, true)], vec![]);
        assert_eq!(ff.pick_main10_encoder(HwAccel::Auto).0.unwrap().name, "hevc_nvenc");
        // Vulkan encodes only H.264: as if nothing was asked, and no warning.
        assert_eq!(ff.pick_main10_encoder(HwAccel::Vulkan), (ff.caps.encoders.first(), None));
        assert_eq!(ff.pick_main10_encoder(HwAccel::None).0.unwrap().name, "libx265");
        assert_eq!(ff.software_encoder_for(VideoCodec::Hevc, true).unwrap().name, "libx265");
        // None at all.
        let ff = fake(vec![hevc("libx265", HwAccel::None, false)], vec![]);
        assert_eq!(ff.pick_main10_encoder(HwAccel::Auto).0, None);
        assert_eq!(ff.software_encoder_for(VideoCodec::Hevc, true), None);
        assert!(ff.software_encoder_for(VideoCodec::Hevc, false).is_some());
    }

    #[test]
    fn vulkan_on_the_cpu_is_told_apart() {
        let device =
            |line: &str| format!("[AVHWDeviceContext @ 0x55] GPU listing:\n[AVHWDeviceContext @ 0x55] {line}\n");
        assert!(software_vulkan(&device("Device 0 selected: llvmpipe (LLVM 19.1.7, 256 bits) (software) (0x0)")));
        assert!(!software_vulkan(&device("Device 0 selected: NVIDIA GeForce RTX 5070 (discrete) (0x2c05)")));
        assert!(!software_vulkan(&device("Device 1 selected: Intel(R) Arc(tm) Graphics (integrated) (0x7d55)")));
        // Listed, not chosen.
        assert!(!software_vulkan(&device("    1: llvmpipe (LLVM 19.1.7, 256 bits) (software) (0x0)")));
    }

    #[test]
    fn tonemapper_selection_prefers_libplacebo_for_dv() {
        let ff = fake(vec![], vec![Tonemapper::Opencl, Tonemapper::Libplacebo, Tonemapper::Zscale]);
        assert_eq!(ff.pick_tonemapper(TonemapMode::Auto, true, false).0, Some(Tonemapper::Libplacebo));
        assert_eq!(ff.pick_tonemapper(TonemapMode::Auto, false, false).0, Some(Tonemapper::Opencl));
        let ff = fake(vec![], vec![Tonemapper::Zscale]);
        let (choice, warnings) = ff.pick_tonemapper(TonemapMode::Auto, true, false);
        assert_eq!(choice, Some(Tonemapper::Zscale));
        assert!(warnings.iter().any(|w| w.contains("Dolby Vision")));
        // OpenCL with BT.2390 (Pley's FFmpeg) reshapes profile 5 itself.
        let mut ff = fake(vec![], vec![Tonemapper::Opencl]);
        assert!(ff.pick_tonemapper(TonemapMode::Auto, true, false).1.iter().any(|w| w.contains("Dolby Vision")));
        ff.caps.opencl_bt2390 = true;
        assert_eq!(ff.pick_tonemapper(TonemapMode::Auto, true, false), (Some(Tonemapper::Opencl), vec![]));
    }

    #[test]
    fn a_vaapi_encoder_gets_frames_only_from_tone_mappers_that_reach_it() {
        let mut ff = fake(vec![], vec![Tonemapper::Libplacebo, Tonemapper::Opencl, Tonemapper::Zscale]);
        // AMD: libplacebo's Vulkan device made from VAAPI's works, OpenCL's
        // can't be made from it.
        ff.caps.vaapi_tonemappers = vec![Tonemapper::Libplacebo, Tonemapper::Zscale];
        assert_eq!(ff.pick_tonemapper(TonemapMode::Auto, false, true).0, Some(Tonemapper::Libplacebo));
        let (choice, warnings) = ff.pick_tonemapper(TonemapMode::Opencl, false, true);
        assert_eq!(choice, Some(Tonemapper::Libplacebo));
        assert!(warnings.iter().any(|w| w.contains("VAAPI")), "{warnings:?}");
        // Other encoders take any.
        assert_eq!(ff.pick_tonemapper(TonemapMode::Opencl, false, false), (Some(Tonemapper::Opencl), vec![]));

        // Neither reaches it: zimg, on the CPU, always does.
        ff.caps.vaapi_tonemappers = vec![Tonemapper::Zscale];
        assert_eq!(ff.pick_tonemapper(TonemapMode::Auto, false, true).0, Some(Tonemapper::Zscale));
        let (choice, warnings) = ff.pick_tonemapper(TonemapMode::Auto, true, true);
        assert_eq!(choice, Some(Tonemapper::Zscale));
        assert!(warnings.iter().any(|w| w.contains("Dolby Vision")), "{warnings:?}");
        ff.caps.tonemappers = vec![Tonemapper::Opencl];
        let (choice, warnings) = ff.pick_tonemapper(TonemapMode::Auto, false, true);
        assert_eq!(choice, None);
        assert!(warnings.iter().any(|w| w.contains("no tone mapper")), "{warnings:?}");
    }

    /// Pley's FFmpeg's tonemapx reshapes profile 5 on the CPU, where
    /// libplacebo on a CPU's Vulkan comes last. jellyfin-ffmpeg's keeps every
    /// frame's metadata it reshapes by, and isn't given it.
    #[test]
    fn only_pleys_tonemapx_reshapes_profile_5() {
        let mut ff = fake(vec![], vec![Tonemapper::Zscale, Tonemapper::Libplacebo]);
        assert_eq!(ff.pick_tonemapper(TonemapMode::Auto, true, false).0, Some(Tonemapper::Libplacebo));
        assert_eq!(tonemapper_names(&ff.caps), "zscale, libplacebo");
        ff.caps.tonemapx = true;
        ff.caps.ffmpeg_version = Some("7.1.3-Jellyfin".into());
        assert!(!reshapes_on_the_cpu(&ff.caps));
        assert_eq!(ff.pick_tonemapper(TonemapMode::Auto, true, false).0, Some(Tonemapper::Libplacebo));
        let off = vec![DOLBY_VISION_P5_OFF_COLORS.to_owned()];
        assert_eq!(ff.pick_tonemapper(TonemapMode::Zscale, true, false), (Some(Tonemapper::Zscale), off));
        assert_eq!(tonemapper_names(&ff.caps), "tonemapx, zscale, libplacebo");
        ff.caps.ffmpeg_version = Some("9.1-pley".into());
        for mode in [TonemapMode::Auto, TonemapMode::Zscale] {
            assert_eq!(ff.pick_tonemapper(mode, true, false), (Some(Tonemapper::Zscale), vec![]));
            assert_eq!(ff.pick_tonemapper(mode, true, true), (Some(Tonemapper::Zscale), vec![]), "into VAAPI");
        }
        // libplacebo on a GPU comes first, and keeps it.
        ff.caps.tonemappers = vec![Tonemapper::Libplacebo, Tonemapper::Zscale];
        assert_eq!(ff.pick_tonemapper(TonemapMode::Auto, true, false).0, Some(Tonemapper::Libplacebo));
        // The table is named where the Mac's GPU reads it.
        ff.caps.tonemap_lut = true;
        assert_eq!(tonemapper_names(&ff.caps), "libplacebo, tonemapx, zscale");
        ff.caps.vt_tonemap = true;
        assert_eq!(tonemapper_names(&ff.caps), "libplacebo, tonemap_lut, tonemapx, zscale, tonemap_videotoolbox");
    }

    /// The start-up tests of the CPU's tone mappers pass where FFmpeg has
    /// them, on whatever loops this CPU has.
    #[tokio::test]
    async fn the_cpus_tone_mappers_pass_their_start_up_tests() {
        if crate::testing::has_build_filter("tonemapx") {
            assert!(test_tonemapx(Path::new("ffmpeg")).await);
        }
        if crate::testing::has_build_filter("tonemap_lut") {
            assert!(test_tonemap_lut(Path::new("ffmpeg")).await);
        }
    }

    /// The side of a test color's square.
    const SQUARE: usize = 64;

    /// Squares of `colors` (10-bit Y, U, V) side by side, as planar 4:2:0.
    fn squares(colors: &[[u16; 3]]) -> Vec<u8> {
        let plane = |i: usize, side: usize| {
            let row = colors.iter().flat_map(move |c| std::iter::repeat_n(c[i], side)).collect::<Vec<_>>();
            std::iter::repeat_n(row, side).flatten().flat_map(u16::to_le_bytes).collect::<Vec<_>>()
        };
        [plane(0, SQUARE), plane(1, SQUARE / 2), plane(2, SQUARE / 2)].concat()
    }

    /// The 8-bit Y, U, V in the middle of each of `count` squares after
    /// `filters`, from `input`: FFmpeg's arguments for it, and what it reads.
    fn colors_after(input: &[&str], stdin: Vec<u8>, count: usize, filters: &str) -> Vec<[i32; 3]> {
        use std::io::Write;
        let mut child = std::process::Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error"])
            .args(input)
            .args(["-frames:v", "1", "-vf", filters, "-pix_fmt", "yuv420p", "-f", "rawvideo", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut pipe = child.stdin.take().unwrap();
        let writer = std::thread::spawn(move || {
            let _ = pipe.write_all(&stdin);
        });
        let out = child.wait_with_output().unwrap();
        writer.join().unwrap();
        assert!(out.status.success(), "{filters}: {}", String::from_utf8_lossy(&out.stderr));
        let (luma, half) = (SQUARE * SQUARE * count, SQUARE / 2);
        assert_eq!(out.stdout.len(), luma * 3 / 2, "{filters}");
        let chroma = |start: usize, i: usize| out.stdout[start + half * count * (half / 2) + half * i + half / 2];
        (0..count)
            .map(|i| {
                let y = out.stdout[SQUARE * count * half + SQUARE * i + half];
                [y, chroma(luma, i), chroma(luma + luma / 4, i)].map(i32::from)
            })
            .collect()
    }

    /// [`squares`] of HDR10 `colors` after `filters`.
    fn hdr10_after(colors: &[[u16; 3]], filters: &str) -> Vec<[i32; 3]> {
        let size = format!("{}x{SQUARE}", SQUARE * colors.len());
        let input = ["-f", "rawvideo", "-pix_fmt", "yuv420p10le", "-s", &size, "-i", "-"];
        colors_after(&input, squares(colors), colors.len(), &format!("{HDR_TAGS},{filters}"))
    }

    /// The most two sets of colors differ by, in any of their values.
    fn furthest(a: &[[i32; 3]], b: &[[i32; 3]]) -> i32 {
        a.iter().flatten().zip(b.iter().flatten()).map(|(a, b)| (a - b).abs()).max().unwrap()
    }

    /// Gray at 20, 100 and 600 cd/m², and BT.709's red, green and blue and a
    /// skin tone at 100, in BT.2020 with PQ.
    const HDR10_COLORS: [[u16; 3]; 7] = [
        [377, 512, 512],
        [509, 512, 512],
        [674, 512, 512],
        [341, 446, 601],
        [468, 430, 476],
        [238, 654, 536],
        [468, 494, 529],
    ];

    /// The same colors in profile 5's own (IPT-PQ-C2, full range).
    const P5_COLORS: [[u16; 3]; 7] = [
        [365, 511, 512],
        [520, 511, 512],
        [712, 511, 512],
        [341, 726, 715],
        [451, 376, 684],
        [332, 427, 257],
        [467, 549, 558],
    ];

    /// What libplacebo makes of them, in 8-bit BT.709, from either (measured
    /// on Mesa's llvmpipe with `plan::PLACEBO_CURVE`: within 1 of each other).
    const LIBPLACEBO: [[i32; 3]; 7] = [
        [94, 128, 128],
        [167, 128, 128],
        [231, 128, 128],
        [73, 104, 188],
        [144, 73, 86],
        [48, 197, 127],
        [144, 115, 148],
    ];

    /// The table makes libplacebo's picture; tonemapx its grays and skin
    /// tone, with purer primaries. From P010 they make what they make from
    /// planar frames. Whatever peak a title gives, tonemapx leaves nothing
    /// brighter than 100 cd/m² darker than it, up to PQ's 10,000.
    #[test]
    fn the_cpus_tone_mappers_give_hdr10_its_colors() {
        use crate::plan::{tonemap_lut, tonemapx};
        if crate::testing::has_build_filter("tonemapx") {
            let planar = hdr10_after(&HDR10_COLORS, &tonemapx(Some(1000), false, false));
            assert!(furthest(&planar, &LIBPLACEBO) <= 24, "{planar:?}");
            for i in [0, 1, 2, 6] {
                assert!(furthest(&planar[i..=i], &LIBPLACEBO[i..=i]) <= 7, "{planar:?}");
            }
            let p010 = hdr10_after(&HDR10_COLORS, &format!("format=p010le,{}", tonemapx(Some(1000), false, true)));
            assert!(furthest(&planar, &p010) <= 1, "{planar:?} {p010:?}");
            // Gray from 100 to 10,000 cd/m².
            let ramp = [509, 573, 636, 674, 723, 789, 855, 940].map(|y| [y, 512, 512]);
            for peak in [None, Some(1), Some(100), Some(250), Some(600), Some(1000), Some(4000), Some(65_535)] {
                let out = hdr10_after(&ramp, &tonemapx(peak, false, false));
                assert!(out.iter().all(|gray| gray[0] >= out[0][0] - 3), "{peak:?}: {out:?}");
            }
        }
        if crate::testing::has_build_filter("tonemap_lut") {
            let planar = hdr10_after(&HDR10_COLORS, &tonemap_lut(None, false));
            assert!(furthest(&planar, &LIBPLACEBO) <= 2, "{planar:?}");
            let p010 = hdr10_after(&HDR10_COLORS, &format!("format=p010le,{}", tonemap_lut(None, true)));
            assert!(furthest(&planar, &p010) <= 1, "{planar:?} {p010:?}");
        }
    }

    /// Profile 5 reshaped by tonemapx comes out near libplacebo's colors,
    /// its grays and skin tone nearest, from planar frames and from P010 (the
    /// GPUs' decoders'); with its metadata unread, as by zimg's chain, far off.
    #[tokio::test]
    async fn tonemapx_gives_profile_5_its_colors() {
        use crate::plan::{ZSCALE_TONEMAP, tonemapx};
        if !crate::testing::has_build_filter("tonemapx") || !crate::testing::has_encoder("libx265") {
            return;
        }
        let dir = crate::testing::tempdir();
        let (raw, clip) = (dir.path().join("p5.yuv"), dir.path().join("p5.mkv"));
        std::fs::write(&raw, squares(&P5_COLORS).repeat(3)).unwrap();
        let size = format!("{}x{SQUARE}", SQUARE * P5_COLORS.len());
        let made = std::process::Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "yuv420p10le", "-s", &size])
            .arg("-i")
            .arg(&raw)
            .args(["-c:v", "libx265", "-preset", "ultrafast", "-x265-params", "log-level=error:lossless=1"])
            .arg(&clip)
            .status()
            .unwrap();
        assert!(made.success());
        let clip = dolby_vision_clip(Path::new("ffmpeg"), &clip, dir.path()).await.unwrap();
        let p5 = |filters: &str| {
            colors_after(
                &["-i", &clip.to_string_lossy()],
                Vec::new(),
                P5_COLORS.len(),
                &format!("{HDR_TAGS},{filters}"),
            )
        };
        let planar = p5(&tonemapx(None, true, false));
        assert!(furthest(&planar, &LIBPLACEBO) <= 36, "{planar:?}");
        for i in [0, 1, 2, 6] {
            assert!(furthest(&planar[i..=i], &LIBPLACEBO[i..=i]) <= 7, "{planar:?}");
        }
        let p010 = p5(&format!("format=p010le,{}", tonemapx(None, true, true)));
        assert!(furthest(&p010, &planar) <= 1, "{p010:?} {planar:?}");
        for unread in [tonemapx(None, false, false), ZSCALE_TONEMAP.to_owned()] {
            let off = p5(&unread);
            assert!(furthest(&off, &LIBPLACEBO) > 60, "{unread}: {off:?}");
        }
    }
}
