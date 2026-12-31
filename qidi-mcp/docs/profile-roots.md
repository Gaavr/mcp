# Profile roots

This document records the local profile roots used by `qidic` for each
supported slicer. Paths were checked against upstream source at the listed
versions and against the public OrcaSlicer user-profile documentation. No
installed slicer or real user profile was inspected on the development
machine; verification against real installations remains part of the optional
checks in [research](research.md).

## Verified locations by slicer version

### macOS

| Slicer | Versions checked | Bundled root | User root |
| --- | --- | --- | --- |
| QIDI Studio | `02.00.03.56` through `02.07.02.73` (latest release checked); `02.09.02.65` on `main` | `/Applications/QIDIStudio.app/Contents/Resources/profiles` | `~/Library/Application Support/QIDIStudio/user/default` |
| OrcaSlicer | `2.0.0` through `2.5.5` (source checked at `2.0.0`, `2.2.0`, `2.3.0`, `2.4.0`, `2.5.0`, `main`) | `/Applications/OrcaSlicer.app/Contents/Resources/profiles` | `~/Library/Application Support/OrcaSlicer/user/default` |

QIDI Studio uses `wxStandardPaths::GetUserDataDir()` on macOS. Both slicers
place their bundled resources in `Contents/Resources` inside the application
bundle and keep user presets under `<user data dir>/user/default`.

### Linux

| Slicer | Versions checked | Bundled root | User root |
| --- | --- | --- | --- |
| QIDI Studio | `02.00.03.56` through `02.07.02.73`; `02.09.02.65` on `main` | `/usr/share/QIDIStudio/profiles` (FHS build; `/usr/local/share/QIDIStudio/profiles` for a `/usr/local` prefix) | `${XDG_CONFIG_HOME:-~/.config}/QIDIStudio/user/default` |
| OrcaSlicer | `2.0.0` through `2.5.5` | `/usr/share/OrcaSlicer/profiles` (FHS build; `/usr/local/share/OrcaSlicer/profiles` for a `/usr/local` prefix) | `${XDG_CONFIG_HOME:-~/.config}/OrcaSlicer/user/default`; Flatpak: `~/.var/app/com.orcaslicer.OrcaSlicer/config/OrcaSlicer/user/default` (legacy `io.github.softfever.OrcaSlicer` used when the current Flatpak directory is absent) |

On Linux both slicers use `$XDG_CONFIG_HOME/<App>/user/default` when
`XDG_CONFIG_HOME` is set and non-empty, and fall back to
`~/.config/<App>/user/default`. The checked 2.x tags for OrcaSlicer already
contain this lookup. For OrcaSlicer Flatpak, the host-visible user directory
above is used; the bundled profiles live inside the sandbox.

### Non-standard and packaged installations

- **AppImage:** both slicers ship Linux AppImages. Their resources are placed
  under the extracted AppImage mount next to `bin/` (`../resources/profiles`),
  which is a temporary path and is not guessed by automatic discovery. Pass an
  explicit root pointing at the extracted or mounted `resources/profiles`
  directory.
- **Flatpak bundled resources:** OrcaSlicer's Flatpak build installs resources
  under `/app/share/OrcaSlicer/profiles` inside the sandbox. The host-visible
  user root is listed in the table above.
- **Portable data directories:** QIDI Studio supports a portable
  `configuration` directory near the program, and OrcaSlicer 2.2+ checks a
  portable `data_dir` directory near the application/binary (2.5+ has explicit
  Linux handling). Automatic discovery does not scan for these; use an
  explicit root if you use a portable install.

## Explicit roots

`[profiles]` accepts explicit roots for tests and non-standard installations:

```toml
[profiles]
qidi_studio_roots = ["/opt/qidi/resources/profiles", "/home/me/.config/QIDIStudio/user/default"]
orca_slicer_roots = ["/opt/orca/resources/profiles"]
```

- Entries must be absolute paths.
- For each slicer, a non-empty list replaces that slicer's automatic roots.
  The other slicer still uses its automatic roots.
- Missing paths are ignored, and a slicer with no existing roots yields an
  empty profile list rather than an error.
- Bundled roots use the bundled layout (vendor directories under the root).
  User roots use the user layout (`machine`, `process` and `filament`
  directories directly under the root, or a root named `default`). Explicit
  roots are classified by this layout so synthetic bundled and user fixtures
  work without installed slicers.

## Parent resolution across roots

Parent references resolve by display name within the same slicer and preset
kind across all roots for that slicer. The verified upstream sources have not
established bundled-versus-user precedence, so neither root takes priority and
the index does not guess one.

This has a visible consequence when a user preset reuses a bundled preset name:

- A user override that inherits from its own display name resolves to the
  other preset with that name (for example the bundled preset), because an
  entry never matches itself.
- Any other preset that inherits from that same name sees both the bundled and
  user candidates. The reference is reported as an ambiguous parent diagnostic
  and the dependent preset is omitted from listings until precedence is
  verified and documented.

This is a documented limitation of name-based resolution, not a silent
preference for either root.

## Evidence

- QIDI Studio `v2.07.02.73`:
  - [`src/slic3r/GUI/GUI_App.cpp`](https://github.com/QIDITECH/QIDIStudio/blob/v2.07.02.73/src/slic3r/GUI/GUI_App.cpp)
    (`init_app_config`: macOS `GetUserDataDir()`, Linux `XDG_CONFIG_HOME` /
    `~/.config/QIDIStudio`).
  - [`src/QIDIStudio.cpp`](https://github.com/QIDITECH/QIDIStudio/blob/v2.07.02.73/src/QIDIStudio.cpp)
    (macOS `Contents/Resources`, Linux `resources` or FHS resources).
  - [`CMakeLists.txt`](https://github.com/QIDITECH/QIDIStudio/blob/v2.07.02.73/CMakeLists.txt)
    (`SLIC3R_FHS_RESOURCES` is `${CMAKE_INSTALL_FULL_DATAROOTDIR}/QIDIStudio`).
  - [`src/libslic3r/PresetBundle.cpp`](https://github.com/QIDITECH/QIDIStudio/blob/v2.07.02.73/src/libslic3r/PresetBundle.cpp)
    (`user` + `default` user folder and `resources/profiles` bundled root).
- OrcaSlicer `v2.5.5`:
  - [`src/libslic3r/utils.cpp`](https://github.com/OrcaSlicer/OrcaSlicer/blob/v2.5.5/src/libslic3r/utils.cpp)
    (`xdg_config_dir`, portable `data_dir`, Linux `default_data_dir`).
  - [`src/OrcaSlicer.cpp`](https://github.com/OrcaSlicer/OrcaSlicer/blob/v2.5.5/src/OrcaSlicer.cpp)
    (macOS `Resources`, Linux `resources` or FHS resources).
  - [`CMakeLists.txt`](https://github.com/OrcaSlicer/OrcaSlicer/blob/v2.5.5/CMakeLists.txt)
    (`SLIC3R_FHS_RESOURCES` is `${CMAKE_INSTALL_FULL_DATAROOTDIR}/OrcaSlicer`).
  - [`src/libslic3r/PresetBundle.cpp`](https://github.com/OrcaSlicer/OrcaSlicer/blob/v2.5.5/src/libslic3r/PresetBundle.cpp)
    (`user` + `default` user folder and `resources/profiles` bundled root).
  - [OrcaSlicer user profiles documentation](https://github.com/OrcaSlicer/OrcaSlicer/wiki/user_profiles)
    (macOS, Linux and Flatpak user directories).
