use crate::{
    adb::{self, Device, native_path},
    profile::{Tools, Values, read_ini},
};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::Utc;
use serde_json::{Value, json};
use std::{fs, path::Path};

const PROPERTIES: &str = "getprop sys.boot_completed; getprop ro.boot.qemu.avd_name; getprop ro.build.version.release; getprop ro.build.version.sdk; getprop ro.kernel.qemu";

fn configured(path: &Path, name: &str) -> Result<Value> {
    let descriptor = read_ini(path)?;
    let directory = match descriptor.get("path").filter(|v| !v.is_empty()) {
        Some(value) => native_path(value)?,
        None => path.with_extension("avd"),
    };
    let config = read_ini(&directory.join("config.ini"))?;
    let get = |key: &str| config.get(key).map(String::as_str).unwrap_or_default();
    let resolution = [get("hw.lcd.width"), get("hw.lcd.height")]
        .into_iter()
        .filter(|v| !v.is_empty())
        .collect::<Vec<_>>()
        .join(" × ");
    let target = descriptor
        .get("target")
        .map(String::as_str)
        .unwrap_or_default();
    Ok(
        json!({"name":name,"configured":true,"api":target.strip_prefix("android-").unwrap_or(target),
        "abi":get("abi.type"),"memory":get("hw.ramSize"),"resolution":resolution}),
    )
}

fn inventory() -> Result<Vec<Value>> {
    let dir = Tools::new(&Values::new())?.avds()?;
    if !dir.try_exists()? {
        return Ok(vec![]);
    }
    let mut paths = fs::read_dir(dir)?
        .map(|entry| entry.map(|e| e.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    paths.sort();
    let mut items = vec![];
    for path in paths {
        if path.extension().is_none_or(|ext| ext != "ini") {
            continue;
        }
        let name = path
            .file_stem()
            .context("Invalid AVD descriptor")?
            .to_string_lossy();
        items.push(configured(&path, &name).unwrap_or_else(
            |_| json!({"name":name,"configured":true,"detail":"AVD configuration is unreadable"}),
        ));
    }
    Ok(items)
}

async fn properties(device: &Device, local: bool) -> Result<Option<Value>> {
    let output = adb::text(Some(&device.serial), &["shell", PROPERTIES]).await?;
    let lines = output.lines().map(str::trim).collect::<Vec<_>>();
    let [boot, avd, version, api, qemu, ..] = lines.as_slice() else {
        anyhow::bail!("Emulator properties are incomplete")
    };
    if !local && *qemu != "1" {
        return Ok(None);
    }
    let mut name = avd.to_string();
    if name.is_empty()
        && local
        && let Ok(reply) = adb::text(Some(&device.serial), &["emu", "avd", "name"]).await
    {
        name = reply
            .lines()
            .map(str::trim)
            .find(|s| !s.is_empty() && *s != "OK")
            .unwrap_or_default()
            .to_owned();
    }
    let ready = *boot == "1";
    let mut item = json!(device);
    item["name"] = json!(if name.is_empty() {
        "Unidentified emulator"
    } else {
        &name
    });
    item["avdName"] = json!(name);
    item["state"] = json!(if ready { "online" } else { "booting" });
    item["androidVersion"] = json!(version);
    item["api"] = json!(api);
    item["bootCompleted"] = json!(ready);
    Ok(Some(item))
}

async fn inspect(device: Device) -> Option<Value> {
    let local = device
        .serial
        .strip_prefix("emulator-")
        .is_some_and(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()));
    let (state, detail) = if device.connection != "device" {
        (
            device.connection.as_str(),
            "Boot state cannot be read".to_string(),
        )
    } else {
        match properties(&device, local).await {
            Ok(result) => return result,
            Err(e) => ("unknown", e.to_string()),
        }
    };
    if !local {
        return None;
    }
    let mut item = json!(device);
    item["name"] = json!(if device.model.is_empty() {
        &device.serial
    } else {
        &device.model
    });
    item["state"] = json!(state);
    item["detail"] = json!(detail);
    Some(item)
}

pub async fn snapshot() -> Result<Value> {
    let mut warnings = vec![];
    let (adb, found) = adb::collect(&mut warnings, inspect).await;
    let running: Vec<_> = found.into_iter().flatten().collect();
    let unresolved = !warnings.is_empty()
        || adb["state"] != "available"
        || running
            .iter()
            .any(|v| v["avdName"].as_str().is_none_or(str::is_empty));
    let configured = inventory().unwrap_or_else(|_| {
        warnings.push("AVD inventory could not be read".into());
        vec![]
    });
    let mut result = vec![];
    for mut config in configured {
        let mut matched = false;
        for item in running
            .iter()
            .filter(|item| item["avdName"] == config["name"])
        {
            let mut entry = config.clone();
            if let (Some(base), Some(fields)) = (entry.as_object_mut(), item.as_object()) {
                base.extend(fields.clone());
            }
            result.push(entry);
            matched = true;
        }
        if !matched {
            config["serial"] = Value::Null;
            config["state"] = json!(if unresolved {
                "unknown"
            } else {
                "disconnected"
            });
            result.push(config);
        }
    }
    for mut item in running {
        if !result.iter().any(|v| v["serial"] == item["serial"]) {
            item["configured"] = json!(false);
            result.push(item);
        }
    }
    Ok(
        json!({"observedAt":Utc::now().to_rfc3339(),"adb":adb,"emulators":result,"warnings":warnings}),
    )
}

pub async fn screenshot(serial: &str) -> Result<String> {
    ensure!(adb::valid_serial(serial), "Invalid ADB serial");
    let device = adb::devices(&mut vec![])
        .await?
        .into_iter()
        .find(|d| d.serial == serial && d.connection == "device")
        .context("The selected emulator is not connected")?;
    ensure!(
        inspect(device)
            .await
            .is_some_and(|item| item["state"] == "online"),
        "Screen capture requires a booted Android emulator"
    );
    let data = adb::read(
        Some(serial),
        &["exec-out", "screencap", "-p"],
        8 * 1024 * 1024,
    )
    .await?;
    ensure!(
        data.starts_with(b"\x89PNG\r\n\x1a\n"),
        "The emulator did not return a PNG screenshot"
    );
    Ok(STANDARD.encode(data))
}
