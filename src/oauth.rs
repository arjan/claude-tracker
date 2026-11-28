use std::time::Duration;

use chrono::Utc;

use crate::app::UsageData;

const USAGE_ENDPOINT: &str = "https://api.anthropic.com/api/oauth/usage";
const PROFILE_ENDPOINT: &str = "https://api.anthropic.com/api/oauth/profile";
const REFRESH_ENDPOINT: &str = "https://api.anthropic.com/v1/oauth/token";
pub const CLIENT_ID: &str = "9d1c250a-e61b-44d9-88ed-5944d1962f5e";
const BETA_HEADER: &str = "oauth-2025-04-20";
const USER_AGENT: &str = "claude-code/2.0.32";

pub struct OAuthProfile {
    pub email: String,
    pub org_id: String,
}

/// Read Claude Code's access token for the current (default) instance.
pub fn read_claude_code_access_token() -> anyhow::Result<String> {
    let raw = read_primary_credential()?;
    parse_access_token(&raw)
}

/// Read all Claude Code credentials (default instance + alternate profiles),
/// deduplicated by access token.
///
/// Returns raw credential JSON strings in the `{"claudeAiOauth": {...}}` shape
/// the rest of the app understands. On macOS this enumerates Keychain entries;
/// on Linux it reads `.credentials.json` files from the default config dir and
/// every `~/.claude-profiles/<name>/` directory.
pub fn read_all_claude_code_credentials() -> anyhow::Result<Vec<String>> {
    let raws = read_all_credentials()?;
    if raws.is_empty() {
        return Err(anyhow::anyhow!(
            "No Claude Code credentials found. Log into Claude Code first."
        ));
    }

    let mut credentials = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for raw in raws {
        // Dedup by access token, but keep full raw credential
        if let Ok(access) = parse_access_token(&raw) {
            if seen.insert(access) {
                credentials.push(raw);
            }
        }
    }

    if credentials.is_empty() {
        return Err(anyhow::anyhow!(
            "Found Claude Code credentials but none contained a valid token."
        ));
    }
    Ok(credentials)
}

// ---------------------------------------------------------------------------
// Platform-specific credential discovery
// ---------------------------------------------------------------------------

/// The credential for the instance Claude Code is currently logged into.
#[cfg(target_os = "macos")]
fn read_primary_credential() -> anyhow::Result<String> {
    read_keychain_raw("Claude Code-credentials")
}

/// All credentials found on the system (Keychain entries).
#[cfg(target_os = "macos")]
fn read_all_credentials() -> anyhow::Result<Vec<String>> {
    let service_names = discover_credential_services()?;
    let mut out = Vec::new();
    for svc in &service_names {
        if let Ok(raw) = read_keychain_raw(svc) {
            out.push(raw);
        }
    }
    Ok(out)
}

/// Discover all `Claude Code-credentials*` service names in the login keychain.
#[cfg(target_os = "macos")]
fn discover_credential_services() -> anyhow::Result<Vec<String>> {
    let output = std::process::Command::new("security")
        .args(["dump-keychain"])
        .output()
        .map_err(|e| anyhow::anyhow!("Failed to run security dump-keychain: {e}"))?;

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut services = Vec::new();
    for line in stdout.lines() {
        // Lines look like: "svce"<blob>="Claude Code-credentials"
        if let Some(rest) = line.strip_prefix("    \"svce\"<blob>=\"") {
            if let Some(name) = rest.strip_suffix('"') {
                if name.starts_with("Claude Code-credentials") {
                    services.push(name.to_string());
                }
            }
        }
    }
    services.dedup();
    Ok(services)
}

/// Read the raw credential string from a keychain service (preserving all fields).
#[cfg(target_os = "macos")]
fn read_keychain_raw(service: &str) -> anyhow::Result<String> {
    let output = std::process::Command::new("security")
        .args(["find-generic-password", "-s", service, "-w"])
        .output()
        .map_err(|e| anyhow::anyhow!("Failed to run security command: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(anyhow::anyhow!(
            "No credentials found for service '{service}'. ({stderr})"
        ));
    }

    let raw = String::from_utf8(output.stdout)
        .map_err(|e| anyhow::anyhow!("Invalid UTF-8 in keychain data: {e}"))?;
    Ok(raw.trim().to_string())
}

