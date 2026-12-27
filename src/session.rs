use crate::{
    cancel,
    profile::{self, Tools, Values, enabled, read_ini},
    tree::Tree,
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs::{self, File},
    path::Path,
};

#[cfg(unix)]
fn check_owner(path: &Path) -> Result<()> {
    let raw = fs::read(path)?;
    let pid = raw.strip_suffix(&[0]).unwrap_or(&raw);
    ensure!(pid.iter().all(u8::is_ascii_digit), "Invalid lock PID");
    let pid = std::str::from_utf8(pid)?.parse::<i32>()?;
    ensure!(pid > 0, "Invalid lock PID");
    // SAFETY: signal zero checks existence/permission without sending a signal.
    ensure!(
        unsafe { libc::kill(pid, 0) } != 0
            && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH),
        "Live or unverifiable lock owner"
    );
    Ok(())
}

fn probe(path: &Path) -> Result<Option<File>> {
    ensure!(!path.is_symlink(), "Unexpected symlink");
    let file = match path.file_name().and_then(|name| name.to_str()) {
        Some("hardware-qemu.ini.lock") => {
            #[cfg(unix)]
            {
                ensure!(path.is_file(), "Unexpected PID file");
                check_owner(path)?;
                return Ok(None);
            }
            #[cfg(windows)]
            {
                ensure!(path.is_dir(), "Unexpected PID directory");
                path.join("pid")
            }
        }
        Some("multiinstance.lock") => path.to_owned(),
        _ => bail!("Unknown lock"),
    };
    ensure!(!file.is_symlink() && file.is_file(), "Unexpected lock type");
    let mut options = File::options();
    options.read(true).write(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Preserve shared reads while excluding the emulator's native writer.
        options.share_mode(1);
    }
    let handle = options.open(file)?;
    #[cfg(unix)]
    handle.try_lock()?;
    Ok(Some(handle))
}

fn configuration_locks(directory: &Path) -> Result<Vec<File>> {
    let mut locks = vec![];
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        if !path
            .file_name()
            .is_some_and(|s| s.to_string_lossy().ends_with(".lock"))
        {
            continue;
        }
        if let Some(handle) = probe(&path).with_context(|| {
            format!(
                "Existing AVD lock is busy or unverifiable: {}. Configuration was not changed.",
                path.display()
            )
        })? {
            locks.push(handle);
        }
    }
    Ok(locks)
}

fn resize_requires_wipe(config: &Path, values: &Values) -> Result<bool> {
    let Some(size) = values
        .get("EMULATOR_CONFIG_disk__dataPartition__size")
        .filter(|s| !s.is_empty())
    else {
        return Ok(false);
    };
    let current = read_ini(config)?;
    if current.get("disk.dataPartition.size") == Some(size) {
        return Ok(false);
    }
    let dir = config.parent().context("Invalid config path")?;
    let userdata = dir.join("userdata-qemu.img").try_exists()?
        || dir.join("userdata-qemu.img.qcow2").try_exists()?;
    let custom = values
        .get("EMULATOR_VALUE_data")
        .is_some_and(|v| !v.is_empty())
        || [
            current.get("disk.dataPartition.path"),
            values.get("EMULATOR_CONFIG_disk__dataPartition__path"),
        ]
        .into_iter()
        .flatten()
        .any(|s| !s.is_empty() && s != "<temp>");
    if !userdata && !custom {
        return Ok(false);
    }
    ensure!(
        values
            .get("EMULATOR_ALLOW_DATA_WIPE")
            .is_some_and(|s| enabled(s)),
        "Resizing existing AVD data requires explicit EMULATOR_ALLOW_DATA_WIPE=true"
    );
    Ok(true)
}

