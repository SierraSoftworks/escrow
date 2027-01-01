//! The server's configuration file.
//!
//! `config.example.toml` documents every key with its default, and a test loads it, so it can't
//! drift from the types here. Unknown keys are refused, because a setting that is silently
//! ignored is worse than one that stops the server from starting.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use escrow_api::{MIN_KEEP_DAYS, SignUps};
use human_errors::{Error, ResultExt, user};
use serde::de::IgnoredAny;
use serde::{Deserialize, Deserializer, de};
use url::Url;

const ADVICE_CONFIG: &[&str] =
    &["Compare your file with config.example.toml, which lists every setting and its default."];

/// Uploads are encrypted in memory before they are stored, so there has to be a ceiling.
const LARGEST_MAX_CONTENT: u64 = 256 * 1024 * 1024;

/// A hundred years, which is as good as forever and still a date that everything can write.
const LONGEST_MAX_KEEP_DAYS: u32 = 36_500;

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Config {
    pub server: Server,
    pub accounts: Accounts,
    /// Lets people sign in with an identity provider, as well as with a passkey.
    pub oidc: Option<Oidc>,
    pub limits: Limits,
}

#[derive(Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Server {
    /// The address people type into their browser. Passkeys only work at this host.
    pub base_url: Url,
    pub listen: SocketAddr,
    pub data_dir: PathBuf,
    /// How many reverse proxies in front of this server add to `X-Forwarded-For`. It has to be
    /// given with https, which means there is one.
    pub trusted_proxy_hops: Option<usize>,
    /// Encrypts everything secret in the database. Kept in a file beside it if left out.
    pub secret_key: Option<String>,
    /// Keys that `secret_key` replaced, so that what they encrypted can still be read.
    pub previous_secret_keys: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Accounts {
    /// Who may make an account, once there is a first one.
    pub sign_ups: SignUps,
}

/// An OpenID Connect provider.
#[derive(Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Oidc {
    /// What people call it. The buttons say "Sign in with {name}".
    pub name: String,
    /// Its issuer. Everything else about it is discovered from here.
    pub endpoint: Url,
    pub client_id: String,
    pub client_secret: String,
    /// Who may make an account with it. The same as `[accounts] sign_ups` if left out.
    pub sign_ups: Option<SignUps>,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Limits {
    /// The largest original the server will keep.
    #[serde(deserialize_with = "byte_size")]
    pub max_content: u64,
    /// How much one account's originals may take up.
    #[serde(deserialize_with = "byte_size")]
    pub account_storage: u64,
    /// How much all originals together may take up.
    #[serde(deserialize_with = "byte_size")]
    pub total_storage: u64,
    /// How many seals one account may make in 24 hours.
    pub seals_per_day: u32,
    /// The longest that anyone may have a seal kept, in days from when they choose.
    pub max_keep_days: u32,
    /// Does nothing, because a seal without an account isn't stored. It is only here so that
    /// upgrading doesn't stop a server that has it in its file.
    pub anonymous_seals_per_day: Option<IgnoredAny>,
}

impl Default for Server {
    fn default() -> Self {
        Self {
            base_url: Url::parse("http://localhost:8080").expect("the default address is valid"),
            listen: SocketAddr::from(([127, 0, 0, 1], 8080)),
            data_dir: PathBuf::from("data"),
            trusted_proxy_hops: None,
            secret_key: None,
            previous_secret_keys: Vec::new(),
        }
    }
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_content: 32 << 20,
            account_storage: 1 << 30,
            total_storage: 20 << 30,
            seals_per_day: 200,
            max_keep_days: 365,
            anonymous_seals_per_day: None,
        }
    }
}

impl std::fmt::Debug for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Server")
            .field("base_url", &self.base_url.as_str())
            .field("listen", &self.listen)
            .field("data_dir", &self.data_dir)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for Oidc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Oidc")
            .field("name", &self.name)
            .field("endpoint", &self.endpoint.as_str())
            .field("client_id", &self.client_id)
            .finish_non_exhaustive()
    }
}

impl Oidc {
    /// Providers don't agree on whether it ends with a slash, so ours never does.
    pub fn issuer(&self) -> &str {
        self.endpoint.as_str().trim_end_matches('/')
    }
}

impl Server {
    pub fn database(&self) -> PathBuf {
        self.data_dir.join("escrow.sqlite")
    }

    pub fn key_file(&self) -> PathBuf {
        self.data_dir.join("escrow.sqlite.key")
    }

