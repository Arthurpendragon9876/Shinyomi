use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::env;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;
use tauri::async_runtime;
use url::Url;
use zip::ZipArchive;

const REPO: &str = "Project-DeepSync/Shinyomi";
const ELECTRON_VERSION: &str = "45.5.0";

#[derive(Deserialize)]
struct Release {
    draft: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct InstallResult {
    messages: String,
    remote_name: Option<String>,
}

#[tauri::command]
async fn install(
    role: String,
    shell: String,
    server_url: String,
    autostart: bool,
    titlebar: String,
) -> Result<InstallResult, String> {
    async_runtime::spawn_blocking(move || run_install(role, shell, server_url, autostart, titlebar))
        .await
        .map_err(|error| format!("The installer stopped unexpectedly: {error}"))?
}

#[tauri::command]
fn open_shinyomi(remote_name: Option<String>) -> Result<(), String> {
    let binary = home_dir()?.join(".local/bin/shinyomi");
    let mut command = Command::new(binary);
    command.arg("open");
    if let Some(name) = remote_name.filter(|name| !name.is_empty()) {
        command.args(["--server", &name]);
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Could not open ShinYomi: {error}"))
}

fn run_install(
    role: String,
    shell: String,
    server_url: String,
    autostart: bool,
    titlebar: String,
) -> Result<InstallResult, String> {
    if !cfg!(target_os = "linux") {
        return Err("The ShinYomi installer currently supports Linux only.".into());
    }
    if !matches!(shell.as_str(), "native" | "electron" | "browser") {
        return Err("Choose a supported window type.".into());
    }

    let remote = match role.as_str() {
        "host" => None,
        "client" => Some(validate_server(&server_url)?),
        _ => return Err("Choose Host or Client to continue.".into()),
    };

    let temp = tempfile::tempdir().map_err(|error| format!("Creating temporary files: {error}"))?;
    let source = download_package(&shell, temp.path())?;
    if shell == "electron" {
        prepare_electron(
            &source,
            temp.path(),
            if titlebar == "system" {
                "system"
            } else {
                "none"
            },
        )?;
    }

    let mut command = Command::new(source.join("shinyomi"));
    command.args(["install", "--window", &shell]);
    if let Some((name, url)) = &remote {
        command.args(["--client", name, "--url", url]);
    } else if autostart {
        command.arg("--autostart");
    } else {
        command.arg("--no-autostart");
    }
    let environment =
        env::vars_os().filter(|(key, _)| !key.to_string_lossy().starts_with("SHINYOMI_"));
    let output = command
        .envs(environment)
        .current_dir(&source)
        .output()
        .map_err(|error| format!("Starting the ShinYomi installer: {error}"))?;
    let messages = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
    .trim()
    .to_string();
    if !output.status.success() {
        return Err(if messages.is_empty() {
            "ShinYomi could not be installed. Please try again.".into()
        } else {
            messages
        });
    }

    Ok(InstallResult {
        messages: if messages.is_empty() {
            "ShinYomi is installed.".into()
        } else {
            messages
        },
        remote_name: remote.map(|(name, _)| name),
    })
}

fn validate_server(input: &str) -> Result<(String, String), String> {
    let input = input.trim().trim_end_matches('/');
    let parsed = Url::parse(input)
        .map_err(|_| "Enter a valid server address, including http:// or https://.".to_string())?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err("Enter a server address starting with http:// or https://.".into());
    }

    let mut url = input.to_string();
    url.push('/');
    let response = request(&format!("{url}__health"))
        .map_err(|error| format!("Could not reach that server: {error}"))?;
    let body = response
        .into_string()
        .map_err(|error| format!("Reading the server response: {error}"))?;
    if body.trim() != "ok" {
        return Err("That address does not appear to be a ShinYomi server.".into());
    }

    let mut host = parsed.host_str().unwrap_or_default().to_string();
    if let Some(port) = parsed.port() {
        host.push_str(&format!("-{port}"));
    }
    let name = safe_remote_name(&host);
    Ok((url, name))
}

fn safe_remote_name(host: &str) -> String {
    let name: String = host
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
                character
            } else {
                '-'
            }
        })
        .collect();
    name.trim_matches('-').to_string()
}

