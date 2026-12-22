//! What's set before the database opens ([ops.md](../../../specs/ops.md#configuration)):
//! flags win over environment variables (`BOSH_…`), which win over
//! `bosh.toml` in the data folder. Everything else is in the database,
//! changed in Settings.

use std::ffi::OsString;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// The server's TCP port (and iroh's UDP port): "BOSH" on a phone keypad.
pub const DEFAULT_PORT: u16 = 2674;

/// The UDP port Jellyfin's apps ask for servers on.
pub const DEFAULT_DISCOVERY_PORT: u16 = 7359;

/// The config file's name, in the data folder.
pub const FILE_NAME: &str = "bosh.toml";

/// The options every command takes, from flags or the environment.
#[derive(clap::Args, Debug, Default, Clone)]
pub struct Flags {
    /// The data folder [default: ~/.local/share/bosh on Linux,
    /// ~/Library/Application Support/bosh on macOS, %LOCALAPPDATA%\bosh on Windows]
    #[arg(long, env = "BOSH_DATA_DIR", value_name = "FOLDER", global = true)]
    pub data_dir: Option<PathBuf>,

    /// Where to listen: an address and port, or a port alone [default: every address, port 2674]
    #[arg(long, env = "BOSH_LISTEN", value_name = "ADDRESS", global = true)]
    pub listen: Option<String>,

    /// The UDP port to answer Jellyfin apps looking for servers on; apps look on 7359 alone, so 0 (any free port) is for tests [default: 7359]
    #[arg(long, env = "BOSH_DISCOVERY_PORT", value_name = "PORT", global = true)]
    pub discovery_port: Option<u16>,

    /// Log levels: one for everything (`info`), or per area as well (`info,scan=debug`) [default: info]
    #[arg(long, env = "BOSH_LOG", value_name = "LEVELS", global = true)]
    pub log: Option<String>,

    /// How log lines are written [default: text]
    #[arg(long, env = "BOSH_LOG_FORMAT", value_enum, global = true)]
    pub log_format: Option<LogFormat>,

    /// The transcoder the server runs beside it [default: bosh-transcoder in the server's own folder]
    #[arg(long, env = "BOSH_TRANSCODER", value_name = "PROGRAM", global = true)]
    pub transcoder: Option<PathBuf>,

    /// FFmpeg, which the transcoder runs [default: ffmpeg from PATH]
    #[arg(long, env = "BOSH_FFMPEG", value_name = "PROGRAM", global = true)]
    pub ffmpeg: Option<PathBuf>,

    /// FFprobe, which the transcoder runs [default: ffprobe from PATH]
    #[arg(long, env = "BOSH_FFPROBE", value_name = "PROGRAM", global = true)]
    pub ffprobe: Option<PathBuf>,

    /// Reverse proxies whose forwarded headers say each client's own address, separated by commas: addresses or networks holding proxies alone (`127.0.0.1,::1`), never every address or a wide public network; set here, Settings → Network only shows them [default: the list Settings → Network keeps, none at first]
    #[arg(long, env = TRUSTED_PROXIES_VAR, value_name = "ADDRESSES", global = true)]
    pub trusted_proxies: Option<String>,

    /// Tailscale's LocalAPI socket, for signing in on the tailnet (a named pipe's name on Windows) [default: where Tailscale's own clients look on this system]
    #[arg(long, env = "BOSH_TAILSCALE_SOCKET", value_name = "PATH", global = true)]
    pub tailscale_socket: Option<PathBuf>,

    /// Whether clap took `trusted_proxies` from `BOSH_TRUSTED_PROXIES`
    /// rather than the flag ([`Flags::note_sources`]).
    #[arg(skip)]
    pub trusted_proxies_from_env: bool,
}

impl Flags {
    /// Notes where clap found what `matches` gave: a flag, or the
    /// environment.
    pub fn note_sources(&mut self, matches: &clap::ArgMatches) {
        self.trusted_proxies_from_env =
            matches.value_source("trusted_proxies") == Some(clap::parser::ValueSource::EnvVariable);
    }
}

