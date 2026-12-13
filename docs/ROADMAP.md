# EdgeSync Roadmap & Future Enhancements

This document tracks planned and candidate enhancements for EdgeSync. Features are prioritized for practical day-to-day value on Omarchy / Arch Linux while keeping the binary fast, native, and minimal in third-party dependencies.

---

## Completed / In Progress

### Two-Way Device Management
- [x] **Send Routes / Courses to the Edge** — Drag-and-drop or browse for `.gpx`, `.tcx`, `.fit`, and `.crs` route files to copy them into `Garmin/NewFiles/` (auto-imported on next boot), plus view/remove queued files and existing `Garmin/Courses/`.
- [x] **Automatic Local `.fit` Backup Archive** — Mirror detected `.fit` files into a local year-organized archive (`~/Documents/EdgeSync/Archive/YYYY/`) with SHA-256 verification and collision-safe naming.
- [x] **Safe Device Cleanup & Pruning** — Delete individual synced activities or bulk-prune older synced activities from the Edge to reclaim storage, strictly enforcing a SHA-256-verified local backup before removing any file from the device.

---

## Planned & Candidate Enhancements

### 1. Richer Activity Inspection (Offline, Pure `egui`)
- **GPS Route Trace & Elevation / HR / Power Sparklines** — Parse `.fit` `record` messages (`position_lat`, `position_long`, `altitude`, `heart_rate`, `cadence`, `power`) and render a crisp vector GPS outline + elevation/HR chart directly inside the Activity Editor or a collapsible preview drawer without webviews or map tiles.
- **Additional Cycling Metrics** — Surface power (avg / max / normalized power), cadence, calories, and lap splits for riders with sensors.
- **One-Click GPX Export** — Right-click any activity → *Export as GPX…* generated directly from the `.fit` file.

### 2. Faster Daily Sync Workflows
- **Auto-Start in System Tray (`--tray` + systemd user service)** — Optional login autostart so plugging in a Garmin Edge after a ride automatically backs up, syncs, and pops an Omarchy desktop notification without opening the window manually.
- **Default Title Templates & Per-Sport Bike Defaults** — Configurable title templates (e.g. `{time_of_day} {sport}`) and default bike/equipment per sport type so routine commutes or trainer rides need zero manual edits.
- **Batch Metadata Editing** — Multi-select several activities in the table to assign equipment, sport type, or tags in one step.
- **Activity Status Filters & YTD Summary** — Quick filter chips (`All` / `New` / `Synced` / `Errors`) and a compact monthly/YTD distance & elevation summary from the local archive.

### 3. Additional Sync Destinations & Device Protocols
- **Intervals.icu Integration** — Direct `.fit` upload via Intervals.icu's free API key (zero-dependency Python stdlib helper, matching `helper/strava_helper.py`).
- **Auto-Mount MTP Garmin Edge Units** — Automatically detect and mount newer MTP-only Garmin Edge devices (Edge 540 / 840 / 1040 / 1050) via `gio mount` so they work plug-and-play without manual Custom Folder setup.

### 4. Keyboard Polish & Packaging
- **Keyboard Shortcuts** — `Enter` to edit selected activity, `Ctrl+Return` to sync, `Ctrl+R` to reconcile, `Ctrl+E` to eject.
- **Arch Packaging / Distribution** — Signed `.pkg.tar.zst` packages on GitHub Releases remain the primary install/upgrade path while new AUR submissions are closed; revisit an `edgesync-bin` AUR package if/when AUR submissions reopen.