fn launch(config: &Path, tools: &Tools, values: &Values, tree: &mut Option<Tree>) -> Result<i32> {
    if let Some(code) = cancel::exit_code() {
        return Ok(code);
    }
    let locks = configuration_locks(config.parent().context("Invalid config path")?)?;
    let wipe = resize_requires_wipe(config, values)?;
    let mut args = vec!["-avd".into(), values["AVD_NAME"].clone()];
    if wipe
        && !values
            .get("EMULATOR_FLAG_wipe_data")
            .is_some_and(|s| enabled(s))
    {
        args.push("-wipe-data".into());
    }
    args.extend(profile::arguments(values, "EMULATOR", "-", &[]));
    let mut cmd = tools.run("emulator", &args)?;
    if let Some(display) = values.get("EMULATOR_DISPLAY").filter(|s| !s.is_empty()) {
        cmd.env("DISPLAY", display);
    }
    profile::apply_config(config, values)?;
    drop(locks);
    if let Some(code) = cancel::exit_code() {
        return Ok(code);
    }
    println!("Starting emulator...");
    let child = tree.insert(Tree::start(cmd)?);
    let code = child.wait()?;
    println!("Emulator process has exited.");
    Ok(code)
}

fn cleanup(guard: &Path, stop: impl FnOnce() -> std::io::Result<()>) -> Result<()> {
    stop()?;
    fs::remove_dir(guard)?;
    Ok(())
}

pub fn start(values: &Values) -> Result<i32> {
    let tools = Tools::new(values)?;
    let config = tools.config(values)?;
    let guard = config.with_file_name("config.ini.profile-start.guard");
    fs::create_dir(&guard).context("AVD start guard is busy or its directory is unavailable; inspect the owning launch before recovery")?;
    let mut tree = None;
    let result = launch(&config, &tools, values, &mut tree);
    // Always stop owned descendants before releasing the guard. A failed stop
    // retains recovery evidence and must not hide the original error or signal.
    if let Err(e) = cleanup(&guard, || tree.as_mut().map_or(Ok(()), Tree::stop)) {
        let message = format!("AVD cleanup failed; guard retained for recovery: {e}");
        if matches!(result, Ok(0)) {
            bail!("{message}");
        }
        eprintln!("{message}");
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_tree_cleanup_retains_guard() {
        let dir = tempfile::tempdir().unwrap();
        let guard = dir.path().join("guard");
        fs::create_dir(&guard).unwrap();
        assert!(cleanup(&guard, || Err(std::io::Error::other("stop failed"))).is_err());
        assert!(guard.is_dir());
    }

    #[test]
    fn native_lock_probes_preserve_existing_contents() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let multi = root.join("multiinstance.lock");
        fs::write(&multi, "keep").unwrap();
        let hardware = root.join("hardware-qemu.ini.lock");
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            fs::create_dir(&hardware).unwrap();
            let pid = hardware.join("pid");
            fs::write(&pid, "123").unwrap();
            for lock in [&multi, &pid] {
                let owner = File::options()
                    .write(true)
                    .share_mode(1)
                    .open(lock)
                    .unwrap();
                assert!(configuration_locks(root).is_err());
                drop(owner);
            }
            assert_eq!(fs::read_to_string(pid).unwrap(), "123");
        }
        #[cfg(unix)]
        {
            let owner = File::open(&multi).unwrap();
            owner.lock_shared().unwrap();
            assert!(configuration_locks(root).is_err());
            drop(owner);
            for contents in [
                format!("{}\0", std::process::id()),
                "invalid".into(),
                String::new(),
            ] {
                fs::write(&hardware, contents).unwrap();
                assert!(configuration_locks(root).is_err());
            }
            let mut child = std::process::Command::new("true").spawn().unwrap();
            child.wait().unwrap();
            fs::write(&hardware, format!("{}\0", child.id())).unwrap();
        }
        let locks = configuration_locks(root).unwrap();
        assert!(hardware.exists());
        assert_eq!(fs::read_to_string(multi).unwrap(), "keep");
        drop(locks);
    }
}
