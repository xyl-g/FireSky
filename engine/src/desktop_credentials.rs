//! Local ADS credentials. Never return or include tokens in error messages.
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, io::Write, path::PathBuf};

pub const ADS_URL: &str = "https://ads.atmosphere.copernicus.eu/api";
const MAX_BYTES: u64 = 64 * 1024;

fn non_empty_env_str(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn path() -> Result<PathBuf, String> {
    crate::paths::non_empty_env("CDSAPI_RC")
        .or_else(|| {
            crate::paths::non_empty_env("HOME")
                .or_else(|| crate::paths::non_empty_env("USERPROFILE"))
                .map(|home| home.join(".cdsapirc"))
        })
        .ok_or_else(|| "cannot locate ADS credentials file".into())
}

fn read(path: &std::path::Path) -> Result<BTreeMap<String, String>, String> {
    use std::io::Read;
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(_) => return Err("cannot read ADS configuration".into()),
    };
    if metadata.file_type().is_symlink() || !metadata.is_file() || metadata.len() > MAX_BYTES {
        return Err("invalid ADS configuration file".into());
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = match options.open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(_) => return Err("cannot read ADS configuration".into()),
    };
    let file_meta = file
        .metadata()
        .map_err(|_| "cannot read ADS configuration")?;
    if !file_meta.is_file() || file_meta.len() > MAX_BYTES {
        return Err("invalid ADS configuration file".into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "cannot read ADS configuration")?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("invalid ADS configuration file".into());
    }
    let text = String::from_utf8(bytes).map_err(|_| "cannot read ADS configuration")?;
    let mut config = BTreeMap::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if line.starts_with(char::is_whitespace) {
            return Err("multiline ADS configuration is not allowed".into());
        }
        let (raw_name, value) = trimmed.split_once(':').ok_or("invalid ADS configuration")?;
        let name = raw_name.trim();
        if name.is_empty()
            || name.chars().any(char::is_whitespace)
            || config
                .insert(name.to_owned(), value.trim().to_owned())
                .is_some()
        {
            return Err("invalid ADS configuration".into());
        }
    }
    Ok(config)
}

fn valid_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 16384
        && key
            .bytes()
            .all(|v| v.is_ascii_alphanumeric() || b"._:+/=-".contains(&v))
}

pub fn status() -> Value {
    let env_key = non_empty_env_str("CDSAPI_KEY");
    let env_url = non_empty_env_str("CDSAPI_URL");
    let path = path();
    let can_save = env_key.is_none()
        && env_url
            .as_deref()
            .is_none_or(|url| url.trim_end_matches('/') == ADS_URL);
    let mut result = json!({
        "configured":false, "state":"missing",
        "path":path.as_ref().ok().map(|p|p.to_string_lossy().into_owned()).unwrap_or_default(),
        "environment_key":env_key.is_some(), "can_save":can_save
    });
    let config = if env_key.is_none() || env_url.is_none() {
        match path.and_then(|p| read(&p)) {
            Ok(config) => config,
            Err(_) => {
                result["state"] = json!("unreadable");
                return result;
            }
        }
    } else {
        BTreeMap::new()
    };
    let key = env_key.as_ref().or_else(|| config.get("key"));
    if !key.is_some_and(|key| valid_key(key)) {
        return result;
    }
    let url = env_url.as_ref().or_else(|| config.get("url"));
    result["state"] = if !url.is_some_and(|url| url.trim_end_matches('/') == ADS_URL) {
        json!("wrong_endpoint")
    } else if config.get("verify").is_some_and(|v| v != "1") {
        json!("tls_disabled")
    } else {
        result["configured"] = json!(true);
        json!("configured")
    };
    result
}

pub(crate) fn key() -> Result<String, String> {
    if status()["configured"] != true {
        return Err("CAMS credentials are not configured".into());
    }
    non_empty_env_str("CDSAPI_KEY")
        .or_else(|| read(&path().ok()?).ok()?.remove("key"))
        .ok_or_else(|| "CAMS credentials are not configured".into())
}

