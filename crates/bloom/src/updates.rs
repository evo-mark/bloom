//! Updating Bloom from its GitHub releases (Settings → General → "Check for
//! updates"), for every kind of install but Flatpak, which Flatpak itself
//! updates:
//!
//! - AppImage: the new AppImage takes the old one's place (same path, so
//!   launchers and shortcuts carry on working).
//! - Tarball (`install.sh` put it in `~/.local/lib/uk.co.evomark.bloom`, or
//!   it's run from where it was unpacked): the new tarball's app folder
//!   takes the old one's place.
//! - .deb: the matching package (the same distribution's build) is
//!   installed by apt, through pkexec, which asks for the password.
//! - Built from source: only told about; there's nothing to download.
//!
//! Downloads are checked against the SHA-256 GitHub records for each file.
//! The new version runs from the next start ([`restart`]).

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use serde::Deserialize;
use sha2::{Digest, Sha256};

/// Bloom's releases.
const LATEST: &str = "https://api.github.com/repos/evo-mark/bloom/releases/latest";
/// Where Bloom's .deb puts it.
const DEB_BINARY: &str = "/usr/bin/bloom";

/// How this Bloom was installed, which decides how it's updated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Install {
    /// Flatpak updates it.
    Flatpak,
    /// The AppImage file it runs from.
    AppImage(PathBuf),
    /// A tarball's app folder (holding `AppRun`).
    Bundle(PathBuf),
    /// The .deb, built for this distribution (e.g. `ubuntu24.04`).
    Deb { distro: Option<String> },
    /// Built from source.
    Source,
}

impl Install {
    pub fn detect() -> Self {
        if crate::flatpak::active() {
            return Self::Flatpak;
        }
        // AppImages set both; a tarball's launcher only APPDIR.
        if let Some(file) = std::env::var_os("APPIMAGE")
            .map(PathBuf::from)
            .filter(|p| p.is_file())
        {
            return Self::AppImage(file);
        }
        let exe = std::env::current_exe().ok();
        if let Some(dir) = std::env::var_os("APPDIR")
            .map(PathBuf::from)
            .and_then(|d| d.canonicalize().ok())
            .filter(|d| d.join("AppRun").exists())
            .filter(|d| exe.as_ref().is_some_and(|e| e.starts_with(d)))
        {
            return Self::Bundle(dir);
        }
        if exe.as_deref() == Some(Path::new(DEB_BINARY))
            && let Some(version) = installed_deb_version()
        {
            return Self::Deb {
                distro: deb_distro(&version).or_else(os_release_distro),
            };
        }
        Self::Source
    }

    /// Bloom looks for updates itself (not Flatpak's).
    pub fn checks(&self) -> bool {
        *self != Self::Flatpak
    }

    /// Bloom can install an update itself (not just say there is one).
    pub fn installs(&self) -> bool {
        matches!(self, Self::AppImage(_) | Self::Bundle(_) | Self::Deb { .. })
    }
}

/// A release newer than this Bloom.
#[derive(Debug, Clone)]
pub struct Release {
    pub version: String,
    /// Its page on GitHub (notes, every download).
    pub page: String,
    /// What's new: the release's notes (Markdown, as
    /// `packaging/release-notes.sh` writes them), without the link to the
    /// full comparison. Empty if it has none.
    pub notes: String,
    /// The file for this install (`None`: none fits it, or built from source).
    pub download: Option<Download>,
}

#[derive(Debug, Clone)]
pub struct Download {
    pub name: String,
    url: String,
    size: u64,
    /// SHA-256, hex, where GitHub gives one.
    sha256: Option<String>,
}

#[derive(Deserialize)]
struct ApiRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<ApiAsset>,
}

#[derive(Deserialize)]
struct ApiAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
    /// `sha256:<hex>`.
    #[serde(default)]
    digest: Option<String>,
}

fn agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .build()
        .new_agent()
}

fn user_agent() -> String {
    format!("Bloom/{}", env!("CARGO_PKG_VERSION"))
}

