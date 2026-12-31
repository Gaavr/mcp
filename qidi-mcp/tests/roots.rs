mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use qidi_mcp::config::{ConfigFile, ProfileConfig};
use qidi_mcp::model::{PresetOrigin, Slicer};
use qidi_mcp::roots::{Platform, ProfileRoot, RootEnvironment, resolve_profile_roots};
use support::TempConfig;

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("qidi-mcp-roots-test-{}-{id}", std::process::id()));
        fs::create_dir_all(&path).expect("create temp directory");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

struct Fixture {
    dir: TempDir,
    env: RootEnvironment,
}

fn fixture(platform: Platform) -> Fixture {
    let dir = TempDir::new();
    let home = dir.path().join("home");
    touch_dir(&home);
    let env = RootEnvironment {
        platform,
        home,
        xdg_config_home: None,
        applications_dir: dir.path().join("Applications"),
        system_data_dirs: vec![
            dir.path().join("usr/share"),
            dir.path().join("usr/local/share"),
        ],
    };
    Fixture { dir, env }
}

fn touch_dir(path: &Path) {
    fs::create_dir_all(path).expect("create fixture directory");
}

fn toml_paths(paths: &[&Path]) -> String {
    paths
        .iter()
        .map(|path| format!("\"{}\"", path.display()))
        .collect::<Vec<_>>()
        .join(", ")
}

fn profile_config(qidi: &[&Path], orca: &[&Path]) -> ProfileConfig {
    let contents = format!(
        "[profiles]\nqidi_studio_roots = [{}]\norca_slicer_roots = [{}]\n",
        toml_paths(qidi),
        toml_paths(orca)
    );
    let config = TempConfig::new(&contents);
    ConfigFile::new(config.path())
        .profiles()
        .expect("valid profile config")
}

fn root(slicer: Slicer, origin: PresetOrigin, path: PathBuf) -> ProfileRoot {
    ProfileRoot {
        slicer,
        origin,
        path,
    }
}

#[test]
fn resolves_macos_bundled_and_user_roots_when_present() {
    let fx = fixture(Platform::MacOs);
    let qidi_bundled = fx
        .env
        .applications_dir
        .join("QIDIStudio.app/Contents/Resources/profiles");
    let orca_bundled = fx
        .env
        .applications_dir
        .join("OrcaSlicer.app/Contents/Resources/profiles");
    let qidi_user = fx
        .env
        .home
        .join("Library/Application Support/QIDIStudio/user/default");
    let orca_user = fx
        .env
        .home
        .join("Library/Application Support/OrcaSlicer/user/default");
    for path in [&qidi_bundled, &orca_bundled, &qidi_user, &orca_user] {
        touch_dir(path);
    }

    let config = profile_config(&[], &[]);
    let roots = resolve_profile_roots(&config, &fx.env);

    assert_eq!(
        roots,
        vec![
            root(
                Slicer::QidiStudio,
                PresetOrigin::Bundled,
                qidi_bundled.clone()
            ),
            root(Slicer::QidiStudio, PresetOrigin::User, qidi_user.clone()),
            root(
                Slicer::OrcaSlicer,
                PresetOrigin::Bundled,
                orca_bundled.clone()
            ),
            root(Slicer::OrcaSlicer, PresetOrigin::User, orca_user.clone()),
        ]
    );
}

#[test]
fn resolves_linux_roots_with_xdg_config_home_and_system_data_dirs() {
    let mut fx = fixture(Platform::Linux);
    let xdg = fx.dir.path().join("xdg");
    touch_dir(&xdg);
    fx.env.xdg_config_home = Some(xdg.clone());

    let qidi_bundled = fx.env.system_data_dirs[0].join("QIDIStudio/profiles");
    let orca_bundled = fx.env.system_data_dirs[0].join("OrcaSlicer/profiles");
    let orca_local = fx.env.system_data_dirs[1].join("OrcaSlicer/profiles");
    let qidi_user = xdg.join("QIDIStudio/user/default");
    let orca_user = xdg.join("OrcaSlicer/user/default");
    for path in [
        &qidi_bundled,
        &orca_bundled,
        &orca_local,
        &qidi_user,
        &orca_user,
    ] {
        touch_dir(path);
    }

    let config = profile_config(&[], &[]);
    let roots = resolve_profile_roots(&config, &fx.env);

    assert_eq!(
        roots,
        vec![
            root(Slicer::QidiStudio, PresetOrigin::Bundled, qidi_bundled),
            root(Slicer::QidiStudio, PresetOrigin::User, qidi_user),
            root(Slicer::OrcaSlicer, PresetOrigin::Bundled, orca_bundled),
            root(Slicer::OrcaSlicer, PresetOrigin::Bundled, orca_local),
            root(Slicer::OrcaSlicer, PresetOrigin::User, orca_user),
        ]
    );
}

