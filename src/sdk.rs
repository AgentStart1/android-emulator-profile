use crate::profile::{self, Tools, Values, command, on_path, resolve_in};
use anyhow::{Context, Result, bail, ensure};
use std::{
    env,
    fs::{self, File},
    io::{self, Write},
    path::{Component, Path},
    process::{Command, Stdio},
};

fn checked(mut cmd: Command, what: &str) -> Result<()> {
    let status = cmd
        .status()
        .with_context(|| format!("Cannot start {what}"))?;
    ensure!(status.success(), "{what} failed ({status})");
    Ok(())
}

pub fn accept(tools: &Tools) -> Result<()> {
    eprintln!("Accepting Android SDK licenses.");
    let mut child = tools
        .run("sdkmanager", &["--licenses".into()])?
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()?;
    if let Some(mut input) = child.stdin.take() {
        while input.write_all(b"y\n").is_ok() {}
    }
    ensure!(
        child.wait()?.success(),
        "Failed to accept Android SDK licenses"
    );
    Ok(())
}

fn extract(archive: &Path, stage: &Path) -> Result<()> {
    let mut zip = zip::ZipArchive::new(File::open(archive)?)?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        let path = Path::new(entry.name());
        if !path.starts_with("cmdline-tools") {
            continue;
        }
        ensure!(
            path.components().all(|c| matches!(c, Component::Normal(_))) && !entry.is_symlink(),
            "Unexpected SDK archive entry"
        );
        let target = stage.join(path);
        if entry.is_dir() {
            fs::create_dir_all(target)?;
            continue;
        }
        fs::create_dir_all(target.parent().context("Invalid archive path")?)?;
        let mut output = File::create_new(target)?;
        io::copy(&mut entry, &mut output)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = output.metadata()?.permissions().mode() & 0o777;
            let execute = entry.unix_mode().unwrap_or_default() & 0o111;
            output.set_permissions(fs::Permissions::from_mode(mode | (execute & (mode >> 2))))?;
        }
    }
    ensure!(
        resolve_in(&stage.join("cmdline-tools/bin"), "sdkmanager").is_some(),
        "Downloaded tools have no sdkmanager"
    );
    Ok(())
}

fn update_tools(root: &Path) -> Result<()> {
    let os = if cfg!(windows) {
        "win"
    } else if cfg!(target_os = "macos") {
        "mac"
    } else {
        "linux"
    };
    let url = format!(
        "https://dl.google.com/android/repository/commandlinetools-{os}-14742923_latest.zip"
    );
    // Stage on the same filesystem so both swaps and rollback use rename.
    let temp = tempfile::Builder::new()
        .prefix("download.")
        .tempdir_in(root)?;
    let archive = temp.path().join("tools.zip");
    let file = archive.to_str().context("Invalid SDK path")?.to_owned();
    let download = if let Some(curl) = on_path("curl") {
        command(&curl, &["-fL".into(), url, "-o".into(), file])?
    } else {
        command(
            &on_path("wget").context("Install curl or wget")?,
            &["-O".into(), file, url],
        )?
    };
    checked(download, "Download of Android command-line tools")?;
    extract(&archive, temp.path()).context("Failed to extract command-line tools")?;
    let latest = root.join("latest");
    let previous = if latest.try_exists()? {
        let backup = tempfile::Builder::new()
            .prefix("previous.")
            .tempdir_in(root)?;
        fs::rename(&latest, backup.path().join("latest"))?;
        Some(backup.keep().join("latest"))
    } else {
        None
    };
    if let Err(e) = fs::rename(temp.path().join("cmdline-tools"), &latest) {
        if let Some(old) = previous {
            fs::rename(&old, &latest).with_context(|| {
                format!(
                    "Install failed ({e}); previous tools retained at {}",
                    old.display()
                )
            })?;
        }
        return Err(e.into());
    }
    if let Some(old) = previous {
        eprintln!("Previous tools preserved at {}", old.display());
    }
    Ok(())
}

pub fn install() -> Result<()> {
    let mut tools = Tools::new(&Values::new())?;
    let root = tools.sdk.join("cmdline-tools");
    fs::create_dir_all(&root)?;
    let latest = root.join("latest");
    let old = fs::read_to_string(latest.join("source.properties"))
        .ok()
        .and_then(|data| {
            data.lines()
                .filter_map(|s| s.split_once('='))
                .find(|(k, _)| k.trim() == "Pkg.Revision")
                .and_then(|(_, v)| v.trim().split('.').next()?.parse::<u32>().ok())
        });
    if !latest.is_dir() || old.is_some_and(|major| major < 20) {
        update_tools(&root)?;
    }
    tools.use_sdk_home();
    accept(&tools)?;
    for package in ["platform-tools", "emulator"] {
        if !tools.sdk.join(package).is_dir() {
            checked(
                tools.run("sdkmanager", &[package.into()])?,
                "SDK package installation",
            )?;
        }
    }
    Ok(())
}

fn image(prefix: &str, arch: &str) -> Result<String> {
    ensure!(
        !matches!(
            prefix.rsplit(';').next(),
            Some("x86_64" | "arm64-v8a" | "armeabi-v7a" | "x86")
        ),
        "SYS_IMG_PKG must not include an ABI suffix"
    );
    let abi = match arch {
        "x86_64" => "x86_64",
        "aarch64" | "arm64" => "arm64-v8a",
        _ => bail!("Unsupported host architecture {arch}"),
    };
    Ok(format!("{prefix};{abi}"))
}

pub fn create(values: &Values) -> Result<()> {
    let name = &values["AVD_NAME"];
    let prefix = values
        .get("SYS_IMG_PKG")
        .filter(|s| !s.is_empty())
        .context("required profile key SYS_IMG_PKG is missing or empty")?;
    let package = image(prefix, env::consts::ARCH)?;
    let tools = Tools::new(values)?;
    let mut list = tools.run("avdmanager", &["list".into(), "avd".into()])?;
    accept(&tools)?;
    let installed = tools
        .run("sdkmanager", &["--list_installed".into()])?
        .output()?;
    if !installed.status.success()
        || !String::from_utf8_lossy(&installed.stdout)
            .lines()
            .any(|line| line.split('|').next().is_some_and(|s| s.trim() == package))
    {
        checked(
            tools.run("sdkmanager", std::slice::from_ref(&package))?,
            "System image installation",
        )?;
    }
    let result = list.output()?;
    ensure!(result.status.success(), "Cannot list existing AVDs");
    if String::from_utf8_lossy(&result.stdout).lines().any(|line| {
        line.trim()
            .strip_prefix("Name:")
            .is_some_and(|s| s.trim() == name)
    }) {
        eprintln!("AVD '{name}' already exists.");
        return Ok(());
    }
    let mut args = vec![
        "create".into(),
        "avd".into(),
        "--name".into(),
        name.clone(),
        "--package".into(),
        package,
    ];
    args.extend(profile::arguments(
        values,
        "AVDMANAGER",
        "--",
        &["name", "package"],
    ));
    checked(tools.run("avdmanager", &args)?, "AVD creation")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn host_selects_abi_and_profiles_cannot_supply_it() {
        assert_eq!(image("pkg", "arm64").unwrap(), "pkg;arm64-v8a");
        assert_eq!(image("pkg", "aarch64").unwrap(), "pkg;arm64-v8a");
        assert_eq!(image("pkg", "x86_64").unwrap(), "pkg;x86_64");
        assert!(image("pkg;x86_64", "aarch64").is_err());
        assert!(image("pkg", "unsupported").is_err());
    }
}
