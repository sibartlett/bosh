//! Settings from the environment ([ops.md](../../../specs/ops.md#settings-from-the-environment)):
//! what's kept in the database and changed in Settings, set by whoever runs
//! the server instead. They always win over what Settings saved. Secrets are
//! kept in memory alone; the database notes Bosh's address, to tell when it
//! changes, and the sign-in provider, whose links it holds. An error names the variable, never what's in it.

use std::ffi::OsString;
use std::io::{self, Read};
use std::path::PathBuf;

use accounts::sso::ConfiguredProvider;
use away::{Address, Way};
use integrations::{Configured, SettingsError};
use serde_json::json;
use zeroize::Zeroizing;

/// The longest value read from a `…_FILE`'s file, in bytes.
const FILE_AT_MOST: usize = 4096;

/// What `bosh --help` says of them.
pub const HELP: &str = "\
Settings from the environment, which Settings then only shows:
  BOSH_BACKUP_DIR
          The folder backups go to, a full path. `bosh backup` and
          `bosh restore` read it too
  BOSH_ADDRESS, BOSH_ADDRESS_WAY
          Bosh's address, as bosh.example.com, and how it's reached: proxy,
          funnel, tailscale or home_https
  BOSH_OIDC_ISSUER, BOSH_OIDC_CLIENT_ID, BOSH_OIDC_CLIENT_SECRET,
  BOSH_OIDC_NAME
          The single sign-on provider, and its name for the sign-in button.
          BOSH_OIDC_CLIENT_SECRET_FILE names a file to read the secret from
          instead
  BOSH_SMTP_HOST, BOSH_SMTP_PORT, BOSH_SMTP_ENCRYPTION, BOSH_SMTP_FROM,
  BOSH_SMTP_USERNAME, BOSH_SMTP_PASSWORD
          The mail server. BOSH_SMTP_USERNAME_FILE and BOSH_SMTP_PASSWORD_FILE
          name a file to read each from instead
  BOSH_TMDB_API_KEY
          Your TMDB API key, or read access token. BOSH_TMDB_API_KEY_FILE
          names a file to read it from instead";

