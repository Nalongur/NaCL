# Na Craft Launcher

NaCL 是面向 Windows 的 Minecraft Java Edition 启动器。当前阶段使用
Tauri 2、Vue 3、TypeScript 与 Rust。当前源码版本为 1.0.0，正在验收，尚未发布。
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
│        ├─ java.rs、java/ # Java 探测、选择和托管运行时
│        ├─ installer.rs、loaders.rs、downloader.rs # 安装、加载器与下载
│        ├─ launch.rs、auth.rs # 游戏启动与账号认证
│        ├─ content.rs、maintenance.rs # 模组、整合包和文件校验修复
│        ├─ logs.rs      # 本地日志索引与安全读取
│        └─ system.rs    # 诊断信息与 Windows 目录入口
├─ src/                  # Vue 界面
│  ├─ assets/            # 字体与品牌资源
│  ├─ components/        # 创建、设置和日志侧滑组件
│  ├─ modules/           # 账号、启动会话、安装任务、目录和设置状态
│  └─ styles/            # 主题变量与全局样式
├─ src-tauri/            # Tauri 桌面壳与前后端命令桥接
└─ Cargo.toml            # Rust workspace
```

构建产物默认进入 `app/target/` 和 `app/dist/`，不放入源码模块中。
本地隔离验证可显式设置 `CARGO_TARGET_DIR` 或发布脚本的产物目录参数。

## 设置何时生效

全局设置和下载策略自动保存。`src/modules/settings.ts` 仅提交相对上次确认值发生变化的字段。后端在写入锁内读取最新配置，合并并校验后原子保存，界面采用后端返回的完整设置。不同窗口修改不同字段时能保留双方的改动。同一字段以后一次成功保存为准，写入锁被占用时需重试。其他窗口不会实时同步。读取配置失败时暂停普通设置写入，避免默认值覆盖原文件。

- **外观**。保存后应用主题、密度和标题字体。动画速度同时控制页面切换与抽屉开合。关闭切换动画后，下载进度仍会更新。
- **窗口与启动**。标题栏关闭按钮和系统关闭请求由 `src-tauri/src/window_behavior.rs` 读取已保存的退出或最小化偏好。默认页面和上次选择的实例在下次打开时恢复。
- **更新和通知**。自动检查更新在启动时决定是否查询正式版。系统通知和失败后自动诊断分别控制 Windows 提醒和本地诊断摘要，保存后对后续事件生效。关闭两项后仍可在应用内查看错误和游戏日志，也可手动诊断。若未看到横幅，可在 Windows 通知中心查看是否收到提醒。

## Windows 用户数据

1.0.0 默认在可执行文件所在目录（下称 `<installation>`）存放游戏根目录与缓存，布局如下。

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
切换到离线档案不会退出 Microsoft 账号。下次启动时，若能读取已保存的 Microsoft 档案，启动器会优先选用该档案。
Microsoft 登录通过系统浏览器完成；刷新令牌使用 Windows 用户级 DPAPI 加密，
账号令牌不写入 `settings.json`。可以登记和切换多个游戏根目录；选择已有 `.minecraft`
时直接使用所选目录，不再追加一层 `.minecraft`。旧目录登记和自定义缓存保留，更改路径不会自动迁移旧数据。

0.5.0 的“实例目录”保存实例记录，实际游戏根在它下面的 `.minecraft`。即使记录目录本身也叫 `.minecraft`，升级仍按旧版的实际路径登记，避免对外层的同名版本执行操作。新添加的游戏目录不受此规则影响。

如果旧记录目录或旧游戏根正好等于新版默认游戏根，首次升级会直接启用旧游戏根，以免重复登记或隐藏实例。程序恰好安装在旧记录目录中且没有自定义缓存时，会继续使用旧版的 `%LOCALAPPDATA%\NaCL\cache`。

如果早期开发版已把旧记录目录和游戏根登记为同一路径，NaCL 会阻止启用该登记。可在恢复页切换到其他独立的可写目录。请先备份并核对内外两层的版本、存档与实例记录归属，避免直接合并或删除目录。

发现已有版本为只读操作；添加时选择游戏根目录或版本目录。外部版本删除和恢复只处理 NaCL 记录，
复制、自动修复及共享根目录导出受限。新实例默认简体中文，可在全局设置选择其他语言，已有语言不被覆盖；
已验证原版 1.10.2、1.21.1 与 Fabric 1.21.1 的中文标题界面，其他组合仍待验收。

添加已有版本时，NaCL 根据入口类、依赖和启动参数识别加载器。对于使用自定义名称的版本，NaCL 会沿继承关系查找基础版本。若基础配置的 `id` 含数字和点以外的字符，还会尝试读取客户端 JAR 内的 `version.json`。旧客户端缺少该文件时沿用基础配置的 `id`。添加前请核对识别出的游戏版本，并按原存档位置选择共享目录或独立版本目录。

添加已有版本时，NaCL 根据入口类、依赖和启动参数识别加载器。对于使用自定义名称的版本，NaCL 会沿继承关系查找基础版本。若基础配置的 `id` 含数字和点以外的字符，还会尝试读取客户端 JAR 内的 `version.json`。旧客户端缺少该文件时沿用基础配置的 `id`。添加前请核对识别出的游戏版本，并按原存档位置选择共享目录或独立版本目录。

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
cargo test -p nacl --lib --locked
npm.cmd run tauri dev
```

Windows CI 执行构建和自动测试，发布打包使用 `npm.cmd run release`。
完整构建在两种安装包均生成并读取成功后才更新 `target/privacy-artifacts/<version>/`。
`npm.cmd run release -- -NoBundle` 默认写入 `target/privacy-artifacts/<version>-portable/`。
核对成品时，以对应目录下的 `SHA256SUMS.txt` 为准。

需要验证安装器时，在 GitHub Actions 的 Windows build and test 中手动选择同一提交，分别运行一次 `msi` 和一次 `nsis`。默认选项 `skip`、普通推送和 PR 只执行基础检查。手动验收在 GitHub 托管的 Windows 临时运行器上本地打包，不上传产物。

每次运行只测一种安装器。脚本先核对 `SHA256SUMS.txt` 中便携版、NSIS 和 MSI 三项文件名与 SHA-256，再检查默认安装位置、卸载登记和版本，写入四份模拟玩家文件，移开启动程序后执行同版本重装，核对程序和样本哈希，并再次检查卸载登记。静默卸载后再次检查样本，并确认启动程序和卸载登记均已移除。

验收 1.0.0 时，脚本会保留上述样本，从本仓库的正式发行版下载同格式的 0.5.0 安装包，按脚本内固定的 SHA-256 校验后安装，再原地升级到 1.0.0。升级后的主程序必须与首次安装一致，卸载登记必须唯一且版本正确。安装旧版、升级和最终卸载后分别核对四份样本。这项检查不覆盖交互式向导、普通用户首次启动或真实游戏启动。请勿在日常系统运行安装验收脚本。

需要保留既有产物时，可从 `app/` 显式指定一个尚不存在的输出目录：

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/build-release.ps1 -ArtifactsDirectory target/review-artifacts
```

该参数拒绝已存在的目标、受保护目录和经过重解析点的路径；不改变默认产物位置，
也不跳过可执行文件路径隐私扫描。构建本身不会安装、发布产物或修改版本号。

自动检查不能替代真实账号、桌面交互和游戏运行验收。设置的实际生效语义与
默认 `.minecraft` 布局的各入口正在逐项核查；进度见[开发状态](../docs/DEVELOPMENT-STATUS.md)。