/// The latest release, if it's newer than this Bloom. Blocks: call it off
/// the UI thread.
pub fn check(install: &Install) -> Result<Option<Release>> {
    let response = agent(Duration::from_secs(20))
        .get(LATEST)
        .header("User-Agent", user_agent())
        .header("Accept", "application/vnd.github+json")
        .call();
    let release: ApiRelease = match response {
        // No release yet.
        Err(ureq::Error::StatusCode(404)) => return Ok(None),
        r => r
            .context("couldn't reach GitHub")?
            .body_mut()
            .read_json()
            .context("unexpected reply from GitHub")?,
    };
    let version = release.tag_name.trim_start_matches('v').to_owned();
    if release.draft || release.prerelease || !newer(&version, env!("CARGO_PKG_VERSION")) {
        return Ok(None);
    }
    let download = file_for(install, &version, &release.assets).map(|a| Download {
        name: a.name.clone(),
        url: a.browser_download_url.clone(),
        size: a.size,
        sha256: a
            .digest
            .as_deref()
            .and_then(|d| d.strip_prefix("sha256:"))
            .map(str::to_ascii_lowercase),
    });
    Ok(Some(Release {
        version,
        page: release.html_url,
        notes: notes(release.body.as_deref().unwrap_or_default()),
        download,
    }))
}

/// A release's notes without the "Full Changelog" link (the dialog has the
/// release page's) or blank lines at the end.
fn notes(body: &str) -> String {
    let kept: Vec<&str> = body
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.starts_with("**Full Changelog**"))
        .collect();
    kept.join("\n").trim().to_owned()
}

/// `a` is a later version than `b` (`major.minor.patch`).
fn newer(a: &str, b: &str) -> bool {
    let parse = |v: &str| -> Option<(u64, u64, u64)> {
        let mut parts = v.split(['.', '-', '+']).map(str::parse::<u64>);
        Some((
            parts.next()?.ok()?,
            parts.next()?.ok()?,
            parts.next()?.ok()?,
        ))
    };
    match (parse(a), parse(b)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

/// The release's file for this install, by the names the release workflow
/// gives them.
fn file_for<'a>(install: &Install, version: &str, assets: &'a [ApiAsset]) -> Option<&'a ApiAsset> {
    let arch = std::env::consts::ARCH;
    let name = match install {
        Install::AppImage(_) => format!("Bloom-{version}-{arch}.AppImage"),
        Install::Bundle(_) => format!("bloom-{version}-{arch}-linux.tar.gz"),
        Install::Deb { distro } => {
            let deb_arch = match arch {
                "x86_64" => "amd64",
                "aarch64" => "arm64",
                other => other,
            };
            format!("bloom_{version}_{}_{deb_arch}.deb", distro.as_deref()?)
        }
        Install::Flatpak | Install::Source => return None,
    };
    assets.iter().find(|a| a.name == name)
}

/// The installed .deb's version (`0.2.0-1~ubuntu24.04`).
fn installed_deb_version() -> Option<String> {
    let out = Command::new("dpkg-query")
        .args(["-W", "-f=${Status}\t${Version}", "bloom"])
        .output()
        .ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    let (status, version) = text.split_once('\t')?;
    status
        .ends_with("installed")
        .then(|| version.trim().to_owned())
}

/// The distribution a .deb was built for, from its revision
/// (`0.2.0-1~ubuntu24.04` → `ubuntu24.04`).
fn deb_distro(version: &str) -> Option<String> {
    let (_, distro) = version.rsplit_once('~')?;
    (!distro.is_empty()).then(|| distro.to_owned())
}

/// This system's distribution as the release names its .debs, from
/// `/etc/os-release` (Ubuntu's derivatives as the Ubuntu they're built on).
fn os_release_distro() -> Option<String> {
    let text = std::fs::read_to_string("/etc/os-release").ok()?;
    os_release_name(&text)
}