fn save_to_path(path: &std::path::Path, key: &str) -> Result<(), String> {
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > MAX_BYTES {
            return Err("ADS configuration target is not a writable regular file".into());
        }
    }
    let mut config = read(path).unwrap_or_default();
    config.insert("url".into(), ADS_URL.into());
    config.insert("key".into(), key.into());
    config.insert("verify".into(), "1".into());
    let content = config
        .into_iter()
        .map(|(name, value)| format!("{name}: {value}\n"))
        .collect::<String>();
    if content.len() as u64 > MAX_BYTES {
        return Err("ADS configuration exceeds limit".into());
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or("invalid ADS configuration path")?;
    fs::create_dir_all(parent).map_err(|_| "cannot create ADS configuration directory")?;
    if !fs::symlink_metadata(parent)
        .map_err(|_| "cannot verify ADS configuration directory")?
        .file_type()
        .is_dir()
    {
        return Err("symlink ADS configuration directory is not writable".into());
    }
    let mut temporary = tempfile::Builder::new()
        .prefix(".firesky-ads-")
        .tempfile_in(parent)
        .map_err(|_| "cannot create temporary ADS configuration")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        temporary
            .as_file()
            .set_permissions(fs::Permissions::from_mode(0o600))
            .map_err(|_| "cannot set ADS configuration permissions")?;
    }
    temporary
        .write_all(content.as_bytes())
        .and_then(|_| temporary.as_file().sync_all())
        .map_err(|_| "cannot write ADS configuration")?;
    temporary
        .persist(path)
        .map_err(|_| "cannot replace ADS configuration")?;
    Ok(())
}

pub fn save(params: Value) -> Result<Value, String> {
    let key = params["key"].as_str().unwrap_or_default().trim();
    if !valid_key(key) {
        return Err("请输入有效的 ADS Personal Access Token，不要粘贴整段配置。".into());
    }
    if status()["can_save"] != true {
        return Err(
            "环境变量正在覆盖 ADS 配置，请先修改 CDSAPI_KEY / CDSAPI_URL，再重新启动。".into(),
        );
    }
    let operation = || -> Result<(), String> {
        let target = path()?;
        save_to_path(&target, key)
    };
    operation()
        .map_err(|_| "无法安全保存 CAMS 配置，请检查配置文件格式、位置和写入权限。".to_string())?;
    Ok(status())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_without_accepting_configuration_as_key() {
        assert!(valid_key("token-._:+/=="));
        assert!(!valid_key("key: token"));
        assert!(!valid_key("secret\ninjected"));
        assert!(!valid_key(""));
    }

    #[test]
    fn flat_file_parser_trims_field_names_and_rejects_ambiguous_fields() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        writeln!(file, "url : {ADS_URL}\nkey : test\nverify : 1").unwrap();
        assert_eq!(read(file.path()).unwrap()["key"], "test");
        writeln!(file, "key: duplicate").unwrap();
        assert!(read(file.path()).is_err());

        let mut spaced_key = tempfile::NamedTempFile::new().unwrap();
        writeln!(spaced_key, "bad name: value").unwrap();
        assert!(read(spaced_key.path()).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn read_and_save_enforce_private_mode_and_reject_symlinks() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("real-rc");
        let link = dir.path().join("linked-rc");
        fs::write(&target, format!("url : {ADS_URL}\nkey : old_token\nverify : 1\n")).unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(read(&link).is_err());
        assert!(save_to_path(&link, "new_token").is_err());

        save_to_path(&target, "new_token").unwrap();
        let parsed = read(&target).unwrap();
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed["key"], "new_token");
        let mode = fs::symlink_metadata(&target).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        let outside = tempfile::tempdir().unwrap();
        let linked_dir = dir.path().join("linked-dir");
        std::os::unix::fs::symlink(outside.path(), &linked_dir).unwrap();
        assert!(save_to_path(&linked_dir.join(".cdsapirc"), "new_token").is_err());
    }

}
