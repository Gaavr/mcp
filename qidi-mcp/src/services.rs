//! Typed read-only operations shared by the CLI and MCP transports.

use std::path::PathBuf;
use std::sync::Arc;

use crate::config::ConfigFile;
use crate::model::{Error, PrinterStatus, ProfileList};
use crate::moonraker::MoonrakerClient;
use crate::profiles::list_profiles;
use crate::roots::RootEnvironment;

/// Source of typed printer status.
pub trait PrinterStatusService: Send + Sync {
    fn status(&self) -> Result<PrinterStatus, Error>;
}

/// Source of the offline profile listing.
pub trait ProfileListService: Send + Sync {
    fn list(&self) -> Result<ProfileList, Error>;
}

/// Services injected into a transport.
#[derive(Clone)]
pub struct Services {
    printer_status: Arc<dyn PrinterStatusService>,
    profile_list: Arc<dyn ProfileListService>,
}

impl Services {
    pub fn new<P, L>(printer_status: P, profile_list: L) -> Self
    where
        P: PrinterStatusService + 'static,
        L: ProfileListService + 'static,
    {
        Self {
            printer_status: Arc::new(printer_status),
            profile_list: Arc::new(profile_list),
        }
    }

    /// Services backed by the local configuration file at `config_path`.
    ///
    /// Configuration is read lazily per operation so one invalid section
    /// cannot affect the other service.
    pub fn local(config_path: impl Into<PathBuf>) -> Self {
        let config = ConfigFile::new(config_path);
        Self::new(
            LocalPrinterStatus {
                config: config.clone(),
            },
            LocalProfileList { config },
        )
    }

    pub fn printer_status(&self) -> Result<PrinterStatus, Error> {
        self.printer_status.status()
    }

    pub fn profiles_list(&self) -> Result<ProfileList, Error> {
        self.profile_list.list()
    }
}

struct LocalPrinterStatus {
    config: ConfigFile,
}

impl PrinterStatusService for LocalPrinterStatus {
    fn status(&self) -> Result<PrinterStatus, Error> {
        let printer = self.config.printer()?;
        MoonrakerClient::new(&printer)?.status()
    }
}

struct LocalProfileList {
    config: ConfigFile,
}

impl ProfileListService for LocalProfileList {
    fn list(&self) -> Result<ProfileList, Error> {
        let profiles = self.config.profiles()?;
        let env = RootEnvironment::current().ok_or_else(|| Error::Internal {
            message: "profile root discovery is unsupported on this platform".to_string(),
        })?;
        Ok(list_profiles(&profiles, &env))
    }
}