fn download_package(shell: &str, directory: &Path) -> Result<PathBuf, String> {
    let arch = match env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        other => return Err(format!("Linux {other} packages are not available yet.")),
    };
    let name = package_asset_name(arch, shell);
    let response = request(&format!("https://api.github.com/repos/{REPO}/releases"))?;
    let releases: Vec<Release> = response
        .into_json()
        .map_err(|error| format!("Reading available releases: {error}"))?;
    let (package_url, checksum_url) = package_asset_urls(&releases, &name)
        .ok_or_else(|| format!("No verified {shell} package for Linux {arch} is available yet."))?;

    let package_path = directory.join(&name);
    download_to(&package_url, &package_path)?;
    let checksum_path = directory.join(format!("{name}.sha256"));
    download_to(&checksum_url, &checksum_path)?;
    let expected = fs::read_to_string(&checksum_path)
        .map_err(|error| format!("Reading package checksum: {error}"))?
        .split_whitespace()
        .next()
        .ok_or_else(|| "The package checksum is empty.".to_string())?
        .to_string();
    let actual = sha256_file(&package_path)?;
    if !actual.eq_ignore_ascii_case(&expected) {
        return Err("The downloaded package failed its checksum. Please try again.".into());
    }

    unpack_package(&package_path, directory)?;
    let source = directory.join("shinyomi");
    if !source.join("shinyomi").is_file() {
        return Err("The downloaded package is missing the ShinYomi program.".into());
    }
    Ok(source)
}

fn package_asset_name(arch: &str, shell: &str) -> String {
    format!("shinyomi-linux-{arch}-{shell}.tar.gz")
}

fn package_asset_urls(releases: &[Release], name: &str) -> Option<(String, String)> {
    let expected_path = format!("/{REPO}/releases/download/");
    releases
        .iter()
        .filter(|release| !release.draft)
        .find_map(|release| {
            let package = release.assets.iter().find(|asset| asset.name == name)?;
            let checksum = release
                .assets
                .iter()
                .find(|asset| asset.name == format!("{name}.sha256"))?;
            let package_url = Url::parse(&package.browser_download_url).ok()?;
            let checksum_url = Url::parse(&checksum.browser_download_url).ok()?;
            if [package_url, checksum_url].iter().any(|url| {
                url.scheme() != "https"
                    || url.host_str() != Some("github.com")
                    || !url.path().starts_with(&expected_path)
            }) {
                return None;
            }
            Some((
                package.browser_download_url.clone(),
                checksum.browser_download_url.clone(),
            ))
        })
}

fn unpack_package(archive_path: &Path, destination: &Path) -> Result<(), String> {
    let archive_file =
        File::open(archive_path).map_err(|error| format!("Opening the package: {error}"))?;
    let mut archive = tar::Archive::new(GzDecoder::new(archive_file));
    let entries = archive
        .entries()
        .map_err(|error| format!("Reading the package archive: {error}"))?;
    for entry in entries {
        let mut entry = entry.map_err(|error| format!("Reading a package file: {error}"))?;
        let path = entry
            .path()
            .map_err(|error| format!("Reading a package path: {error}"))?
            .into_owned();
        if path.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        }) {
            return Err("The package contains an unsafe file path.".into());
        }
        let kind = entry.header().entry_type();
        if !kind.is_file() && !kind.is_dir() {
            return Err("The package contains an unsupported file type.".into());
        }
        if !entry
            .unpack_in(destination)
            .map_err(|error| format!("Unpacking the package: {error}"))?
        {
            return Err("The package contains an unsafe file path.".into());
        }
    }
    Ok(())
}

