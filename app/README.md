# Na Craft Launcher

NaCL 是面向 Windows 的 Minecraft Java Edition 启动器。当前阶段使用
Tauri 2、Vue 3、TypeScript 与 Rust。当前版本为 0.5.0；1.0.0 仍在开发和验收中。
支持原版及 Fabric、Quilt、Forge、NeoForge 实例，具体版本组合仍需实际验证。

## 源码目录

```text
app/
├─ crates/
│  └─ launcher-core/     # 与界面无关的启动器核心逻辑和数据模型
│     ├─ examples/       # 可独立运行的核心功能示例
│     └─ src/
│        ├─ data.rs      # 用户目录、全局设置与持久化
│        ├─ instance.rs  # 实例配置模型与路径
│        ├─ java.rs      # 本机 Java 检测
│        ├─ logs.rs      # 本地日志索引与安全读取
│        └─ system.rs    # 诊断信息与 Windows 目录入口
├─ src/                  # Vue 界面
│  ├─ assets/            # 字体与品牌资源
│  ├─ components/        # 创建、设置和日志侧滑组件
│  └─ styles/            # 主题变量与全局样式
├─ src-tauri/            # Tauri 桌面壳与前后端命令桥接
└─ Cargo.toml            # Rust workspace
```

构建产物统一进入 `app/target/` 和 `app/dist/`，不放入源码模块中。

## Windows 用户数据

需要随用户设置保留、适合备份的数据位于 `%APPDATA%\NaCL`：

```text
NaCL/
├─ config/
│  ├─ settings.json
│  ├─ download-settings.json
│  └─ offline-profile.json
└─ instances/
   ├─ <instance-id>/instance.json
   └─ .minecraft/
      ├─ assets/
      ├─ libraries/
      └─ versions/<version-name>/
```

可重新下载或自动生成的数据位于 `%LOCALAPPDATA%\NaCL`：

```text
NaCL/
├─ cache/
│  ├─ manifests/
│  ├─ versions/
│  └─ downloads/
├─ runtimes/
└─ logs/
```

离线档案包含用户名和据此生成的稳定 UUID，不包含密码或 Microsoft 令牌。
Microsoft 登录通过系统浏览器完成；刷新令牌使用 Windows 用户级 DPAPI 加密，
账号令牌不写入 `settings.json`。数据目录可在设置中更改；更改路径不会自动迁移旧数据。
具体数据与联网说明见[隐私说明](../PRIVACY.md)。

## 开发与验证

在 Windows 上安装 Node.js 24、Rust stable/MSVC 与 WebView2 Runtime，然后在本目录执行：

```powershell
npm.cmd ci
npm.cmd test
npm.cmd run build
cargo test -p nacl-launcher-core --locked
cargo check -p nacl --locked
npm.cmd run tauri dev
```

Windows CI 执行构建和自动测试，发布打包使用 `npm.cmd run release`。
自动检查不能替代真实账号、桌面交互和游戏运行验收。设置的实际生效语义与
默认 `.minecraft` 布局的各入口正在逐项核查；进度见[开发状态](../docs/DEVELOPMENT-STATUS.md)。