    /// The key to each escrow, kept apart so that one can be destroyed for certain.
    pub fn vault(&self) -> PathBuf {
        self.data_dir.join("escrow-keys.sqlite")
    }

    pub fn setup_token(&self) -> PathBuf {
        self.data_dir.join("setup-token")
    }

    pub fn is_https(&self) -> bool {
        self.base_url.scheme() == "https"
    }

    /// Whether the site is only reachable from this computer, as it is during development.
    pub fn is_loopback(&self) -> bool {
        self.base_url.domain().is_some_and(is_loopback)
    }
}

/// Whether what is sent to an address is safe from everyone in between.
pub fn is_private(url: &Url) -> bool {
    url.scheme() == "https" || url.scheme() == "http" && url.domain().is_some_and(is_loopback)
}

pub fn is_loopback(host: &str) -> bool {
    host == "localhost" || host.ends_with(".localhost")
}

impl Config {
    pub fn oidc_sign_ups(&self) -> SignUps {
        self.oidc.as_ref().map_or(SignUps::Closed, |oidc| {
            oidc.sign_ups.unwrap_or(self.accounts.sign_ups)
        })
    }

    pub fn load(path: &Path) -> Result<Self, Error> {
        let text = std::fs::read_to_string(path).wrap_user_err(
            format!("We could not read the config file '{}'.", path.display()),
            &[
                "Check that the file exists and that you can read it.",
                "Pass a different file with --config, or start from config.example.toml.",
            ],
        )?;
        Self::parse(&text, |name| std::env::var(name).ok()).wrap_user_err(
            format!("We could not use the config file '{}'.", path.display()),
            ADVICE_CONFIG,
        )
    }