fn prepare_electron(source: &Path, temp: &Path, titlebar: &str) -> Result<(), String> {
    let bundled_shell = source.join("electron");
    if !bundled_shell.join("main.js").is_file() {
        return Err("The Electron package is incomplete. Download it again.".into());
    }
    let electron_dir = share_dir()?.join("electron");
    fs::create_dir_all(&electron_dir)
        .map_err(|error| format!("Preparing the Electron app: {error}"))?;
    for filename in ["main.js", "preload.js", "package.json"] {
        fs::copy(bundled_shell.join(filename), electron_dir.join(filename))
            .map_err(|error| format!("Copying the Electron app: {error}"))?;
    }
    fs::copy(source.join("build/icon.png"), electron_dir.join("icon.png"))
        .map_err(|error| format!("Copying the ShinYomi icon: {error}"))?;
    fs::write(electron_dir.join("titlebar"), titlebar)
        .map_err(|error| format!("Saving the window style: {error}"))?;

    if executable_in_path("electron") {
        return Ok(());
    }
    let apparmor = Path::new("/proc/sys/kernel/apparmor_restrict_unprivileged_userns");
    if fs::read_to_string(apparmor).is_ok_and(|value| value.trim() == "1") {
        return Err("This system blocks downloaded Electron. Install Electron with your package manager, or choose another window.".into());
    }

    let arch = match env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        other => return Err(format!("Electron is not available for Linux {other} yet.")),
    };
    let filename = format!("electron-v{ELECTRON_VERSION}-linux-{arch}.zip");
    let base =
        format!("https://github.com/electron/electron/releases/download/v{ELECTRON_VERSION}");
    let sums = request(&format!("{base}/SHASUMS256.txt"))?
        .into_string()
        .map_err(|error| format!("Reading Electron checksums: {error}"))?;
    let expected = sums
        .lines()
        .find_map(|line| {
            let mut fields = line.split_whitespace();
            let hash = fields.next()?;
            let asset = fields.next()?.trim_start_matches('*');
            (asset == filename).then(|| hash.to_string())
        })
        .ok_or_else(|| "Could not find a checksum for the Electron runtime.".to_string())?;

    let archive_path = temp.join(&filename);
    download_to(&format!("{base}/{filename}"), &archive_path)?;
    if !sha256_file(&archive_path)?.eq_ignore_ascii_case(&expected) {
        return Err("The Electron runtime failed its checksum. Please try again.".into());
    }
    let runtime = electron_dir.join("runtime");
    if runtime.exists() {
        fs::remove_dir_all(&runtime)
            .map_err(|error| format!("Replacing the Electron runtime: {error}"))?;
    }
    fs::create_dir_all(&runtime)
        .map_err(|error| format!("Preparing the Electron runtime: {error}"))?;
    unpack_electron_zip(&archive_path, &runtime)?;
    if !runtime.join("electron").is_file() {
        return Err("The Electron download did not contain its executable.".into());
    }

    let link_dir = electron_dir.join("node_modules/.bin");
    fs::create_dir_all(&link_dir)
        .map_err(|error| format!("Preparing the Electron launcher: {error}"))?;
    let link = link_dir.join("electron");
    if fs::symlink_metadata(&link).is_ok() {
        fs::remove_file(&link)
            .map_err(|error| format!("Replacing the Electron launcher: {error}"))?;
    }
    symlink(runtime.join("electron"), link)
        .map_err(|error| format!("Creating the Electron launcher: {error}"))?;
    Ok(())
}

fn unpack_electron_zip(archive_path: &Path, destination: &Path) -> Result<(), String> {
    let archive_file = File::open(archive_path)
        .map_err(|error| format!("Opening the Electron runtime: {error}"))?;
    let mut archive = ZipArchive::new(archive_file)
        .map_err(|error| format!("Reading the Electron runtime: {error}"))?;
    for index in 0..archive.len() {
        let mut file = archive
            .by_index(index)
            .map_err(|error| format!("Reading an Electron file: {error}"))?;
        let relative = file
            .enclosed_name()
            .ok_or_else(|| "The Electron archive contains an unsafe file path.".to_string())?
            .to_owned();
        let mode = file.unix_mode().unwrap_or(0);
        if mode & 0o170000 == 0o120000 {
            return Err("The Electron archive contains an unsupported link.".into());
        }
        let target = destination.join(relative);
        if file.is_dir() {
            fs::create_dir_all(&target).map_err(|error| format!("Unpacking Electron: {error}"))?;
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("Unpacking Electron: {error}"))?;
        }
        let mut output =
            File::create(&target).map_err(|error| format!("Unpacking Electron: {error}"))?;
        io::copy(&mut file, &mut output).map_err(|error| format!("Unpacking Electron: {error}"))?;
        if mode & 0o777 != 0 {
            fs::set_permissions(&target, fs::Permissions::from_mode(mode & 0o777))
                .map_err(|error| format!("Setting Electron permissions: {error}"))?;
        }
    }
    Ok(())
}

fn executable_in_path(name: &str) -> bool {
    env::var_os("PATH")
        .into_iter()
        .flat_map(|paths| env::split_paths(&paths).collect::<Vec<_>>())
        .map(|directory| directory.join(name))
        .any(|path| {
            fs::metadata(path)
                .map(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
                .unwrap_or(false)
        })
}

fn share_dir() -> Result<PathBuf, String> {
    let root = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or(home_dir()?.join(".local/share"));
    Ok(root.join("shinyomi"))
}

fn home_dir() -> Result<PathBuf, String> {
    env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or_else(|| "Could not determine your home directory.".into())
}

fn request(url: &str) -> Result<ureq::Response, String> {
    ureq::get(url)
        .set("User-Agent", "ShinYomi-Setup")
        .timeout(Duration::from_secs(30))
        .call()
        .map_err(|error| format!("Network request failed: {error}"))
}

fn download_to(url: &str, destination: &Path) -> Result<(), String> {
    let response = request(url)?;
    let mut reader = response.into_reader();
    let mut file =
        File::create(destination).map_err(|error| format!("Creating a download file: {error}"))?;
    io::copy(&mut reader, &mut file).map_err(|error| format!("Downloading a file: {error}"))?;
    file.flush()
        .map_err(|error| format!("Saving a download: {error}"))?;
    Ok(())
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file =
        File::open(path).map_err(|error| format!("Opening a file to verify it: {error}"))?;
    let mut digest = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        let count = file
            .read(&mut buffer)
            .map_err(|error| format!("Verifying a download: {error}"))?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
    }
    Ok(format!("{:x}", digest.finalize()))
}

