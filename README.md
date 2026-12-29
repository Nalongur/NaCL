<div align="center">
  <img src="app/src-tauri/icons/128x128@2x.png" width="88" height="88" alt="NaCL">
  <h1>Na Craft Launcher</h1>
  <p>在 Windows 上安装 Minecraft Java 版，管理多个游戏目录，按实例切换模组和运行环境。</p>
  <p>A Windows launcher for Minecraft Java Edition with separate game profiles, mod management and Java settings.</p>
  <p>
    <a href="https://github.com/Nalongur/NaCL/releases/latest"><strong>下载最新版 · Latest release</strong></a> ·
    <a href="#english">English</a> ·
    <a href="CHANGELOG.md">更新日志</a> ·
    <a href="PRIVACY.md">隐私说明</a> ·
    <a href="app/README.md">开发文档</a>
  </p>
</div>

## 下载 NaCL 1.0.0

适用于 **Windows 10 / 11 x64**，需要 Microsoft Edge WebView2 Runtime。下面三个文件选一个即可。

| 下载 | 适用场景 | 大小 |
| --- | --- | ---: |
| **[EXE 安装版](https://github.com/Nalongur/NaCL/releases/download/v1.0.0/NaCL_1.0.0_windows-x64-setup.exe)** | 首次使用推荐。默认安装到当前用户目录 | 5.36 MiB |
| [便携版](https://github.com/Nalongur/NaCL/releases/download/v1.0.0/NaCL_1.0.0_windows-x64-portable.exe) | 无需安装。先把程序放进一个有写入权限的独立文件夹，再运行 | 19.16 MiB |
| [MSI 安装版](https://github.com/Nalongur/NaCL/releases/download/v1.0.0/NaCL_1.0.0_windows-x64.msi) | 通过 Windows Installer 安装或部署，默认安装到 `Program Files` | 7.27 MiB |

[发布说明](https://github.com/Nalongur/NaCL/releases/tag/v1.0.0) · [SHA-256 校验清单](https://github.com/Nalongur/NaCL/releases/download/v1.0.0/SHA256SUMS.txt) · [历史版本](https://github.com/Nalongur/NaCL/releases)

安装包和便携版尚未进行代码签名，Windows 可能显示 SmartScreen 提示。请从本仓库下载并核对校验值。GitHub 自动生成的 **Source code** 压缩包只含源码。

<details>
<summary>如何核对下载文件？</summary>

在下载目录打开 PowerShell，运行下面的命令。使用便携版或 MSI 时，将文件名替换为下载的文件名。

```powershell
Get-FileHash -Algorithm SHA256 -LiteralPath .\NaCL_1.0.0_windows-x64-setup.exe
```

在 `SHA256SUMS.txt` 中找到同名文件，核对全部 64 位十六进制字符。大小写不影响结果。如果不一致，请勿运行该文件。

</details>

## 第一次启动

1. **选择身份。** 在首页通过系统浏览器登录 Microsoft，或创建本机离线档案。离线档案不验证游戏所有权，无法代替需要正版认证的登录。
2. **选择游戏。** 全新安装时点击「添加实例」，选择 Minecraft 版本及加载器。支持原版、Fabric、Quilt、Forge 和 NeoForge。已有游戏目录可直接按下文添加。
3. **确认 Java。** 在「全局设置 → Java」中选择本机 Java，或开启「管理独立运行环境」让 NaCL 下载兼容的 Eclipse Temurin。内存、窗口大小和 JVM 参数可按实例设置。
4. **启动。** 回到首页，确认选中的实例和玩家名，再点击启动。需要排查问题时，从错误提示进入对应的启动器日志或游戏日志。

### 已有 PCL 或其他启动器的游戏目录

在「全局设置 → 存储与维护 → 添加游戏目录」中，选中包含 `versions`、`assets` 和 `libraries` 的 **`.minecraft` 文件夹本身**。NaCL 直接使用它，不会再追加一层 `.minecraft`。

在「已有游戏版本」中核对识别结果。原存档在 `.minecraft/saves` 时选择共享游戏根，在 `.minecraft/versions/<版本名>/saves` 时选择对应的独立版本目录。选错目录时请先核对存档位置，避免把空列表误认为存档丢失。

发现版本时只读取文件。移除外部实例只移除 NaCL 的登记。安装模组、管理内容或启动游戏仍可能改动所选目录，请提前备份重要存档。

### 从 0.5.0 升级

关闭游戏和启动器，备份重要存档后，**手动下载与原来相同格式的安装包**进行升级。便携版请保留原来的程序目录。若升级后列表为空，先到「存储与维护 → 当前游戏目录」切回旧游戏根。

已有 0.5.0 存储配置会保留原有路径映射。若旧记录目录本身也叫 `.minecraft`，实际游戏文件可能在内层的 `.minecraft` 中。遇到目录归属不明确的提示，请先备份并核对两层目录，避免直接合并或删除。详见[旧版路径与恢复说明](app/README.md#windows-用户数据)。

## 管理实例与下载

| 想做什么 | 在哪里操作 |
| --- | --- |
| 给不同存档搭配不同的模组 | 在「实例」中创建、复制或配置独立实例。托管实例可移入回收区并恢复 |
| 安装模组或整合包 | 在「下载 → 社区内容」中选择目标实例，搜索 Modrinth，也可导入本地文件和 `.mrpack` |
| 排查缺失依赖和损坏文件 | 查看兼容性提示，在实例的「文件」页校验并补全受管文件 |
| 控制下载速度 | 在「下载 → 下载策略」设置连接数、重试和限速，在安装队列查看整批进度 |
| 更改新实例的语言 | 在全局设置修改默认游戏语言。默认简体中文，已有语言设置会保留 |

下载意外中断后，重新发起相同安装可复用匹配的已完成分片。主动取消会尝试清除临时进度。安装期间可以继续选择其他实例。

## 当前边界 / Current boundaries

- 新安装默认将 `.minecraft` 和 `cache` 放在程序旁边。若 Windows 拒绝写入，请在恢复页**同时选择可写的游戏根和缓存目录**。切换目录不会自动搬移文件。便携版仍会把配置、账号信息及日志写入 Windows 用户数据目录。
- 托管内容被其他工具修改后，NaCL 会在更新或移除前提示。请先将要保留的文件移出游戏目录，再移除旧条目，必要时重新导入。停用的文件在游戏目录的 `.nacl/disabled` 下。
- 外部实例的复制、自动修复和共享根目录导出受限。旧布局的托管实例可能需要先迁移，复制时仍可能依赖原缓存。
- 1.0.0 已在 Windows 上验证 Minecraft 1.21.1 原版与 Fabric 0.20.1 进入中文主菜单。其他游戏、Java、显卡和整合包组合的兼容性各有差异。参见[验证记录与已知限制](docs/DEVELOPMENT-STATUS.md)。

## English

**Windows 10 / 11 x64** with Microsoft Edge WebView2 Runtime. Choose [EXE setup](https://github.com/Nalongur/NaCL/releases/download/v1.0.0/NaCL_1.0.0_windows-x64-setup.exe) for a per-user install, [portable](https://github.com/Nalongur/NaCL/releases/download/v1.0.0/NaCL_1.0.0_windows-x64-portable.exe) to run from a writable folder, or [MSI](https://github.com/Nalongur/NaCL/releases/download/v1.0.0/NaCL_1.0.0_windows-x64.msi) for Windows Installer deployments. Binaries are unsigned. Check your download against [SHA256SUMS.txt](https://github.com/Nalongur/NaCL/releases/download/v1.0.0/SHA256SUMS.txt) before running it.

1. Sign in through your system browser with Microsoft or create a local offline profile. Offline profiles cannot authenticate with online services.
2. Create a vanilla, Fabric, Quilt, Forge or NeoForge instance. For an existing PCL installation, add the `.minecraft` folder itself and choose the shared root or the individual version folder according to where your saves live.
3. Select a compatible Java installation or enable managed runtimes. Confirm the instance and player on the home page, then launch.

Manage Modrinth content and local `.mrpack` files, check mod dependencies, repair managed files and set download speed and connection limits. Restarting the same install can reuse matching segments after an interruption.

**Upgrading from 0.5.0** requires a manual download. Back up your saves, close the game and launcher, and use the same installer format. Keep portable builds in the original folder. If profiles are missing, select the previous game root in storage settings. Switching roots leaves files in place. If Windows blocks writes, choose both a writable game root and a writable cache folder on the recovery screen.

[Release notes](https://github.com/Nalongur/NaCL/releases/tag/v1.0.0) · [Changelog](CHANGELOG.md) · [Privacy notice](PRIVACY.md)

## 开发 / Development

NaCL 使用 Tauri 2、Vue 3、TypeScript 和 Rust。开发环境需要 Windows、Node.js 24、Rust stable/MSVC 和 WebView2。普通用户直接下载上方成品即可。

```powershell
cd app
npm.cmd ci
npm.cmd run tauri dev
```

测试、生产构建与安装验收见 [app/README.md](app/README.md#开发与验证)。`npm.cmd run release` 会检查本机路径并生成 Windows x64 三件套及校验清单。提交前请阅读[公开内容检查](PUBLIC_CONTENT.md)。

## 声明 / Disclaimer

NaCL 是独立社区项目，未经 Mojang 或 Microsoft 批准，与二者均无关联。Minecraft 名称及相关资产归各自权利人所有。

**NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.**

项目代码目前未单独授予开源许可证。第三方字体遵循各自许可证，详见[得意黑许可](app/src/assets/fonts/OFL.txt)。