    fn parse(text: &str, env: impl Fn(&str) -> Option<String>) -> Result<Self, Error> {
        let mut table: toml::Table = toml::from_str(text).map_err(|err: toml::de::Error| {
            // Its own description quotes the line, which could have a key in it.
            let before = err.span().and_then(|span| text.get(..span.start));
            let line = before.map_or(1, |before| before.matches('\n').count() + 1);
            user(
                format!("Line {line} is not valid TOML: {}.", redact(err.message())),
                ADVICE_CONFIG,
            )
        })?;
        // Substituting after parsing means a value with a quote in it can't add settings.
        for (_, value) in table.iter_mut() {
            substitute(value, &env)?;
        }
        let config: Self = table.try_into().map_err(|err: toml::de::Error| {
            user(
                format!(
                    "One of its settings is not right: {}",
                    redact(&err.to_string())
                ),
                ADVICE_CONFIG,
            )
        })?;
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> Result<(), Error> {
        let url = &self.server.base_url;
        if url.domain().is_none() {
            return Err(user(
                format!("[server] base_url is '{url}', but passkeys need a name, not an address."),
                &["Use the host name people will visit, or 'localhost' to try it out."],
            ));
        }
        if !is_private(url) {
            return Err(user(
                format!("[server] base_url is '{url}', but passkeys only work over https."),
                &["Put the server behind a proxy that provides https, and use its address here."],
            ));
        }
        if url.path() != "/" || url.query().is_some() || url.fragment().is_some() {
            return Err(user(
                format!("[server] base_url is '{url}', but it can't include a path."),
                &["Give Escrow a host name of its own, such as https://escrow.example.com."],
            ));
        }
        if self.server.is_https() && self.server.trusted_proxy_hops.is_none() {
            return Err(user(
                "[server] trusted_proxy_hops must be set when base_url is https.",
                &[
                    "Set it to 1 if one proxy in front of Escrow adds the visitor's address to X-Forwarded-For.",
                    "Set it to 0 if nothing does. Then all visitors share one allowance, and any of them could stop the others signing in.",
                ],
            ));
        }
        if let Some(oidc) = &self.oidc {
            let url = &oidc.endpoint;
            if !is_private(url) || url.query().is_some() || url.fragment().is_some() {
                return Err(user(
                    format!("[oidc] endpoint is '{url}', but it must be a plain https address."),
                    &[
                        "Use your identity provider's issuer, which is the address before /.well-known/openid-configuration.",
                    ],
                ));
            }
            for (setting, value) in [
                ("name", &oidc.name),
                ("client_id", &oidc.client_id),
                ("client_secret", &oidc.client_secret),
            ] {
                if value.trim().is_empty() {
                    return Err(user(
                        format!("[oidc] {setting} is empty."),
                        &["Fill it in, or remove the [oidc] section if you don't want it."],
                    ));
                }
            }
        }
        if !(1..=LARGEST_MAX_CONTENT).contains(&self.limits.max_content) {
            return Err(user(
                "[limits] max_content must be between 1 byte and 256MiB.",
                &["Larger files can still be sealed if the author keeps the original."],
            ));
        }
        if !(MIN_KEEP_DAYS..=LONGEST_MAX_KEEP_DAYS).contains(&self.limits.max_keep_days) {
            return Err(user(
                format!(
                    "[limits] max_keep_days must be between {MIN_KEEP_DAYS} and {LONGEST_MAX_KEEP_DAYS}."
                ),
                &["Everything the server keeps has to expire some day. The default is 365."],
            ));
        }
        Ok(())
    }
}

/// Hides quoted values, because one of them could be a key.
fn redact(message: &str) -> String {
    match (message.find('"'), message.rfind('"')) {
        (Some(start), Some(end)) if start < end => {
            format!("{}\"…\"{}", &message[..start], &message[end + 1..])
        }
        _ => message.to_owned(),
    }
}

/// Replaces `${{ env.NAME }}` in every string.
fn substitute(value: &mut toml::Value, env: &impl Fn(&str) -> Option<String>) -> Result<(), Error> {
    match value {
        toml::Value::String(text) => *text = expand(text, env)?,
        toml::Value::Array(items) => {
            for item in items {
                substitute(item, env)?;
            }
        }
        toml::Value::Table(table) => {
            for (_, item) in table.iter_mut() {
                substitute(item, env)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn expand(text: &str, env: &impl Fn(&str) -> Option<String>) -> Result<String, Error> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("${{") {
        let name = after
            .split_once("}}")
            .and_then(|(expression, tail)| {
                rest = tail;
                expression.trim().strip_prefix("env.")
            })
            .ok_or_else(|| {
                user(
                    "One of the settings has a '${{' that we don't understand.",
                    &["Write ${{ env.NAME }} to use an environment variable."],
                )
            })?;
        out.push_str(before);
        out.push_str(&env(name).ok_or_else(|| {
            user(
                format!("The environment variable '{name}' is not set."),
                &["Set it before starting the server, or add it to your .env file."],
            )
        })?);
    }
    out.push_str(rest);
    Ok(out)
}

/// Reads `33554432`, `"512KiB"` or `"32MiB"`.
fn byte_size<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Size {
        Bytes(u64),
        Text(String),
    }

    match Size::deserialize(deserializer)? {
        Size::Bytes(bytes) => Ok(bytes),
        Size::Text(text) => parse_size(&text)
            .ok_or_else(|| de::Error::custom(format!("'{text}' is not a size, such as 32MiB"))),
    }
}

fn parse_size(text: &str) -> Option<u64> {
    let text = text.trim();
    let (number, unit) = text.split_at(text.find(|c: char| !c.is_ascii_digit())?);
    let scale = match unit.trim() {
        "B" => 1,
        "KiB" => 1 << 10,
        "MiB" => 1 << 20,
        "GiB" => 1 << 30,
        _ => return None,
    };
    number.parse::<u64>().ok()?.checked_mul(scale)
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;

    const OIDC: &str = "[oidc]\nname = 'Us'\nendpoint = 'https://id.example.com'\nclient_id = 'escrow'\nclient_secret = 's'";

    fn parse(text: &str) -> Result<Config, Error> {
        Config::parse(text, |name| (name == "KEY").then(|| "se\"cret".to_string()))
    }

    #[test]
    fn the_example_file_is_valid_and_shows_the_defaults() {
        let config = parse(include_str!("../../config.example.toml")).unwrap();
        assert_eq!(config, Config::default());
        assert_eq!(parse("").unwrap(), Config::default());
    }

    #[test]
    fn the_example_of_single_sign_on_is_valid() {
        let (_, example) = include_str!("../../config.example.toml")
            .split_once("# [oidc]")
            .unwrap();
        let example: String = example
            .lines()
            .take_while(|line| !line.starts_with('['))
            .filter_map(|line| line.strip_prefix("# "))
            .filter(|line| line.contains(" = "))
            .map(|line| line.replace("env.ESCROW_OIDC_CLIENT_SECRET", "env.KEY") + "\n")
            .collect();
        let config = parse(&format!("[oidc]\n{example}")).unwrap();
        assert_eq!(config.oidc_sign_ups(), SignUps::Open);
        assert_eq!(config.oidc.as_ref().unwrap().client_secret, "se\"cret");
        assert!(!format!("{config:?}").contains("cret\""));
    }

    #[test]
    fn single_sign_on_follows_the_usual_rule_unless_it_has_its_own() {
        let config = parse(&format!("{OIDC}\n[accounts]\nsign_ups = 'closed'")).unwrap();
        assert_eq!(config.oidc_sign_ups(), SignUps::Closed);
        assert_eq!(config.oidc.unwrap().issuer(), "https://id.example.com");
        let config = parse(&format!("{OIDC}\nsign_ups = 'open'")).unwrap();
        assert_eq!(config.oidc_sign_ups(), SignUps::Open);
        assert_eq!(config.accounts.sign_ups, SignUps::Invite);
    }

    #[rstest]
    #[case::proxies_not_mentioned("[server]\nbase_url = 'https://escrow.example.com'")]
    #[case::typo("[server]\nbase_ulr = 'https://a.example'")]
    #[case::unknown_section("[auth]\nsign_ups = 'open'")]
    #[case::unknown_choice("[accounts]\nsign_ups = 'anyone'")]
    #[case::address("[server]\nbase_url = 'https://192.0.2.1'")]
    #[case::not_secure("[server]\nbase_url = 'http://escrow.example.com'")]
    #[case::path("[server]\nbase_url = 'https://example.com/escrow'")]
    #[case::unset("[server]\nsecret_key = '${{ env.MISSING }}'")]
    #[case::unclosed("[server]\nsecret_key = '${{ env.KEY'")]
    #[case::not_env("[server]\nsecret_key = '${{ KEY }}'")]
    #[case::too_big("[limits]\nmax_content = '257MiB'")]
    #[case::nothing("[limits]\nmax_content = 0")]
    #[case::not_even_a_day("[limits]\nmax_keep_days = 0")]
    #[case::forever("[limits]\nmax_keep_days = 36501")]
    #[case::incomplete("[oidc]\nname = 'Us'")]
    #[case::exposed(&OIDC.replace("https", "http"))]
    #[case::nameless(&OIDC.replace("'Us'", "' '"))]
    #[case::unit("[limits]\nmax_content = '32MB'")]
    #[case::overflow("[limits]\nmax_content = '99999999999999999MiB'")]
    fn mistakes_stop_the_server(#[case] text: &str) {
        assert!(parse(text).is_err());
    }

    #[test]
    fn a_setting_that_no_longer_does_anything_is_still_accepted() {
        let mut config = parse("[limits]\nanonymous_seals_per_day = 1000").unwrap();
        assert!(config.limits.anonymous_seals_per_day.take().is_some());
        assert_eq!(config, Config::default());
    }

    #[test]
    fn secrets_come_from_the_environment_without_being_reparsed_or_logged() {
        let config = parse("[server]\nsecret_key = 'x${{ env.KEY }}y'").unwrap();
        assert_eq!(config.server.secret_key.as_deref(), Some("xse\"crety"));
        assert!(!format!("{config:?}").contains("cret\""));
    }

    #[rstest]
    #[case::never_closed("[server]\nsecret_key = \"hunter2")]
    #[case::unquoted("[server]\nsecret_key = hunter2")]
    #[case::trailing("[server]\nsecret_key = \"hunter2\" x")]
    #[case::repeated("[server]\nsecret_key = \"hunter2\"\nsecret_key = \"hunter2\"")]
    #[case::not_a_list("[server]\nprevious_secret_keys = \"hunter2\"")]
    #[case::bad_expression("[server]\nsecret_key = \"hunter2${{ KEY }}\"")]
    #[case::incomplete("[oidc]\nclient_secret = \"hunter2\"")]
    #[case::wrong_section("server = \"hunter2\"")]
    fn mistakes_are_explained_without_repeating_a_key(#[case] text: &str) {
        let error = parse(text).unwrap_err();
        for shown in [
            human_errors::pretty(&error).to_string(),
            format!("{error:?}"),
        ] {
            assert!(!shown.contains("hunter2"), "{shown}");
        }
    }

    #[rstest]
    #[case("'512KiB'", 512 * 1024)]
    #[case("'1 MiB'", 1024 * 1024)]
    #[case("4096", 4096)]
    fn sizes(#[case] text: &str, #[case] bytes: u64) {
        let config = parse(&format!("[limits]\nmax_content = {text}")).unwrap();
        assert_eq!(config.limits.max_content, bytes);
    }
}