/// The credential for the instance Claude Code is currently logged into.
#[cfg(target_os = "linux")]
fn read_primary_credential() -> anyhow::Result<String> {
    let dir = default_claude_config_dir()?;
    read_credentials_file(&dir.join(".credentials.json"))
}

/// All credentials found on the system (`.credentials.json` files).
#[cfg(target_os = "linux")]
fn read_all_credentials() -> anyhow::Result<Vec<String>> {
    let mut paths: Vec<std::path::PathBuf> = Vec::new();

    // Default instance (~/.claude, or $CLAUDE_CONFIG_DIR when set).
    if let Ok(dir) = default_claude_config_dir() {
        paths.push(dir.join(".credentials.json"));
    }

    // Alternate profiles under ~/.claude-profiles/<name>/.credentials.json.
    if let Some(home) = dirs::home_dir() {
        let profiles_dir = home.join(".claude-profiles");
        if let Ok(entries) = std::fs::read_dir(&profiles_dir) {
            for entry in entries.flatten() {
                let candidate = entry.path().join(".credentials.json");
                if candidate.is_file() {
                    paths.push(candidate);
                }
            }
        }
    }

    let mut out = Vec::new();
    let mut seen_paths = std::collections::HashSet::new();
    for path in paths {
        if seen_paths.insert(path.clone()) {
            if let Ok(raw) = read_credentials_file(&path) {
                out.push(raw);
            }
        }
    }
    Ok(out)
}

/// Resolve the active Claude Code config directory.
#[cfg(target_os = "linux")]
fn default_claude_config_dir() -> anyhow::Result<std::path::PathBuf> {
    if let Ok(dir) = std::env::var("CLAUDE_CONFIG_DIR") {
        if !dir.is_empty() {
            return Ok(std::path::PathBuf::from(dir));
        }
    }
    let home = dirs::home_dir().ok_or_else(|| anyhow::anyhow!("No home directory found"))?;
    Ok(home.join(".claude"))
}

/// Extract the `claudeAiOauth` object from a Claude Code `.credentials.json`
/// file and re-serialize it in the shape the rest of the app expects.
#[cfg(target_os = "linux")]
fn read_credentials_file(path: &std::path::Path) -> anyhow::Result<String> {
    let contents = std::fs::read_to_string(path)
        .map_err(|e| anyhow::anyhow!("Failed to read {}: {e}", path.display()))?;
    let value: serde_json::Value = serde_json::from_str(&contents)
        .map_err(|e| anyhow::anyhow!("Invalid JSON in {}: {e}", path.display()))?;
    if let Some(oauth) = value.get("claudeAiOauth") {
        serde_json::to_string(&serde_json::json!({ "claudeAiOauth": oauth }))
            .map_err(Into::into)
    } else {
        // No claudeAiOauth wrapper; return the raw file (may be a legacy shape).
        Ok(contents)
    }
}