fn os_release_name(text: &str) -> Option<String> {
    let field = |key: &str| {
        text.lines().find_map(|l| {
            let v = l.strip_prefix(key)?.strip_prefix('=')?;
            Some(v.trim_matches('"').to_owned())
        })
    };
    let id = field("ID")?;
    let like = field("ID_LIKE").unwrap_or_default();
    let version = field("VERSION_ID")?;
    if id == "debian" {
        return Some(format!("debian{}", version.split('.').next()?));
    }
    if id == "ubuntu" || like.split(' ').any(|l| l == "ubuntu") {
        // Derivatives that number themselves (Mint) name their Ubuntu by
        // its codename.
        let ubuntu = match field("UBUNTU_CODENAME").as_deref() {
            Some("noble") => "24.04".to_owned(),
            Some("resolute") => "26.04".to_owned(),
            _ => version,
        };
        return Some(format!("ubuntu{ubuntu}"));
    }
    None
}

/// Where downloads go.
fn download_dir() -> Result<PathBuf> {
    let dir = crate::config::project_dirs()
        .map(|d| d.cache_dir().join("updates"))
        .ok_or_else(|| anyhow!("no cache folder"))?;
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Download `release`'s file and install it, reporting progress (0–1).
/// Blocks: call it off the UI thread.
pub fn install(install: &Install, release: &Release, progress: impl Fn(f32)) -> Result<()> {
    let download = release
        .download
        .as_ref()
        .ok_or_else(|| anyhow!("no download for this install"))?;
    let file = fetch(download, &progress)?;
    let result = match install {
        Install::AppImage(path) => replace_appimage(&file, path),
        Install::Bundle(dir) => replace_bundle(&file, dir),
        Install::Deb { .. } => install_deb(&file),
        Install::Flatpak | Install::Source => bail!("this install isn't updated by Bloom"),
    };
    let _ = std::fs::remove_file(&file);
    result
}

/// Download to the cache, checking its SHA-256.
fn fetch(download: &Download, progress: &impl Fn(f32)) -> Result<PathBuf> {
    let dir = download_dir()?;
    let path = dir.join(&download.name);
    let partial = dir.join(format!("{}.part", download.name));
    let mut response = agent(Duration::from_secs(30 * 60))
        .get(&download.url)
        .header("User-Agent", user_agent())
        .call()
        .context("download failed")?;
    let total = response
        .body()
        .content_length()
        .unwrap_or(download.size)
        .max(1);
    let mut reader = response.body_mut().with_config().limit(u64::MAX).reader();
    let mut out = std::fs::File::create(&partial)?;
    let mut hash = Sha256::new();
    let mut buf = vec![0; 256 * 1024];
    let mut done = 0u64;
    loop {
        let n = reader.read(&mut buf).context("download failed")?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
        hash.update(&buf[..n]);
        done += n as u64;
        progress((done as f32 / total as f32).min(1.0));
    }
    out.sync_all()?;
    drop(out);
    if let Some(expected) = &download.sha256 {
        let got: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if &got != expected {
            let _ = std::fs::remove_file(&partial);
            bail!("the download is damaged (its checksum doesn't match)");
        }
    } else {
        tracing::warn!(file = %download.name, "no checksum from GitHub to check the download against");
    }
    std::fs::rename(&partial, &path)?;
    Ok(path)
}

/// The new AppImage in the old one's place.
fn replace_appimage(new: &Path, old: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = old.parent().ok_or_else(|| anyhow!("no folder"))?;
    // Beside it, so the rename doesn't cross file systems.
    let staged = dir.join(".bloom-update.AppImage");
    std::fs::copy(new, &staged).with_context(|| format!("can't write to {}", dir.display()))?;
    std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))?;
    std::fs::rename(&staged, old).inspect_err(|_| {
        let _ = std::fs::remove_file(&staged);
    })?;
    tracing::info!(path = %old.display(), "AppImage updated");
    Ok(())
}

