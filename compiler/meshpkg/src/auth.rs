use std::path::PathBuf;

const CREDENTIALS_FILE: &str = "credentials";
const MESH_DIR: &str = ".mesh";

pub fn credentials_path() -> PathBuf {
    home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(MESH_DIR)
        .join(CREDENTIALS_FILE)
}

#[cfg(all(unix, not(target_os = "redox"), not(target_arch = "wasm32")))]
fn home_dir() -> Option<PathBuf> {
    // On Unix, home delegates to std's HOME/account-database lookup.
    // Keep an empty account home distinct from a real home directory.
    home::home_dir().filter(|home| !home.as_os_str().is_empty())
}

#[cfg(target_os = "redox")]
fn home_dir() -> Option<PathBuf> {
    use redox_users::{All, AllUsers, Config};

    let users = AllUsers::basic(Config::default()).ok()?;
    let user = users.get_by_id(redox_users::get_uid().ok()?)?;
    Some(PathBuf::from(&user.home))
}

#[cfg(windows)]
fn home_dir() -> Option<PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::{ptr, slice};
    use windows_sys::Win32::Globalization::lstrlenW;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_Profile, SHGetKnownFolderPath};

    // Use the real profile folder, not HOME or USERPROFILE overrides.
    let mut path = ptr::null_mut();
    // SAFETY: on success, the API returns a NUL-terminated UTF-16 buffer valid until
    // CoTaskMemFree. Copy its contents before releasing it on either outcome.
    unsafe {
        let status = SHGetKnownFolderPath(&FOLDERID_Profile, 0, ptr::null_mut(), &mut path);
        let home = if status == 0 && !path.is_null() {
            let wide = slice::from_raw_parts(path, lstrlenW(path) as usize);
            Some(PathBuf::from(OsString::from_wide(wide)))
        } else {
            None
        };
        CoTaskMemFree(path.cast());
        home
    }
}

#[cfg(any(target_arch = "wasm32", not(any(unix, windows))))]
fn home_dir() -> Option<PathBuf> {
    None
}

/// Read the auth token from ~/.mesh/credentials.
/// Returns descriptive error if not logged in.
pub fn read_token() -> Result<String, String> {
    let path = credentials_path();
    let content = std::fs::read_to_string(&path)
        .map_err(|_| "Not logged in. Run `meshpkg login` first.".to_string())?;
    let table: toml::Table =
        toml::from_str(&content).map_err(|_| "Corrupted credentials file.".to_owned())?;
    table
        .get("registry")
        .and_then(|r| r.get("token"))
        .and_then(|t| t.as_str())
        .map(|s| s.to_string())
        .ok_or_else(|| "No token found in credentials file.".to_string())
}

/// Write an auth token to ~/.mesh/credentials.
/// Creates ~/.mesh/ directory if it does not exist.
pub fn write_token(token: &str) -> Result<(), String> {
    write_token_to(&credentials_path(), token)
}

/// Write the credentials file readable by its owner only: the token publishes
/// packages as that user.
fn write_token_to(path: &std::path::Path, token: &str) -> Result<(), String> {
    use std::io::Write;

    let parent = path.parent().unwrap_or(std::path::Path::new("."));
    std::fs::create_dir_all(parent).map_err(|e| format!("Failed to create ~/.mesh/: {}", e))?;
    let mut registry = toml::Table::new();
    registry.insert("token".to_string(), token.into());
    let mut table = toml::Table::new();
    table.insert("registry".to_string(), registry.into());
    let content =
        toml::to_string(&table).map_err(|e| format!("Failed to encode credentials: {}", e))?;

    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options
        .open(path)
        .map_err(|e| format!("Failed to write credentials: {}", e))?;
    // `mode` applies only to a new file; tighten one an older meshpkg wrote.
    #[cfg(unix)]
    std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o600))
        .map_err(|e| format!("Failed to restrict credentials: {}", e))?;
    file.write_all(content.as_bytes())
        .map_err(|e| format!("Failed to write credentials: {}", e))
}

#[cfg(test)]
mod tests {
    #[test]
    fn credentials_path_probe() {
        if let Some(expected) = std::env::var_os("MESH_TEST_CREDENTIALS_HOME") {
            assert_eq!(
                super::credentials_path(),
                std::path::PathBuf::from(expected).join(".mesh/credentials")
            );
        }
        #[cfg(all(unix, not(target_os = "redox"), not(target_arch = "wasm32")))]
        if std::env::var_os("MESH_TEST_ACCOUNT_HOME").is_some() {
            let expected = std::env::home_dir()
                .filter(|home| !home.as_os_str().is_empty())
                .unwrap_or_else(|| std::path::PathBuf::from("."));
            assert_eq!(
                super::credentials_path(),
                expected.join(".mesh/credentials")
            );
        }
    }

    #[cfg(all(unix, not(target_os = "redox"), not(target_arch = "wasm32")))]
    #[test]
    fn credentials_path_uses_home_or_account_database() {
        use std::os::unix::ffi::OsStrExt;
        use std::path::Path;
        use std::process::Command;

        let temporary = tempfile::tempdir().unwrap();
        let non_unicode = temporary
            .path()
            .join(std::ffi::OsStr::from_bytes(b"home-\xff"));
        let current_exe = std::env::current_exe().unwrap();

        for home in [
            Some(temporary.path()),
            Some(non_unicode.as_path()),
            Some(Path::new("relative-home")),
            None,
            Some(Path::new("")),
        ] {
            let mut child = Command::new(&current_exe);
            child.args(["--exact", "auth::tests::credentials_path_probe"]);
            if let Some(home) = home {
                child.env("HOME", home);
            } else {
                child.env_remove("HOME");
            }
            if let Some(home) = home.filter(|home| !home.as_os_str().is_empty()) {
                child.env("MESH_TEST_CREDENTIALS_HOME", home);
            } else {
                child.env("MESH_TEST_ACCOUNT_HOME", "1");
            }
            let output = child.output().unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stdout)
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn credentials_path_ignores_windows_environment_overrides() {
        let profile = super::home_dir().expect("test requires a real profile");
        let temporary = tempfile::tempdir().unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "auth::tests::credentials_path_probe"])
            .env("MESH_TEST_CREDENTIALS_HOME", profile)
            .env("HOME", temporary.path())
            .env("USERPROFILE", temporary.path())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
    }

    #[test]
    fn credentials_are_owner_only_and_round_trip_any_token() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".mesh/credentials");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "old").unwrap();

        super::write_token_to(&path, "tok\"en\\x").unwrap();

        let table: toml::Table = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(table["registry"]["token"].as_str(), Some("tok\"en\\x"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }
}