fn parse_access_token(json_str: &str) -> anyhow::Result<String> {
    let value: serde_json::Value = serde_json::from_str(json_str)?;

    // Claude Code wraps credentials under "claudeAiOauth"; fall back to top-level
    let creds = value.get("claudeAiOauth").unwrap_or(&value);

    creds
        .get("accessToken")
        .or_else(|| creds.get("access_token"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .ok_or_else(|| anyhow::anyhow!("Missing access_token in Claude Code credentials"))
}

/// Fetch the account profile to identify which account a token belongs to.
pub async fn fetch_profile(access_token: &str) -> anyhow::Result<OAuthProfile> {
    let client = crate::api::http_client();
    let resp = client
        .get(PROFILE_ENDPOINT)
        .header("Authorization", format!("Bearer {}", access_token))
        .header("anthropic-beta", BETA_HEADER)
        .header("User-Agent", USER_AGENT)
        .timeout(Duration::from_secs(10))
        .send()
        .await?;

    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        crate::log_debug!(
            "[oauth/profile] HTTP {status} | body: {}",
            &body[..body.len().min(500)],
        );
        return Err(anyhow::anyhow!("HTTP {} {}", status.as_u16(), status.canonical_reason().unwrap_or("")));
    }

    let json: serde_json::Value = resp.json().await?;

    let account = json
        .get("account")
        .ok_or_else(|| anyhow::anyhow!("Missing account in profile response"))?;
    let org = json
        .get("organization")
        .ok_or_else(|| anyhow::anyhow!("Missing organization in profile response"))?;

    Ok(OAuthProfile {
        email: account
            .get("email")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown")
            .to_string(),
        org_id: org
            .get("uuid")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow::anyhow!("Missing or empty org ID in profile response"))?
            .to_string(),
    })
}

/// Fetch usage data using an OAuth access token.
pub async fn fetch_oauth_usage(access_token: &str) -> anyhow::Result<UsageData> {
    let client = crate::api::http_client();
    let resp = client
        .get(USAGE_ENDPOINT)
        .header("Authorization", format!("Bearer {}", access_token))
        .header("anthropic-beta", BETA_HEADER)
        .header("User-Agent", USER_AGENT)
        .timeout(Duration::from_secs(10))
        .send()
        .await?;

    let status = resp.status();
    if !status.is_success() {
        let retry_after = resp
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string());
        let body = resp.text().await.unwrap_or_default();
        crate::log_debug!(
            "[oauth/usage] HTTP {status} | retry-after: {} | body: {}",
            retry_after.as_deref().unwrap_or("none"),
            &body[..body.len().min(500)],
        );
        return Err(anyhow::anyhow!(
            "HTTP {} {}{}",
            status.as_u16(),
            status.canonical_reason().unwrap_or(""),
            retry_after
                .map(|r| format!(" (retry-after: {r})"))
                .unwrap_or_default()
        ));
    }

    let raw_body = resp.text().await?;
    crate::log_debug!("[oauth/usage] raw response: {}", &raw_body[..raw_body.len().min(1000)]);
    let body: serde_json::Value = serde_json::from_str(&raw_body)?;

    let five_hour = body
        .get("five_hour")
        .ok_or_else(|| anyhow::anyhow!("Missing five_hour field"))?;

    let utilization = parse_utilization(five_hour);
    let resets_at = parse_resets_at(five_hour);

    let (weekly_utilization, weekly_resets_at) = body
        .get("seven_day")
        .filter(|v| !v.is_null())
        .map(|seven_day| (Some(parse_utilization(seven_day)), parse_resets_at(seven_day)))
        .unwrap_or((None, None));

    Ok(UsageData {
        utilization,
        resets_at,
        weekly_utilization,
        weekly_resets_at,
    })
}

/// Extract the refresh token from a stored credential (JSON formats only).
/// Returns None for plain access token strings (no refresh token available).
pub(crate) fn extract_refresh_token(raw: &str) -> Option<String> {
    if !raw.starts_with('{') {
        return None;
    }
    let value: serde_json::Value = serde_json::from_str(raw).ok()?;
    let creds = value.get("claudeAiOauth").unwrap_or(&value);
    creds
        .get("refreshToken")
        .or_else(|| creds.get("refresh_token"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

/// Refresh an expired access token using the refresh token.
pub async fn refresh_access_token(refresh_token: &str) -> anyhow::Result<RefreshResponse> {
    let client = crate::api::http_client();
    let resp = client
        .post(REFRESH_ENDPOINT)
        .header("User-Agent", USER_AGENT)
        .form(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
            ("client_id", CLIENT_ID),
        ])
        .timeout(Duration::from_secs(10))
        .send()
        .await?;

    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        crate::log_debug!(
            "[oauth/refresh] HTTP {status} | body: {}",
            &body[..body.len().min(500)],
        );
        return Err(anyhow::anyhow!("Refresh failed: HTTP {}", status.as_u16()));
    }

    let json: serde_json::Value = resp.json().await?;
    let access_token = json
        .get("access_token")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("Missing access_token in refresh response"))?
        .to_string();
    let new_refresh = json
        .get("refresh_token")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let expires_in = json
        .get("expires_in")
        .and_then(|v| v.as_i64())
        .unwrap_or(28800); // default 8 hours

    let expires_at = Utc::now().timestamp_millis() + (expires_in * 1000);

    Ok(RefreshResponse {
        access_token,
        refresh_token: new_refresh,
        expires_at,
    })
}