fn main() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![install, open_shinyomi])
        .run(tauri::generate_context!())
        .expect("error while running ShinYomi Setup");
}

#[cfg(test)]
mod tests {
    use super::{
        package_asset_name, package_asset_urls, safe_remote_name, unpack_package, Asset, Release,
    };
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::fs::File;
    use std::io::Cursor;
    use tar::{Builder, Header};
    use tempfile::tempdir;

    #[test]
    fn package_names_follow_the_window_choice() {
        assert_eq!(
            package_asset_name("x64", "native"),
            "shinyomi-linux-x64-native.tar.gz"
        );
        assert_eq!(
            package_asset_name("x64", "electron"),
            "shinyomi-linux-x64-electron.tar.gz"
        );
        assert_eq!(
            package_asset_name("x64", "browser"),
            "shinyomi-linux-x64-browser.tar.gz"
        );
    }

    #[test]
    fn remote_names_are_safe_for_launcher_arguments() {
        assert_eq!(safe_remote_name("192.168.1.20-7802"), "192-168-1-20-7802");
    }

    #[test]
    fn package_and_checksum_must_come_from_the_same_github_release() {
        let releases = [
            Release {
                draft: false,
                assets: vec![Asset {
                    name: "shinyomi-linux-x64-native.tar.gz".into(),
                    browser_download_url:
                        "https://github.com/Project-DeepSync/Shinyomi/releases/download/v1/package"
                            .into(),
                }],
            },
            Release {
                draft: false,
                assets: vec![Asset {
                    name: "shinyomi-linux-x64-native.tar.gz.sha256".into(),
                    browser_download_url:
                        "https://github.com/Project-DeepSync/Shinyomi/releases/download/v1/checksum"
                            .into(),
                }],
            },
        ];
        assert!(package_asset_urls(&releases, "shinyomi-linux-x64-native.tar.gz").is_none());
    }

    #[test]
    fn package_asset_links_must_be_https_links_to_this_repository() {
        let release = |checksum_url: &str| Release {
            draft: false,
            assets: vec![
                Asset {
                    name: "shinyomi-linux-x64-native.tar.gz".into(),
                    browser_download_url:
                        "https://github.com/Project-DeepSync/Shinyomi/releases/download/v1/package"
                            .into(),
                },
                Asset {
                    name: "shinyomi-linux-x64-native.tar.gz.sha256".into(),
                    browser_download_url: checksum_url.into(),
                },
            ],
        };
        assert!(package_asset_urls(
            &[release(
                "https://github.com/Project-DeepSync/Shinyomi/releases/download/v1/checksum"
            )],
            "shinyomi-linux-x64-native.tar.gz"
        )
        .is_some());
        let releases = [release("https://example.com/checksum")];
        assert!(package_asset_urls(&releases, "shinyomi-linux-x64-native.tar.gz").is_none());
    }

    #[test]
    fn package_extraction_accepts_regular_files() {
        let temp = tempdir().unwrap();
        let archive_path = temp.path().join("package.tar.gz");
        let encoder = GzEncoder::new(File::create(&archive_path).unwrap(), Compression::default());
        let mut archive = Builder::new(encoder);
        let contents = b"binary";
        let mut header = Header::new_gnu();
        header.set_size(contents.len() as u64);
        header.set_mode(0o755);
        header.set_cksum();
        archive
            .append_data(&mut header, "shinyomi/shinyomi", Cursor::new(contents))
            .unwrap();
        archive.into_inner().unwrap().finish().unwrap();

        let destination = temp.path().join("unpacked");
        std::fs::create_dir(&destination).unwrap();
        unpack_package(&archive_path, &destination).unwrap();
        assert_eq!(
            std::fs::read(destination.join("shinyomi/shinyomi")).unwrap(),
            contents
        );
    }

    #[test]
    fn package_extraction_rejects_links() {
        let temp = tempdir().unwrap();
        let archive_path = temp.path().join("unsafe.tar.gz");
        let encoder = GzEncoder::new(File::create(&archive_path).unwrap(), Compression::default());
        let mut archive = Builder::new(encoder);
        let mut header = Header::new_gnu();
        header.set_entry_type(tar::EntryType::Symlink);
        header.set_size(0);
        header.set_mode(0o777);
        header.set_cksum();
        archive
            .append_link(&mut header, "link", "../outside")
            .unwrap();
        archive.into_inner().unwrap().finish().unwrap();

        let destination = temp.path().join("unpacked");
        std::fs::create_dir(&destination).unwrap();
        assert!(unpack_package(&archive_path, &destination).is_err());
        assert!(!temp.path().join("outside").exists());
    }
}
