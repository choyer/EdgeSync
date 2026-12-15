# EdgeSync Roadmap & Future Enhancements

This document tracks planned and candidate enhancements for EdgeSync. Features are prioritized for practical day-to-day value on Omarchy / Arch Linux while keeping the binary fast, native, and minimal in third-party dependencies.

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
- [x] **Keyboard Shortcuts & Offline Local Archive Browser** — Full keyboard navigation (`Ctrl+,` Settings toggle, `Ctrl+1/2/3`, `/`/`Ctrl+F`, `Enter`, `Ctrl+Enter`, `Ctrl+R`, `Ctrl+Shift+R`, `Ctrl+E`, `Ctrl+A`, `Esc`, `?` cheatsheet) plus background local archive browsing when no Edge is connected.

---

## Planned & Candidate Enhancements

### 1. Richer Activity Inspection (Offline, Pure `egui`)
- **GPS Route Trace & Elevation / HR / Power Sparklines** — Parse `.fit` `record` messages (`position_lat`, `position_long`, `altitude`, `heart_rate`, `cadence`, `power`) and render a crisp vector GPS outline + elevation/HR chart directly inside the Activity Editor or a collapsible preview drawer without webviews or map tiles.
- **Additional Cycling Metrics** — Surface power (avg / max / normalized power), cadence, calories, and lap splits for riders with sensors.
- **One-Click GPX Export** — Right-click any activity → *Export as GPX…* generated directly from the `.fit` file.

### 2. Additional Sync Destinations & Device Protocols
- **Intervals.icu Integration** — Direct `.fit` upload via Intervals.icu's free API key (zero-dependency Python stdlib helper, matching `helper/strava_helper.py`).
- **Auto-Mount MTP Garmin Edge Units** — Automatically detect and mount newer MTP-only Garmin Edge devices (Edge 540 / 840 / 1040 / 1050) via `gio mount` so they work plug-and-play without manual Custom Folder setup.

### 3. Packaging & Distribution
- **Arch Packaging / Distribution** — Signed `.pkg.tar.zst` packages on GitHub Releases remain the primary install/upgrade path while new AUR submissions are closed; revisit an `edgesync-bin` AUR package if/when AUR submissions reopen.
