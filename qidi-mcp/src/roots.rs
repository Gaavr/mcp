//! Discovery of bundled and user profile roots for supported slicers.
//!
//! Standard locations are documented in `docs/profile-roots.md`. Explicit roots
//! configured for a slicer replace its default roots. Paths that do not exist
//! are ignored, so an absent installation produces no roots instead of an error.

use std::env;
use std::path::{Path, PathBuf};

use crate::config::ProfileConfig;
use crate::model::{PresetOrigin, Slicer};

/// Host platform for default profile root discovery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    MacOs,
    Linux,
}

impl Platform {
    /// Platform of the running process, or `None` on unsupported systems.
    pub fn current() -> Option<Self> {
        if cfg!(target_os = "macos") {
            Some(Self::MacOs)
        } else if cfg!(target_os = "linux") {
            Some(Self::Linux)
        } else {
            None
        }
    }
}

/// Environment used to locate default profile roots.
///
/// The locations are explicit so discovery can be tested without reading the
/// current user's real slicer directories.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootEnvironment {
    pub platform: Platform,
    pub home: PathBuf,
    pub xdg_config_home: Option<PathBuf>,
    pub applications_dir: PathBuf,
    pub system_data_dirs: Vec<PathBuf>,
}

impl RootEnvironment {
    /// Capture the environment of the current process on a supported platform.
    pub fn current() -> Option<Self> {
        let platform = Platform::current()?;
        let home = env::var_os("HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)?;
        let xdg_config_home = env::var_os("XDG_CONFIG_HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from);

        Some(Self {
            platform,
            home,
            xdg_config_home,
            applications_dir: PathBuf::from("/Applications"),
            system_data_dirs: vec![
                PathBuf::from("/usr/share"),
                PathBuf::from("/usr/local/share"),
            ],
        })
    }

    fn config_dir(&self) -> PathBuf {
        self.xdg_config_home
            .clone()
            .unwrap_or_else(|| self.home.join(".config"))
    }
}

/// One local profile directory with its slicer and origin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileRoot {
    pub slicer: Slicer,
    pub origin: PresetOrigin,
    pub path: PathBuf,
}

/// Resolve existing profile roots for both slicers.
///
/// A non-empty explicit root list from `config` replaces the default roots for
/// that slicer. Missing directories are omitted, so absent installations yield
/// no roots.
pub fn resolve_profile_roots(config: &ProfileConfig, env: &RootEnvironment) -> Vec<ProfileRoot> {
    let mut roots = Vec::new();
    roots.extend(resolve_slicer(
        Slicer::QidiStudio,
        config.qidi_studio_roots(),
        env,
    ));
    roots.extend(resolve_slicer(
        Slicer::OrcaSlicer,
        config.orca_slicer_roots(),
        env,
    ));
    roots
}

fn resolve_slicer(slicer: Slicer, explicit: &[PathBuf], env: &RootEnvironment) -> Vec<ProfileRoot> {
    if !explicit.is_empty() {
        return explicit
            .iter()
            .filter(|path| is_directory(path))
            .map(|path| ProfileRoot {
                slicer,
                origin: explicit_origin(path),
                path: path.clone(),
            })
            .collect();
    }

    default_candidates(slicer, env)
        .into_iter()
        .filter(|(_, path)| is_directory(path))
        .map(|(origin, path)| ProfileRoot {
            slicer,
            origin,
            path,
        })
        .collect()
}

fn default_candidates(slicer: Slicer, env: &RootEnvironment) -> Vec<(PresetOrigin, PathBuf)> {
    let mut candidates = Vec::new();
    match env.platform {
        Platform::MacOs => {
            let (app, data) = match slicer {
                Slicer::QidiStudio => ("QIDIStudio.app", "QIDIStudio"),
                Slicer::OrcaSlicer => ("OrcaSlicer.app", "OrcaSlicer"),
            };
            candidates.push((
                PresetOrigin::Bundled,
                env.applications_dir
                    .join(app)
                    .join("Contents/Resources/profiles"),
            ));
            candidates.push((
                PresetOrigin::User,
                env.home
                    .join("Library/Application Support")
                    .join(data)
                    .join("user/default"),
            ));
        }
        Platform::Linux => {
            let (share_name, data_name) = match slicer {
                Slicer::QidiStudio => ("QIDIStudio", "QIDIStudio"),
                Slicer::OrcaSlicer => ("OrcaSlicer", "OrcaSlicer"),
            };
            for base in &env.system_data_dirs {
                candidates.push((
                    PresetOrigin::Bundled,
                    base.join(share_name).join("profiles"),
                ));
            }
            candidates.push((
                PresetOrigin::User,
                env.config_dir().join(data_name).join("user/default"),
            ));
            if slicer == Slicer::OrcaSlicer {
                // Flatpak keeps its config root inside the sandbox app directory.
                let current = env
                    .home
                    .join(".var/app/com.orcaslicer.OrcaSlicer/config/OrcaSlicer/user/default");
                let legacy = env
                    .home
                    .join(".var/app/io.github.softfever.OrcaSlicer/config/OrcaSlicer/user/default");
                if is_directory(&current) {
                    candidates.push((PresetOrigin::User, current));
                } else if is_directory(&legacy) {
                    candidates.push((PresetOrigin::User, legacy));
                }
            }
        }
    }
    candidates
}

fn explicit_origin(path: &Path) -> PresetOrigin {
    let is_named_default = path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name == "default");
    let has_user_layout = ["machine", "process", "filament"]
        .iter()
        .any(|dir| is_directory(&path.join(dir)));

    if is_named_default || has_user_layout {
        PresetOrigin::User
    } else {
        PresetOrigin::Bundled
    }
}

fn is_directory(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|metadata| metadata.is_dir())
}