/// The tarball's app folder in place of `dir`. Where `install.sh` put it,
/// the new tarball's `install.sh` does it, refreshing the desktop entry and
/// icons too.
fn replace_bundle(tarball: &Path, dir: &Path) -> Result<()> {
    let unpacked = download_dir()?.join("unpacked");
    let _ = std::fs::remove_dir_all(&unpacked);
    std::fs::create_dir_all(&unpacked)?;
    let status = Command::new("tar")
        .arg("-xzf")
        .arg(tarball)
        .arg("-C")
        .arg(&unpacked)
        .status()
        .context("can't run tar")?;
    if !status.success() {
        bail!("can't unpack the download");
    }
    let root = std::fs::read_dir(&unpacked)?
        .flatten()
        .map(|e| e.path())
        .find(|p| p.join("app/AppRun").exists())
        .ok_or_else(|| anyhow!("the download has no app folder"))?;
    let result = if installed_by_script(dir) {
        let status = Command::new("sh")
            .arg(root.join("packaging/linux/install.sh"))
            .status()
            .context("can't run install.sh")?;
        if status.success() {
            Ok(())
        } else {
            Err(anyhow!("install.sh failed"))
        }
    } else {
        swap_folder(&root.join("app"), dir)
    };
    let _ = std::fs::remove_dir_all(&unpacked);
    result?;
    tracing::info!(path = %dir.display(), "app folder updated");
    Ok(())
}

/// `dir` is where `install.sh` installs a tarball.
fn installed_by_script(dir: &Path) -> bool {
    std::env::var_os("HOME").is_some_and(|home| {
        Path::new(&home)
            .join(".local/lib")
            .join(crate::APP_ID)
            .canonicalize()
            .is_ok_and(|d| d == dir)
    })
}

/// `new` in place of the folder `old` (the running Bloom keeps the files
/// it has open).
fn swap_folder(new: &Path, old: &Path) -> Result<()> {
    let name = old
        .file_name()
        .ok_or_else(|| anyhow!("no folder name"))?
        .to_string_lossy();
    let parent = old.parent().ok_or_else(|| anyhow!("no folder"))?;
    let staged = parent.join(format!(".{name}.new"));
    let retired = parent.join(format!(".{name}.old"));
    let _ = std::fs::remove_dir_all(&staged);
    let _ = std::fs::remove_dir_all(&retired);
    // `cp -a`: the download may be on another file system.
    let status = Command::new("cp")
        .arg("-a")
        .arg(new)
        .arg(&staged)
        .status()?;
    if !status.success() {
        bail!("can't write to {}", parent.display());
    }
    std::fs::rename(old, &retired)?;
    if let Err(e) = std::fs::rename(&staged, old) {
        let _ = std::fs::rename(&retired, old);
        return Err(e.into());
    }
    let _ = std::fs::remove_dir_all(&retired);
    Ok(())
}

/// apt installs the package, as root through pkexec (which asks for the
/// password).
fn install_deb(deb: &Path) -> Result<()> {
    let status = Command::new("pkexec")
        .args([
            "env",
            "DEBIAN_FRONTEND=noninteractive",
            "apt-get",
            "install",
            "-y",
        ])
        .arg(deb)
        .status()
        .context("can't run pkexec")?;
    match status.code() {
        Some(0) => Ok(()),
        // pkexec: the password dialog was dismissed, or not allowed.
        Some(126 | 127) => bail!("not authorised"),
        _ => bail!("apt couldn't install the update"),
    }
}

