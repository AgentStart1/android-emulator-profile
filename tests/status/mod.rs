use super::common::{Fixture, Server};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::json;

const PNG: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aWQAAAABJRU5ErkJggg==";

fn inventory() -> Fixture {
    let f = Fixture::new();
    f.write(
        "avds/test-avd.ini",
        format!(
            "path={}\ntarget=android-35\n",
            f.path("avds/custom.avd").display()
        ),
    );
    f.write(
        "avds/custom.avd/config.ini",
        "abi.type=x86_64\nhw.ramSize=2048\nhw.lcd.width=1080\nhw.lcd.height=2400\n",
    );
    f
}

#[test]
fn status_matches_avd_filters_phone_and_never_captures() {
    let f = inventory();
    f.write("devices", "emulator-5554 device\nphone device\n");
    let result = f.status();
    let items = result["emulators"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    let item = &items[0];
    assert_eq!(item["state"], "online");
    assert_eq!(item["abi"], "x86_64");
    assert_eq!(item["resolution"], "1080 × 2400");
    assert_eq!(item["memory"], "2048");
    assert!(!f.read("calls").contains("exec-out"));
}

#[test]
fn disconnected_requires_a_successful_observation() {
    let f = inventory();
    let failed = f.status();
    assert_eq!(failed["adb"]["state"], "unavailable");
    assert_eq!(failed["emulators"][0]["state"], "unknown");
    f.write("devices", "");
    assert_eq!(f.status()["emulators"][0]["state"], "disconnected");
}

#[test]
fn booting_and_offline_are_not_disconnected() {
    let f = inventory();
    f.write("devices", "emulator-5554 device\n");
    f.write("props", "0\ntest-avd\n15\n35\n1\n");
    assert_eq!(f.status()["emulators"][0]["state"], "booting");
    f.write("devices", "emulator-5554 offline\n");
    let snapshot = f.status();
    assert_eq!(snapshot["emulators"][0]["state"], "unknown");
    assert_eq!(snapshot["emulators"][1]["state"], "offline");
}

#[test]
fn missing_property_falls_back_to_console_for_local_emulators() {
    let f = inventory();
    f.write("devices", "emulator-5554 device\n");
    f.write("props", "1\n\n15\n35\n1\n");
    assert_eq!(f.status()["emulators"][0]["state"], "online");
    assert!(f.read("calls").contains("-s emulator-5554 emu avd name"));
}

#[test]
fn app_only_screenshot_rechecks_identity_boot_and_png_on_every_request() {
    let f = inventory();
    f.write("devices", "emulator-5554 device\nphone device\n");
    f.write("screen.png", STANDARD.decode(PNG).unwrap());
    let mut server = Server::start(&f);
    let name = "android_emulator_screenshot";
    let tools = server.call("tools/list", json!({}));
    let tool = &tools["tools"][1];
    assert_eq!(tool["name"], name);
    assert_eq!(tool["_meta"]["ui"]["visibility"], json!(["app"]));
    assert!(tool["_meta"].get("openai/ui").is_none());
    let mut capture = |serial: &str| {
        server.call(
            "tools/call",
            json!({"name":name,"arguments":{"serial":serial}}),
        )
    };
    let result = capture("emulator-5554");
    assert_eq!(result["content"][0]["data"], PNG);
    assert_eq!(result["content"][0]["mimeType"], "image/png");
    assert!(
        f.read("calls")
            .contains("-s emulator-5554 exec-out screencap -p")
    );
    for serial in [
        "phone",
        "-s attacker",
        "serial;touch marker",
        "not-connected",
    ] {
        assert_eq!(capture(serial)["isError"], true);
    }
    f.write("props", "0\ntest-avd\n15\n35\n1\n");
    assert_eq!(capture("emulator-5554")["isError"], true);
    f.write("devices", "emulator-5554 unauthorized\n");
    assert_eq!(capture("emulator-5554")["isError"], true);
    assert_eq!(f.read("calls").matches("exec-out").count(), 1);
    f.write("devices", "emulator-5554 device\n");
    f.write("props", "1\ntest-avd\n15\n35\n1\n");
    f.write("screen.png", "not PNG");
    assert_eq!(capture("emulator-5554")["isError"], true);
}
