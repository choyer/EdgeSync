# EdgeSync Roadmap & Future Enhancements

This document tracks planned and candidate enhancements for EdgeSync. Features are prioritized for practical day-to-day value on Linux (Omarchy, Arch, Ubuntu, and Debian) while keeping the binary fast, native, and minimal in third-party dependencies.

---

## Completed

### Two-Way Device Management *(Complete)*
- [x] **Send Routes / Courses to the Edge** — Drag-and-drop or browse for `.gpx`, `.tcx`, `.fit`, and `.crs` route files to copy them into `Garmin/NewFiles/` (auto-imported on next boot), plus view/remove queued files and existing `Garmin/Courses/`.
- [x] **Automatic Local `.fit` Backup Archive** — Mirror detected `.fit` files into a local year-organized archive (`~/Documents/EdgeSync/Archive/YYYY/`) with SHA-256 verification and collision-safe naming.
- [x] **Safe Device Cleanup & Pruning** — Delete individual synced activities or bulk-prune older synced activities from the Edge to reclaim storage, strictly enforcing a SHA-256-verified local backup before removing any file from the device.

### Gear Management, Activity Icons & UI Polish *(Complete)*
- [x] **Gear Sidebar Section** — Full Garmin Connect gear CRUD (with logged distance stats, retired toggle, and default gear selection) alongside a Strava bikes view.
- [x] **Cycling & Unicycling Activity Icons** — Custom `24×24` SVG icon set covering 11 cycling subdisciplines plus Mountain Unicycling and Distance Unicycling, wired into the Activities table, searchable Activity Edit pickers, and Strava `sport_type` mapping.
- [x] **Activity Edit Right Sheet & Settings Refresh** — Compact right-hand sheet with 3-row Bento metrics grid and searchable pickers; reordered Settings with searchable theme picker, follow-system/dark-mode toggles, Garmin Connect avatar/profile header, and sidebar Settings toggle.

### Faster Daily Sync Workflows *(Complete)*
- [x] **Auto-Start in System Tray (`--tray` + systemd user service)** — Login autostart toggle in Settings installing `~/.config/systemd/user/edgesync.service` (`edgesync --tray`) so plugging in a Garmin Edge backs up, syncs, and notifies automatically.
- [x] **Default Title Templates & Per-Sport Equipment Defaults** — Configurable global and per-sport title templates (`{time_of_day}`, `{sport}`, `{day}`, `{date}`, `{distance}`), plus per-sport Garmin/Strava equipment and commute/trainer defaults applied automatically when selecting an Activity Type.
- [x] **Batch Metadata Editing** — Multi-select activities to update Activity Type, equipment, title template, and commute/trainer flags in one step via a right-hand Batch Edit sheet.
- [x] **Activity Status Filters & YTD Summary** — Quick status filter chips (`All` / `New` / `Synced` / `Errors`) and a compact deduplicated Monthly & YTD distance/elevation/duration summary across connected device and local archive.
- [x] **Keyboard Shortcuts & Offline Local Archive Browser** — Full keyboard navigation (`Ctrl+,` Settings toggle, `Ctrl+1/2/3`, `/`/`Ctrl+F`, `Enter`, `Ctrl+Enter`, `Ctrl+R`, `Ctrl+Shift+R`, `Ctrl+E`, `Ctrl+A`, `Esc`, `?` cheatsheet) plus cached multi-core local archive browsing when no Edge is connected.

### Richer Activity Inspection *(Complete)*
- [x] **GPS Route Map (OpenStreetMap / CyclOSM) & Telemetry Charts** — Lazy-loaded `.fit` trackpoint parsing rendered inside the Edit Activity Details `Analysis` tab with keyless OpenStreetMap (auto dark/light filtered) and CyclOSM cycling/trail map tiles (disk-cached, graceful offline fallback), route coloring (`Solid` / `Elev` / `Speed` / `HR`), real-world scale bar, and interactive `Elevation` / `Speed` / `HR` / `Cadence` / `Power` charts with faint elevation backdrop and synced map↔chart hover crosshair.
- [x] **Additional Cycling Metrics & Lap Splits** — Surfaces avg cadence, avg/normalized power, calories, max HR, and a collapsible `Laps` disclosure when present in the `.fit` file.
- [x] **One-Click GPX Export** — Export any GPS activity as full-resolution GPX 1.1 (including elevation, timestamps, HR, cadence, and power extensions) from the Edit Activity footer or right-click menu.

### Auto-Mount MTP Garmin Edge Units *(Complete)*
- [x] **Plug-and-Play MTP Support** — Automatically detect and mount newer MTP-only Garmin Edge devices (Edge 540 / 840 / 1040 / 1050) via `gio mount` / `gvfs-mtp` (with sysfs USB fallback, GVFS FUSE `Primary/GARMIN/` & `Internal Storage/GARMIN/` discovery, MTP-safe course copying, `gio info -f` storage fallback, safe `gio mount -u` eject with anti-remount guard, and an **Auto-mount Garmin Edge when plugged in** Settings toggle).

### GitHub Pages Single-Page Project Site *(Complete)*
- [x] **EdgeSync Landing Page** — Clean, visual, non-technical single-page site in `docs/` (`index.html`, `styles.css`, `app.js`, `.nojekyll`) featuring a framed hero shot of EdgeSync, one-line installer (`https://choyer.github.io/EdgeSync/install`), 3-step overview, interactive 4-view visual app tour with click-to-zoom lightbox, feature grid, compatible Edge model showcase, and light/dark toggle.

### Packaging & Distribution *(Complete)*
- [x] **Multi-Distro Packaging, Signed APT & Pacman Repos & Zero-`uv` Runtime** — Local-only GPG-signed `.pkg.tar.zst` (Omarchy / Arch) and `.deb` (Ubuntu 24.04 LTS, Ubuntu 26.04.1 LTS, Debian 13 Trixie — built locally in an Ubuntu 24.04 `glibc 2.39` container) releases published alongside signed flat Pacman (`arch-repo`) and APT (`apt-repo`) repositories on GitHub Releases, driven by a unified one-line installer (`curl -fsSL https://choyer.github.io/EdgeSync/install | sh`). End-user machines no longer require `uv`; Garmin Connect runs in a private `python3 -m venv` verified with `pip install --require-hashes --only-binary :all:`.

---

## Planned & Candidate Enhancements

### Backburner / Future Ideas
- **Pure-Rust Garmin Connect Client** — Replace `helper/garmin_helper.py` with a native Rust client (using a browser-impersonating TLS stack such as `wreq` for Garmin SSO/Cloudflare compatibility) to eliminate Python runtime dependencies for Garmin Connect entirely and deliver a single zero-runtime binary.
- **Intervals.icu Direct Sync** — Direct `.fit` upload via Intervals.icu's personal API key (zero-dependency Python stdlib helper matching `helper/strava_helper.py`).
- **AUR (`edgesync-bin`)** — Revisit publishing an `edgesync-bin` AUR package if/when new AUR submissions reopen.
