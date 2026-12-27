//! Offline fake SDK tools, emulator tree and ADB process.
use std::{
    env, fs,
    io::Write,
    path::Path,
    process::{Command, exit},
    thread::sleep,
    time::Duration,
};

fn log(line: &str) {
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open("calls")
        .unwrap();
    file.write_all(format!("{line}\n").as_bytes()).unwrap();
}

fn main() {
    let exe = env::current_exe().unwrap();
    let name = exe.file_stem().unwrap().to_str().unwrap();
    let mut args = env::args().skip(1).collect::<Vec<_>>();
    log(&format!("{name} {}", args.join(" ")));
    match name {
        "adb" => {
            let serial = if args[0] == "-s" {
                let s = args[1].clone();
                args.drain(..2);
                s
            } else {
                String::new()
            };
            match args[0].as_str() {
                "devices" => {
                    if env::var_os("DELAY").is_some() {
                        println!("private");
                        sleep(Duration::from_secs(60));
                    }
                    if !Path::new("devices").is_file() {
                        exit(1);
                    }
                    print!("{}", fs::read_to_string("devices").unwrap());
                }
                "shell" => {
                    let default = if serial == "phone" {
                        "1\n\n15\n35\n0\n"
                    } else {
                        "1\ntest-avd\n15\n35\n1\n"
                    };
                    print!(
                        "{}",
                        fs::read_to_string("props").unwrap_or_else(|_| default.into())
                    );
                }
                "emu" => println!("test-avd\nOK"),
                "exec-out" => std::io::stdout()
                    .write_all(&fs::read("screen.png").unwrap())
                    .unwrap(),
                _ => exit(1),
            }
        }
        "curl" => {
            let at = args.iter().position(|s| s == "-o").unwrap();
            fs::copy("archive.zip", &args[at + 1]).unwrap();
        }
        "sdkmanager" => {
            if args[0] == "--list_installed" && env::var_os("MISSING").is_none() {
                for abi in ["x86_64", "arm64-v8a"] {
                    println!("system-images;android-36.1;google_apis;{abi} | 1 | installed");
                }
            }
            if args[0] == "--licenses" {
                let mut line = String::new();
                std::io::stdin().read_line(&mut line).unwrap();
                assert_eq!(line.trim(), "y");
                if env::var_os("REJECT").is_some() {
                    exit(23);
                }
            }
        }
        "avdmanager" => {
            if args[0] == "list" {
                println!("  Name: {}", env::var("LISTED").unwrap_or_default());
            } else {
                fs::write("create-args", args.join("\n")).unwrap();
            }
        }
        "emulator" => {
            if args.first().is_some_and(|s| s == "worker") {
                let mut out = fs::File::create("heartbeat").unwrap();
                for _ in 0..1500 {
                    out.write_all(b".").unwrap();
                    sleep(Duration::from_millis(20));
                }
                return;
            }
            if env::var_os("WORKER").is_some() {
                let _worker = Command::new(&exe).arg("worker").spawn().unwrap();
                for _ in 0..500 {
                    if Path::new("heartbeat").metadata().is_ok_and(|m| m.len() > 0) {
                        break;
                    }
                    sleep(Duration::from_millis(10));
                }
            }
            for key in [
                "DISPLAY",
                "ANDROID_HOME",
                "ANDROID_AVD_HOME",
                "ANDROID_USER_HOME",
                "EMULATOR_VALUE_Custom_Value",
                "TEST_LITERAL",
            ] {
                if let Ok(value) = env::var(key) {
                    fs::write(key, value).unwrap();
                }
            }
            fs::write("args", args.join("\n")).unwrap();
            fs::write("ready", std::process::id().to_string()).unwrap();
            if env::var_os("HOLD").is_some() {
                sleep(Duration::from_secs(30));
            }
            exit(
                env::var("STATUS")
                    .ok()
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0),
            );
        }
        _ => exit(99),
    }
}
