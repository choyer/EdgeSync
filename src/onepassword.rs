//! Secure on-demand 1Password CLI (`op`) integration and Wayland/X11 clipboard paste helper.
//!
//! Security properties:
//! - Never stores 1Password secrets, master passwords, or tokens on disk.
//! - Only invokes `op` when explicitly requested by the user (delegating unlock/auth
//!   to 1Password Desktop biometric/Polkit integration or the user's `op` session).
//! - Never logs revealed credential payloads.

use std::env;
use std::path::Path;
use std::process::Command;

use serde::Deserialize;

/// A candidate Garmin Connect login item discovered in 1Password.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpCandidate {
    pub id: String,
    pub title: String,
    pub vault_id: String,
    pub vault_name: String,
    pub url_hint: Option<String>,
}

/// Credentials fetched transiently into memory from a 1Password Login item.
#[derive(Clone)]
pub struct OpCredentials {
    pub item_id: String,
    pub vault_id: String,
    pub title: String,
    pub username: String,
    pub password: String,
    pub has_otp: bool,
}

impl std::fmt::Debug for OpCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpCredentials")
            .field("item_id", &self.item_id)
            .field("title", &self.title)
            .field("username", &self.username)
            .field("password", &"<redacted>")
            .field("has_otp", &self.has_otp)
            .finish()
    }
}

/// Result of attempting to auto-detect Garmin Connect credentials via `op`.
#[derive(Clone, Debug)]
pub enum OpLookupResult {
    /// Exactly one Garmin item matched and its credentials were retrieved.
    Filled(OpCredentials),
    /// Multiple Garmin items matched; let the user choose which one to fill.
    Multiple(Vec<OpCandidate>),
    /// No Garmin items matched automatically.
    NotFound,
}

/// Returns `true` if the `op` (1Password CLI) executable is present on `PATH`.
/// Does not spawn any subprocesses.
#[must_use]
pub fn is_op_available() -> bool {
    let Some(paths) = env::var_os("PATH") else {
        return false;
    };
    env::split_paths(&paths).any(|dir| {
        let candidate = dir.join("op");
        is_executable_file(&candidate)
    })
}

