//! Independent loading of printer and profile configuration.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use url::Url;

use crate::model::Error;

const DEFAULT_TIMEOUT_MS: u64 = 5_000;
const MAX_TIMEOUT_MS: u64 = 60_000;

/// Validated printer connection settings.
///
/// Debug output redacts the API key.
#[derive(Clone, PartialEq, Eq)]
pub struct PrinterConfig {
    base_url: String,
    api_key: Option<String>,
    timeout: Duration,
}

impl PrinterConfig {
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn api_key(&self) -> Option<&str> {
        self.api_key.as_deref()
    }

    pub fn timeout(&self) -> Duration {
        self.timeout
    }
}

impl fmt::Debug for PrinterConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PrinterConfig")
            .field("base_url", &self.base_url)
            .field("api_key", &self.api_key.as_ref().map(|_| "<redacted>"))
            .field("timeout", &self.timeout)
            .finish()
    }
}

/// Explicit local profile roots.
///
/// For each slicer, a non-empty list replaces the platform default roots.
/// Empty lists allow default root discovery.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProfileConfig {
    qidi_studio_roots: Vec<PathBuf>,
    orca_slicer_roots: Vec<PathBuf>,
}

impl ProfileConfig {
    pub fn qidi_studio_roots(&self) -> &[PathBuf] {
        &self.qidi_studio_roots
    }

    pub fn orca_slicer_roots(&self) -> &[PathBuf] {
        &self.orca_slicer_roots
    }
}

/// Both configuration results loaded independently.
#[derive(Debug)]
pub struct LoadedConfig {
    pub printer: Result<PrinterConfig, Error>,
    pub profiles: Result<ProfileConfig, Error>,
}

/// Local TOML configuration file.
#[derive(Debug, Clone)]
pub struct ConfigFile {
    path: PathBuf,
}

impl ConfigFile {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Load only the printer section.
    pub fn printer(&self) -> Result<PrinterConfig, Error> {
        let root = self.read_root()?;
        parse_printer(&root)
    }

    /// Load only the profiles section.
    pub fn profiles(&self) -> Result<ProfileConfig, Error> {
        let root = self.read_root()?;
        parse_profiles(&root)
    }

    /// Load both services so a failure in one does not affect the other.
    pub fn load(&self) -> LoadedConfig {
        match self.read_root() {
            Ok(root) => LoadedConfig {
                printer: parse_printer(&root),
                profiles: parse_profiles(&root),
            },
            Err(error) => LoadedConfig {
                printer: Err(error.clone()),
                profiles: Err(error),
            },
        }
    }

    fn read_root(&self) -> Result<toml::Table, Error> {
        let contents = fs::read_to_string(&self.path).map_err(|_| Error::ConfigRead {
            message: "could not read configuration file".to_string(),
        })?;
        toml::from_str::<toml::Table>(&contents).map_err(|_| Error::ConfigRead {
            message: "configuration file is not valid TOML".to_string(),
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPrinterConfig {
    base_url: String,
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default)]
    timeout_ms: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawProfileConfig {
    #[serde(default)]
    qidi_studio_roots: Vec<String>,
    #[serde(default)]
    orca_slicer_roots: Vec<String>,
}

fn parse_printer(root: &toml::Table) -> Result<PrinterConfig, Error> {
    let section = root
        .get("printer")
        .ok_or_else(|| invalid_printer("missing [printer] section"))?;
    let raw: RawPrinterConfig = section
        .clone()
        .try_into()
        .map_err(|_| invalid_printer("printer configuration has invalid or unknown fields"))?;

    let parsed = Url::parse(&raw.base_url)
        .map_err(|_| invalid_printer("printer.base_url must be a valid http or https URL"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(invalid_printer("printer.base_url must use http or https"));
    }
    if parsed.host_str().is_none() {
        return Err(invalid_printer("printer.base_url must include a host"));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(invalid_printer(
            "printer.base_url must not include credentials",
        ));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(invalid_printer(
            "printer.base_url must not include a query or fragment",
        ));
    }

    let base_url = parsed.as_str().trim_end_matches('/').to_string();

    if let Some(api_key) = &raw.api_key
        && api_key.trim().is_empty()
    {
        return Err(invalid_printer(
            "printer.api_key must not be empty when present",
        ));
    }

    let timeout_ms = raw.timeout_ms.unwrap_or(DEFAULT_TIMEOUT_MS);
    if timeout_ms == 0 || timeout_ms > MAX_TIMEOUT_MS {
        return Err(invalid_printer(
            "printer.timeout_ms must be between 1 and 60000",
        ));
    }

    Ok(PrinterConfig {
        base_url,
        api_key: raw.api_key,
        timeout: Duration::from_millis(timeout_ms),
    })
}

fn parse_profiles(root: &toml::Table) -> Result<ProfileConfig, Error> {
    let Some(section) = root.get("profiles") else {
        return Ok(ProfileConfig::default());
    };
    let raw: RawProfileConfig = section
        .clone()
        .try_into()
        .map_err(|_| invalid_profiles("profiles configuration has invalid or unknown fields"))?;

    Ok(ProfileConfig {
        qidi_studio_roots: validate_roots(raw.qidi_studio_roots, "qidi_studio_roots")?,
        orca_slicer_roots: validate_roots(raw.orca_slicer_roots, "orca_slicer_roots")?,
    })
}

fn validate_roots(roots: Vec<String>, field: &str) -> Result<Vec<PathBuf>, Error> {
    let mut validated = Vec::with_capacity(roots.len());
    for root in roots {
        let path = PathBuf::from(root);
        if path.as_os_str().is_empty() || !path.is_absolute() {
            return Err(invalid_profiles(format!(
                "profiles.{field} entries must be non-empty absolute paths"
            )));
        }
        validated.push(path);
    }
    Ok(validated)
}

fn invalid_printer(message: &str) -> Error {
    Error::InvalidPrinterConfig {
        message: message.to_string(),
    }
}

fn invalid_profiles(message: impl Into<String>) -> Error {
    Error::InvalidProfileConfig {
        message: message.into(),
    }
}