pub struct RefreshResponse {
    pub access_token: String,
    /// New refresh token, if the server rotated it. Otherwise reuse the old one.
    pub refresh_token: Option<String>,
    /// Epoch millis when the new access token expires.
    pub expires_at: i64,
}

/// Rebuild the stored credential JSON with updated tokens.
pub(crate) fn update_credential_json(
    raw: &str,
    new_access: &str,
    new_refresh: Option<&str>,
    expires_at: i64,
) -> String {
    if let Ok(mut value) = serde_json::from_str::<serde_json::Value>(raw) {
        // Update in the claudeAiOauth wrapper if present, otherwise top-level
        let creds = if value.get("claudeAiOauth").is_some() {
            value.get_mut("claudeAiOauth").unwrap()
        } else {
            &mut value
        };

        if let Some(obj) = creds.as_object_mut() {
            // Update access token (try both field names)
            if obj.contains_key("accessToken") {
                obj.insert("accessToken".into(), new_access.into());
            } else {
                obj.insert("access_token".into(), new_access.into());
            }
            // Update refresh token if rotated
            if let Some(rt) = new_refresh {
                if obj.contains_key("refreshToken") {
                    obj.insert("refreshToken".into(), rt.into());
                } else {
                    obj.insert("refresh_token".into(), rt.into());
                }
            }
            // Update expiry
            if obj.contains_key("expiresAt") {
                obj.insert("expiresAt".into(), expires_at.into());
            } else {
                obj.insert("expires_at".into(), expires_at.into());
            }
        }
        serde_json::to_string(&value).unwrap_or_else(|_| raw.to_string())
    } else {
        // Plain token — can't store refresh info, just return new access token
        new_access.to_string()
    }
}

/// Extract the access token from a stored keyring value.
/// Handles both the old JSON format ({"access_token":"...","refresh_token":"...",...})
/// and the new plain-string format.
pub(crate) fn normalize_stored_token(raw: &str) -> String {
    if raw.starts_with('{') {
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(raw) {
            let creds = value.get("claudeAiOauth").unwrap_or(&value);
            if let Some(token) = creds
                .get("accessToken")
                .or_else(|| creds.get("access_token"))
                .and_then(|v| v.as_str())
            {
                return token.to_string();
            }
        }
    }
    raw.to_string()
}

/// Generate a random state string for CSRF protection in OAuth flows.
pub fn generate_random_state() -> String {
    use rand::Rng;
    let mut rng = rand::thread_rng();
    let bytes: Vec<u8> = (0..32).map(|_| rng.gen()).collect();
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn parse_utilization(bucket: &serde_json::Value) -> u32 {
    bucket
        .get("utilization")
        .and_then(|v| v.as_u64().map(|n| n as f64).or_else(|| v.as_f64()))
        .map(|v| v.round() as u32)
        .unwrap_or(0)
}

pub(crate) fn parse_resets_at(bucket: &serde_json::Value) -> Option<chrono::DateTime<Utc>> {
    bucket
        .get("resets_at")
        .and_then(|v| v.as_str())
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.with_timezone(&Utc))
}

