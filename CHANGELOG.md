# 更新日志 / Changelog

本项目遵循[语义化版本](https://semver.org/lang/zh-CN/)。

This project follows [Semantic Versioning](https://semver.org/).

## [1.0.0](https://github.com/Nalongur/NaCL/releases/tag/v1.0.0) - 2026-12-29

从 0.5.0 升级前，请备份存档并关闭游戏与启动器。手动下载与原安装方式相同的版本，便携版请保留原程序目录。详见[升级说明](README.md#从-050-升级)。

To upgrade from 0.5.0, back up your saves, close the game and launcher, then download the same installer format manually. Keep portable builds in their original folder.

- 升级旧版存储配置时沿用托管实例原有的游戏根，避免回收同名的外层版本。无法确认归属的旧登记会提示切换目录。
- 帮助页和复制的诊断信息显示当前共享缓存目录。诊断尚未就绪时，“关于”页使用应用包版本。
- Upgrades preserve the original game root for managed instances and protect same-named versions in an outer directory. Ambiguous legacy registrations require choosing another directory.
- Help and copied diagnostics show the active cache directory. About uses the package version while diagnostics are unavailable.

- 普通版本安装在创建实例前再次检查暂停和取消请求。即使最后一个资源已校验完毕，此时收到的取消也会保留原来的实例选择。
- Version installs check for pause and cancellation again before creating an instance. A cancellation received at this point leaves the previous selection intact.

- 版本或整合包安装完成时，如果当前选中的实例或启动器记住的实例与安装开始时不同，会保留当前选择和页面，并关闭对应的安装详情。
- 启动器后台进程仍在运行时，重新加载界面后，安装队列会补上漏掉的进度更新。连续任务交接时会刷新实例列表，前一项的迟到进度不会覆盖新任务。
- 关闭“管理独立运行环境”后，首页和实例页缺少兼容 Java 时会引导你前往 Java 设置，手动选择 Java 或启用下载。
- 修复切换游戏目录期间右键启动实例可能误启动其他实例的问题。
- 实例恢复后再次移入回收区，先前的彻底删除确认会失效。旧窗口会刷新回收区，需重新核对并确认才能删除。
- 新建、复制和迁移实例时会避开回收区保留的版本目录，避免同名实例占用原实例的恢复位置。版本目录与实例名称不同时，侧栏、回收区和删除确认框会显示目录名。
- 旧窗口保存离线档案或退出 Microsoft 账号前会核对当前玩家，避免覆盖或删除另一窗口刚切换到的档案。退出确认框会显示对应的玩家名。
- 游戏启动前会核对所选玩家 ID。其他窗口切换账号或修改离线档案后，旧窗口会提示重新打开启动器确认账号，避免用另一名玩家的身份启动。
- 修复“修改离线档案”无法打开编辑框的问题。从实例页创建离线档案时会转到首页表单。取消创建会保留当前登录身份，保存成功后才切换到新档案。
- 启动时不再等待全目录容量统计和已有游戏版本扫描。进入“存储与维护”时再识别版本，容量统计在后台运行。
- 修复部分外部实例把带空格的自定义名称当作游戏版本、导致添加失败的问题。客户端提供版本信息时可从 JAR 中读取。
- 添加外部版本时，名称里的加载器字样不再干扰识别。修复带有 `:universal` 等分类标记的 Forge 版本无法添加的问题，并读取 NeoForge 启动参数中声明的版本号。
- 修复版本清单和附加游戏参数重复指定窗口尺寸时，游戏可能退回默认尺寸的问题。宽度和高度分别采用最后指定的值。带引号的 Windows 路径也会保留普通反斜杠。
- 多个窗口编辑同一实例时，保存只会更新本次修改的字段。另一窗口保存的内存、窗口尺寸和启动参数会保留。合并后的内存范围无效时，原文件保持不变。
- 修复切换主页面时旧页面可能提前消失的问题。切换会等待页面自身的淡出和位移动画结束，页面内的进度动画不影响导航。
- 文件校验会报告损坏或无法解析的资源索引，避免跳过资源文件后误报全部通过。无法读取文件信息时也会和文件缺失区分开。
- 多个资源名称指向同一文件时，安装器只下载和校验一次，避免并发写入同一个临时文件。进度按实际文件数统计。
- 安装队列和详情现在显示整批下载的合计速度与连接数。命中缓存时，其他文件仍在进行的下载会继续显示。分片和流式下载同时进行时会标明两种方式。
- 批量安装时，正在下载的文件共享速度上限。已缓存或已完成的文件不再占用带宽配额。
- 游戏、Java 运行时和社区文件下载现在共用设置中的超时时间。修复社区文件连接成功后仍按固定时长等待响应、Java 下载忽略超时设置的问题。
- 修复多个窗口分别修改全局设置或下载策略时，后保存的窗口把其他选项恢复为旧值的问题。
- 启用、禁用、移除和更新托管内容前，按清单中的 SHA-512 或 SHA-1 核对现有文件。若玩家或其他启动器已替换文件，NaCL 会保留它并提示处理方式。
- 单项和批量更新会重新核对已装版本和界面提示的目标版本。其他窗口已移除或更新内容时，旧窗口会刷新列表并提示重新检查，避免误装。
- 修复旧清单中本地内容编号重复时可能移除错误文件的问题。本地导入会检查同类托管文件是否重名或内容相同，包括已停用的文件。不同存档仍可独立导入同一数据包。
- 切换当前实例后，社区内容页会更新安装目标。仅刷新列表时保留手动选择。旧布局实例可从下载页前往迁移，整合包安装入口仍然可用。
- 首页为旧布局实例提供迁移入口，避免误提示启动或重装。实例概览中的“文件状态”可直接进入文件维护页。
- 修复旧实例迁移时反复提示“请先迁移旧实例”的问题。迁移和回退期间阻止其他 NaCL 进程同时安装或修复。
- 导出前检查存档占用，跳过大小写不同的日志目录、世界会话锁和启动器任务锁。复制和切换布局时也不再带入临时运行库及任务锁。
- 共用同一游戏目录的实例在运行游戏或修改内容时会互相排斥，避免另一个启动器窗口同时启动游戏或改写资源包、模组等文件。
- 安装和补全 Forge、NeoForge 时，直接读取安装器声明的目标配置，避免误选版本号前缀相同的缓存。
- Forge 按版本号排序，修复部分旧版游戏默认选择最早构建的问题。NeoForge 区分 Minecraft 26 系列的补丁版本，排除面向游戏快照和预发布版的构建，仅推荐稳定版。
- 修复侧滑面板关闭时动画提前中断的问题，面板和遮罩统一跟随动画速度设置。
- 已启用的 Modrinth 模组要求特定前置版本时，内容页会标出与已启用前置的版本冲突。
- 更新或重装已禁用的模组时，新补装的依赖也保持禁用。重新启用时自动恢复缺失的内容目录。
- 内容更新按发布时间推荐，避免将较旧的正式版推荐给测试版用户。批量更新跳过未关联文件，筛选无结果时显示对应提示。
- 批量操作仅选择当前可见的托管文件，部分操作失败后刷新各项的实际状态。
- 整合包内的模组显示自身名称和版本，资源包不再误用整合包版本。兼容 Fabric 模组描述中的直接换行，已安装实例无需重装。
- 切换整合包时清除上一项目的版本，避免网络中断后装错包。版本选项显示适用的 Minecraft 版本，缺少可安装文件时给出提示。
- 整合包下载显示实时速度、连接数和缓存命中，同一阶段累计各文件的下载量。分片写入后先更新进度再等待限速。
- 整合包下载、校验和解压完成后再创建实例。中途取消或失败后重试可复用已校验文件，安装成功后自动清理临时副本。
- 修复整合包将仅供服务器使用的文件登记为已安装内容的问题。同一次内容或整合包安装共用下载客户端。
- 安装中刷新启动器窗口后，队列保留任务名称和最近一次下载进度。
- Fabric 和 Quilt 按版本号排序，优先推荐最新稳定版，保留测试版供手动选择。
- 队列显示版本清单和资源索引已下载的字节数。安装面板和队列共用进度与速度显示，文件大小和导出报告统一使用 KiB、MiB。
- 安装或补全 Fabric、Quilt 时，从 Maven 仓库获取清单缺失的依赖摘要，供下载和后续本地校验使用。复用下载缓存前核对标称大小。
- 安装或补全托管实例时，若同编号的资源索引已有不同修订，新修订单独保存，保留其他实例正在使用的索引。
- 重新校验或确认补全后清除旧报告，避免失败时仍显示上次成功的提示。取消确认时保留原报告。
- 版本配置出现无效 UTF-8 编码时，文件校验会列出损坏项，托管实例可继续补全。外部版本的报告不再将文件标为可自动修复。
- 已安装的托管版本可直接使用版本目录中的配置和客户端创建副本，清空下载缓存后仍可复制。
- 游戏运行时，其他新版 NaCL 窗口会拒绝重复启动或修改同一实例。复制、迁移时会检查存档占用并跳过世界的 `session.lock` 文件。
- 在另一窗口切换游戏目录后，旧窗口会拒绝对同编号实例的删除、启动、内容修改和文件维护请求。重新打开启动器并核对目录后再操作。
- 复制实例后切换主题或保存偏好，不再把上次选择改回原实例。关闭实例记忆并重新开启时，已清除的选择不会被旧设置恢复。
- 安装进度监听延迟时，启动器仍可读取配置并检查游戏退出状态。
- 新断点只保存下载地址摘要。恢复旧断点时迁移地址，检查分片总长度与资源标识，下载器的 HTTP 状态错误不再显示完整地址。
- 切换目录后忽略旧版本清单响应。手动刷新失败时保留已有列表和搜索条件。
- 分片下载中途切换单连接时保留旧进度。回退传输被强制中断后，重新发起同一安装仍可复用匹配的分片。
- 安装队列按任务处理进度和控制操作，避免重复提交和旧取消请求影响下一次安装。整合包安装可从队列暂停和继续。
- 版本清单缓存损坏时自动重取。刷新响应无效时保留可用的本地清单。
- Restoring and recycling an instance invalidates earlier permanent deletion confirmations. The launcher refreshes the recycle list and requires a new confirmation.
- Creating, copying or migrating an instance now leaves recycled instances' version directories available for restoration. When a directory differs from the instance name, the sidebar, recycle area and deletion prompts show it.
- Saving an offline profile and signing out of Microsoft now check the selected player to avoid overwriting or removing a different profile from another window. The sign-out prompt includes the player name.
- Launch now checks the selected player ID. If another window changes the account or offline profile, reopen the launcher to confirm the player before starting the game.
- Editing an existing offline profile now opens the form. Creating one from the instance page takes you to the form on the home page. Your current account stays selected until you save the new profile.
- Startup no longer waits for directory sizes or game profile discovery. Storage usage is calculated in the background, and opening storage settings triggers profile discovery.
- Fixed imports of renamed profiles with spaces in their IDs by reading the Minecraft version from the client JAR when available.
- External profiles now use loader metadata instead of matching loader names in profile IDs. Forge profiles with Maven classifiers such as `:universal` can be imported, and NeoForge versions are read from game arguments when declared.
- Custom game arguments can override width and height independently without duplicating the version's resolution options. Quoted Windows paths retain literal backslashes.
- Saving instance settings now preserves unrelated changes made in other windows. If the combined memory range is invalid, the file stays unchanged.
- Page navigation now waits for the outgoing page's fade and slide to finish without waiting for progress animations inside the page.
- File checks now report unreadable or malformed asset indexes instead of silently skipping the assets. They also distinguish missing files from errors reading file metadata.
- The installer downloads and verifies each shared asset once, preventing concurrent writes to the same temporary file. Progress counts distinct asset files.
- Installation details and the queue now show batch-wide speed and connection counts. A cache hit no longer hides active transfers, and mixed streaming and segmented downloads are labeled together.
- Active files in an installation batch now share the speed limit. Cached and completed files no longer reserve bandwidth.
- Game, Java runtime and community file downloads now use the configured timeout, including when waiting for a response after connecting.
- Saving preferences or download settings in one window now preserves unrelated edits made in another window.
- Before enabling, disabling, removing or updating managed content, NaCL checks the existing file against its recorded SHA-512 or SHA-1 when available. Modified files stay in place.
- Single and batch updates recheck the installed and offered versions. If another window removed or updated an item, the old window refreshes the list and asks you to check again.
- Fix removal of the wrong file when older local imports share an ID. Local imports now detect matching managed filenames and identical files within the same content type and world, including disabled entries.
- Community downloads now follow the active instance when it changes and keep a manually selected target during list refreshes. Legacy instances offer a migration shortcut while modpack installation stays available.
- Guide legacy instances to migration from the home screen instead of prompting a launch or reinstall. File status in the instance overview now opens the maintenance tab directly.
- Fix a migration prompt that prevented legacy instances from migrating. Other NaCL processes cannot install or repair files in the same game or cache directory during migration or rollback.
- Check for busy worlds before exporting. Exclude logs regardless of directory name casing, world session locks and launcher task locks from archives. Skip extracted native libraries and task locks when copying instances or changing layouts.
- Instances that share a game directory now prevent other NaCL windows from launching a second game or modifying content in that directory while a game or content task is active.
- Read the exact profile declared by the Forge or NeoForge installer during installation and repair to avoid picking a cached version with the same prefix.
- Sort Forge builds numerically and match NeoForge to the exact Minecraft 26.x patch. Exclude builds for game snapshots and pre-releases from release lists and recommend only stable builds.
- Let drawers finish sliding closed before removal and apply the selected animation speed to both the drawer and its backdrop.
- Flag mismatched Modrinth version pins between enabled mods and their enabled dependencies in the content panel.
- Keep newly installed dependencies disabled when updating or reinstalling a disabled mod. Recreate missing content directories when enabling files.
- Compare publication dates to avoid recommending older releases to beta users. Skip unlinked files in batch updates and distinguish empty filter results from empty instances.
- Limit batch selection to visible managed files and refresh their status after partial failures.
- Show individual mod names and versions in existing and new modpacks. Read Fabric descriptions with literal line breaks and stop labeling resource packs with the modpack release.
- Clear the previous modpack selection if loading another project fails. Show supported Minecraft versions and explain when no installable archive is available.
- Show live modpack download progress, speed and cache hits. Count bytes across files in the current stage and report segment writes before rate limiting.
- Prepare modpack downloads and overrides before creating the instance. Reuse verified temporary files on retry and remove them after a successful installation.
- Exclude server-only modpack files from the installed content list. Reuse one download client per content or modpack installation.
- Restore the task name and latest download progress when reloading the launcher window during installation.
- Recommend the newest stable Fabric or Quilt loader even when the catalog arrives out of order. Keep preview builds selectable.
- Report downloaded bytes for version metadata and asset indexes. The install panel, queue and export report use consistent binary units.
- Use Maven checksums for Fabric and Quilt dependencies missing SHA-1 in the loader profile. Check declared file sizes before reusing cached downloads.
- Keep different revisions of the same asset index in separate files when installing or repairing managed instances. Existing profiles retain their original index.
- Clear outdated file checks and repair results on retry. Cancelling the confirmation keeps the previous report.
- Report invalid UTF-8 in managed version metadata so repair can proceed. Mark issues in external versions as requiring the original launcher.
- Duplicate installed managed versions using their local profile and client files, even when the download cache is empty.
- Prevent a second updated NaCL window from launching or modifying the same instance during gameplay. Check for locked worlds and omit world `session.lock` files when copying or migrating.
- Reject stale instance, launch, content and maintenance requests after another window switches game directories. Reopen the launcher to confirm the active directory.
- Preserve the selected copy when saving preferences after duplicating an instance. Re-enabling instance memory no longer restores an ID from a stale settings form.
- Keep loading settings and checking game exits while installation progress registration is pending.
- Store a URL digest in new checkpoints, migrate matching legacy checkpoints and check segment totals and resource validators. HTTP status errors in the downloader omit URL paths and queries.
- Ignore stale catalog responses after storage changes. Keep existing versions and search filters available when refresh fails.
- Preserve completed segments while falling back to one connection. Restarting the same install can reuse matching segments after an interrupted fallback.
- Installation controls and progress are scoped to each task. Modpack installs can be paused and resumed from the queue.
- Retry corrupt version catalogs and keep the last valid cache when a refresh returns invalid data.
- 预检或确认期间切换实例会取消原启动请求。最近启动记录保留实际启动的实例名，退出事件监听不可用时继续查询进程结果。
- Switching instances during preflight or confirmation cancels the pending launch. Recent activity keeps the launched instance name, and exit polling stays active if event registration fails.
- 清单路径异常或实例私有内容目录被联接到其他位置时，停止相关读写并报告错误。
- Stop affected operations when the content manifest path is invalid or private content directories are redirected.
- 安装或更新社区内容前检查已禁用的前置、指定版本冲突和循环依赖。保留新安装内容明确指定的前置版本，避免单独更新前置时破坏已有组合。
- Check for disabled requirements, version conflicts and dependency cycles before installing community content. Remember explicit dependency pins to guard against incompatible updates.
- 批量更新仅检查勾选的托管项目，全部成功后统一刷新实例内容。
- Batch updates check only selected managed items and refresh the content list once after success.
- 修复读取账号时点击离线启动可能打开 Microsoft 登录的问题。启用、禁用、移除和更新内容时，清单保存失败会尝试还原原文件。更新已禁用的 Mod 会保留禁用状态。
- Fixed a startup race that could open Microsoft sign-in from the offline launch button. Content changes now attempt to restore the original file if saving the manifest fails. Disabled mods stay disabled after an update.

- 文件检查覆盖 NeoForge 的额外运行库。修复现有实例时不再创建临时实例或增加回收站记录。安装期间可取消 Java 探测，并限制单次探测等待时间。
- File checks now include extra NeoForge runtime libraries. Repairs no longer create temporary instances or recycle bin entries. Java detection during installation supports cancellation and a per-process timeout.
- 修复 Forge 和 NeoForge 安装中断后复用损坏客户端、启动时缺少依赖的问题。安装、启动与文件检查统一按当前 Windows 架构选择原生库。
- 快速切换加载器、社区项目或实例时忽略旧请求结果。优化大日志读取和批量启停、移除内容时的重复扫描。
- Fixed interrupted client recovery and missing runtime libraries for Forge and NeoForge. Installation, launch and file checks now agree on Windows native libraries.
- Prevented late responses from overwriting newer loader and content selections. Bounded log reads and reduced repeated scans during batch enable, disable and removal.
- 新安装默认在可执行文件旁使用 `.minecraft` 与 `cache`，支持登记和切换多个游戏根目录，保留旧目录记录与自定义缓存，不自动迁移数据。
- 增加只读发现和添加已有 PCL 版本；外部记录的删除与恢复不移动游戏文件，复制、自动修复及共享根目录导出受限。
- 新实例默认语言为简体中文，可选择其他语言；已有语言保留，按资源索引或已知版本处理语言代码大小写。已在原版 1.10.2、原版及 Fabric 1.21.1 的真实标题界面验证中文。修复同一层的不同平台依赖相互覆盖导致 1.10.2 无法启动的问题。
- New installations default to `.minecraft` and `cache` beside the executable. You can switch between registered game roots and keep previous paths without moving data. Existing PCL versions can be registered with a choice of game directory. Some operations on external instances are restricted to protect game files.
- New instances default to Simplified Chinese and preserve existing language preferences. Language-code casing follows the asset index or known release version. Chinese title screens were verified on vanilla 1.10.2 and on vanilla and Fabric 1.21.1. Platform-specific libraries declared in the same profile now coexist, fixing a startup failure on 1.10.2.
- 修复 Windows 扩展路径传入 Java classpath 和 JNA 路径参数造成的类加载与本地库加载失败；文件系统路径校验保持原有边界。
- Fixed Java class and JNA native-library loading when Windows extended paths reach Java arguments, while retaining filesystem path validation.
- 接通正式版本更新提示、系统通知、失败后的本地诊断和启动器日志维护；遵循对应的设置开关。
- 修复自动 Java 检测门控、首选路径反馈、窗口尺寸与 Windows 最大化处理；下载重试、连接超时与并发限速采用实际下载策略。
- 拆分账号、设置保存与事件生命周期逻辑；设置保存失败保留原生效值并反馈错误。
- Windows 持续集成覆盖前端、核心和桌面测试。MSI 和 EXE 均通过新装、重装、从 0.5.0 原地升级及卸载验收，四份模拟玩家文件的摘要保持不变。
- Connected stable-release notices, system notifications, local failure diagnostics and launcher-log maintenance to their settings.
- Fixed Java discovery gating, preferred-path errors, display parameters and download-policy consumers; extracted account, persistence and event lifecycle modules and added Windows CI.
- Both Windows installers passed clean installation, reinstallation, in-place upgrade from 0.5.0 and removal checks. All four sample player files retained their original hashes.
- 默认目录无法写入时，可在启动恢复页同时改选游戏根和缓存。已有登记会保留，损坏的配置不会被覆盖。详见[开发状态](docs/DEVELOPMENT-STATUS.md)。
- If the default directories are unwritable, the recovery screen lets you choose a game root and cache together. It preserves registered directories and protects malformed configuration. See the [development status](docs/DEVELOPMENT-STATUS.md).

## [0.5.0] - 2026-11-13

- 新实例采用 PCL 可识别的 `.minecraft` 布局。现有实例支持手动迁移和回退，回退会带回最新存档和内容状态。
- 实例右键菜单支持启动、设置、打开游戏目录和复制。文本框右键只保留常用编辑命令。
- 实例 ZIP 导出排除 PCL 本地配置和版本启动文件。
- New instances use a PCL-compatible `.minecraft` layout. Existing instances can be migrated manually and rolled back with current saves and content state.
- Added instance context actions and trimmed text-field context menus to editing commands.
- Instance ZIP exports omit local PCL settings and version launch files.

## [0.4.1] - 2026-09-26

NaCL 0.4.1 改进实例删除的可恢复性、安全策略和下载界面的可用性。

NaCL 0.4.1 improves recoverable instance deletion, production WebView security, and download UI usability.

- 为生产版 WebView 配置内容安全策略，限制脚本、连接和图片来源。
- 删除实例时先将实例与存档移入当前实例目录的 `.deleted` 回收区；支持恢复和手动彻底删除。
- 将回收区入口移至实例导航栏，并为版本安装面板增加可滚动内容区和固定操作按钮。
- Added a production WebView content security policy and recoverable instance deletion with restore and permanent removal controls.
- Moved the recycle area into instance navigation and made the version-install drawer scrollable with visible actions.

## [0.4.0] - 2026-08-04

NaCL 0.4.0 将模组加载器、社区内容与 Modrinth 整合包三阶段合并为首个模组支持版本，继续保留现有 NaCL 实例、下载队列和右侧抽屉交互。

NaCL 0.4.0 combines loader installation, community content management, and Modrinth modpack installation into the first mod-capable release while retaining NaCL's existing instance, queue, and drawer interactions.

### 新增 / Added

- 支持 Fabric、Quilt、Forge 与 NeoForge 版本目录、安装配置和独立实例启动元数据。
- 在实例“模组与资源”页搜索、安装、更新、启停和可恢复移除 Mod、资源包与光影包，并支持本地文件导入。
- 增加批量更新、批量启停与批量移除；读取 Fabric、Quilt、Forge 和 NeoForge 本地 Mod 元数据，并诊断重复 ID、缺少前置与加载器不匹配。
- 数据包按具体 Minecraft 存档搜索、安装、导入和管理，避免写入无效的实例全局目录。
- 实例“文件”页新增大小/SHA-1 校验与补全、最近崩溃日志本地分析，以及排除日志和运行缓存的 ZIP 导出。
- 支持在线 Modrinth 项目与本地 `.mrpack` 创建新实例，自动读取 Minecraft/加载器依赖并应用客户端覆盖文件。
- 新增独立启动标识窗口，主 WebView 完成关键加载后才显示，避免启动阶段出现黑白空窗。
- Added Fabric, Quilt, Forge, and NeoForge instance profiles; Modrinth content browsing and management; local content import; and online/local `.mrpack` installation.
- Added batch content updates/toggling/removal, local Fabric/Quilt/Forge/NeoForge metadata diagnostics, per-world data-pack management, managed-file verification and repair, local crash analysis, and privacy-conscious instance ZIP export.
- Added a dedicated startup-mark window so the main WebView remains hidden until critical data is ready instead of exposing a blank native frame.

### 校验与安全 / Validation and safety

- 下载内容优先校验 SHA-512，回退到 SHA-1；整合包还会校验声明大小、归档格式、路径穿越和符号链接。
- 加载器配置迁移和内容清单使用原子写入；内容操作按实例互斥，整合包失败会回滚新实例。
- Fabric JAR-in-JAR 模块仅用于满足依赖，不再作为顶层 Mod ID 展示或误报重复；递归读取受路径、层级、数量和解压大小限制。
- Downloaded content is verified with SHA-512 or SHA-1. Archive paths and links are constrained, manifests are atomically replaced, content tasks are serialized per instance, and failed modpack installs remove the newly created instance.
- Fabric JAR-in-JAR modules satisfy dependencies without being displayed or diagnosed as duplicate top-level IDs; recursive inspection is bounded by path, depth, count, and extracted-size limits.

### 当前验证边界 / Current validation boundary

- 自动化测试与生产构建已覆盖数据迁移、路径校验、加载器元数据合并和界面类型检查。
- 已完成一次定向真实回归：Fabric 0.19.3 / Minecraft 26.1.1（含 Fabric API）、Quilt 0.20.0-beta.9 / 1.21.1、Forge 52.1.16 / 1.21.1 与 NeoForge 21.1.248 / 1.21.1 均进入渲染和声音初始化阶段。
- 已用 Modrinth `RnOABzNk` 验证在线 `.mrpack`：10 个远程文件共 14,176,983 字节全部通过 SHA-1/SHA-512 与大小复核，覆盖文件落地后实例加载 96 个模组。
- 以上加载器回归使用离线档案；更多 Minecraft/加载器组合、正版账号模组启动、光影实际渲染和大型第三方整合包仍需扩展验证。Forge/NeoForge 官方安装器步骤在 NaCL 隔离缓存中运行。
- Automated tests and production builds cover migrations, path checks, loader metadata merging, and UI typing. Targeted live launches reached renderer and sound initialization for Fabric 0.19.3 / Minecraft 26.1.1 with Fabric API, Quilt 0.20.0-beta.9 / 1.21.1, Forge 52.1.16 / 1.21.1, and NeoForge 21.1.248 / 1.21.1.
- The Modrinth `RnOABzNk` `.mrpack` was installed online: all 10 remote files (14,176,983 bytes) matched their declared size, SHA-1, and SHA-512 values, overrides were applied, and the resulting instance loaded 96 mods. These loader checks used an offline profile; broader version combinations, authenticated modded launches, actual shader rendering, and large third-party packs remain pending.

## [0.3.0] - 2026-08-03

NaCL 0.3.0 是项目的第一个公开阶段正式版。本版本提供 Windows 便携程序、NSIS 与 MSI 安装程序，并完成一次 Microsoft 正版账号、官方资料和原版单人世界启动回归验证。

NaCL 0.3.0 is the project's first public Stage 1 release. It ships as a Windows portable executable plus NSIS and MSI installers, with one completed regression of Microsoft authentication, official profile data, and vanilla single-player launch.

### 新增 / Added

- 接入 Microsoft 系统浏览器登录、PKCE、Xbox/XSTS、Minecraft 资格与官方档案读取。
- 使用 Windows 当前用户级 DPAPI 加密保存刷新令牌；短期令牌仅保存在内存中。
- 正版启动传入官方玩家名、UUID 与 Minecraft 访问令牌，使游戏加载账号当前皮肤和披风。
- 首页和侧栏显示官方皮肤头像、正版状态与当前启用披风，并保留离线档案切换。
- 实例安装目录与共享缓存目录可独立自定义和恢复默认，不自动移动或删除旧数据。
- Added system-browser Microsoft sign-in with PKCE, Xbox/XSTS exchange, Minecraft entitlement validation, official profile data, DPAPI-protected refresh tokens, authenticated launch, skin/cape status, and independently configurable instance/cache paths.

### 修复与改进 / Fixed and Changed

- 下载系统改为 Rust 原生 Range 分片与流式回退，不再包含或调用外置 aria2。
- 安装锁在异常退出时可靠释放，Java 下载接入统一进度与取消控制。
- 保持设置页第二栏选择、第三栏内容切换的原有交互；存储路径功能直接加入“存储与维护”。
- Replaced external aria2 with the native downloader, hardened install-state cleanup, unified Java download controls, and retained the existing second/third-column settings interaction.

### 已知限制 / Known limitations

- 当前仅面向 Windows 与 Minecraft: Java Edition 原版实例，不包含 Forge、Fabric 或模组管理。
- 文件修复、完整断点恢复、崩溃归因与广泛版本兼容回归仍在完善。
- 更改实例或缓存路径不会自动迁移、合并或删除旧目录。
- 首个发布包尚未进行代码签名，Windows 可能显示 SmartScreen 提示。
- Windows and vanilla Minecraft: Java Edition only; Forge, Fabric, and mod management are not included.
- File repair, complete resume recovery, crash attribution, and broad version regression remain in progress.
- Changing instance or cache paths does not migrate, merge, or delete previous directories.
- The first release binaries are not code-signed and may trigger a Windows SmartScreen warning.

## [0.2.0] - 2026-07-31

### 新增 / Added

- 新增本地离线档案，使用用户名生成稳定 UUID，并支持直接启动已安装的原版 Minecraft 实例。
- 根据官方版本元数据生成 classpath、JVM 参数和游戏参数，解压 Windows 原生库并选择兼容的 Java 运行环境。
- 新增游戏进程日志记录、日志列表查看和启动失败诊断；首次启动失败时也会保留可见日志。
- 新增游戏运行状态与退出检测，启动器可识别游戏结束并恢复可启动状态。
- 安装队列新增实时进度、速度、暂停、取消及“查看详情”入口。
- Added local offline profiles with stable UUIDs and direct launch for installed vanilla Minecraft instances.
- Added metadata-driven classpath, JVM/game arguments, Windows native extraction, compatible Java selection, game logs, and process lifecycle tracking.

### 修复与改进 / Fixed and Changed

- Windows 启动游戏时改用 `javaw.exe`，避免额外显示 Java 控制台窗口。
- 下载中的右侧安装面板可随时收起到安装队列，任务会继续运行；左侧下载分类栏保持固定。
- 修复日志详情关闭按钮偏移、首次启动失败无日志，以及游戏关闭后启动器无法识别的问题。
- 首页选择版本不再自动跳转到实例页。
- 版本设置中的游戏版本、Java 与 JVM、内存、显示、文件和高级选项分别打开对应设置内容。
- 更新中英文项目说明和隐私说明，使其与离线档案、离线启动及本地游戏日志行为一致。
- Switched Windows launches to `javaw.exe`, improved log and exit detection, kept downloads active when the install drawer is collapsed, and separated instance-setting panels by function.
