//! Typed read-only operations shared by the CLI and MCP transports.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::box_status::BoxStatus;
use crate::comparison::{LocalComparisonService, ProfileComparison, handle_comparison};
use crate::config::{ConfigFile, PrinterConfig};
use crate::model::{ComparisonRequest, ComparisonResult, Error, PrinterStatus, ProfileList};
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

/// One read-only printer client created on demand for a status operation.
pub trait PrinterClient: Send + Sync {
    fn status(&self) -> Result<PrinterStatus, Error>;

    /// Read-only QIDI Box telemetry; unsupported clients return the default.
    fn box_status(&self) -> Result<BoxStatus, Error> {
        Ok(BoxStatus::default())
    }
}

/// Source of typed read-only QIDI Box telemetry.
pub trait BoxStatusService: Send + Sync {
    fn box_status(&self) -> Result<BoxStatus, Error>;
}

/// Factory for printer clients.
///
/// Composition never calls the factory while constructing comparison services.
pub trait PrinterClientFactory: Send + Sync {
    fn create(&self, config: &PrinterConfig) -> Result<Arc<dyn PrinterClient>, Error>;
}

/// Observer notified when a printer status operation completes.
pub trait PrinterStatusObserver: Send + Sync {
    fn observe(&self, result: &Result<PrinterStatus, Error>);
}

/// Production printer client factory backed by the read-only Moonraker client.
#[derive(Debug, Clone, Copy, Default)]
pub struct MoonrakerPrinterClientFactory;

impl PrinterClientFactory for MoonrakerPrinterClientFactory {
    fn create(&self, config: &PrinterConfig) -> Result<Arc<dyn PrinterClient>, Error> {
        Ok(Arc::new(MoonrakerPrinterClient {
            inner: MoonrakerClient::new(config)?,
        }))
    }
}

struct MoonrakerPrinterClient {
    inner: MoonrakerClient,
}

impl PrinterClient for MoonrakerPrinterClient {
    fn status(&self) -> Result<PrinterStatus, Error> {
        self.inner.status()
    }

    fn box_status(&self) -> Result<BoxStatus, Error> {
        self.inner.box_status()
    }
}

/// Production observer that intentionally ignores completed status reads.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoopPrinterStatusObserver;

impl PrinterStatusObserver for NoopPrinterStatusObserver {
    fn observe(&self, _result: &Result<PrinterStatus, Error>) {}
}

/// Injectable printer collaborators used by the single composition seam.
#[derive(Clone)]
pub struct PrinterCollaborators {
    factory: Arc<dyn PrinterClientFactory>,
    observer: Arc<dyn PrinterStatusObserver>,
}

impl PrinterCollaborators {
    /// Production collaborators: Moonraker factory and no-op observer.
    pub fn production() -> Self {
        Self::new(MoonrakerPrinterClientFactory, NoopPrinterStatusObserver)
    }

    /// Inject a recording or alternative factory and status observer.
    pub fn new<F, O>(factory: F, observer: O) -> Self
    where
        F: PrinterClientFactory + 'static,
        O: PrinterStatusObserver + 'static,
    {
        Self {
            factory: Arc::new(factory),
            observer: Arc::new(observer),
        }
    }

    pub fn from_arc(
        factory: Arc<dyn PrinterClientFactory>,
        observer: Arc<dyn PrinterStatusObserver>,
    ) -> Self {
        Self { factory, observer }
    }
}

impl Default for PrinterCollaborators {
    fn default() -> Self {
        Self::production()
    }
}

/// Single composition seam for read-only CLI and MCP operations.
///
/// Both transports construct their services from one configuration path here.
/// Printer collaborators are injectable and production Moonraker collaborators
/// are used by default. The comparison service only holds profile
/// configuration and is built without constructing a printer client.
#[derive(Clone)]
pub struct Composition {
    config: ConfigFile,
    collaborators: PrinterCollaborators,
}

impl Composition {
    /// Production composition from a configuration path.
    pub fn production(config_path: impl Into<PathBuf>) -> Self {
        Self::with_collaborators(config_path, PrinterCollaborators::production())
    }

    /// Composition with injected printer collaborators.
    pub fn with_collaborators(
        config_path: impl Into<PathBuf>,
        collaborators: PrinterCollaborators,
    ) -> Self {
        Self {
            config: ConfigFile::new(config_path),
            collaborators,
        }
    }

    /// Composition with an injectable printer-client factory and observer.
    pub fn with_printer_collaborators<F, O>(
        config_path: impl Into<PathBuf>,
        factory: F,
        observer: O,
    ) -> Self
    where
        F: PrinterClientFactory + 'static,
        O: PrinterStatusObserver + 'static,
    {
        Self::with_collaborators(config_path, PrinterCollaborators::new(factory, observer))
    }

    pub fn config_path(&self) -> &Path {
        self.config.path()
    }

    /// Construct the lazy local comparison service for this configuration.
    pub fn comparison_service(&self) -> LocalComparisonService {
        LocalComparisonService::new(self.config.clone())
    }

