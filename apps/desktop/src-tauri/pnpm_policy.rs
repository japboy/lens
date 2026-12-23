//! The root packageManager selects pnpm; mise.lock owns the native archive identity.
use std::{fs, path::Path};
pub const INPUTS: [&str; 4] = [
    "mise.toml",
    "mise.lock",
    "package.json",
    "apps/desktop/package.json",
];
pub const HISTORY_INPUT: &str = "apps/desktop/src-tauri/agent-runtime/pnpm-history.toml";
#[derive(Debug, PartialEq, Eq)]
pub struct PnpmPolicy {
    pub version: String,
    pub archive_name: String,
    pub archive_url: String,
    pub archive_sha256: String,
    pub previous: Vec<(String, String)>,
}
pub fn read(root: &Path) -> Result<PnpmPolicy, String> {
    let [config, lock, package, desktop] =
        INPUTS.map(|path| fs::read_to_string(root.join(path)).map_err(|e| format!("{path}: {e}")));
    validate_mise(&config?)?;
    validate_package("apps/desktop/package.json", &desktop?)?;
    let mut policy = parse(&package?, &lock?)?;
    policy.previous = parse_history(
        &fs::read_to_string(root.join(HISTORY_INPUT))
            .map_err(|e| format!("{HISTORY_INPUT}: {e}"))?,
    )?;
    let current_digest = format!("sha256:{}", policy.archive_sha256);
    if policy
        .previous
        .iter()
        .any(|(version, digest)| version == &policy.version && digest != &current_digest)
    {
        return Err("conflicting current and historical pnpm digest".into());
    }
    Ok(policy)
}
pub fn validate_mise(text: &str) -> Result<(), String> {
    let config: toml::Value = toml::from_str(text).map_err(|e| format!("mise.toml: {e}"))?;
    let enabled = config
        .get("settings")
        .and_then(|v| v.get("idiomatic_version_file_enable_tools"))
        .and_then(toml::Value::as_array)
        .is_some_and(|tools| tools.iter().any(|v| v.as_str() == Some("pnpm")));
    if !enabled || config.get("tools").and_then(|v| v.get("pnpm")).is_some() {
        return Err(
            "mise.toml: enable pnpm via idiomatic_version_file_enable_tools and omit tools.pnpm"
                .into(),
        );
    }
    Ok(())
}
pub fn validate_package(path: &str, text: &str) -> Result<serde_json::Value, String> {
    let package: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("{path}: {e}"))?;
    if package["engines"].get("pnpm").is_some()
        || package["devEngines"].get("packageManager").is_some()
        || (path != "package.json" && package.get("packageManager").is_some())
    {
        return Err(format!(
            "{path}: only the root packageManager may select pnpm"
        ));
    }
    Ok(package)
}
fn exact_version(version: &str) -> bool {
    let parts: Vec<_> = version.split('.').collect();
    parts.len() == 3
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.bytes().all(|b| b.is_ascii_digit())
                && (p.len() == 1 || !p.starts_with('0'))
        })
}
fn hex_digest(value: &str, size: usize) -> bool {
    value.len() == size
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
pub fn parse(package: &str, lock: &str) -> Result<PnpmPolicy, String> {
    let package = validate_package("package.json", package)?;
    let version = package["packageManager"]
        .as_str()
        .and_then(|manager| manager.strip_prefix("pnpm@"))
        .ok_or("package.json: packageManager must specify pnpm@x.y.z")?;
    if !exact_version(version) || version.split('.').next() != Some("12") {
        return Err("managed pnpm requires an exact stable 12.x.y native version".into());
    }
    let lock: toml::Value = toml::from_str(lock).map_err(|e| format!("mise.lock: {e}"))?;
    let entries = lock
        .get("tools")
        .and_then(|v| v.get("pnpm"))
        .and_then(toml::Value::as_array)
        .ok_or("mise.lock: pnpm requires exactly one entry")?;
    let [entry] = entries.as_slice() else {
        return Err("mise.lock: pnpm requires exactly one entry".into());
    };
    if entry.get("version").and_then(toml::Value::as_str) != Some(version)
        || entry.get("backend").and_then(toml::Value::as_str) != Some("aqua:pnpm/pnpm")
    {
        return Err(
            "mise.lock: pnpm version/backend must match package.json and aqua:pnpm/pnpm".into(),
        );
    }
    let archive_name = "pnpm-darwin-arm64.tar.gz".to_string();
    let archive_url =
        format!("https://github.com/pnpm/pnpm/releases/download/v{version}/{archive_name}");
    let artifact = entry
        .get("platforms.macos-arm64")
        .ok_or("mise.lock: missing managed pnpm macos-arm64 artifact")?;
    if artifact.get("url").and_then(toml::Value::as_str) != Some(archive_url.as_str()) {
        return Err(
            "mise.lock: pnpm URL must be the official versioned darwin-arm64 tar.gz".into(),
        );
    }
    let checksum = artifact
        .get("checksum")
        .and_then(toml::Value::as_str)
        .and_then(|v| v.strip_prefix("sha256:"))
        .ok_or("mise.lock: pnpm checksum must use sha256")?;
    if !hex_digest(checksum, 64) {
        return Err("mise.lock: pnpm checksum must be 64 lowercase hexadecimal digits".into());
    }
    Ok(PnpmPolicy {
        version: version.into(),
        archive_name,
        archive_url,
        archive_sha256: checksum.into(),
        previous: Vec::new(),
    })
}
pub fn parse_history(text: &str) -> Result<Vec<(String, String)>, String> {
    let history: toml::Value = toml::from_str(text).map_err(|e| e.to_string())?;
    let table = history.as_table().ok_or("pnpm history must be a table")?;
    if table.keys().any(|key| key != "previous") {
        return Err("pnpm history owns only previous identities".into());
    }
    let entries = table
        .get("previous")
        .and_then(toml::Value::as_array)
        .ok_or("pnpm history requires previous array")?;
    let mut identities = Vec::new();
    for entry in entries {
        let entry = entry
            .as_table()
            .ok_or("pnpm history entry must be a table")?;
        if entry.len() != 2
            || entry
                .keys()
                .any(|key| !["version", "archive_digest"].contains(&key.as_str()))
        {
            return Err("pnpm history entry requires version and archive_digest only".into());
        }
        let version = entry
            .get("version")
            .and_then(toml::Value::as_str)
            .ok_or("missing historical pnpm version")?;
        let digest = entry
            .get("archive_digest")
            .and_then(toml::Value::as_str)
            .ok_or("missing historical pnpm digest")?;
        let valid_digest = match version.split('.').next() {
            Some("11") => digest
                .strip_prefix("sha512:")
                .is_some_and(|v| hex_digest(v, 128)),
            Some("12") => digest
                .strip_prefix("sha256:")
                .is_some_and(|v| hex_digest(v, 64)),
            _ => false,
        };
        if !exact_version(version) || !valid_digest {
            return Err("unsupported or noncanonical historical pnpm identity".into());
        }
        if identities.iter().any(|(approved, _)| approved == version) {
            return Err("duplicate historical pnpm version".into());
        }
        identities.push((version.to_string(), digest.to_string()));
    }
    Ok(identities)
}
