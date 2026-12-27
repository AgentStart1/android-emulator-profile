use super::{CONFIG, GUARD, ORIGINAL, PROFILE, common::check, fixture};
use std::{
    fs,
    process::{Command, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};

#[test]
fn first_boot_configures_without_wiping_or_touching_other_avds() {
    let f = fixture();
    f.write(
        CONFIG,
        format!("{ORIGINAL}disk.dataPartition.path=<temp>\n"),
    );
    let output = f.action("start-avd").output().unwrap();
    check(&output, 0);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("Starting emulator...") && stdout.contains("Emulator process has exited.")
    );
    assert_eq!(
        f.read("args").lines().collect::<Vec<_>>(),
        [
            "-avd",
            "名称",
            "-Mixed-Case",
            "-no-audio",
            "-no-snapshot",
            "-Custom-Value",
            "space value",
            "-gpu",
            "swiftshader_indirect",
            "-memory",
            "2048"
        ]
    );
    let config = f.read(CONFIG);
    for entry in [
        "hw.gpu.enabled=yes",
        "hw.gpu.mode=swiftshader_indirect",
        "hw.accelerometer_uncalibrated=no",
        "disk.dataPartition.size=10G",
        "duplicate.key=final",
        "disk.dataPartition.path=<temp>",
    ] {
        assert!(config.lines().any(|s| s == entry), "{entry}");
    }
    assert_eq!(config.matches("duplicate.key=").count(), 1);
    assert_eq!(f.read("DISPLAY"), ":42");
    assert_eq!(f.read("avds/unrelated.avd/running.lock"), "");
    assert!(!f.read("calls").contains("adb"));
    f.absent(&[
        GUARD,
        "unexpected",
        "TEST_LITERAL",
        "EMULATOR_VALUE_Custom_Value",
    ]);
    f.write("avds/名称.avd/multiinstance.lock", "");
    f.write("avds/名称.avd/userdata-qemu.img", "keep");
    check(&f.action("start-avd").output().unwrap(), 0);
    assert!(!f.read("args").contains("-wipe-data"));
    assert_eq!(f.read("avds/名称.avd/userdata-qemu.img"), "keep");
    assert_eq!(f.read("avds/名称.avd/multiinstance.lock"), "");
}

#[test]
fn inherited_consent_is_not_wipe_authorization_for_any_data_source() {
    let f = fixture();
    for (path, image, extra) in [
        ("<temp>", "userdata-qemu.img", ""),
        ("<temp>", "userdata-qemu.img.qcow2", ""),
        ("custom.img", "", ""),
        ("<temp>", "", "EMULATOR_VALUE_data=custom.img"),
        (
            "<temp>",
            "",
            "EMULATOR_CONFIG_disk__dataPartition__path=custom.img",
        ),
    ] {
        let config = format!("{ORIGINAL}disk.dataPartition.path={path}\n");
        f.write(CONFIG, &config);
        f.write("test.profile", format!("{PROFILE}{extra}\n"));
        let file = format!("avds/名称.avd/{image}");
        if !image.is_empty() {
            f.write(&file, "keep");
        }
        let log = check(&f.action("start-avd").output().unwrap(), 1);
        assert!(log.contains("EMULATOR_ALLOW_DATA_WIPE"));
        assert_eq!(f.read(CONFIG), config);
        f.absent(&["ready", GUARD]);
        if !image.is_empty() {
            assert_eq!(f.read(&file), "keep");
            fs::remove_file(f.path(&file)).unwrap();
        }
    }
}

#[test]
fn approved_resize_requests_wipe_only_on_change() {
    let f = fixture();
    f.write("avds/名称.avd/userdata-qemu.img", "existing");
    f.write(
        "test.profile",
        format!("{PROFILE}EMULATOR_ALLOW_DATA_WIPE=true\n"),
    );
    check(&f.action("start-avd").output().unwrap(), 0);
    assert!(f.read("args").contains("-wipe-data"));
    assert!(f.read(CONFIG).contains("disk.dataPartition.size=10G"));
    check(&f.action("start-avd").output().unwrap(), 0);
    assert!(!f.read("args").contains("-wipe-data"));
}

#[test]
fn unknown_native_lock_blocks_config_changes_and_is_preserved() {
    let f = fixture();
    f.write("avds/名称.avd/stale.lock", "keep");
    let log = check(&f.action("start-avd").output().unwrap(), 1);
    assert!(log.contains("Existing AVD lock"));
    assert_eq!(f.read(CONFIG), ORIGINAL);
    assert_eq!(f.read("avds/名称.avd/stale.lock"), "keep");
    f.absent(&[GUARD, "ready"]);
}

#[test]
fn required_profile_values_and_architecture_must_not_come_from_environment() {
    let f = fixture();
    f.write("test.profile", "EMULATOR_FLAG_verbose=true\n");
    assert!(check(&f.action("start-avd").output().unwrap(), 1).contains("AVD_NAME"));
    for key in [
        "ARCH",
        "ABI",
        "AVD_ARCH",
        "AVD_ABI",
        "AVDMANAGER_ARCH",
        "AVDMANAGER_ABI",
        "EMULATOR_ARCH",
        "EMULATOR_ABI",
    ] {
        f.write("test.profile", format!("{PROFILE}{key}=invalid\n"));
        assert!(check(&f.action("create-avd").output().unwrap(), 1).contains("architecture"));
    }
    f.absent(&["calls", GUARD]);
}

