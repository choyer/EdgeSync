# AGENTS.md — EdgeSync Contributor & AI Agent Guide

EdgeSync is a native Linux desktop app (supporting Omarchy, Arch Linux, Ubuntu 24.04 / 26.04.1 LTS, and Debian 13 Trixie) that syncs `.fit` activities from USB Mass Storage and MTP **Garmin Edge** cycling computers to **Garmin Connect** and optionally directly to **Strava (API v3)**.

## Stack & Toolchain

- **Language / UI:** Rust (Edition 2024, MSRV `1.98`), [`crmne/fastframe`](https://github.com/crmne/fastframe) `v0.20.0`, `eframe` / `egui` `0.38`.
- **Toolchain manager:** `mise` ([mise.toml](mise.toml)) pins Rust + `rustfmt` + `clippy`.
- **Helpers:**
  - `helper/garmin_helper.py` — Garmin Connect helper (`garminconnect==0.3.22`, `curl-cffi==0.17.1`). In local dev, `uv` maintains `helper/garmin_helper.py.lock` and exports the SHA-256 hash-locked `helper/garmin_requirements.txt` (`mise run lock-garmin`). At runtime on user machines, `src/uploader.rs` bootstraps a private `python3 -m venv` (`~/.local/state/edgesync/garmin_venv`) using `pip install --require-hashes --only-binary :all: --no-deps` — **no `uv` required on end-user machines**.
  - `helper/strava_helper.py` — **zero-dependency** Python 3 standard library script (`urllib.request`, `http.server`), invoked directly via `python3`.

## Project Layout

| Path | Responsibility |
| --- | --- |
| `src/main.rs` | Single-instance guard (`fastframe-instance`), `reload-themes` CLI verb, `--hidden`, panic log (`~/.local/state/edgesync/panic.log`), `fastframe-shell` tray/window lifecycle |
| `src/app.rs` | Core `EdgeSyncApp` state, background polling, dual-destination sync, local backup, course transfer, tray menu, native notifications |
| `src/archive.rs` | Local year-organized `.fit` backup archive, atomic copy + SHA-256 verification, and safe device deletion |
| `src/device.rs` | `/proc/mounts` + `lsblk -J` USB detection, `GarminDevice.xml` parser, `df` storage query, `/sys/class/power_supply` battery check, `Garmin/NewFiles/` + `Garmin/Courses/` management, `udisksctl` mount/eject |
| `src/fit.rs` | Pure-Rust `.fit` parser (`fitparser` wrapped in `catch_unwind`), SHA-256 content hashing, metric/imperial formatting |
| `src/ledger.rs` | Atomic JSON sync ledger (Garmin + Strava entries + pre-sync metadata drafts) and `AppSettings` via `fastframe-file` |
| `src/uploader.rs` | Background worker threads driving `garmin_helper.py` (private hash-verified `python3 -m venv`) and `strava_helper.py` (`python3`) over newline-delimited JSON |
| `src/onepassword.rs` | On-demand 1Password CLI (`op`) credential & TOTP lookup + Wayland/X11 clipboard paste fallback |
| `src/theme.rs` | Live Omarchy theme sync (`fastframe-theme`), 12 presets, `Reveal::Band` transitions |
| `src/icon.rs` | App/tray icons + `LucideBytesLoader` serving white Lucide SVGs for `fastframe_ui::Icon` widget tinting |
| `src/ui/mod.rs` | Sidebar + CentralPanel + compact fixed-height `StatusBar` + startup Garmin-disabled `AlertDialog` |
| `src/ui/device_card.rs` | Sidebar hardware card, colourized battery icon, activity counters, storage bar, Eject button |
| `src/ui/device_illustrations.rs` | Head-on front-elevation illustrations for all compatible Garmin Edge models (`EdgeModel::from_device_name`) |
| `src/ui/rides.rs` | Activities table, attached toolbar, right-click `Menu`, pre-sync Edit Activity Details `Dialog`, and safe device cleanup / prune dialogs |
| `src/ui/courses.rs` | Courses tab (`Garmin/NewFiles/` queue, `Garmin/Courses/` list, file picker & course removal confirmation) |
| `src/ui/gear.rs` | Gear tab (Garmin Connect full CRUD table + Add/Edit/Retire/Delete dialogs, Strava read-only bikes table) |
| `src/ui/settings.rs` | Sync & Device settings, Local Backup Archive, Omarchy themes, Garmin Connect (with double-confirm disable), and Strava API v3 section |
| `src/ui/account.rs` | Garmin Connect Sign-In & MFA dialogs with 1Password autofill and Paste buttons |
| `packaging/arch/` | `PKGBUILD`, `build-local.sh`, and `release-local.sh.example` (template for local GPG-signed Arch/Omarchy + Ubuntu/Debian releases & signed repos; real `release-local.sh` stays gitignored) |
| `packaging/deb/` | `Dockerfile.builder` (`ubuntu:24.04` / `glibc 2.39`) and `build-local.sh` building `.deb` + flat APT repo locally via `podman`/`docker` |
| `packaging/test-distros.sh` | Local container smoke tests verifying built packages on `ubuntu:24.04`, `ubuntu:26.04`, `debian:13`, and `archlinux:latest` |
| `contrib/` | Desktop entry (`edgesync.desktop`) and Omarchy theme template/hook (`contrib/omarchy/`) |
| `docs/ROADMAP.md` | Tracked roadmap & candidate future enhancements |

## Verification Commands

Always run before finishing any change:

```bash
mise run check
# Equivalent raw commands:
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
python3 -m py_compile helper/garmin_helper.py helper/strava_helper.py
```

When modifying `helper/garmin_helper.py` dependencies, update exact pins, regenerate both `helper/garmin_helper.py.lock` and `helper/garmin_requirements.txt` via `mise run lock-garmin`, and verify with `uv run --locked --script helper/garmin_helper.py --token-dir /tmp/test status` (plus `pip install --require-hashes --only-binary :all: --no-deps -r helper/garmin_requirements.txt` in a test venv).

## Security & Supply-Chain Invariants

1. **Never pass secrets via CLI arguments or write plaintext passwords to disk.** Pass credentials/secrets over stdin JSON pipes; keep token files private (`0600` files inside `0700` dirs).
2. **Keep `garmin_helper.py` strictly SHA-256 hash-locked.** Never remove `--require-hashes --only-binary :all: --no-deps` from `GarminRuntime::ensure_venv` in `src/uploader.rs` or revert to floating specifiers. Always ship `helper/garmin_requirements.txt` alongside `helper/garmin_helper.py` (embedded in binary and installed in `PKGBUILD` and `.deb`), and keep `helper/garmin_helper.py.lock` synced via `mise run lock-garmin`.
3. **Keep `strava_helper.py` stdlib-only.** Do not add third-party PyPI dependencies to `strava_helper.py`, and preserve its OAuth2 `state` CSRF validation.
4. **Never weaken Garmin Connect safeguards:** `sync_garmin_enabled` defaults to `true`, disabling it in Settings requires two sequential confirmation dialogs, and launching while disabled shows a startup `AlertDialog` to re-enable or proceed disabled.
5. **Never weaken safe device deletion:** `src/archive.rs` must always verify an intact SHA-256-matching backup copy exists outside the device mount (and refuse to delete files inside the archive itself) before removing any `.fit` file from a Garmin Edge.

## Architecture & UI Conventions

- **Never block the Wayland/UI thread:** Run `lsblk`, `df`, `.fit` scanning, `udisksctl`, `op`, Garmin uploads, and Strava OAuth on background threads and notify the UI via `WorkerEvent` + `waker.wake()`.
- **Terminology:** Use **Activities / Activity** in all user-facing labels, tooltips, banners, and dialogs (keep Strava API wire `sport_type` values like `"Ride"` / `"GravelRide"` untouched).
- **Icons & Themes:** Use built-in `fastframe_ui::Icon` via `crate::icon::ui_icon(...)` so icons auto-tint with the active Omarchy theme. Never hardcode colors that break light/dark Omarchy palettes.
- **StatusBar height:** Always give vertical `Separator` widgets inside `StatusBar` an explicit `.length(12.0)` so the bar keeps its compact fixed height.
- **Headless UI tests:** Keep `ui::tests::renders_all_device_states_without_panicking` and `ui::device_illustrations::tests::renders_all_edge_models_without_panicking` updated when adding dialogs, menus, or device models. Remember to call `out.textures_delta.clear()` after headless `ctx.run_ui(...)` calls.

<!-- takt:start -->
## Takt

Tests, builds, browsers, servers, renders and evals run through [Takt](https://takt.now), on whichever of the team's machines has room: `takt run --name "EdgeSync: <what>" -- <command>`, never directly in the agent session. Before the first one, run `takt skill print` and follow it. Where `takt` isn't installed, run them as usual.
<!-- takt:end -->