/// How log lines are written.
#[derive(clap::ValueEnum, Deserialize, Debug, Default, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LogFormat {
    /// One line per event, for people.
    #[default]
    Text,
    /// JSON lines, for collectors.
    Json,
}

/// `bosh.toml`. The data folder isn't in it: it's where the file is.
#[derive(Deserialize, Debug, Default)]
#[serde(deny_unknown_fields)]
struct File {
    listen: Option<String>,
    discovery_port: Option<u16>,
    log: Option<String>,
    log_format: Option<LogFormat>,
    transcoder: Option<PathBuf>,
    ffmpeg: Option<PathBuf>,
    ffprobe: Option<PathBuf>,
    places_file: Option<PathBuf>,
    trusted_proxies: Option<Vec<String>>,
    tailscale_socket: Option<PathBuf>,
}

/// The configuration the server runs with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub data_dir: PathBuf,
    pub listen: SocketAddr,
    /// The UDP port Jellyfin apps looking for servers are answered on.
    pub discovery_port: u16,
    /// Log levels, in `EnvFilter`'s syntax; checked when logging starts.
    pub log: String,
    pub log_format: LogFormat,
    /// The managed transcoder's program.
    pub transcoder: PathBuf,
    /// FFmpeg's programs, for the transcoder; its own defaults when not set.
    pub ffmpeg: Option<PathBuf>,
    pub ffprobe: Option<PathBuf>,
    /// A country list for places beside addresses (ops.md#places-for-addresses),
    /// in place of DB-IP's downloaded one; from the data folder when relative.
    pub places_file: Option<PathBuf>,
    /// The reverse proxies whose forwarded headers are believed
    /// ([remote.md](../../../specs/remote.md#named-proxies)), and what set
    /// them: when none of the file, the environment or a flag names a
    /// list, Settings → Network keeps it.
    pub trusted_proxies: Option<(proxies::Trusted, proxies::SetBy)>,
    /// Tailscale's LocalAPI socket (accounts.md#tailscale); found as
    /// Tailscale's clients find it when not set.
    pub tailscale_socket: Option<PathBuf>,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("this system has no default data folder: give one with --data-dir or BOSH_DATA_DIR")]
    NoDataDir,
    #[error("can't find the current folder, to make {0} absolute: {1}")]
    Relative(PathBuf, #[source] io::Error),
    #[error("can't read {0}: {1}")]
    Read(PathBuf, #[source] io::Error),
    #[error("{0}: {1}")]
    Parse(PathBuf, #[source] Box<toml::de::Error>),
    #[error(
        "`{0}` isn't an address to listen on: give an address and port (`192.168.1.10:2674`, `[::]:2674`) or a port (`2674`)"
    )]
    Listen(String),
    #[error("trusted proxies: {0}")]
    TrustedProxies(#[from] proxies::BadNetwork),
    #[error("trusted proxies: {0} {1}: list only the proxies' own addresses, or networks holding proxies alone")]
    TooWide(proxies::Network, &'static str),
}

impl Config {
    /// The configuration from `flags` (which clap fills from the
    /// environment too) and the data folder's config file.
    pub fn resolve(flags: &Flags) -> Result<Self, ConfigError> {
        let data_dir = match &flags.data_dir {
            Some(dir) => absolute(dir)?,
            None => default_data_dir(&|name| std::env::var_os(name)).ok_or(ConfigError::NoDataDir)?,
        };
        let file = read_file(&data_dir.join(FILE_NAME))?;
        let listen = match flags.listen.as_deref().or(file.listen.as_deref()) {
            Some(value) => parse_listen(value)?,
            None => SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), DEFAULT_PORT),
        };
        let trusted_proxies = trusted_proxies(
            flags.trusted_proxies.as_deref(),
            flags.trusted_proxies_from_env,
            std::env::var(TRUSTED_PROXIES_VAR).ok().as_deref(),
            file.trusted_proxies.as_deref(),
        )?;
        Ok(Self {
            listen,
            trusted_proxies,
            discovery_port: flags.discovery_port.or(file.discovery_port).unwrap_or(DEFAULT_DISCOVERY_PORT),
            log: flags.log.clone().or(file.log).unwrap_or_else(|| "info".to_owned()),
            log_format: flags.log_format.or(file.log_format).unwrap_or_default(),
            transcoder: program(flags.transcoder.as_deref(), file.transcoder, &data_dir)?
                .unwrap_or_else(default_transcoder),
            ffmpeg: program(flags.ffmpeg.as_deref(), file.ffmpeg, &data_dir)?,
            ffprobe: program(flags.ffprobe.as_deref(), file.ffprobe, &data_dir)?,
            places_file: file.places_file.map(|p| if p.is_absolute() { p } else { data_dir.join(p) }),
            tailscale_socket: flags.tailscale_socket.clone().or(file.tailscale_socket),
            data_dir,
        })
    }

    /// Refuses trusted proxies holding a network Settings would refuse as
    /// too wide: anyone in it could say who they are. Only the server uses
    /// them, so the other commands don't ask.
    pub fn refuse_wide_proxies(&self) -> Result<(), ConfigError> {
        match self.trusted_proxies.as_ref().and_then(|(trusted, _)| trusted.too_wide()) {
            Some((network, proxies::Refusal::Everyone)) => Err(ConfigError::TooWide(network, "is every address")),
            Some((network, _)) => Err(ConfigError::TooWide(network, "is too much of the internet")),
            None => Ok(()),
        }
    }
}

