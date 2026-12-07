use std::path::PathBuf;

/// Settings from environment variables.
#[derive(Debug, Clone)]
pub struct Config {
    pub port: u16,
    pub data_dir: PathBuf,
    pub log_level: String,
    /// Evaluate `X-Forwarded-*` from a reverse proxy.
    pub trust_proxy: bool,
    /// Allowed host names (lowercase). Empty = any host.
    pub allowed_hosts: Vec<String>,
    /// Fetch titles and images from internal addresses too.
    pub allow_private_urls: bool,
    /// New users may create an account themselves.
    pub registration: bool,
}

impl Config {
    pub fn from_env() -> Result<Self, String> {
        let port = match env("PORT") {
            Some(value) => value
                .parse::<u16>()
                .ok()
                .filter(|port| *port != 0)
                .ok_or_else(|| {
                    format!("PORT must be a number between 1 and 65535, not \"{value}\"")
                })?,
            None => 8080,
        };

        let data_dir = env("DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| "/data".into());

        let log_level = env("LOG_LEVEL")
            .unwrap_or_else(|| "info".into())
            .to_lowercase();
        if !matches!(
            log_level.as_str(),
            "error" | "warn" | "info" | "debug" | "trace"
        ) {
            return Err(format!(
                "LOG_LEVEL must be error, warn, info, debug or trace, not \"{log_level}\""
            ));
        }

        let trust_proxy = bool_env("TRUST_PROXY")?;
        let allow_private_urls = bool_env("ALLOW_PRIVATE_URLS")?;
        let registration = bool_env("REGISTRATION")?;

        let allowed_hosts = env("ALLOWED_HOSTS")
            .map(|value| {
                value
                    .split(',')
                    .map(|host| host.trim().to_ascii_lowercase())
                    .filter(|host| !host.is_empty())
                    .collect()
            })
            .unwrap_or_default();

        Ok(Self {
            port,
            data_dir,
            log_level,
            trust_proxy,
            allowed_hosts,
            allow_private_urls,
            registration,
        })
    }

    #[cfg(test)]
    pub fn for_tests() -> Self {
        Self {
            port: 0,
            data_dir: PathBuf::from("."),
            log_level: "info".into(),
            trust_proxy: false,
            allowed_hosts: Vec::new(),
            allow_private_urls: false,
            registration: false,
        }
    }
}

/// Reads an environment variable; empty values count as unset.
pub fn env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .filter(|value| !value.trim().is_empty())
}

fn bool_env(name: &str) -> Result<bool, String> {
    match env(name)
        .map(|value| value.trim().to_lowercase())
        .as_deref()
    {
        None | Some("false" | "0" | "no" | "nein") => Ok(false),
        Some("true" | "1" | "yes" | "ja") => Ok(true),
        Some(other) => Err(format!("{name} must be true or false, not \"{other}\"")),
    }
}