    /// Construct all read-only services, keeping printer and profile sections
    /// independent.
    pub fn services(&self) -> Services {
        Services::with_comparison_entry(
            LocalPrinterStatus {
                config: self.config.clone(),
                factory: Arc::clone(&self.collaborators.factory),
                observer: Arc::clone(&self.collaborators.observer),
            },
            LocalBoxStatus {
                config: self.config.clone(),
                factory: Arc::clone(&self.collaborators.factory),
            },
            LocalProfileList {
                config: self.config.clone(),
            },
            self.comparison_service(),
            ComparisonEntry {
                config_path: self.config.path().to_path_buf(),
                collaborators: self.collaborators.clone(),
            },
        )
    }
}

#[derive(Clone)]
struct ComparisonEntry {
    config_path: PathBuf,
    collaborators: PrinterCollaborators,
}

/// Services injected into a transport.
#[derive(Clone)]
pub struct Services {
    printer_status: Arc<dyn PrinterStatusService>,
    box_status: Arc<dyn BoxStatusService>,
    profile_list: Arc<dyn ProfileListService>,
    comparison: Arc<dyn ProfileComparison>,
    comparison_entry: Option<ComparisonEntry>,
}

impl Services {
    pub fn new<P, L>(printer_status: P, profile_list: L) -> Self
    where
        P: PrinterStatusService + 'static,
        L: ProfileListService + 'static,
    {
        Self::with_comparison(printer_status, profile_list, UnavailableComparison)
    }

    pub fn with_comparison<P, L, C>(printer_status: P, profile_list: L, comparison: C) -> Self
    where
        P: PrinterStatusService + 'static,
        L: ProfileListService + 'static,
        C: ProfileComparison + 'static,
    {
        Self {
            printer_status: Arc::new(printer_status),
            box_status: Arc::new(DefaultBoxStatus),
            profile_list: Arc::new(profile_list),
            comparison: Arc::new(comparison),
            comparison_entry: None,
        }
    }

    fn with_comparison_entry<P, B, L, C>(
        printer_status: P,
        box_status: B,
        profile_list: L,
        comparison: C,
        entry: ComparisonEntry,
    ) -> Self
    where
        P: PrinterStatusService + 'static,
        B: BoxStatusService + 'static,
        L: ProfileListService + 'static,
        C: ProfileComparison + 'static,
    {
        Self {
            printer_status: Arc::new(printer_status),
            box_status: Arc::new(box_status),
            profile_list: Arc::new(profile_list),
            comparison: Arc::new(comparison),
            comparison_entry: Some(entry),
        }
    }

    /// Services backed by the local configuration file at `config_path`.
    ///
    /// Configuration is read lazily per operation so one invalid section
    /// cannot affect the other service.
    pub fn local(config_path: impl Into<PathBuf>) -> Self {
        Composition::production(config_path).services()
    }

    pub fn printer_status(&self) -> Result<PrinterStatus, Error> {
        self.printer_status.status()
    }

    pub fn box_status(&self) -> Result<BoxStatus, Error> {
        self.box_status.box_status()
    }

    pub fn profiles_list(&self) -> Result<ProfileList, Error> {
        self.profile_list.list()
    }

    /// Shared library-level comparison operation used by both transports.
    pub fn profiles_compare(&self, request: &ComparisonRequest) -> Result<ComparisonResult, Error> {
        handle_comparison(self.comparison.as_ref(), request)
    }

    pub fn comparison_service(&self) -> &dyn ProfileComparison {
        self.comparison.as_ref()
    }

    pub(crate) fn comparison_entry(&self) -> Option<(&Path, &PrinterCollaborators)> {
        self.comparison_entry
            .as_ref()
            .map(|entry| (entry.config_path.as_path(), &entry.collaborators))
    }
}

struct UnavailableComparison;

impl ProfileComparison for UnavailableComparison {
    fn compare(&self, _request: &ComparisonRequest) -> Result<ComparisonResult, Error> {
        Err(Error::Internal {
            message: "profile comparison service is not configured".to_string(),
        })
    }
}

struct LocalPrinterStatus {
    config: ConfigFile,
    factory: Arc<dyn PrinterClientFactory>,
    observer: Arc<dyn PrinterStatusObserver>,
}

impl PrinterStatusService for LocalPrinterStatus {
    fn status(&self) -> Result<PrinterStatus, Error> {
        let printer = self.config.printer()?;
        let client = self.factory.create(&printer)?;
        let result = client.status();
        self.observer.observe(&result);
        result
    }
}

struct DefaultBoxStatus;

impl BoxStatusService for DefaultBoxStatus {
    fn box_status(&self) -> Result<BoxStatus, Error> {
        Ok(BoxStatus::default())
    }
}

struct LocalBoxStatus {
    config: ConfigFile,
    factory: Arc<dyn PrinterClientFactory>,
}

impl BoxStatusService for LocalBoxStatus {
    fn box_status(&self) -> Result<BoxStatus, Error> {
        let printer = self.config.printer()?;
        let client = self.factory.create(&printer)?;
        client.box_status()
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