/// The environment variable that names the trusted proxies.
const TRUSTED_PROXIES_VAR: &str = "BOSH_TRUSTED_PROXIES";

/// The trusted proxies from `given` (a flag's, or the environment's when
/// clap took it from there: `from_env`), else the environment's `env`,
/// else the file's `listed`, and which set them; none when none names one
/// (an empty one doesn't), for Settings to keep.
fn trusted_proxies(
    given: Option<&str>,
    from_env: bool,
    env: Option<&str>,
    listed: Option<&[String]>,
) -> Result<Option<(proxies::Trusted, proxies::SetBy)>, ConfigError> {
    // A flag passed empty sets nothing, so the environment's does.
    let named = |list: &&str| !list.trim().is_empty();
    let set = match given.filter(named) {
        Some(given) => Some((given, if from_env { proxies::SetBy::Environment } else { proxies::SetBy::Flag })),
        None => env.filter(named).map(|env| (env, proxies::SetBy::Environment)),
    };
    if let Some((list, set_by)) = set {
        return Ok(Some((proxies::Trusted::parse(list)?, set_by)));
    }
    match listed {
        Some(listed) if !listed.is_empty() => {
            let trusted = listed.iter().map(|one| one.parse::<proxies::Network>()).collect::<Result<_, _>>()?;
            Ok(Some((trusted, proxies::SetBy::File)))
        }
        _ => Ok(None),
    }
}

/// A program's path, from a flag or the config file: a bare name is found
/// in `PATH` when it's run; a relative path is from the current folder for
/// a flag, and from the data folder, where the file is, for the file.
fn program(flag: Option<&Path>, file: Option<PathBuf>, data_dir: &Path) -> Result<Option<PathBuf>, ConfigError> {
    let bare = |path: &Path| path.components().count() == 1 && path.is_relative();
    Ok(match (flag, file) {
        (Some(path), _) if bare(path) => Some(path.to_owned()),
        (Some(path), _) => Some(absolute(path)?),
        (None, Some(path)) if bare(&path) || path.is_absolute() => Some(path),
        (None, Some(path)) => Some(data_dir.join(path)),
        (None, None) => None,
    })
}

/// `bosh-transcoder` beside the server's own program, as the release
/// archives, the Docker image and the packages put it; from `PATH` when the
/// server's folder can't be told.
fn default_transcoder() -> PathBuf {
    let name = format!("bosh-transcoder{}", std::env::consts::EXE_SUFFIX);
    match std::env::current_exe() {
        Ok(exe) => exe.parent().map_or_else(|| PathBuf::from(&name), |dir| dir.join(&name)),
        Err(_) => PathBuf::from(name),
    }
}