fn is_executable_file(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .map(|m| m.is_file() && (m.permissions().mode() & 0o111) != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

/// Lists Login items from 1Password and filters those matching Garmin Connect.
/// If exactly one item matches, immediately fetches its credentials.
pub fn detect_and_fill_garmin() -> Result<OpLookupResult, String> {
    let output = Command::new("op")
        .args(["item", "list", "--categories", "Login", "--format", "json"])
        .output()
        .map_err(|e| format!("Could not run 1Password CLI (`op`): {e}"))?;

    if !output.status.success() {
        return Err(format_op_error(&output.stderr));
    }

    let items = parse_item_list(&output.stdout)?;
    let matches = filter_garmin_candidates(&items);

    match matches.as_slice() {
        [] => Ok(OpLookupResult::NotFound),
        [single] => {
            let creds = fetch_item_credentials(&single.id, Some(&single.vault_id))?;
            Ok(OpLookupResult::Filled(creds))
        }
        _ => Ok(OpLookupResult::Multiple(matches)),
    }
}

/// Fetches username, password, and OTP availability for a specific 1Password item
/// (by item ID, title, or `op://` reference).
pub fn fetch_item_credentials(
    item_ref: &str,
    vault_id: Option<&str>,
) -> Result<OpCredentials, String> {
    let mut cmd = Command::new("op");
    cmd.args(["item", "get", item_ref, "--format", "json", "--reveal"]);
    if let Some(vault) = vault_id
        && !vault.is_empty()
    {
        cmd.args(["--vault", vault]);
    }

    let output = cmd
        .output()
        .map_err(|e| format!("Could not run 1Password CLI (`op`): {e}"))?;

    if !output.status.success() {
        return Err(format_op_error(&output.stderr));
    }

    parse_item_credentials(&output.stdout)
}

/// Fetches the current one-time password (TOTP) for a 1Password item.
pub fn fetch_item_otp(item_id: &str, vault_id: Option<&str>) -> Result<String, String> {
    let mut cmd = Command::new("op");
    cmd.args(["item", "get", item_id, "--otp"]);
    if let Some(vault) = vault_id
        && !vault.is_empty()
    {
        cmd.args(["--vault", vault]);
    }

    let output = cmd
        .output()
        .map_err(|e| format!("Could not run 1Password CLI (`op`): {e}"))?;

    if !output.status.success() {
        return Err(format_op_error(&output.stderr));
    }

    let code = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if code.is_empty() {
        Err("No OTP code available on this 1Password item.".to_owned())
    } else {
        Ok(code)
    }
}

/// Reads plain text from the system clipboard (`wl-paste` on Wayland, `xclip`/`xsel` on X11)
/// as a reliable fallback alongside native egui `Ctrl+V`.
pub fn read_clipboard_text() -> Result<String, String> {
    let candidates: &[(&str, &[&str])] = &[
        ("wl-paste", &["--no-newline", "--type", "text/plain"]),
        ("wl-paste", &["--no-newline"]),
        ("xclip", &["-o", "-selection", "clipboard"]),
        ("xsel", &["-ob"]),
    ];

    for (bin, args) in candidates {
        if let Ok(output) = Command::new(bin).args(*args).output()
            && output.status.success()
        {
            let text = String::from_utf8_lossy(&output.stdout);
            let trimmed = text.trim_end_matches(['\r', '\n']).to_owned();
            if !trimmed.is_empty() {
                return Ok(trimmed);
            }
        }
    }

    Err("Clipboard is empty or no clipboard helper (wl-paste/xclip) is available.".to_owned())
}

fn format_op_error(stderr: &[u8]) -> String {
    let raw = String::from_utf8_lossy(stderr).trim().to_owned();
    if raw.is_empty() {
        "1Password CLI returned an error. Ensure 1Password Desktop CLI integration is enabled."
            .to_owned()
    } else if raw.to_ascii_lowercase().contains("not signed in")
        || raw.to_ascii_lowercase().contains("account is not")
    {
        "1Password is locked or CLI integration is disabled. Enable Settings → Developer → Integrate with 1Password CLI in 1Password.".to_owned()
    } else {
        raw
    }
}

#[derive(Debug, Deserialize)]
struct OpListItem {
    id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    vault: OpVaultRef,
    #[serde(default)]
    urls: Vec<OpUrl>,
}

#[derive(Debug, Default, Deserialize)]
struct OpVaultRef {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
}

#[derive(Debug, Deserialize)]
struct OpUrl {
    #[serde(default)]
    href: String,
}

#[derive(Debug, Deserialize)]
struct OpItemDetail {
    id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    vault: OpVaultRef,
    #[serde(default)]
    fields: Vec<OpField>,
}

#[derive(Debug, Deserialize)]
struct OpField {
    #[serde(default)]
    id: String,
    #[serde(default)]
    label: String,
    #[serde(rename = "type", default)]
    field_type: String,
    #[serde(default)]
    purpose: String,
    #[serde(default)]
    value: Option<String>,
}

fn parse_item_list(bytes: &[u8]) -> Result<Vec<OpListItem>, String> {
    serde_json::from_slice(bytes).map_err(|e| format!("Failed to parse 1Password item list: {e}"))
}

fn filter_garmin_candidates(items: &[OpListItem]) -> Vec<OpCandidate> {
    let mut scored: Vec<(u8, OpCandidate)> = Vec::new();

    for item in items {
        let title_lower = item.title.to_ascii_lowercase();
        let url_match = item.urls.iter().find(|u| {
            let href = u.href.to_ascii_lowercase();
            href.contains("garmin.com") || href.contains("garmin.")
        });

        let score = if let Some(u) = url_match {
            let href = u.href.to_ascii_lowercase();
            if href.contains("connect.garmin.com") || href.contains("sso.garmin.com") {
                0
            } else {
                1
            }
        } else if title_lower.contains("garmin connect") {
            1
        } else if title_lower.contains("garmin") {
            2
        } else {
            continue;
        };

        scored.push((
            score,
            OpCandidate {
                id: item.id.clone(),
                title: item.title.clone(),
                vault_id: item.vault.id.clone(),
                vault_name: item.vault.name.clone(),
                url_hint: url_match
                    .map(|u| u.href.clone())
                    .or_else(|| item.urls.first().map(|u| u.href.clone())),
            },
        ));
    }

    scored.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.title.cmp(&b.1.title)));
    scored.into_iter().map(|(_, c)| c).collect()
}