#[derive(Debug, thiserror::Error)]
pub enum EnvironmentError {
    #[error("{0} isn't readable text")]
    NotText(String),
    #[error("{0} and {0}_FILE are both set: set only one")]
    Both(String),
    #[error("can't read the file {0} names: {1}")]
    File(String, #[source] io::Error),
    #[error("the file {0} names is empty")]
    FileEmpty(String),
    #[error("the file {0} names is too long: it holds the value alone")]
    FileTooLong(String),
    #[error("{0} can't be used: it's {1}")]
    Invalid(String, &'static str),
    #[error("the connection the environment sets can't be used: {0}")]
    Settings(#[from] SettingsError),
    #[error("{0} is only partly set: set {1} too")]
    Part(&'static str, String),
}

/// The variables, blank ones as if they weren't set: Docker Compose passes
/// one left empty in its `.env` as an empty one.
struct Vars<'a>(&'a dyn Fn(&str) -> Option<OsString>);

impl Vars<'_> {
    fn given(&self, name: &str) -> Result<Option<String>, EnvironmentError> {
        let Some(value) = (self.0)(name) else { return Ok(None) };
        let value = value.into_string().map_err(|_| EnvironmentError::NotText(name.to_owned()))?;
        Ok((!value.trim().is_empty()).then_some(value))
    }

    /// `name`, without the spaces around it, checked: what it should be is
    /// said when it isn't.
    fn checked<T>(
        &self,
        name: &str,
        should_be: &'static str,
        check: impl FnOnce(&str) -> Option<T>,
    ) -> Result<Option<T>, EnvironmentError> {
        let Some(value) = self.given(name)? else { return Ok(None) };
        let checked = check(value.trim()).ok_or_else(|| EnvironmentError::Invalid(name.to_owned(), should_be))?;
        Ok(Some(checked))
    }

    /// `name`, or what the file `name_FILE` names holds, without the line's
    /// end; checked as [`Vars::checked`] does.
    fn secret(
        &self,
        name: &str,
        should_be: &'static str,
        check: impl FnOnce(&str) -> bool,
    ) -> Result<Option<String>, EnvironmentError> {
        let from_file = format!("{name}_FILE");
        let (value, from) = match (self.given(name)?, self.given(&from_file)?) {
            (Some(_), Some(_)) => return Err(EnvironmentError::Both(name.to_owned())),
            (Some(value), None) => (value, name.to_owned()),
            (None, Some(path)) => (read(&path, &from_file)?, from_file),
            (None, None) => return Ok(None),
        };
        let value = value.trim_end_matches(['\r', '\n']).to_owned();
        if check(&value) { Ok(Some(value)) } else { Err(EnvironmentError::Invalid(from, should_be)) }
    }
}

/// What the file at `path`, which `name` gave, holds. An error doesn't say
/// the path: it may be the secret, set by mistake where its file goes.
fn read(path: &str, name: &str) -> Result<String, EnvironmentError> {
    let failed = |err| EnvironmentError::File(name.to_owned(), err);
    let mut held = Vec::new();
    let file = std::fs::File::open(path.trim()).map_err(failed)?;
    file.take(FILE_AT_MOST as u64 + 1).read_to_end(&mut held).map_err(failed)?;
    if held.len() > FILE_AT_MOST {
        return Err(EnvironmentError::FileTooLong(name.to_owned()));
    }
    let text = String::from_utf8(held).map_err(|_| EnvironmentError::NotText(format!("the file {name} names")))?;
    // Some editors on Windows start a file with a byte order mark.
    let text = text.trim_start_matches('\u{feff}');
    if text.trim().is_empty() {
        return Err(EnvironmentError::FileEmpty(name.to_owned()));
    }
    Ok(text.to_owned())
}

/// What the environment sets.
#[derive(Debug, Default)]
pub struct Settings {
    /// Bosh's address.
    pub address: Option<Address>,
    /// The folder backups go to.
    pub backup_folder: Option<PathBuf>,
    /// Connections: the mail server, and TMDB.
    pub connections: Vec<Configured>,
    /// The single sign-on provider.
    pub sign_on: Option<ConfiguredProvider>,
}

/// What the environment sets, `var` giving its variables.
pub fn settings(var: &dyn Fn(&str) -> Option<OsString>) -> Result<Settings, EnvironmentError> {
    let vars = Vars(var);
    Ok(Settings {
        address: address(&vars)?,
        backup_folder: backup_folder(var)?,
        connections: mail_server(&vars)?.into_iter().chain(tmdb(&vars)?).collect(),
        sign_on: sign_on(&vars)?,
    })
}

/// The folder backups go to, for the commands that make one as well as the
/// server. Whether it's there is told as each backup is made: it may be a
/// share that's back by then.
pub fn backup_folder(var: &dyn Fn(&str) -> Option<OsString>) -> Result<Option<PathBuf>, EnvironmentError> {
    Vars(var).checked("BOSH_BACKUP_DIR", "not a full path, such as /backups", |folder| {
        Some(PathBuf::from(folder)).filter(|folder| folder.is_absolute())
    })
}

/// The owner's key. `BOSH_TMDB_KEY` is the project's, read as Bosh is built.
fn tmdb(vars: &Vars) -> Result<Option<Configured>, EnvironmentError> {
    let should_be = "not a TMDB API key or read access token";
    let Some(key) = vars.secret("BOSH_TMDB_API_KEY", should_be, |key| metadata_tmdb::valid_key(key.trim()))? else {
        return Ok(None);
    };
    let settings = json!({ metadata_tmdb::API_KEY: key.trim() });
    Ok(Some(Configured::new(&metadata_tmdb::Tmdb::default(), metadata_tmdb::CONFIGURED, settings)?))
}

/// All of it or none: a provider that isn't given its secret turns every
/// sign-in down, and the button needs a name.
fn sign_on(vars: &Vars) -> Result<Option<ConfiguredProvider>, EnvironmentError> {
    let issuer = vars.checked("BOSH_OIDC_ISSUER", "not an address, such as https://auth.example.com", |issuer| {
        oidc::valid_issuer(issuer).then(|| issuer.to_owned())
    })?;
    let client_id = vars.checked("BOSH_OIDC_CLIENT_ID", "too long, or more than one line", |id| {
        oidc::valid_credential(id).then(|| id.to_owned())
    })?;
    let secret = vars.secret("BOSH_OIDC_CLIENT_SECRET", "too long, or more than one line", oidc::valid_credential)?;
    let name = vars.checked("BOSH_OIDC_NAME", "too long, or more than one line", accounts::sso::provider_name)?;
    let missing = missing([
        (issuer.is_none(), "BOSH_OIDC_ISSUER"),
        (client_id.is_none(), "BOSH_OIDC_CLIENT_ID"),
        (secret.is_none(), "BOSH_OIDC_CLIENT_SECRET (or BOSH_OIDC_CLIENT_SECRET_FILE)"),
        (name.is_none(), "BOSH_OIDC_NAME"),
    ]);
    match (issuer, client_id, secret, name) {
        (None, None, None, None) => Ok(None),
        (Some(issuer), Some(client_id), Some(secret), Some(name)) => Ok(Some(ConfiguredProvider {
            kind: oidc::KIND,
            name,
            settings: json!({ "issuer": issuer, "client_id": client_id }),
            secret: Zeroizing::new(secret.trim().to_owned()),
        })),
        _ => Err(EnvironmentError::Part("single sign-on", missing.join(", "))),
    }
}

/// The names of what's missing.
fn missing<const N: usize>(parts: [(bool, &'static str); N]) -> Vec<&'static str> {
    parts.into_iter().filter_map(|(missing, name)| missing.then_some(name)).collect()
}

/// Both variables or neither: a name can't tell how it's reached (Tailscale
/// Serve and Funnel share one), nor whether that's from the internet.
fn address(vars: &Vars) -> Result<Option<Address>, EnvironmentError> {
    let name = vars.checked("BOSH_ADDRESS", "not a name, such as bosh.example.com", away::name::parse)?;
    let way = vars.checked("BOSH_ADDRESS_WAY", "not proxy, funnel, tailscale or home_https", |way| {
        Way::parse(&way.to_ascii_lowercase()).filter(|way| *way != Way::Home)
    })?;
    match (name, way) {
        (None, None) => Ok(None),
        (Some(name), Some(way)) => Ok(Some(Address { way, name: Some(name) })),
        (Some(_), None) => Err(EnvironmentError::Part(
            "Bosh's address",
            "BOSH_ADDRESS_WAY (to proxy, funnel, tailscale or home_https)".to_owned(),
        )),
        (None, Some(_)) => Err(EnvironmentError::Part("Bosh's address", "BOSH_ADDRESS".to_owned())),
    }
}

fn mail_server(vars: &Vars) -> Result<Option<Configured>, EnvironmentError> {
    let host = vars.checked("BOSH_SMTP_HOST", "not a server's name, such as smtp.example.com", |host| {
        smtp::valid_host(host).then(|| host.to_owned())
    })?;
    let encryption = vars.checked("BOSH_SMTP_ENCRYPTION", "neither starttls nor tls", |encryption| {
        ["STARTTLS", "TLS"].into_iter().find(|known| known.eq_ignore_ascii_case(encryption))
    })?;
    let from = vars.checked("BOSH_SMTP_FROM", "not an email address, such as bosh@example.com", |from| {
        smtp::valid_address(from).then(|| from.to_owned())
    })?;
    let credential = |name| vars.secret(name, "too long, or more than one line", smtp::valid_credential);
    let (username, password) = (credential("BOSH_SMTP_USERNAME")?, credential("BOSH_SMTP_PASSWORD")?);
    let username = username.map(|name| name.trim().to_owned());

    let missing = missing([
        (host.is_none(), "BOSH_SMTP_HOST"),
        (from.is_none(), "BOSH_SMTP_FROM"),
        (username.is_none(), "BOSH_SMTP_USERNAME (or BOSH_SMTP_USERNAME_FILE)"),
        (password.is_none(), "BOSH_SMTP_PASSWORD (or BOSH_SMTP_PASSWORD_FILE)"),
    ]);
    // Kubernetes sets the port to an address (`tcp://10.0.0.5:25`) for a
    // service called `bosh-smtp`: that alone sets nothing.
    let given = vars.given("BOSH_SMTP_PORT")?;
    let kubernetes = given.as_ref().is_some_and(|port| port.trim().starts_with("tcp://"));
    if missing.len() == 4 && encryption.is_none() && (given.is_none() || kubernetes) {
        return Ok(None);
    }
    let should_be = if kubernetes {
        "an address, which Kubernetes sets for a service called bosh-smtp: set the port yourself"
    } else {
        "not a port, from 1 to 65535"
    };
    let port = vars.checked("BOSH_SMTP_PORT", should_be, |port| port.parse::<u16>().ok().filter(|port| *port != 0))?;
    if !missing.is_empty() {
        return Err(EnvironmentError::Part("the mail server", missing.join(", ")));
    }
    // 465 is TLS's own port, and 587 STARTTLS's: either says the other.
    let encryption = encryption.unwrap_or(if port == Some(465) { "TLS" } else { "STARTTLS" });
    let port = port.unwrap_or(if encryption == "TLS" { 465 } else { 587 });
    let settings = json!({
        "host": host, "port": port, "encryption": encryption, "from": from,
        "username": username, "password": password,
    });
    Ok(Some(Configured::new(&smtp::Smtp, smtp::CONFIGURED, settings)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHOLE: [(&str, &str); 4] = [
        ("BOSH_SMTP_HOST", " smtp.example.com "),
        ("BOSH_SMTP_FROM", "bosh@example.com"),
        ("BOSH_SMTP_USERNAME", "sam"),
        ("BOSH_SMTP_PASSWORD", "hunter2 and more"),
    ];

    fn connections(var: &dyn Fn(&str) -> Option<OsString>) -> Result<Vec<Configured>, EnvironmentError> {
        settings(var).map(|settings| settings.connections)
    }

    /// The connections the environment sets, with `changes` over [`WHOLE`]: one changed
    /// to nothing is taken out.
    fn given(changes: &[(&str, &str)]) -> Result<Vec<Configured>, EnvironmentError> {
        connections(&|name| {
            let changed = changes.iter().find(|(n, _)| *n == name);
            changed.or(WHOLE.iter().find(|(n, _)| *n == name)).map(|(_, value)| OsString::from(value))
        })
    }

    fn config(changes: &[(&str, &str)]) -> serde_json::Value {
        let configured = given(changes).unwrap();
        assert_eq!(configured.len(), 1);
        assert!(!format!("{configured:?}").contains("hunter2"));
        assert_eq!(configured[0].info().secrets_set, ["password", "username"]);
        configured[0].info().config.clone().into()
    }

    #[test]
    fn the_mail_server_with_its_defaults() {
        let expected = |port: u16, encryption: &str| json!({"host":"smtp.example.com","port":port,"encryption":encryption,"from":"bosh@example.com"});
        assert_eq!(config(&[]), expected(587, "STARTTLS"));
        assert_eq!(config(&[("BOSH_SMTP_ENCRYPTION", "tls")]), expected(465, "TLS"));
        assert_eq!(config(&[("BOSH_SMTP_PORT", "465")]), expected(465, "TLS"));
        assert_eq!(config(&[("BOSH_SMTP_PORT", "2525")]), expected(2525, "STARTTLS"));
        assert!(given(&[("BOSH_SMTP_USERNAME", " sam \n")]).is_ok(), "a line's end, as a secret's may have");
        let both = [("BOSH_SMTP_PORT", "465"), ("BOSH_SMTP_ENCRYPTION", "StartTLS")];
        assert_eq!(config(&both), expected(465, "STARTTLS"), "what's said wins");
    }

    #[test]
    fn nothing_set_or_only_blanks_sets_nothing() {
        assert!(connections(&|_| None).unwrap().is_empty());
        assert!(connections(&|_| Some(" ".into())).unwrap().is_empty());
        let linked = |name: &str| (name == "BOSH_SMTP_PORT").then(|| "tcp://10.0.0.5:25".into());
        assert!(connections(&linked).unwrap().is_empty(), "Kubernetes' own");
    }

    #[test]
    fn the_address_and_how_its_reached() {
        let address = |name: &str, way: &str| {
            settings(&|var| match var {
                "BOSH_ADDRESS" => Some(name.into()),
                "BOSH_ADDRESS_WAY" => Some(way.into()),
                _ => None,
            })
            .map(|settings| settings.address)
            .map_err(|err| err.to_string())
        };
        let expected = |way| Ok(Some(Address { way, name: Some("bosh.example.com".to_owned()) }));
        assert_eq!(address("https://Bosh.Example.com/", " Proxy "), expected(Way::Proxy));
        assert_eq!(address("bosh.example.com", "home_https"), expected(Way::HomeHttps));
        assert_eq!(address(" ", ""), Ok(None), "blanks set nothing");
        for (name, way, said) in [
            ("bosh.example.com", "", "Bosh's address is only partly set: set BOSH_ADDRESS_WAY (to proxy"),
            ("", "proxy", "Bosh's address is only partly set: set BOSH_ADDRESS too"),
            ("192.168.1.10", "proxy", "BOSH_ADDRESS can't be used"),
            ("bosh.example.com", "home", "BOSH_ADDRESS_WAY can't be used: it's not proxy, funnel"),
            ("bosh.example.com", "serve", "BOSH_ADDRESS_WAY can't be used"),
        ] {
            let err = address(name, way).unwrap_err();
            assert!(err.starts_with(said), "{err}");
        }
    }

    #[test]
    fn the_backups_folder_is_a_full_path() {
        let folder = |value: &str| {
            backup_folder(&|name| (name == "BOSH_BACKUP_DIR").then(|| value.into())).map_err(|err| err.to_string())
        };
        let full = std::env::temp_dir().join("my backups");
        assert_eq!(folder(&format!(" {} ", full.display())), Ok(Some(full)), "whether it's there or not");
        assert_eq!(folder(" "), Ok(None));
        let err = folder("./backups").unwrap_err();
        assert_eq!(err, "BOSH_BACKUP_DIR can't be used: it's not a full path, such as /backups");
    }

    #[test]
    fn tmdbs_key_is_a_connection() {
        let set = |name: &'static str, value: &str| {
            connections(&|asked| (asked == name).then(|| value.into())).map_err(|err| err.to_string())
        };
        for key in ["0123456789abcdef0123456789abcdef\n", " eyJhbGciOiJI.eyJhdWQiOiI.x-Y_z "] {
            let configured = set("BOSH_TMDB_API_KEY", key).unwrap();
            assert_eq!(configured.len(), 1);
            let info = configured[0].info();
            assert_eq!((info.integration.as_str(), info.id), ("tmdb", metadata_tmdb::CONFIGURED));
            assert_eq!(info.secrets_set, ["api_key"]);
            assert!(!format!("{configured:?}").contains(key.trim()));
        }
        for wrong in ["not a key", "one\ntwo", "key!", "ey.J\u{e9}"] {
            let err = set("BOSH_TMDB_API_KEY", wrong).unwrap_err();
            assert_eq!(err, "BOSH_TMDB_API_KEY can't be used: it's not a TMDB API key or read access token");
        }
        assert!(set("BOSH_TMDB_KEY", "0123456789abcdef").unwrap().is_empty(), "the project's, at build time");
    }

    #[test]
    fn single_sign_on_is_whole_or_named() {
        let set = |changes: &[(&str, &str)]| {
            let whole = [
                ("BOSH_OIDC_ISSUER", " https://auth.example.com "),
                ("BOSH_OIDC_CLIENT_ID", "bosh"),
                ("BOSH_OIDC_CLIENT_SECRET", "hunter2\n"),
                ("BOSH_OIDC_NAME", "Authentik"),
            ];
            settings(&|name| {
                changes.iter().chain(&whole).find(|(n, _)| *n == name).map(|(_, value)| OsString::from(value))
            })
            .map(|settings| settings.sign_on)
            .map_err(|err| err.to_string())
        };
        let provider = set(&[]).unwrap().unwrap();
        assert_eq!(provider.settings, json!({ "issuer": "https://auth.example.com", "client_id": "bosh" }));
        assert_eq!((provider.name.as_str(), provider.secret.as_str()), ("Authentik", "hunter2"));
        assert!(!format!("{provider:?}").contains("hunter2"));
        let secret = set(&[("BOSH_OIDC_CLIENT_SECRET", ""), ("BOSH_OIDC_NAME", " ")]).unwrap_err();
        assert_eq!(
            secret,
            "single sign-on is only partly set: set BOSH_OIDC_CLIENT_SECRET (or BOSH_OIDC_CLIENT_SECRET_FILE), \
             BOSH_OIDC_NAME too"
        );
        for (name, value) in [
            ("BOSH_OIDC_ISSUER", "id.example.org"),
            ("BOSH_OIDC_ISSUER", "https://sam:hunter2@auth.example.com"),
            ("BOSH_OIDC_CLIENT_ID", "bosh\nbosh"),
            ("BOSH_OIDC_CLIENT_SECRET", "hunter2\nhunter2"),
            ("BOSH_OIDC_NAME", "Authentik\nAuthelia"),
        ] {
            let err = set(&[(name, value)]).unwrap_err();
            assert!(err.starts_with(&format!("{name} can't be used")) && !err.contains(value), "{err}");
        }
    }

    fn refused(changes: &[(&str, &str)]) -> String {
        given(changes).unwrap_err().to_string()
    }

    #[test]
    fn what_is_missing_is_named() {
        let err = refused(&[("BOSH_SMTP_HOST", ""), ("BOSH_SMTP_PASSWORD", " ")]);
        assert_eq!(
            err,
            "the mail server is only partly set: set BOSH_SMTP_HOST, BOSH_SMTP_PASSWORD (or BOSH_SMTP_PASSWORD_FILE) too"
        );
        let kubernetes = refused(&[("BOSH_SMTP_PORT", "tcp://10.0.0.5:25")]);
        assert!(kubernetes.contains("which Kubernetes sets"), "{kubernetes}");
        let port_alone = connections(&|name| (name == "BOSH_SMTP_PORT").then(|| "587".into())).unwrap_err();
        assert!(port_alone.to_string().contains("BOSH_SMTP_HOST"), "{port_alone}");
    }

    #[test]
    fn what_cant_be_used_is_named_and_never_repeated() {
        for (name, value) in [
            ("BOSH_SMTP_HOST", "https://smtp.example.com"),
            ("BOSH_SMTP_HOST", "smtp.example.com:587"),
            ("BOSH_SMTP_PORT", "0"),
            ("BOSH_SMTP_PORT", "70000"),
            ("BOSH_SMTP_PORT", "tcp://10.0.0.5:25"),
            ("BOSH_SMTP_ENCRYPTION", "none"),
            ("BOSH_SMTP_FROM", "Bosh <bosh@example.com>"),
            ("BOSH_SMTP_PASSWORD", "secret\nsecret"),
        ] {
            let err = refused(&[(name, value)]);
            assert!(err.starts_with(&format!("{name} can't be used")) && !err.contains(value), "{err}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_variable_that_isnt_text_is_named() {
        use std::os::unix::ffi::OsStringExt;
        let err = connections(&|name| (name == "BOSH_SMTP_HOST").then(|| OsString::from_vec(vec![0xff]))).unwrap_err();
        assert_eq!(err.to_string(), "BOSH_SMTP_HOST isn't readable text");
    }

    #[test]
    fn a_secret_from_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("password");
        let path = path.to_str().unwrap();
        let from_file = |text: &str| {
            std::fs::write(path, text).unwrap();
            let vars = |name: &str| (name == "BOSH_SMTP_PASSWORD_FILE").then(|| path.into());
            Vars(&vars).secret("BOSH_SMTP_PASSWORD", "one line", |value| !value.contains('\n'))
        };
        assert_eq!(from_file(" kept as it is \r\n").unwrap().unwrap(), " kept as it is ");
        assert_eq!(from_file("\u{feff}kept").unwrap().unwrap(), "kept");
        assert_eq!(from_file("\n").unwrap_err().to_string(), "the file BOSH_SMTP_PASSWORD_FILE names is empty");
        let long = from_file(&"é".repeat(FILE_AT_MOST)).unwrap_err();
        assert!(matches!(long, EnvironmentError::FileTooLong(_)), "{long}");
        let lines = from_file("one\ntwo\n").unwrap_err().to_string();
        assert!(lines.starts_with("BOSH_SMTP_PASSWORD_FILE can't be used"), "{lines}");

        let gone = refused(&[("BOSH_SMTP_PASSWORD", ""), ("BOSH_SMTP_PASSWORD_FILE", "hunter2")]);
        assert!(gone.contains("BOSH_SMTP_PASSWORD_FILE") && !gone.contains("hunter2"), "{gone}");
        let both = refused(&[("BOSH_SMTP_PASSWORD_FILE", path)]);
        assert_eq!(both, "BOSH_SMTP_PASSWORD and BOSH_SMTP_PASSWORD_FILE are both set: set only one");
    }
}
