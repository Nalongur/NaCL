# Na Craft Launcher

NaCL 是面向 Windows 的 Minecraft Java Edition 启动器。当前阶段使用
Tauri 2、Vue 3、TypeScript 与 Rust。当前版本为 0.5.0；1.0.0 仍在开发和验收中。
支持原版及 Fabric、Quilt、Forge、NeoForge 实例，具体版本组合仍需实际验证。

## 中断后继续下载

重启后重新发起相同安装。下载地址、文件标识、分片布局和服务端校验信息匹配时，下载器可以复用已完成的分片。主动取消会尝试清理临时文件。已有分片时切换单连接，请预留一份完整文件的额外空间。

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

构建产物默认进入 `app/target/` 和 `app/dist/`，不放入源码模块中。
本地隔离验证可显式设置 `CARGO_TARGET_DIR` 或发布脚本的产物目录参数。

## Windows 用户数据

开发版默认使用可执行文件所在目录（下称 `<installation>`）存放游戏根目录与缓存：

```text
<installation>/
├─ .minecraft/
│  ├─ .nacl/instances/<instance-id>/instance.json
│  ├─ assets/
│  ├─ libraries/
│  └─ versions/<version-name>/
└─ cache/                 # manifests、versions 和 downloads
```

设置、身份信息仍位于 `%APPDATA%\NaCL\config`；托管运行时与日志位于
`%LOCALAPPDATA%\NaCL`：

```text
NaCL/
├─ runtimes/
└─ logs/
```

离线档案包含用户名和据此生成的稳定 UUID，不包含密码或 Microsoft 令牌。
Microsoft 登录通过系统浏览器完成；刷新令牌使用 Windows 用户级 DPAPI 加密，
账号令牌不写入 `settings.json`。可以登记和切换多个游戏根目录；选择已有 `.minecraft`
时直接使用所选目录，不再追加一层 `.minecraft`。旧目录登记和自定义缓存保留，更改路径不会自动迁移旧数据。
发现已有版本为只读操作；添加时选择游戏根目录或版本目录。外部版本删除和恢复只处理 NaCL 记录，
复制、自动修复及共享根目录导出受限。新实例默认简体中文，可在全局设置选择其他语言，已有语言不被覆盖；
已验证原版 1.10.2、1.21.1 与 Fabric 1.21.1 的中文标题界面，其他组合仍待验收。

复制已安装的托管实例时，使用 `versions/<name>` 下的同名 JSON 和 JAR。副本更新配置中的版本编号，保留原有设置和客户端内容。旧布局实例仍使用缓存重建版本文件。

安装或补全托管实例时，若 `assets/indexes/<id>.json` 已存在且与本次清单中的 SHA-1 不同，NaCL 将新修订保存为 `<id>-nacl-<sha1>.json`，只修改本次生成的版本配置。其他实例继续使用原文件，资源对象仍按内容共享。已被旧版覆盖的历史索引不会自动还原。

Fabric 和 Quilt 的部分依赖在版本清单中没有 SHA-1。安装或补全时，NaCL 从依赖所在的 Maven 仓库读取对应的 `.sha1`，将校验值保存到实例版本配置中。无法取得有效摘要时，本次安装或补全会提示失败。旧实例可以在“文件”页执行一次“补全文件”，此后“开始校验”即可在本地核对这些依赖。
默认游戏根或缓存无法初始化时，独立恢复入口允许同时改选两个目录并重试，
保留原目录登记。配置损坏时禁止覆盖。已验证隔离写权限拒绝后的恢复、桌面文本输入与原生目录选择器。
真实受保护安装目录仍待验收。具体限制见[开发状态](../docs/DEVELOPMENT-STATUS.md)。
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
需要保留既有产物时，可从 `app/` 显式指定一个尚不存在的输出目录：

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/build-release.ps1 -ArtifactsDirectory target/review-artifacts
```

该参数拒绝已存在的目标、受保护目录和经过重解析点的路径；不改变默认产物位置，
也不跳过可执行文件路径隐私扫描。构建本身不会安装、发布产物或修改版本号。

自动检查不能替代真实账号、桌面交互和游戏运行验收。设置的实际生效语义与
默认 `.minecraft` 布局的各入口正在逐项核查；进度见[开发状态](../docs/DEVELOPMENT-STATUS.md)。