#[test]
fn linux_user_root_falls_back_to_home_config_when_xdg_is_unset() {
    let mut fx = fixture(Platform::Linux);
    fx.env.xdg_config_home = None;
    let orca_user = fx.env.home.join(".config/OrcaSlicer/user/default");
    touch_dir(&orca_user);

    let config = profile_config(&[], &[]);
    let roots = resolve_profile_roots(&config, &fx.env);

    assert_eq!(
        roots,
        vec![root(Slicer::OrcaSlicer, PresetOrigin::User, orca_user)]
    );
}

#[test]
fn linux_orca_flatpak_user_root_is_discovered_with_legacy_fallback() {
    let fx = fixture(Platform::Linux);
    let legacy = fx
        .env
        .home
        .join(".var/app/io.github.softfever.OrcaSlicer/config/OrcaSlicer/user/default");
    touch_dir(&legacy);

    let config = profile_config(&[], &[]);
    let roots = resolve_profile_roots(&config, &fx.env);
    assert_eq!(
        roots,
        vec![root(Slicer::OrcaSlicer, PresetOrigin::User, legacy.clone())]
    );

    let current = fx
        .env
        .home
        .join(".var/app/com.orcaslicer.OrcaSlicer/config/OrcaSlicer/user/default");
    touch_dir(&current);
    let roots = resolve_profile_roots(&config, &fx.env);
    assert_eq!(
        roots,
        vec![root(Slicer::OrcaSlicer, PresetOrigin::User, current)]
    );
}

#[test]
fn absent_installations_resolve_to_no_roots() {
    for platform in [Platform::MacOs, Platform::Linux] {
        let fx = fixture(platform);
        let config = profile_config(&[], &[]);
        assert!(
            resolve_profile_roots(&config, &fx.env).is_empty(),
            "expected no roots for absent {platform:?} installation"
        );
    }
}

#[test]
fn explicit_roots_replace_defaults_for_that_slicer_only() {
    let fx = fixture(Platform::MacOs);
    let qidi_default_bundled = fx
        .env
        .applications_dir
        .join("QIDIStudio.app/Contents/Resources/profiles");
    let qidi_default_user = fx
        .env
        .home
        .join("Library/Application Support/QIDIStudio/user/default");
    let orca_default_bundled = fx
        .env
        .applications_dir
        .join("OrcaSlicer.app/Contents/Resources/profiles");
    let orca_default_user = fx
        .env
        .home
        .join("Library/Application Support/OrcaSlicer/user/default");
    for path in [
        &qidi_default_bundled,
        &qidi_default_user,
        &orca_default_bundled,
        &orca_default_user,
    ] {
        touch_dir(path);
    }

    let explicit_bundled = fx.dir.path().join("fixtures/qidi/profiles");
    let explicit_user = fx.dir.path().join("fixtures/qidi-user");
    let missing = fx.dir.path().join("fixtures/missing");
    touch_dir(&explicit_bundled.join("Q Series/machine"));
    touch_dir(&explicit_user.join("machine"));

    let config = profile_config(&[&explicit_bundled, &missing, &explicit_user], &[]);
    let roots = resolve_profile_roots(&config, &fx.env);

    assert_eq!(
        roots,
        vec![
            root(
                Slicer::QidiStudio,
                PresetOrigin::Bundled,
                explicit_bundled.clone()
            ),
            root(
                Slicer::QidiStudio,
                PresetOrigin::User,
                explicit_user.clone()
            ),
            root(
                Slicer::OrcaSlicer,
                PresetOrigin::Bundled,
                orca_default_bundled.clone()
            ),
            root(
                Slicer::OrcaSlicer,
                PresetOrigin::User,
                orca_default_user.clone()
            ),
        ]
    );
}

#[test]
fn explicit_missing_root_does_not_fall_back_to_defaults() {
    let fx = fixture(Platform::MacOs);
    let default_bundled = fx
        .env
        .applications_dir
        .join("QIDIStudio.app/Contents/Resources/profiles");
    touch_dir(&default_bundled);

    let missing = fx.dir.path().join("fixtures/missing");
    let config = profile_config(&[&missing], &[]);

    assert!(resolve_profile_roots(&config, &fx.env).is_empty());
}

#[test]
fn explicit_root_named_default_is_user_origin() {
    let fx = fixture(Platform::Linux);
    let explicit_user = fx.dir.path().join("custom/OrcaSlicer/user/default");
    touch_dir(&explicit_user);

    let config = profile_config(&[], &[&explicit_user]);
    let roots = resolve_profile_roots(&config, &fx.env);

    assert_eq!(
        roots,
        vec![root(Slicer::OrcaSlicer, PresetOrigin::User, explicit_user)]
    );
}
