use serde_json::{Value, json};
use std::{
    env, fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    sync::OnceLock,
};
use tempfile::TempDir;

const EXE: &str = env!("CARGO_BIN_EXE_android-emulator-profile");

pub struct Fixture(pub TempDir);

impl Fixture {
    pub fn new() -> Self {
        // Build the external process fixture once per suite, outside the production binary.
        static TOOL: OnceLock<PathBuf> = OnceLock::new();
        let binary = TOOL.get_or_init(|| {
            let bin = env::current_exe().unwrap().parent().unwrap().join(format!(
                "fixture-{}{}",
                env!("CARGO_PKG_NAME"),
                env::consts::EXE_SUFFIX
            ));
            assert!(
                Command::new("rustc")
                    .args(["--edition=2024", "tests/fixtures/tool.rs", "-o"])
                    .arg(&bin)
                    .status()
                    .unwrap()
                    .success()
            );
            bin
        });
        let fixture = Self(
            tempfile::Builder::new()
                .prefix("android test 名称 ")
                .tempdir()
                .unwrap(),
        );
        fs::copy(binary, fixture.tool("adb")).unwrap();
        fixture
    }

    pub fn path(&self, path: impl AsRef<Path>) -> PathBuf {
        self.0.path().join(path)
    }
    pub fn tool(&self, name: &str) -> PathBuf {
        self.path(format!("{name}{}", env::consts::EXE_SUFFIX))
    }
    pub fn write(&self, path: &str, data: impl AsRef<[u8]>) {
        let path = self.path(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }
    pub fn read(&self, path: &str) -> String {
        fs::read_to_string(self.path(path)).unwrap()
    }

    pub fn cli(&self) -> Command {
        let mut cmd = Command::new(EXE);
        cmd.env(
            "PATH",
            env::join_paths(
                std::iter::once(self.path(""))
                    .chain(env::split_paths(&env::var_os("PATH").unwrap())),
            )
            .unwrap(),
        )
        .env("FIXTURE", self.0.path())
        .env("ANDROID_ADB_COMMAND", self.tool("adb"))
        .env("ANDROID_AVD_HOME", self.path("avds"))
        .env_remove("ANDROID_DEVICE_LOCK_PATH")
        .current_dir(self.0.path());
        cmd
    }

    pub fn status(&self) -> Value {
        let output = self.cli().arg("status").output().unwrap();
        check(&output, 0);
        serde_json::from_slice(&output.stdout).unwrap()
    }
}

pub fn check(result: &Output, code: i32) -> String {
    let log = String::from_utf8_lossy(&result.stderr);
    assert_eq!(result.status.code(), Some(code), "{log}");
    log.into_owned()
}

pub struct Server(Child);

impl Server {
    pub fn start(f: &Fixture) -> Self {
        f.write("panel.html", "<title>Test panel</title>");
        let mut server = Self(
            f.cli()
                .args(["serve", "--panel", "panel.html"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let result=server.call("initialize",json!({"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"test","version":"1"}}));
        assert_eq!(result["protocolVersion"], "2025-11-25");
        writeln!(
            server.0.stdin.as_mut().unwrap(),
            "{}",
            json!({"jsonrpc":"2.0","method":"notifications/initialized"})
        )
        .unwrap();
        server
    }

    pub fn call(&mut self, method: &str, params: Value) -> Value {
        writeln!(
            self.0.stdin.as_mut().unwrap(),
            "{}",
            json!({"jsonrpc":"2.0","id":1,"method":method,"params":params})
        )
        .unwrap();
        let mut line = String::new();
        BufReader::new(self.0.stdout.as_mut().unwrap())
            .read_line(&mut line)
            .unwrap();
        let response: Value = serde_json::from_str(&line).unwrap();
        assert!(response.get("error").is_none(), "{response}");
        response["result"].clone()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn status_is_read_only_and_only_exposes_the_global_panel() {
    let f = Fixture::new();
    f.write("devices", "emulator-5554 device model:Test\n");
    let mut server = Server::start(&f);
    let tools = server.call("tools/list", json!({}));
    let tool = &tools["tools"][0];
    assert_eq!(tool["name"], "android_emulator_status");
    assert_eq!(tool["annotations"]["readOnlyHint"], true);
    assert_eq!(
        tool["_meta"]["openai/ui"]["entrypoints"],
        json!([{"type":"global"}])
    );
    let uri = &tool["_meta"]["ui"]["resourceUri"];
    let resource = server.call("resources/read", json!({"uri":uri}));
    assert_eq!(
        resource["contents"][0]["mimeType"],
        "text/html;profile=mcp-app"
    );
    assert_eq!(resource["contents"][0]["text"], "<title>Test panel</title>");
    let result = server.call("tools/call", json!({"name":tool["name"],"arguments":{}}));
    assert_eq!(result["isError"], false);
    assert_eq!(result["structuredContent"]["adb"]["state"], "available");
    assert_eq!(
        result["content"][0]["annotations"]["audience"],
        json!(["assistant"])
    );
    assert!(!result.to_string().contains("owner_token"));
}

#[test]
fn timed_out_adb_is_unavailable_and_does_not_expose_output() {
    let f = Fixture::new();
    let result = f.cli().env("DELAY", "1").arg("status").output().unwrap();
    check(&result, 0);
    let snapshot: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(snapshot["adb"]["state"], "unavailable");
    assert!(
        snapshot["adb"]["detail"]
            .as_str()
            .unwrap()
            .contains("timed out")
    );
    assert!(!snapshot.to_string().contains("private"));
}
