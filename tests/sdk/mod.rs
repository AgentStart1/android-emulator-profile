use super::{
    PROFILE,
    common::{Fixture, check},
    fixture,
};
use std::{fs, io::Write};
use zip::{ZipWriter, write::SimpleFileOptions};

fn installer() -> Fixture {
    let f = fixture();
    let mut zip = ZipWriter::new(fs::File::create(f.path("archive.zip")).unwrap());
    zip.start_file(
        "cmdline-tools/bin/sdkmanager",
        SimpleFileOptions::default().unix_permissions(0o755),
    )
    .unwrap();
    zip.write_all(b"#!/bin/sh\nexit 0\n").unwrap();
    zip.start_file(
        "cmdline-tools/source.properties",
        SimpleFileOptions::default().unix_permissions(0o644),
    )
    .unwrap();
    zip.write_all(b"Pkg.Revision=20.0\n").unwrap();
    zip.finish().unwrap();
    f.write("commandline-tools.zip", "project-owned");
    f
}

#[test]
fn installation_preserves_archives_permissions_and_uses_no_sudo_or_unzip() {
    let f = installer();
    check(&f.action("install-sdk").output().unwrap(), 0);
    assert_eq!(f.read("commandline-tools.zip"), "project-owned");
    let latest = f.path("sdk/cmdline-tools/latest");
    assert!(latest.join("bin/sdkmanager").is_file());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &str| latest.join(path).metadata().unwrap().permissions().mode() & 0o111;
        assert_ne!(mode("bin/sdkmanager"), 0);
        assert_eq!(mode("source.properties"), 0);
    }
    let calls = f.read("calls");
    assert!(!calls.contains("sudo") && !calls.contains("unzip"));
    for arg in ["--licenses", "platform-tools", "emulator"] {
        assert!(calls.contains(&format!("sdkmanager {arg}")));
    }
}

#[test]
fn corrupt_archive_cannot_replace_current_installation() {
    let f = installer();
    f.write(
        "sdk/cmdline-tools/latest/source.properties",
        "Pkg.Revision=19.0\n",
    );
    f.write("archive.zip", "broken");
    let log = check(&f.action("install-sdk").output().unwrap(), 1);
    assert!(log.contains("Failed to extract"));
    assert_eq!(
        f.read("sdk/cmdline-tools/latest/source.properties"),
        "Pkg.Revision=19.0\n"
    );
}

#[test]
fn newer_tools_and_installed_packages_are_reused() {
    let f = installer();
    f.write(
        "sdk/cmdline-tools/latest/source.properties",
        "Pkg.Revision=20.0.1\n",
    );
    f.write("sdk/emulator/existing", "");
    f.write("sdk/platform-tools/existing", "");
    check(&f.action("install-sdk").output().unwrap(), 0);
    assert_eq!(f.read("calls"), "sdkmanager --licenses\n");
    assert_eq!(
        f.read("sdk/cmdline-tools/latest/source.properties"),
        "Pkg.Revision=20.0.1\n"
    );
}

#[test]
fn upgrade_backs_up_previous_tools() {
    let f = installer();
    f.write(
        "sdk/cmdline-tools/latest/source.properties",
        "Pkg.Revision=19.0\n",
    );
    f.write("sdk/cmdline-tools/latest/keep", "previous");
    check(&f.action("install-sdk").output().unwrap(), 0);
    let backups: Vec<_> = fs::read_dir(f.path("sdk/cmdline-tools"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|p| p.join("latest/keep").exists())
        .collect();
    assert_eq!(backups.len(), 1);
    assert_eq!(
        fs::read_to_string(backups[0].join("latest/keep")).unwrap(),
        "previous"
    );
    assert_eq!(f.read("commandline-tools.zip"), "project-owned");
}

#[test]
fn create_matches_the_exact_name_and_does_not_download_an_installed_image() {
    for (name, create) in [("名称", false), ("名称-extra", true)] {
        let f = fixture();
        let log = check(
            &f.action("create-avd").env("LISTED", name).output().unwrap(),
            0,
        );
        assert!(!f.read("calls").contains("sdkmanager system-images;"));
        assert_eq!(f.path("create-args").is_file(), create);
        if create {
            assert!(
                f.read("create-args")
                    .starts_with("create\navd\n--name\n名称\n--package\n")
            );
        } else {
            assert!(log.contains("AVD '名称' already exists."));
        }
    }
}

#[test]
fn creation_installs_missing_abi_and_preserves_case_and_literal_arguments() {
    let f = fixture();
    f.write("test.profile",format!("{PROFILE}AVDMANAGER_VALUE_name=ignored\nAVDMANAGER_VALUE_package=ignored\nAVDMANAGER_FLAG_verbose=true\nAVDMANAGER_VALUE_Custom_Path='relative avd'\n"));
    check(
        &f.action("create-avd").env("MISSING", "1").output().unwrap(),
        0,
    );
    let abi = if cfg!(target_arch = "aarch64") {
        "arm64-v8a"
    } else {
        "x86_64"
    };
    let package = format!("system-images;android-36.1;google_apis;{abi}");
    assert!(f.read("calls").contains(&format!("sdkmanager {package}")));
    assert_eq!(
        f.read("create-args"),
        format!(
            "create\navd\n--name\n名称\n--package\n{package}\n--verbose\n--Custom-Path\nrelative avd"
        )
    );
}

#[test]
fn license_failure_stops_before_sdk_or_avd_changes() {
    let f = fixture();
    check(
        &f.action("create-avd").env("REJECT", "1").output().unwrap(),
        1,
    );
    assert_eq!(f.read("calls"), "sdkmanager --licenses\n");
}
