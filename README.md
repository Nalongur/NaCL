# Na Craft Launcher

NaCL 是一款面向 Windows 的极简 Minecraft: Java Edition 启动器，使用 Tauri、Vue、TypeScript 与 Rust 构建。

NaCL is a minimalist Minecraft: Java Edition launcher for Windows, built with Tauri, Vue, TypeScript, and Rust.

> [!IMPORTANT]
> **NaCL 不是 Minecraft 官方产品，未经 Mojang 或 Microsoft 批准，也不与其存在关联。**
>
> **NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.**

## 功能 / Features

- **多加载器实例**：安装并管理原版、Fabric、Quilt、Forge 与 NeoForge 隔离实例。
- **社区内容管理**：从 Modrinth 搜索、安装、更新、启停和移除 Mod、资源包、光影包与数据包，也可导入本地文件。
- **整合包安装**：支持在线 Modrinth 项目和本地 `.mrpack`，校验文件大小、SHA-1/SHA-512 与归档路径。
- **依赖与兼容诊断**：读取常见 Mod 元数据，检查缺少前置、重复顶层 ID 和加载器不匹配；正确识别 Fabric JAR-in-JAR 模块。
- **实例维护**：创建、复制、可恢复删除、配置和导出实例，校验并补全受管文件，分析常见崩溃原因。
- **Microsoft 与离线身份**：支持系统浏览器 Microsoft 登录、正版启动、官方皮肤/披风资料，以及仅保存在本机的离线档案。
- **Java 与内存管理**：检测本机 Java、选择自定义运行时、下载托管 Eclipse Temurin，并按实例配置 JVM 与内存。
- 重启后重新发起相同安装可复用匹配的分片，主动取消会清理下载进度。
- **原生下载引擎**：Rust Range 分片下载、断点状态、重试、限速、流式回退和完整性校验，不依赖外置 aria2。
- **本地存储与日志**：实例目录和共享缓存可独立配置；日志、诊断和崩溃分析默认仅在本机处理。
- **桌面体验**：深浅主题、平面图标、双层导航、右侧任务抽屉，以及加载完成后切换到主窗口的独立启动标识。

- **Multi-loader instances** for Vanilla, Fabric, Quilt, Forge, and NeoForge.
- **Modrinth content management** for mods, resource packs, shaders, data packs, and `.mrpack` modpacks.
- **Dependency and compatibility diagnostics**, including Fabric nested-module detection.
- **Instance maintenance** with recoverable deletion, managed-file verification/repair, crash analysis, and privacy-conscious ZIP export.
- **Microsoft-authenticated and offline launch**, Java/runtime management, and per-instance JVM settings.
- Restart the same install after reopening the launcher to reuse matching segments. Cancelling discards partial progress.
- **Native Rust downloading** with segmented Range requests, resume state, retries, limits, fallback, and integrity checks.

## 下载 / Download

从 [GitHub Releases](https://github.com/Nalongur/NaCL/releases) 下载最新 Windows x64 便携版、EXE 安装程序或 MSI 安装程序。

Download the latest Windows x64 portable build, EXE installer, or MSI installer from [GitHub Releases](https://github.com/Nalongur/NaCL/releases).

当前发布包尚未进行代码签名，Windows 可能显示 SmartScreen 提示。Current binaries are not code-signed and may trigger a Windows SmartScreen warning.

## 当前边界 / Current boundaries

- 当前源码版本为 1.0.0，正在进行发布前验收，尚未发布。进度见[开发状态](docs/DEVELOPMENT-STATUS.md)。
- NaCL 仍处于早期阶段；已完成定向真实启动验证，但尚未覆盖所有 Minecraft、Java、加载器和第三方整合包组合。
- 默认使用程序所在目录的 `.minecraft` 和 `cache`。如果安装在 `Program Files` 等受保护位置，首次启动提示无法写入时，请在恢复页分别选择当前用户可写的游戏根目录和缓存目录。切换目录不会自动移动旧数据。
- 可发现并添加已有 PCL 版本，选择游戏目录为根目录或版本目录；外部版本的删除和恢复只影响 NaCL 记录，复制、自动修复和共享根目录导出受限。发现过程为只读，内容管理等用户操作仍可能修改所选游戏目录。
- 新实例默认简体中文，可在设置中更改。复制和整合包保留已有语言。已实测原版 1.10.2、1.21.1 和 Fabric 1.21.1 的中文标题界面。
- 若提示托管文件已被修改，先把想保留的文件移到游戏目录外，再移除原条目。想继续使用修改版时，可将它重新导入。停用的内容位于游戏目录下的 `.nacl/disabled`。
- 复制已安装的 NaCL 托管版本时，直接使用版本目录中的配置和客户端文件。旧布局实例仍需对应缓存，外部版本请在原启动器中复制。
- 修改实例目录或共享缓存目录不会自动迁移、合并或删除旧数据。
- 离线档案不验证 Minecraft 所有权，也不能替代 Microsoft 登录。
- 重要存档请自行备份；构建成功不等于所有设备和图形环境均已验证。
- NaCL remains an early-stage launcher. Targeted live launches have passed, but broad compatibility coverage is still incomplete.

版本变化见[更新日志](CHANGELOG.md)。本地数据、联网目标、身份验证和删除方式见[隐私说明](PRIVACY.md)。

See the [changelog](CHANGELOG.md) for release details and the [privacy notice](PRIVACY.md) for local data, network destinations, authentication, and deletion behavior.

## 技术栈 / Technology

- Tauri 2：Windows 桌面壳与 Rust 命令桥接
- Vue 3 + TypeScript：界面与交互状态
- Rust：实例、加载器、下载、Java、启动、内容和维护核心

## 开发 / Development

要求 Windows 10/11、Node.js 24、Rust stable/MSVC 和 Microsoft Edge WebView2 Runtime。CI 使用 Windows Server 2025；锁文件固定依赖版本。

```powershell
cd app
npm.cmd ci
npm.cmd run tauri dev
```

构建与自动测试：

```powershell
npm.cmd test
npm.cmd run build
cargo test -p nacl-launcher-core --locked
cargo check -p nacl --locked
```

Windows CI 覆盖上述检查，另有公开内容和历史隐私检查。CI 不等于真实账号、通知、安装器或游戏运行验收。

生产构建：

```powershell
cd app
npm.cmd run release
```

发布构建会替换编译器记录的本机目录，并在打包前检查程序是否仍包含用户目录。完整构建默认把便携版、NSIS 和 MSI 写入 `app/target/privacy-artifacts/<version>/`。使用 `-NoBundle` 时，便携版单独写入同级的 `<version>-portable/`。各目录的 `SHA256SUMS.txt` 只列出本次构建的文件。

Release builds remap local compiler paths and check the executable for user-directory paths before packaging. Full builds write the portable executable and both installers to `app/target/privacy-artifacts/<version>/` by default. With `-NoBundle`, the portable executable goes into the sibling directory `<version>-portable/`. Each `SHA256SUMS.txt` lists only the files from that build.

## 声明 / Disclaimer

NaCL 是独立社区项目，不隶属于 Mojang Studios、Microsoft 或 Xbox，也未获得其批准或背书。Minecraft 名称及相关资产归各自权利人所有。

NaCL is an independent community project and is not affiliated with, approved by, or endorsed by Mojang Studios, Microsoft, or Xbox. Minecraft names and related assets belong to their respective owners.

项目代码当前未单独授予开源许可证。仓库内的第三方字体继续遵循其自身许可证；得意黑许可见 [`app/src/assets/fonts/OFL.txt`](app/src/assets/fonts/OFL.txt)。