#[test]
fn configured_avd_directory_and_child_status_are_preserved() {
    let f = fixture();
    f.write("custom dir.avd/config.ini", ORIGINAL);
    f.write(
        "test.profile",
        format!(
            "{PROFILE}AVDMANAGER_VALUE_path=\"{}\"\n",
            f.path("custom dir.avd").display()
        ),
    );
    check(
        &f.action("start-avd").env("STATUS", "23").output().unwrap(),
        23,
    );
    assert!(f.read("custom dir.avd/config.ini").contains("10G"));
    assert_eq!(f.read(CONFIG), ORIGINAL);
    f.absent(&["custom dir.avd/config.ini.profile-start.guard"]);
}

#[test]
fn profile_overrides_only_the_documented_android_paths() {
    let f = fixture();
    let keys = ["ANDROID_HOME", "ANDROID_AVD_HOME", "ANDROID_USER_HOME"];
    f.write(
        "test.profile",
        format!(
            "{PROFILE}ANDROID_HOME={}\nANDROID_AVD_HOME={}\nANDROID_USER_HOME={}\n",
            f.path("sdk 名称").display(),
            f.path("avds").display(),
            f.path("user").display()
        ),
    );
    check(&f.action("start-avd").output().unwrap(), 0);
    for (key, expected) in keys.iter().zip(["sdk 名称", "avds", "user"]) {
        assert_eq!(std::path::PathBuf::from(f.read(key)), f.path(expected));
    }
    f.absent(&["TEST_LITERAL", "EMULATOR_VALUE_Custom_Value"]);
}

#[cfg(windows)]
#[test]
fn cygpath_handles_unicode_for_inherited_and_profile_paths() {
    let f = fixture();
    let mut values = vec![];
    for (key, path) in [
        ("ANDROID_HOME", "sdk 名称"),
        ("ANDROID_AVD_HOME", "avds"),
        ("ANDROID_USER_HOME", "user"),
    ] {
        let output = Command::new("cygpath")
            .arg("-u")
            .arg(f.path(path))
            .output()
            .unwrap();
        check(&output, 0);
        values.push((
            key,
            path,
            String::from_utf8(output.stdout).unwrap().trim().to_owned(),
        ));
    }
    for from_profile in [false, true] {
        let mut profile = String::from(PROFILE);
        let mut cmd = f.action("start-avd");
        for (key, _, unix) in &values {
            if from_profile {
                profile.push_str(&format!("{key}={unix}\n"));
            } else {
                cmd.env(key, unix);
            }
        }
        f.write("test.profile", profile);
        check(&cmd.output().unwrap(), 0);
        for (key, path, _) in &values {
            assert_eq!(std::path::PathBuf::from(f.read(key)), f.path(path));
        }
    }
}

#[test]
fn path_directory_precedes_executable_suffix() {
    let f = fixture();
    fs::create_dir(f.path("later")).unwrap();
    f.write("later/emulator", "should not be executed");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(f.path("later/emulator"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::rename(f.path("emulator"), f.path("emulator.exe")).unwrap();
    }
    let path = std::env::join_paths([f.path(""), f.path("later")]).unwrap();
    check(
        &f.action("start-avd").env("PATH", path).output().unwrap(),
        0,
    );
    assert!(f.path("ready").exists());
}

fn assert_stopped(f: &super::Fixture) {
    f.absent(&[GUARD]);
    let before = f.read("heartbeat");
    assert!(!before.is_empty());
    sleep(Duration::from_millis(200));
    assert_eq!(f.read("heartbeat"), before);
}

#[test]
fn leader_exit_does_not_abandon_workers() {
    let f = fixture();
    check(
        &f.action("start-avd").env("WORKER", "1").output().unwrap(),
        0,
    );
    assert_stopped(&f);
}

#[cfg(unix)]
fn prepare(_: &mut Command) {}
#[cfg(unix)]
fn interrupt(pid: u32) -> i32 {
    // SAFETY: this is the live child spawned by this test.
    assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGTERM) }, 0);
    143
}

#[cfg(windows)]
fn prepare(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::{Console::AllocConsole, Threading::CREATE_NEW_PROCESS_GROUP};
    // A Windows CI runner may not have an attached console.
    unsafe {
        AllocConsole();
    }
    cmd.creation_flags(CREATE_NEW_PROCESS_GROUP);
}
#[cfg(windows)]
fn interrupt(pid: u32) -> i32 {
    use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, GenerateConsoleCtrlEvent};
    // SAFETY: the target is our child's new console group, never group 0.
    assert_ne!(
        unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, pid) },
        0
    );
    149
}

#[test]
fn contender_is_refused_and_cancellation_joins_emulator_and_workers() {
    let f = fixture();
    let mut cmd = f.action("start-avd");
    prepare(&mut cmd);
    let mut child = cmd
        .env("WORKER", "1")
        .env("HOLD", "1")
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let start = Instant::now();
    while !f.path("ready").exists() {
        assert!(child.try_wait().unwrap().is_none());
        assert!(start.elapsed() < Duration::from_secs(10));
        sleep(Duration::from_millis(20));
    }
    let log = check(&f.action("start-avd").output().unwrap(), 1);
    assert!(log.contains("guard is busy"));
    assert!(f.path(GUARD).is_dir());
    let expected = interrupt(child.id());
    let start = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if start.elapsed() > Duration::from_secs(12) {
            let _ = child.kill();
            panic!("emulator did not stop");
        }
        sleep(Duration::from_millis(20));
    }
    assert_eq!(child.wait().unwrap().code(), Some(expected));
    assert_stopped(&f);
    assert!(!f.read("calls").contains("adb"));
}