fn parse_item_credentials(bytes: &[u8]) -> Result<OpCredentials, String> {
    let detail: OpItemDetail = serde_json::from_slice(bytes)
        .map_err(|e| format!("Failed to parse 1Password item details: {e}"))?;

    let mut username: Option<String> = None;
    let mut password: Option<String> = None;
    let mut has_otp = false;

    for field in &detail.fields {
        if field.field_type.eq_ignore_ascii_case("OTP") {
            has_otp = true;
        }
        let Some(val) = field.value.as_deref().filter(|v| !v.is_empty()) else {
            continue;
        };

        if field.purpose.eq_ignore_ascii_case("USERNAME") {
            username = Some(val.to_owned());
        } else if field.purpose.eq_ignore_ascii_case("PASSWORD") {
            password = Some(val.to_owned());
        }
    }

    // Fallback by label/id if a custom item omits `purpose`
    if username.is_none() {
        for field in &detail.fields {
            let label = field.label.to_ascii_lowercase();
            let id = field.id.to_ascii_lowercase();
            if (label == "username" || label == "email" || id == "username" || id == "email")
                && let Some(val) = field.value.as_deref().filter(|v| !v.is_empty())
            {
                username = Some(val.to_owned());
                break;
            }
        }
    }
    if password.is_none() {
        for field in &detail.fields {
            let label = field.label.to_ascii_lowercase();
            let id = field.id.to_ascii_lowercase();
            if (label == "password" || id == "password")
                && let Some(val) = field.value.as_deref().filter(|v| !v.is_empty())
            {
                password = Some(val.to_owned());
                break;
            }
        }
    }

    let username = username.ok_or_else(|| {
        format!(
            "1Password item '{}' does not contain a username/email field.",
            detail.title
        )
    })?;
    let password = password.ok_or_else(|| {
        format!(
            "1Password item '{}' does not contain a password field.",
            detail.title
        )
    })?;

    Ok(OpCredentials {
        item_id: detail.id,
        vault_id: detail.vault.id,
        title: detail.title,
        username,
        password,
        has_otp,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_and_ranks_garmin_candidates() {
        let json = br#"[
            {"id":"1","title":"GitHub","vault":{"id":"v1","name":"Personal"},"urls":[{"href":"https://github.com"}]},
            {"id":"2","title":"Garmin Store","vault":{"id":"v1","name":"Personal"},"urls":[{"href":"https://garmin.com"}]},
            {"id":"3","title":"Cycling","vault":{"id":"v1","name":"Personal"},"urls":[{"href":"https://connect.garmin.com/modern"}]},
            {"id":"4","title":"Garmin Forum","vault":{"id":"v1","name":"Personal"},"urls":[]}
        ]"#;
        let items = parse_item_list(json).expect("parse list");
        let found = filter_garmin_candidates(&items);
        assert_eq!(found.len(), 3);
        assert_eq!(found[0].id, "3"); // connect.garmin.com ranked first
        assert_eq!(found[1].id, "2");
        assert_eq!(found[2].id, "4");
    }

    #[test]
    fn parses_item_credentials_and_redacts_debug() {
        let json = br#"{
            "id": "abc123",
            "title": "Garmin Connect",
            "vault": {"id": "v1", "name": "Personal"},
            "fields": [
                {"id": "username", "label": "username", "type": "STRING", "purpose": "USERNAME", "value": "rider@example.com"},
                {"id": "password", "label": "password", "type": "CONCEALED", "purpose": "PASSWORD", "value": "s3cr3t!"},
                {"id": "otp", "label": "one-time password", "type": "OTP", "value": "otpauth://..."}
            ]
        }"#;
        let creds = parse_item_credentials(json).expect("parse creds");
        assert_eq!(creds.username, "rider@example.com");
        assert_eq!(creds.password, "s3cr3t!");
        assert!(creds.has_otp);
        let dbg = format!("{creds:?}");
        assert!(!dbg.contains("s3cr3t!"));
        assert!(dbg.contains("<redacted>"));
    }
}
