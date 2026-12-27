# android-emulator-profile

从 UTF-8 配置文件准备 Android SDK、创建 AVD，并以前台进程启动和管理模拟器。`status` 和 MCP 服务只读取状态，不会安装组件或启动设备。

## 使用

```sh
android-emulator-profile status
android-emulator-profile install-sdk
android-emulator-profile create-avd ./mobile.profile
android-emulator-profile start-avd ./mobile.profile
```

`install-sdk` 和 `create-avd` 都会接受 SDK 许可并按需下载组件，仅在已获授权时运行。仅接受许可可用 `accept-sdk-licenses`。SDK 安装需要 curl 或 wget，Android 命令行工具需要 Java。工具查找优先使用 PATH，再检查 `ANDROID_HOME`（默认 `$HOME/android-sdk`）。升级会将原工具保留在 `cmdline-tools/previous.*/latest`。

示例 `mobile.profile` 如下。未指定文件时依次读取 `ANDROID_PROFILE`、`$ANDROID_PROFILE_DIR/mobile.profile` 或 `$HOME/android-profiles/mobile.profile`。

```ini
AVD_NAME=test-phone
SYS_IMG_PKG=system-images;android-35;google_apis
AVDMANAGER_VALUE_device=pixel
EMULATOR_FLAG_no_snapshot=true
EMULATOR_VALUE_memory=2048
EMULATOR_CONFIG_hw__gpu__enabled=yes
```

- 配置是字面量，支持注释行和成对引号，不执行 Shell 展开。系统镜像不带 ABI，按主机架构自动追加 `x86_64` 或 `arm64-v8a`。已注册的同名 AVD 会跳过创建，启动前请核对配置，尤其是自定义的 `AVDMANAGER_VALUE_path`。
- `AVDMANAGER_FLAG_*`、`AVDMANAGER_VALUE_*` 和 `EMULATOR_FLAG_*`、`EMULATOR_VALUE_*` 映射到对应工具参数，保留大小写，将下划线转换为连字符。`EMULATOR_CONFIG_*` 覆盖 `config.ini`，双下划线映射为点。只把配置中的 Android 目录和 `EMULATOR_DISPLAY` 转发为环境变量。
- 调整已有或自定义用户数据分区大小需要在配置中显式设置 `EMULATOR_ALLOW_DATA_WIPE=true`。`EMULATOR_FLAG_wipe_data=true` 会直接请求擦除。两者都可能导致数据丢失。
- 启动器检查原生锁并持有单个 AVD 的 `config.ini.profile-start.guard`，在自有进程树停止后释放。取消使用 Ctrl+C 或 Windows Ctrl+Break。原生锁未知、清理失败或有遗留 guard 时先核对进程归属，不能直接删除锁。Unix 子进程需保持在启动进程组内。
- `status` 合并 `ANDROID_AVD_HOME`（默认 `$ANDROID_USER_HOME/avd` 或 `$HOME/.android/avd`）与 ADB 观测。可用 `ANDROID_ADB_COMMAND` 指定只读探测命令。`serve --panel <HTML>` 通过 MCP stdio 提供 `android_emulator_status` 和指定的 HTML 面板。仅面板可请求 `android_emulator_screenshot`，每次按序列号重新检查启动状态。

## 构建、测试与发布

使用稳定版 Rust 和 Bash（Windows 使用 Git Bash 提供的 Bash 与 cygpath）。测试在临时目录中编译并运行模拟工具，无需 Android 设备或 SDK。

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
```

[GitHub Actions](.github/workflows/ci.yml) 在 Linux、macOS 和 Windows 的 x64、ARM64 环境运行测试。向 `main` 提交 PR 时只检查和测试。推送到 `main` 后还会保存可供 PR 恢复的 Rust 缓存，构建并上传每个平台的可执行文件和 SHA-256 文件。发布 GitHub Release 时从标签重新构建，全部通过后把文件上传到该 Release。

在 Releases 下载对应平台的 `android-emulator-profile-<linux|darwin|win32>-<x64|arm64>`（Windows 追加 `.exe`）及其 `.sha256` 文件。校验通过后将二进制重命名为 `android-emulator-profile`（Windows 保留 `.exe`），Unix 还需添加执行权限。未发布版本可在成功的 `main` 工作流中下载同名 artifact 并解压。