/// Start the updated Bloom once this one has quit (it would otherwise hand
/// over to this one, still running): call it, then quit.
pub fn restart(install: &Install) -> Result<()> {
    let (program, clear): (PathBuf, &[&str]) = match install {
        // The new AppImage's runtime sets these again, for its own mount.
        Install::AppImage(path) => (path.clone(), &["APPIMAGE", "APPDIR", "ARGV0", "OWD"]),
        Install::Bundle(dir) => (dir.join("AppRun"), &[]),
        _ => (std::env::current_exe()?, &[]),
    };
    let mut command = Command::new("sh");
    command
        .args([
            "-c",
            r#"while kill -0 "$1" 2>/dev/null; do sleep 0.2; done; exec "$2""#,
            "sh",
        ])
        .arg(std::process::id().to_string())
        .arg(&program)
        .stdin(std::process::Stdio::null());
    for var in clear {
        command.env_remove(var);
    }
    command.spawn().context("can't restart")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions() {
        assert!(newer("0.2.0", "0.1.9"));
        assert!(newer("1.0.0", "0.10.0"));
        assert!(newer("0.10.0", "0.9.0"));
        assert!(!newer("0.1.0", "0.1.0"));
        assert!(!newer("0.1.0", "0.2.0"));
        assert!(!newer("junk", "0.1.0"));
    }

    #[test]
    fn notes_lose_the_changelog_link() {
        let body = "- Add updates\r\n\r\n  Updates:\r\n  - In place\r\n- Fix\r\n\r\n\
                    **Full Changelog**: https://github.com/o/r/compare/v0.1.0...v0.2.0\r\n";
        assert_eq!(
            notes(body),
            "- Add updates\n\n  Updates:\n  - In place\n- Fix"
        );
        assert_eq!(notes(""), "");
    }

    #[test]
    fn deb_distribution_from_revision() {
        assert_eq!(
            deb_distro("0.2.0-1~ubuntu24.04").as_deref(),
            Some("ubuntu24.04")
        );
        assert_eq!(deb_distro("0.2.0-1"), None);
    }

    #[test]
    fn distribution_from_os_release() {
        let pop = "NAME=\"Pop!_OS\"\nVERSION_ID=\"24.04\"\nID=pop\nID_LIKE=\"ubuntu debian\"\n\
                   UBUNTU_CODENAME=noble\n";
        assert_eq!(os_release_name(pop).as_deref(), Some("ubuntu24.04"));
        let mint = "ID=linuxmint\nID_LIKE=\"ubuntu debian\"\nVERSION_ID=\"22.1\"\n\
                    UBUNTU_CODENAME=noble\n";
        assert_eq!(os_release_name(mint).as_deref(), Some("ubuntu24.04"));
        let debian = "ID=debian\nVERSION_ID=\"13\"\n";
        assert_eq!(os_release_name(debian).as_deref(), Some("debian13"));
        assert_eq!(os_release_name("ID=fedora\nVERSION_ID=43\n"), None);
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("bloom-update-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn replaces_an_appimage_in_place() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("appimage");
        let (old, new) = (dir.join("Bloom.AppImage"), dir.join("download"));
        std::fs::write(&old, "old").unwrap();
        std::fs::write(&new, "new").unwrap();
        replace_appimage(&new, &old).unwrap();
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "new");
        assert_eq!(
            std::fs::metadata(&old).unwrap().permissions().mode() & 0o777,
            0o755
        );
        assert!(!dir.join(".bloom-update.AppImage").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn swaps_an_app_folder() {
        let dir = scratch("bundle");
        let (old, new) = (dir.join("app"), dir.join("unpacked/app"));
        std::fs::create_dir_all(&old).unwrap();
        std::fs::create_dir_all(&new).unwrap();
        std::fs::write(old.join("AppRun"), "old").unwrap();
        std::fs::write(new.join("AppRun"), "new").unwrap();
        swap_folder(&new, &old).unwrap();
        assert_eq!(std::fs::read_to_string(old.join("AppRun")).unwrap(), "new");
        assert!(!dir.join(".app.old").exists() && !dir.join(".app.new").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn picks_this_installs_file() {
        let asset = |name: &str| ApiAsset {
            name: name.into(),
            browser_download_url: String::new(),
            size: 0,
            digest: None,
        };
        let arch = std::env::consts::ARCH;
        let deb_arch = if arch == "aarch64" { "arm64" } else { "amd64" };
        let assets = [
            asset(&format!("Bloom-0.2.0-{arch}.AppImage")),
            asset(&format!("bloom-0.2.0-{arch}-linux.tar.gz")),
            asset(&format!("bloom_0.2.0_ubuntu24.04_{deb_arch}.deb")),
            asset(&format!("bloom_0.2.0_debian13_{deb_arch}.deb")),
        ];
        let pick = |install: Install| file_for(&install, "0.2.0", &assets).map(|a| &a.name);
        assert_eq!(pick(Install::AppImage("/x".into())), Some(&assets[0].name));
        assert_eq!(pick(Install::Bundle("/x".into())), Some(&assets[1].name));
        let deb = |d: &str| Install::Deb {
            distro: Some(d.into()),
        };
        assert_eq!(pick(deb("debian13")), Some(&assets[3].name));
        assert_eq!(pick(deb("fedora43")), None);
        assert_eq!(pick(Install::Source), None);
    }
}
