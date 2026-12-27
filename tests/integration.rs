mod avd;
mod common;
mod sdk;
mod status;

use common::Fixture;
use std::{fs, process::Command};

const CONFIG: &str = "avds/名称.avd/config.ini";
const GUARD: &str = "avds/名称.avd/config.ini.profile-start.guard";
const ORIGINAL: &str = "hw.gpu.enabled=no\nhw.gpu.mode=auto\nhw.accelerometer_uncalibrated=yes\ndisk.dataPartition.size=2G\nduplicate.key=old-first\nduplicate.key=old-second\n";
const PROFILE: &str = r#"AVD_NAME=名称
SYS_IMG_PKG='system-images;android-36.1;google_apis'
EMULATOR_DISPLAY=:42
EMULATOR_FLAG_no_audio=true
EMULATOR_FLAG_no_snapshot=true
EMULATOR_FLAG_verbose=false
EMULATOR_FLAG_Mixed_Case=true
EMULATOR_VALUE_gpu=swiftshader_indirect
EMULATOR_VALUE_memory=2048
EMULATOR_VALUE_Custom_Value="space value"
EMULATOR_CONFIG_hw__gpu__enabled=yes
EMULATOR_CONFIG_hw__gpu__mode=swiftshader_indirect
EMULATOR_CONFIG_hw__accelerometer_uncalibrated=no
EMULATOR_CONFIG_disk__dataPartition__size=10G
EMULATOR_CONFIG_duplicate__key=final
TEST_LITERAL=value; touch unexpected
"#;

fn fixture() -> Fixture {
    let f = Fixture::new();
    for name in [
        "emulator",
        "sdkmanager",
        "avdmanager",
        "curl",
        "sudo",
        "unzip",
    ] {
        fs::copy(f.tool("adb"), f.tool(name)).unwrap();
    }
    f.write(CONFIG, ORIGINAL);
    f.write("avds/unrelated.avd/running.lock", "");
    f.write("test.profile", PROFILE);
    f
}

impl Fixture {
    fn action(&self, op: &str) -> Command {
        let mut cmd = self.cli();
        cmd.arg(op)
            .env("ANDROID_HOME", self.path("sdk"))
            .env("AVD_NAME", "wrong")
            .env("AVDMANAGER_VALUE_path", "invalid")
            .env("EMULATOR_VALUE_Inherited_Case", "ignored")
            .env("EMULATOR_ALLOW_DATA_WIPE", "true")
            .env_remove("EMULATOR_VALUE_Custom_Value")
            .env_remove("TEST_LITERAL");
        if matches!(op, "start-avd" | "create-avd") {
            cmd.arg("test.profile");
        }
        cmd
    }

    fn absent(&self, paths: &[&str]) {
        for path in paths {
            assert!(!self.path(path).exists(), "{path} unexpectedly exists");
        }
    }
}
