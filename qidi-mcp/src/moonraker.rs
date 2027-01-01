//! Bounded read-only Moonraker client for server info, object discovery and
//! supported telemetry fields.

use std::time::{Duration, Instant};

use reqwest::blocking::{Client, RequestBuilder, Response};
use reqwest::header::HeaderValue;
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::box_status::{self, BoxStatus};
use crate::config::PrinterConfig;
use crate::model::{Error, PrinterStatus, Readiness};

const SERVER_INFO_PATH: &str = "/server/info";
const OBJECT_LIST_PATH: &str = "/printer/objects/list";
const QUERY_PATH: &str = "/printer/objects/query";
const BOX_OBJECT: &str = "box_extras";
const BOX_FIELDS: [&str; 3] = ["boxes", "loaded_slot", "auto_refill"];

/// Objects whose fields are mapped into [`PrinterStatus`], in query order.
const SUPPORTED_OBJECTS: [&str; 4] = ["print_stats", "virtual_sdcard", "extruder", "heater_bed"];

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

    /// Read readiness and supported print, progress and temperature fields.
    ///
    /// Only discovered objects from the supported allowlist are queried.
    /// Readiness is returned independently from measurements, and missing
    /// sensors or fields remain `None` instead of being defaulted to zero.
    pub fn status(&self) -> Result<PrinterStatus, Error> {
        let deadline = Instant::now() + self.timeout;
        let server = self.fetch_server_info(deadline)?;
        let readiness = server.readiness;
        if readiness != Readiness::Ready {
            return Ok(PrinterStatus {
                readiness,
                progress: None,
                nozzle_temperature: None,
                bed_temperature: None,
                chamber_temperature: None,
            });
        }

        let discovered = self.fetch_objects(deadline)?;
        let query_objects = supported_query_objects(&discovered);
        if query_objects.is_empty() {
            return Ok(PrinterStatus {
                readiness,
                progress: None,
                nozzle_temperature: None,
                bed_temperature: None,
                chamber_temperature: None,
            });
        }

        let chamber_object = chamber_sensor_object(&query_objects);
        let path = query_path(&query_objects);
        let statuses = self.fetch_statuses(&path, deadline)?;

        Ok(PrinterStatus {
            readiness,
            progress: field_f64(&statuses, "virtual_sdcard", "progress"),
            nozzle_temperature: field_f64(&statuses, "extruder", "temperature"),
            bed_temperature: field_f64(&statuses, "heater_bed", "temperature"),
            chamber_temperature: chamber_object
                .and_then(|object| field_f64(&statuses, object, "temperature")),
        })
    }

    /// Read QIDI Box telemetry when `box_extras` is advertised.
    ///
    /// Not-ready printers and printers without the `box_extras` object return
    /// the default unsupported status without querying the object.
    pub fn box_status(&self) -> Result<BoxStatus, Error> {
        let deadline = Instant::now() + self.timeout;
        let server = self.fetch_server_info(deadline)?;
        if server.readiness != Readiness::Ready {
            return Ok(BoxStatus::default());
        }

        let discovered = self.fetch_objects(deadline)?;
        if !discovered.iter().any(|object| object == BOX_OBJECT) {
            return Ok(BoxStatus::default());
        }

        let path = format!("{QUERY_PATH}?{BOX_OBJECT}={}", BOX_FIELDS.join(","));
        let statuses = self.fetch_statuses(&path, deadline)?;
        Ok(box_status::parse(&Value::Object(statuses)))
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

    fn fetch_statuses(&self, path: &str, deadline: Instant) -> Result<Map<String, Value>, Error> {
        let raw: RawQueryResult = self.get_json(path, deadline)?;
        Ok(raw.status)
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

fn supported_query_objects(discovered: &[String]) -> Vec<String> {
    let mut objects: Vec<String> = SUPPORTED_OBJECTS
        .iter()
        .filter(|supported| discovered.iter().any(|object| object == *supported))
        .map(|supported| (*supported).to_string())
        .collect();

    if let Some(chamber) = chamber_sensor_object(discovered) {
        objects.push(chamber.to_string());
    }
    objects
}

fn chamber_sensor_object(objects: &[String]) -> Option<&str> {
    let mut candidates: Vec<&str> = objects
        .iter()
        .map(String::as_str)
        .filter(|object| is_chamber_sensor(object))
        .collect();
    candidates.sort_by_key(|object| {
        (
            if *object == "temperature_sensor chamber" {
                0
            } else {
                1
            },
            *object,
        )
    });
    candidates.into_iter().next()
}

fn is_chamber_sensor(object: &str) -> bool {
    let name = object
        .strip_prefix("temperature_sensor ")
        .or_else(|| object.strip_prefix("heater_generic "));
    name.is_some_and(|name| name.to_ascii_lowercase().contains("chamber"))
}

fn query_path(objects: &[String]) -> String {
    let params: Vec<String> = objects
        .iter()
        .map(|object| encode_query_value(object))
        .collect();
    format!("{QUERY_PATH}?{}", params.join("&"))
}

fn encode_query_value(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(byte as char);
            }
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

fn field_f64(statuses: &Map<String, Value>, object: &str, field: &str) -> Option<f64> {
    statuses
        .get(object)?
        .get(field)?
        .as_f64()
        .filter(|value| value.is_finite())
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

#[derive(Deserialize)]
struct RawQueryResult {
    status: Map<String, Value>,
}