/// The platform's folder for an account's own data, with `bosh` in it
/// (the service's folder is set by its unit or installer). Only absolute
/// paths count, as the XDG specification says.
fn default_data_dir(var: &dyn Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let absolute = |name: &str| var(name).map(PathBuf::from).filter(|path| path.is_absolute());
    let base = if cfg!(windows) {
        absolute("LOCALAPPDATA")?
    } else if cfg!(target_os = "macos") {
        absolute("HOME")?.join("Library").join("Application Support")
    } else {
        absolute("XDG_DATA_HOME").or_else(|| Some(absolute("HOME")?.join(".local").join("share")))?
    };
    Some(base.join("bosh"))
}

fn absolute(path: &Path) -> Result<PathBuf, ConfigError> {
    std::path::absolute(path).map_err(|err| ConfigError::Relative(path.to_owned(), err))
}

/// The config file, or nothing set when there's none.
fn read_file(path: &Path) -> Result<File, ConfigError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(File::default()),
        Err(err) => return Err(ConfigError::Read(path.to_owned(), err)),
    };
    toml::from_str(&text).map_err(|err| ConfigError::Parse(path.to_owned(), Box::new(err)))
}

/// `address:port`, `[v6 address]:port`, or a port alone (every address).
fn parse_listen(value: &str) -> Result<SocketAddr, ConfigError> {
    let value = value.trim();
    if let Ok(port) = value.parse::<u16>() {
        return Ok(SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port));
    }
    value.parse().map_err(|_| ConfigError::Listen(value.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flags(dir: &Path) -> Flags {
        Flags { data_dir: Some(dir.to_owned()), ..Flags::default() }
    }

    #[test]
    fn defaults_without_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let config = Config::resolve(&flags(dir.path())).unwrap();
        assert_eq!(config.data_dir, dir.path());
        assert_eq!(config.listen, "0.0.0.0:2674".parse().unwrap());
        assert_eq!(config.discovery_port, DEFAULT_DISCOVERY_PORT);
        assert_eq!(config.log, "info");
        assert_eq!(config.log_format, LogFormat::Text);
    }

    #[test]
    fn the_file_fills_in_what_flags_leave() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(FILE_NAME),
            "listen = \"8000\"\ndiscovery_port = 7400\nlog = \"debug\"\nlog_format = \"json\"\n",
        )
        .unwrap();
        let config = Config::resolve(&Flags { log: Some("warn".into()), ..flags(dir.path()) }).unwrap();
        assert_eq!(config.listen, "0.0.0.0:8000".parse().unwrap());
        assert_eq!(config.discovery_port, 7400);
        assert_eq!(config.log, "warn", "a flag wins over the file");
        assert_eq!(config.log_format, LogFormat::Json);
    }

    #[test]
    fn an_unknown_key_in_the_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(FILE_NAME), "data_dir = \"/elsewhere\"\n").unwrap();
        let err = Config::resolve(&flags(dir.path())).unwrap_err();
        assert!(matches!(err, ConfigError::Parse(..)), "{err}");
        assert!(err.to_string().contains("data_dir"), "{err}");
    }

    #[test]
    fn the_default_data_folder() {
        let vars = |pairs: &'static [(&str, &str)]| {
            move |name: &str| pairs.iter().find(|(n, _)| *n == name).map(|(_, v)| OsString::from(v))
        };
        if cfg!(windows) {
            let found = default_data_dir(&vars(&[("LOCALAPPDATA", r"C:\Users\a\AppData\Local")]));
            assert_eq!(found, Some(PathBuf::from(r"C:\Users\a\AppData\Local\bosh")));
        } else if cfg!(target_os = "macos") {
            let found = default_data_dir(&vars(&[("HOME", "/Users/a")]));
            assert_eq!(found, Some(PathBuf::from("/Users/a/Library/Application Support/bosh")));
        } else {
            let found = default_data_dir(&vars(&[("HOME", "/home/a")]));
            assert_eq!(found, Some(PathBuf::from("/home/a/.local/share/bosh")));
            let found = default_data_dir(&vars(&[("HOME", "/home/a"), ("XDG_DATA_HOME", "/data")]));
            assert_eq!(found, Some(PathBuf::from("/data/bosh")));
            let found = default_data_dir(&vars(&[("HOME", "/home/a"), ("XDG_DATA_HOME", "relative")]));
            assert_eq!(found, Some(PathBuf::from("/home/a/.local/share/bosh")));
        }
        assert_eq!(default_data_dir(&vars(&[])), None);
    }

    #[test]
    fn the_example_file_is_valid() {
        let example: File = toml::from_str(include_str!("../bosh.example.toml")).unwrap();
        assert!(example.listen.is_none(), "every option in it is commented out");
        let uncommented: String = include_str!("../bosh.example.toml")
            .lines()
            .filter_map(|line| line.strip_prefix("# ").filter(|rest| rest.contains(" = ")))
            .map(|line| format!("{line}\n"))
            .collect();
        let all: File = toml::from_str(&uncommented).unwrap();
        assert_eq!(parse_listen(all.listen.as_deref().unwrap()).unwrap().port(), DEFAULT_PORT);
        assert_eq!(all.discovery_port, Some(DEFAULT_DISCOVERY_PORT));
        assert_eq!(all.log.as_deref(), Some("info"));
        assert_eq!(all.log_format, Some(LogFormat::Text));
        assert!(all.transcoder.is_some() && all.ffmpeg.is_some() && all.ffprobe.is_some());
        assert!(all.places_file.is_some());
        assert!(all.trusted_proxies.is_some_and(|list| !list.is_empty()));
    }

    #[test]
    fn trusted_proxies_from_the_file_or_a_flag() {
        use proxies::SetBy;
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Config::resolve(&flags(dir.path())).unwrap().trusted_proxies, None, "Settings keeps them");
        std::fs::write(dir.path().join(FILE_NAME), "trusted_proxies = [\"127.0.0.1\", \"fd00::/8\"]\n").unwrap();
        let config = Config::resolve(&flags(dir.path())).unwrap();
        let file = (proxies::Trusted::parse("127.0.0.1, fd00::/8").unwrap(), SetBy::File);
        assert_eq!(config.trusted_proxies, Some(file.clone()));
        let flag = Flags { trusted_proxies: Some("10.0.0.0/8,::1".into()), ..flags(dir.path()) };
        let flagged = (proxies::Trusted::parse("10.0.0.0/8 ::1").unwrap(), SetBy::Flag);
        assert_eq!(Config::resolve(&flag).unwrap().trusted_proxies, Some(flagged));
        let list = proxies::Trusted::parse("::1").unwrap();
        assert_eq!(
            trusted_proxies(Some("::1"), true, Some("::1"), None).unwrap(),
            Some((list.clone(), SetBy::Environment))
        );
        // A flag equal to the environment's is still the flag's.
        assert_eq!(trusted_proxies(Some("::1"), false, Some("::1"), None).unwrap(), Some((list, SetBy::Flag)));
        assert_eq!(trusted_proxies(Some(" "), true, Some(" "), None).unwrap(), None, "an empty one names none");
        assert_eq!(trusted_proxies(None, false, None, Some(&[])).unwrap(), None);
        let env = proxies::Trusted::parse("10.0.0.2").unwrap();
        assert_eq!(
            trusted_proxies(Some(""), false, Some("10.0.0.2"), None).unwrap(),
            Some((env, SetBy::Environment)),
            "a flag passed empty leaves the environment's"
        );
        let empty = Flags { trusted_proxies: Some(String::new()), ..flags(dir.path()) };
        assert_eq!(Config::resolve(&empty).unwrap().trusted_proxies, Some(file), "the file's, then");
        let bad = Flags { trusted_proxies: Some("10.0.0.0/8, proxy.example.org".into()), ..flags(dir.path()) };
        let err = Config::resolve(&bad).unwrap_err();
        assert!(matches!(err, ConfigError::TrustedProxies(_)), "{err}");
        assert!(err.to_string().contains("proxy.example.org"), "{err}");
        for (wide, why) in [("0.0.0.0/0", "every address"), ("::/0", "every address"), ("198.0.0.0/8", "too much")] {
            let listed = Flags { trusted_proxies: Some(format!("::1,{wide}")), ..flags(dir.path()) };
            let err = Config::resolve(&listed).unwrap().refuse_wide_proxies().unwrap_err().to_string();
            assert!(err.contains(wide) && err.contains(why), "{err}");
        }
        assert!(config.refuse_wide_proxies().is_ok());
    }

    #[test]
    fn a_places_file_relative_to_the_file_is_from_the_data_folder() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Config::resolve(&flags(dir.path())).unwrap().places_file, None);
        std::fs::write(dir.path().join(FILE_NAME), "places_file = \"lists/countries.mmdb\"\n").unwrap();
        let config = Config::resolve(&flags(dir.path())).unwrap();
        assert_eq!(config.places_file, Some(dir.path().join("lists/countries.mmdb")));
    }

    #[test]
    fn the_transcoder_is_beside_the_server_unless_set() {
        let dir = tempfile::tempdir().unwrap();
        let config = Config::resolve(&flags(dir.path())).unwrap();
        let exe = std::env::current_exe().unwrap();
        assert_eq!(config.transcoder.parent(), exe.parent());
        assert!(config.transcoder.file_name().unwrap().to_string_lossy().starts_with("bosh-transcoder"));
        assert_eq!((config.ffmpeg, config.ffprobe), (None, None));
        // Absolute on every system ("/opt/t" isn't, on Windows); TOML's
        // literal strings keep a Windows path's backslashes.
        let (transcoder, ffprobe) = (dir.path().join("opt").join("t"), dir.path().join("opt").join("ffprobe"));
        let file = format!("transcoder = '{}'\nffprobe = '{}'\n", transcoder.display(), ffprobe.display());
        std::fs::write(dir.path().join(FILE_NAME), file).unwrap();
        let config = Config::resolve(&flags(dir.path())).unwrap();
        assert_eq!(config.transcoder, transcoder);
        assert_eq!(config.ffprobe.as_deref(), Some(ffprobe.as_path()));
    }

    #[test]
    fn programs_relative_to_the_file_are_from_the_data_folder() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(FILE_NAME), "transcoder = \"bin/t\"\nffmpeg = \"ffmpeg9\"\n").unwrap();
        let config = Config::resolve(&flags(dir.path())).unwrap();
        assert_eq!(config.transcoder, dir.path().join("bin/t"));
        assert_eq!(config.ffmpeg.as_deref(), Some(Path::new("ffmpeg9")), "a bare name is found in PATH");
        let config = Config::resolve(&Flags { ffmpeg: Some("tools/ffmpeg".into()), ..flags(dir.path()) }).unwrap();
        let ffmpeg = config.ffmpeg.unwrap();
        assert!(ffmpeg.is_absolute() && ffmpeg.ends_with("tools/ffmpeg"), "a flag's is from the current folder");
    }

    #[test]
    fn listen_forms() {
        assert_eq!(parse_listen("2675").unwrap(), "0.0.0.0:2675".parse().unwrap());
        assert_eq!(parse_listen(" 127.0.0.1:80 ").unwrap(), "127.0.0.1:80".parse().unwrap());
        assert_eq!(parse_listen("[::1]:2674").unwrap(), "[::1]:2674".parse().unwrap());
        for bad in ["", "localhost:2674", ":2674", "70000", "::1"] {
            assert!(matches!(parse_listen(bad), Err(ConfigError::Listen(_))), "{bad}");
        }
    }

    #[test]
    fn a_relative_data_folder_is_made_absolute() {
        let config = Config::resolve(&Flags { data_dir: Some("no-such-folder".into()), ..Flags::default() }).unwrap();
        assert!(config.data_dir.is_absolute());
        assert!(config.data_dir.ends_with("no-such-folder"));
    }
}
