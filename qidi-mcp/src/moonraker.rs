//! Bounded read-only Moonraker client for server info and object discovery.

use std::time::{Duration, Instant};

use reqwest::blocking::{Client, RequestBuilder, Response};
use reqwest::header::HeaderValue;
use serde::Deserialize;

use crate::config::PrinterConfig;
use crate::model::{Error, Readiness};

const SERVER_INFO_PATH: &str = "/server/info";
const OBJECT_LIST_PATH: &str = "/printer/objects/list";

/// Server state reported by Moonraker's `/server/info`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerInfo {
    pub klippy_connected: bool,
    pub readiness: Readiness,
    pub warnings: Vec<String>,
    pub failed_components: Vec<String>,
}

/// Server info together with the objects advertised when Klipper is ready.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Discovery {
    pub server: ServerInfo,
    pub objects: Vec<String>,
}

/// Read-only Moonraker client.
///
/// Requests use GET only, never follow redirects and share one deadline per
/// operation. Diagnostics never include the configured API key.
pub struct MoonrakerClient {
    http: Client,
    base_url: String,
    api_key: Option<HeaderValue>,
    timeout: Duration,
}

impl MoonrakerClient {
    pub fn new(config: &PrinterConfig) -> Result<Self, Error> {
        let http = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| Error::Connection {
                message: "could not create printer HTTP client".to_string(),
            })?;

        let api_key = match config.api_key() {
            Some(key) => {
                Some(
                    HeaderValue::from_str(key).map_err(|_| Error::InvalidPrinterConfig {
                        message: "printer.api_key contains invalid header characters".to_string(),
                    })?,
                )
            }
            None => None,
        };

        Ok(Self {
            http,
            base_url: config.base_url().to_string(),
            api_key,
            timeout: config.timeout(),
        })
    }

    /// Read `/server/info` within the configured deadline.
    pub fn server_info(&self) -> Result<ServerInfo, Error> {
        let deadline = Instant::now() + self.timeout;
        self.fetch_server_info(deadline)
    }

    /// Read `/printer/objects/list` within the configured deadline.
    pub fn objects(&self) -> Result<Vec<String>, Error> {
        let deadline = Instant::now() + self.timeout;
        self.fetch_objects(deadline)
    }

    /// Read server info and, only when Klipper is ready, discover objects.
    pub fn discover(&self) -> Result<Discovery, Error> {
        let deadline = Instant::now() + self.timeout;
        let server = self.fetch_server_info(deadline)?;
        let objects = if server.readiness == Readiness::Ready {
            self.fetch_objects(deadline)?
        } else {
            Vec::new()
        };
        Ok(Discovery { server, objects })
    }

    fn fetch_server_info(&self, deadline: Instant) -> Result<ServerInfo, Error> {
        let raw: RawServerInfo = self.get_json(SERVER_INFO_PATH, deadline)?;
        Ok(ServerInfo {
            klippy_connected: raw.klippy_connected,
            readiness: readiness_from_state(&raw.klippy_state),
            warnings: raw.warnings,
            failed_components: raw.failed_components,
        })
    }

    fn fetch_objects(&self, deadline: Instant) -> Result<Vec<String>, Error> {
        let raw: RawObjectList = self.get_json(OBJECT_LIST_PATH, deadline)?;
        Ok(raw.objects)
    }

    fn get_json<T>(&self, path: &str, deadline: Instant) -> Result<T, Error>
    where
        T: for<'de> Deserialize<'de>,
    {
        let response = self.get(path, deadline)?;
        let body = response.text().map_err(|error| {
            if error.is_timeout() {
                timeout_error()
            } else {
                invalid_response("could not read printer response")
            }
        })?;
        let envelope: Envelope<T> = serde_json::from_str(&body)
            .map_err(|_| invalid_response("printer returned malformed JSON"))?;
        Ok(envelope.result)
    }

    fn get(&self, path: &str, deadline: Instant) -> Result<Response, Error> {
        let Some(remaining) = remaining(deadline) else {
            return Err(timeout_error());
        };

        let url = format!("{}{}", self.base_url, path);
        let mut request: RequestBuilder = self.http.get(url).timeout(remaining);
        if let Some(api_key) = &self.api_key {
            request = request.header("X-Api-Key", api_key.clone());
        }

        let response = request.send().map_err(|error| {
            if error.is_timeout() {
                timeout_error()
            } else {
                Error::Connection {
                    message: "could not connect to printer".to_string(),
                }
            }
        })?;

        let status = response.status();
        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
            return Err(Error::Authentication {
                message: "printer rejected authentication".to_string(),
            });
        }
        if status.is_redirection() {
            return Err(invalid_response("printer redirect was rejected"));
        }
        if !status.is_success() {
            return Err(Error::Connection {
                message: format!("printer returned HTTP status {}", status.as_u16()),
            });
        }
        Ok(response)
    }
}

fn remaining(deadline: Instant) -> Option<Duration> {
    let now = Instant::now();
    if now >= deadline {
        return None;
    }
    Some(deadline - now)
}

fn timeout_error() -> Error {
    Error::Timeout {
        message: "printer request timed out".to_string(),
    }
}

fn invalid_response(message: &str) -> Error {
    Error::InvalidResponse {
        message: message.to_string(),
    }
}

fn readiness_from_state(state: &str) -> Readiness {
    match state {
        "ready" => Readiness::Ready,
        "startup" => Readiness::Starting,
        "disconnected" => Readiness::Disconnected,
        _ => Readiness::Unknown,
    }
}

#[derive(Deserialize)]
struct Envelope<T> {
    result: T,
}

#[derive(Deserialize)]
struct RawServerInfo {
    #[serde(default)]
    klippy_connected: bool,
    klippy_state: String,
    #[serde(default)]
    warnings: Vec<String>,
    #[serde(default)]
    failed_components: Vec<String>,
}

#[derive(Deserialize)]
struct RawObjectList {
    objects: Vec<String>,
}