// =============================================================================
// Tests
// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn read_credentials_file_extracts_claude_ai_oauth_only() {
        let dir = std::env::temp_dir().join("claude-tracker-test-creds");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(".credentials.json");
        std::fs::write(
            &path,
            r#"{
                "mcpOAuth": {"members|foo": {"accessToken": "mcp-token"}},
                "claudeAiOauth": {"accessToken": "sk-ant-oat01-xxx", "refreshToken": "sk-ant-ort01-yyy", "expiresAt": 123}
            }"#,
        )
        .unwrap();

        let raw = read_credentials_file(&path).unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert!(v.get("claudeAiOauth").is_some(), "claudeAiOauth must survive");
        assert!(v.get("mcpOAuth").is_none(), "mcpOAuth must not leak into the stored credential");
        assert_eq!(v["claudeAiOauth"]["accessToken"], "sk-ant-oat01-xxx");

        // Round-trips through the same parser used by the import flow.
        assert_eq!(parse_access_token(&raw).unwrap(), "sk-ant-oat01-xxx");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn parse_access_token_wrapped_format() {
        let json = r#"{"claudeAiOauth":{"accessToken":"tok123","refreshToken":"ref","expiresAt":0}}"#;
        let token = parse_access_token(json).unwrap();
        assert_eq!(token, "tok123");
    }

    #[test]
    fn parse_access_token_top_level_format() {
        let json = r#"{"access_token":"tok456"}"#;
        let token = parse_access_token(json).unwrap();
        assert_eq!(token, "tok456");
    }

    #[test]
    fn parse_access_token_missing_returns_error() {
        let json = r#"{"claudeAiOauth":{"refreshToken":"ref"}}"#;
        assert!(parse_access_token(json).is_err());
    }

    #[test]
    fn normalize_old_json_format() {
        let old = r#"{"access_token":"eyJtoken","refresh_token":"rt-xxx","expires_at":0}"#;
        assert_eq!(normalize_stored_token(old), "eyJtoken");
    }

    #[test]
    fn normalize_plain_token_passthrough() {
        assert_eq!(normalize_stored_token("eyJplaintoken"), "eyJplaintoken");
    }

    #[test]
    fn normalize_wrapped_format() {
        let raw = r#"{"claudeAiOauth":{"accessToken":"tok-wrapped","refreshToken":"rt","expiresAt":0}}"#;
        assert_eq!(normalize_stored_token(raw), "tok-wrapped");
    }

    #[test]
    fn extract_refresh_token_wrapped() {
        let raw = r#"{"claudeAiOauth":{"accessToken":"at","refreshToken":"rt-123","expiresAt":0}}"#;
        assert_eq!(extract_refresh_token(raw), Some("rt-123".to_string()));
    }

    #[test]
    fn extract_refresh_token_old_format() {
        let raw = r#"{"access_token":"at","refresh_token":"rt-old","expires_at":0}"#;
        assert_eq!(extract_refresh_token(raw), Some("rt-old".to_string()));
    }

    #[test]
    fn extract_refresh_token_plain_string_returns_none() {
        assert_eq!(extract_refresh_token("eyJplaintoken"), None);
    }

    #[test]
    fn update_credential_json_wrapped() {
        let raw = r#"{"claudeAiOauth":{"accessToken":"old-at","refreshToken":"old-rt","expiresAt":0}}"#;
        let updated = update_credential_json(raw, "new-at", Some("new-rt"), 999);
        let v: serde_json::Value = serde_json::from_str(&updated).unwrap();
        let creds = v.get("claudeAiOauth").unwrap();
        assert_eq!(creds["accessToken"], "new-at");
        assert_eq!(creds["refreshToken"], "new-rt");
        assert_eq!(creds["expiresAt"], 999);
    }

    #[test]
    fn update_credential_json_no_refresh_rotation() {
        let raw = r#"{"claudeAiOauth":{"accessToken":"old","refreshToken":"keep-me","expiresAt":0}}"#;
        let updated = update_credential_json(raw, "new-at", None, 500);
        let v: serde_json::Value = serde_json::from_str(&updated).unwrap();
        let creds = v.get("claudeAiOauth").unwrap();
        assert_eq!(creds["accessToken"], "new-at");
        assert_eq!(creds["refreshToken"], "keep-me", "refresh token should be unchanged");
    }
}
