<div align="center">

<img src="assets/edgesync-512.png" alt="EdgeSync app icon" width="128" height="128" />

# EdgeSync

**A native Linux desktop app for syncing Garmin Edge USB `.fit` activities to Garmin Connect & Strava.**

Built in Rust with [`crmne/fastframe`](https://github.com/crmne/fastframe) (`egui`) for **Omarchy, Arch Linux, Ubuntu (24.04 & 26.04.1 LTS), and Debian 13 (Trixie)** — fast, keyboard-friendly, live-themed, and tray-resident.

![Platform](https://img.shields.io/badge/platform-Linux%20%28Wayland%20%2F%20X11%29-0ea5e9?style=flat-square)
![Rust](https://img.shields.io/badge/Rust-2024%20Edition-f97316?style=flat-square)
![Distro](https://img.shields.io/badge/packaged%20for-Arch%20%7C%20Omarchy%20%7C%20Ubuntu%20%7C%20Debian-1793d1?style=flat-square)
![License](https://img.shields.io/badge/license-MIT-22c55e?style=flat-square)

**[Project Website](https://choyer.github.io/EdgeSync/)** · **[Latest Releases](https://github.com/choyer/EdgeSync/releases)** · **[Roadmap](docs/ROADMAP.md)**

<br />

<img src="docs/screenshots/activities.png" alt="EdgeSync Activities view with connected Garmin Edge 500" width="960" />

</div>

---

## Why EdgeSync?

Garmin Express does not run natively on Linux, leaving owners of USB-only and USB Mass Storage Garmin Edge cycling computers (like the classic **Edge 500**, **520**, **530**, **830**, **1030**, and more) stuck manually uploading `.fit` files through a browser.

**EdgeSync** bridges that gap with a clean, native desktop experience: plug in your Edge, review your new activities, optionally set titles, notes, and bike/equipment before uploading, sync in one click (or hands-free automatically), and safely eject.

---

## Key Features

- **Automatic USB & MTP Detection, Auto-Mount & Safe Eject** — Watches USB Mass Storage (`udisks2`) and GVFS MTP mounts (`gio` / `gvfs-mtp` for Edge 540 / 840 / 1040 / 1050), auto-mounts detected Garmin Edge units on connect (or via one-click **Mount Device**), and flushes/unmounts cleanly with **Eject**.
- **Model-Specific Device Hardware Card** — Automatically parses `GarminDevice.xml` (model, serial number, firmware version), displays a realistic head-on illustration matched to your Garmin Edge model, plus live storage capacity and activity counters.
- **Pure-Rust `.fit` Parsing & Local Sync Ledger** — Extracts date, distance, duration, average speed, elevation gain, and average heart rate directly in Rust (`fitparser`), tracking SHA-256 hashes per destination so only new activities are uploaded.
- **Garmin Connect Reconcile & Baselining** — One-click **Reconcile** (plus optional **Auto-reconcile on launch**) matches existing activities already on Garmin Connect by timestamp/distance/duration so previously uploaded rides from Garmin Express aren't duplicated.
- **Pre-Sync Activity Details, Icons & Batch Editing** — Double-click any activity (or right-click → **Edit Details…**) to open a right-hand sheet with a 3-row metrics grid and searchable pickers for **Activity Type** (with custom icons for 11 cycling subdisciplines plus **Mountain Unicycling** and **Distance Unicycling**), **Garmin Connect Equipment**, **Strava Equipment**, **Title Templates**, and **Commute / Indoor Trainer** flags. Multi-select activities to **Batch Edit** in one step.
- **Gear Management** — Dedicated **Gear** section in the sidebar with full Garmin Connect equipment CRUD (including logged distance stats, retired toggle, and default gear selection) alongside a Strava equipment overview.
- **Optional Direct Strava API v3 Sync** — Upload directly to Strava alongside Garmin Connect (Garmin Connect remains enabled by default, guarded by double confirmation before disabling and a startup reminder alert if off).
- **1Password CLI & MFA Support** — One-click **Fill from 1Password** and **Fill OTP from 1Password** (`op` with biometric/Polkit unlock) alongside full `Ctrl+V` / **Paste** fallback.
- **Live Omarchy Theme Sync & Appearance Controls** — Automatically tracks your active Omarchy desktop theme with animated transitions (`edgesync reload-themes`), or switch off follow-system to toggle dark/light mode and pick from 12+ built-in presets via a searchable dropdown.
- **Two-Way Device Management (Courses, Local Backup & Safe Cleanup)** — Drag-and-drop (or browse for) `.gpx`, `.tcx`, `.fit`, and `.crs` routes directly into `Garmin/NewFiles/`, automatically mirror `.fit` activities into a SHA-256-verified local backup archive (`~/Documents/EdgeSync/Archive/YYYY/`), and safely prune synced activities from the device to free up storage.
- **Faster Daily Workflows, Keyboard Navigation & Offline Local Archive** — Optional `systemd --user` login autostart (`edgesync --tray`), global/per-sport title templates & equipment defaults, status filter chips (`All` / `New` / `Synced` / `Errors`), Monthly & YTD two-part summary chips with custom fitness icons, full keyboard shortcuts (`?` cheatsheet), and an offline Local Archive browser with cached multi-core `.fit` scanning.
- **Activity Analysis, Interactive OSM Maps & GPX Export** — Switch to the **Analysis** tab inside **Edit Activity Details** for a zoomable/pannable keyless OpenStreetMap & CyclOSM route map (auto dark/light styled, disk-cached with offline fallback), route coloring (`Solid` / `Elev` / `Speed` / `HR`), interactive `Speed` / `Elev` / `HR` / `Cadence` / `Power` charts with synced map↔chart crosshair, extra sensor metrics, collapsible lap splits, and one-click GPX 1.1 export.

---

## Visual Tour

### Pre-Sync Activity Metadata & Bike/Equipment Editor
Set ride titles, notes, sport type, Garmin equipment, and Strava bikes before uploading—accessible via double-click, the toolbar, or the right-click context menu:

<div align="center">
<img src="docs/screenshots/activity-editor.png" alt="Edit Activity Details sheet" width="900" />
</div>

### Activity Analysis, Route Map & Telemetry Charts
Inspect GPS routes over theme-matched OpenStreetMap or CyclOSM trail tiles, scrub Speed / Elevation / HR / Cadence / Power curves synced with the map, review lap splits, or export full-resolution GPX tracks:

<div align="center">
<img src="docs/screenshots/activity-analysis.png" alt="Edit Activity Details Analysis tab with GPS route and telemetry chart" width="900" />
</div>

### Settings, Live Omarchy Themes & Sync Destinations
Configure auto-sync, auto-reconcile on launch, metric/imperial units, live Omarchy themes, Garmin Connect defaults, and direct Strava API v3 credentials in one place:

<div align="center">
<img src="docs/screenshots/settings.png" alt="EdgeSync Settings view" width="900" />
</div>

---

## Compatible Garmin Edge Devices

EdgeSync dynamically detects both USB Mass Storage and MTP Garmin Edge cycling computers recording `.fit` files and automatically displays the matching head-on device illustration in the sidebar:

| Support Level | Models |
| --- | --- |
| **Plug-and-Play (USB Mass Storage via `udisks2`)** | Edge 20, 25, 130, 130 Plus, 200, **500**, 510, 520, 520 Plus, 530, 800, 810, 820, Explore 820, 830, 1000, Explore 1000, 1030, 1030 Plus, Touring, Touring Plus, Explore, Explore 2, and Edge 540 / 840 / 1040 on pre-MTP firmware |
| **Plug-and-Play (MTP Auto-Mount via `gio` / `gvfs-mtp`)** | Edge 540, 840, 1040, and 1050 on MTP firmware (auto-mounted via `gvfs-mtp` and safely unmounted via `gio mount -u`) |
| **Custom Folder Mode** | Any mounted `.fit` directory configured via **Settings → Custom device folder** |

---

## Installation (Omarchy, Arch, Ubuntu & Debian)

Prebuilt GPG-signed packages and repositories target **x86_64** on:
- **Omarchy & Arch Linux** (signed Pacman repository)
- **Ubuntu 24.04 LTS & Ubuntu 26.04.1 LTS** (signed APT repository)
- **Debian 13 (Trixie)** (signed APT repository)

### Quick Install (Recommended — All Supported Distros)

Automatically trusts the pinned EdgeSync PGP key, configures the signed Pacman or APT repository (so future updates arrive via `pacman -Syu` or `apt upgrade`), and installs EdgeSync:

```bash
curl -fsSL https://choyer.github.io/EdgeSync/install | sh
```

*(Inspect the script first at [docs/install](docs/install).)*

---

### Manual Install — Omarchy / Arch Linux

**1. Trust the EdgeSync release signing key (one-time setup):**

```bash
curl -fsSL https://github.com/choyer/EdgeSync/releases/latest/download/edgesync-release.asc | sudo pacman-key --add -
sudo pacman-key --lsign-key 8501F82BD80748092EFBFB7B88FD337DEDC44938
```

**2. Add the signed `[edgesync]` repository to `/etc/pacman.conf`:**

```ini
[edgesync]
SigLevel = Required DatabaseRequired
Server = https://github.com/choyer/EdgeSync/releases/download/arch-repo
```

**3. Install or upgrade with `pacman`:**

```bash
sudo pacman -Syu edgesync
```

Pacman installs required runtime dependencies (`curl`, `dbus`, `libgl`, `libxkbcommon`, `python`, `udisks2`, `wayland`, `xdg-utils`), registers the **EdgeSync** app launcher entry and icon, and installs the Omarchy theme template and `theme-set` hook.

Optional enhancements:
- `gvfs-mtp` — plug-and-play MTP auto-mount for Edge 540 / 840 / 1040 / 1050
- `1password-cli` — one-click **Fill from 1Password** & OTP autofill
- `wl-clipboard` (Wayland) or `xclip` (X11) — fallback clipboard **Paste** buttons
- `zenity` (GTK) or `kdialog` (KDE) — native file dialogs for sending courses and exporting GPX tracks

To uninstall:

```bash
sudo pacman -R edgesync
```

---

### Manual Install — Ubuntu (24.04 / 26.04.1 LTS) & Debian 13 (Trixie)

**1. Install the EdgeSync signing keyring (one-time setup):**

```bash
curl -fsSL https://github.com/choyer/EdgeSync/releases/download/apt-repo/edgesync-release.asc \
  | gpg --dearmor | sudo tee /usr/share/keyrings/edgesync-archive-keyring.gpg >/dev/null
```

**2. Add the signed APT repository (`/etc/apt/sources.list.d/edgesync.sources`):**

```bash
sudo tee /etc/apt/sources.list.d/edgesync.sources >/dev/null <<'EOF'
Types: deb
URIs: https://github.com/choyer/EdgeSync/releases/download/apt-repo
Suites: ./
Signed-By: /usr/share/keyrings/edgesync-archive-keyring.gpg
EOF
```

**3. Install EdgeSync:**

```bash
sudo apt update
sudo apt install edgesync
```

APT automatically installs all runtime dependencies (including `python3`, `python3-venv`, `udisks2`, Wayland/X11/OpenGL libraries, and recommended MTP `gvfs-backends` + `gvfs-fuse` + `zenity`/`kdialog` + `wl-clipboard`). No `uv` installation is required.

> **Debian GNOME tray note:** Vanilla Debian GNOME does not ship a StatusNotifierItem tray host by default. Install `sudo apt install gnome-shell-extension-appindicator` and enable **AppIndicator and KStatusNotifierItem Support** if you want the EdgeSync tray icon.

To uninstall:

```bash
sudo apt remove edgesync
```

---

### Building Locally

EdgeSync requires Rust **1.98+** (Edition 2024). On Ubuntu/Debian, install Rust via [`rustup`](https://rustup.rs) or [`mise`](https://mise.jdx.dev) rather than APT's older `rustc`, along with build headers:

```bash
# Ubuntu / Debian build dependencies
sudo apt install build-essential pkg-config libdbus-1-dev libgl1-mesa-dev libwayland-dev libxkbcommon-dev
```

With [`mise`](https://mise.jdx.dev) (reads [mise.toml](mise.toml)):

```bash
mise install
mise run build       # Release binary at target/release/edgesync
mise run pkg         # Local Arch/Omarchy .pkg.tar.zst package
mise run pkg-deb     # Local Ubuntu/Debian .deb + flat APT repo (via podman/docker)
mise run smoke-test  # Validate built packages in Arch, Debian 13, Ubuntu 24.04 & 26.04 containers
mise run release     # Build, locally GPG-sign, and publish Arch + APT packages & repos
```

Or directly with Cargo / packaging scripts:

```bash
cargo build --release --locked
./packaging/arch/build-local.sh   # Arch / Omarchy
./packaging/deb/build-local.sh    # Ubuntu 24.04 / 26.04.1 & Debian 13 (uses podman or docker)
```

---

## Quick Start

1. Launch **EdgeSync** from your app launcher (or run `edgesync` / `edgesync --tray`).
2. Click **Sign In** and authenticate with Garmin Connect (optionally via **Fill from 1Password** and MFA).
3. Plug in your **Garmin Edge** over USB.
   - Click **Mount Device** if your desktop did not auto-mount it.
   - Double-click or right-click any activity to edit its title, description, or equipment before syncing.
   - Click **Sync New** (or enable **Auto-sync** in **Settings**).
4. Click **Eject** at the bottom of the sidebar device card before unplugging.

> **Strava API v3 note:** Direct Strava uploads can be enabled under **Settings → Strava Direct Sync (API v3)** using an app created at `strava.com/settings/api` (Callback Domain: `localhost`). Note that Strava requires an active Strava subscription to create/own an API application. If you enable both Garmin Connect and direct Strava sync, disable Strava auto-forwarding inside Garmin Connect to avoid duplicates.

---

## Security & Supply-Chain Design

- **No plaintext passwords on disk:** Garmin credentials are passed once over stdin to obtain session tokens, stored with `0700`/`0600` permissions in `$XDG_STATE_HOME/edgesync/`.
- **Hash-verified Garmin Python helper (no `uv` required for end users):** `helper/garmin_helper.py` pins exact patched versions (`garminconnect==0.3.22`, `curl-cffi==0.17.1`) and runs inside a private `python3 -m venv` (`$XDG_STATE_HOME/edgesync/garmin_venv`) installed with `pip install --require-hashes --only-binary :all: --no-deps` against the checked-in SHA-256 requirements file ([helper/garmin_requirements.txt](helper/garmin_requirements.txt)).
- **Zero-dependency Strava helper:** `helper/strava_helper.py` runs directly on system `python3` using only the Python standard library (`urllib.request`, `http.server`) with OAuth2 CSRF `state` verification and `0600` token storage.
- **Locked Rust builds:** Both Arch `.pkg.tar.zst` and Debian/Ubuntu `.deb` packages build with locked `Cargo.lock` dependencies and are locally GPG-signed.

---

## Architecture & Development

| Path | Role |
| --- | --- |
| `src/main.rs` | Single-instance guard (`fastframe-instance`), `reload-themes`, `--tray`/`--hidden`, panic log, tray/window shell |
| `src/app.rs` | Application state, USB polling, tray menu, native notifications, dual-sync & device management orchestration |
| `src/activity_icons.rs` | Extensible Lucide-style cycling & unicycling SVG activity icon set and Strava `sport_type` mapping |
| `src/archive.rs` | Local year-organized `.fit` backup archive with SHA-256 verification and safe device cleanup |
| `src/device.rs` | USB Mass Storage detection (`/proc/mounts`, sysfs USB VID pre-check + `lsblk`), `GarminDevice.xml`, storage/battery telemetry, `Garmin/NewFiles/` course transfers, `udisksctl` mount/eject |
| `src/fit.rs` | Pure-Rust `.fit` parser (`fitparser` in `catch_unwind`) + SHA-256 file hashing |
| `src/ledger.rs` | Atomic JSON sync ledger (Garmin + Strava + pre-sync drafts + cached archive metrics) and user settings |
| `src/uploader.rs` | Persistent background worker & USB scanner threads managing `garmin_helper.py` (`--locked`) and `strava_helper.py` (`python3`) |
| `src/workflows.rs` | Title templates, per-sport defaults, Monthly/YTD summaries, and login tray autostart (`systemd --user` + XDG autostart fallback) |
| `src/onepassword.rs` | On-demand 1Password CLI (`op`) credential/TOTP autofill + clipboard fallback |
| `src/theme.rs` | `fastframe-theme` live Omarchy integration, follow-system/dark-mode resolution, and `Reveal::Band` transitions |
| `src/ui/` | Sidebar layout, status bar, realistic model illustrations, activities table + right-hand single/batch editors, courses, gear, and settings |
| `helper/` | Hash-locked Garmin helper (`garmin_helper.py` + `garmin_requirements.txt` + dev `.lock`) and stdlib-only Strava helper (`strava_helper.py`) |
| `packaging/` | Arch/Omarchy (`packaging/arch/`) and Ubuntu/Debian (`packaging/deb/`) local packaging, signed repo release script, and multi-distro container smoke tests |

Run the full check suite (formatting, Clippy with `-D warnings`, Python helper validation, and all unit + headless UI tests):

```bash
mise run check
```

See [AGENTS.md](AGENTS.md) for contributor & AI agent conventions, and [docs/ROADMAP.md](docs/ROADMAP.md) for planned future enhancements.

---

## License

MIT — see [LICENSE](LICENSE).
