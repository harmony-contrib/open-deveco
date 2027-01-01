# 模块文档：`open-deveco-project`（`crates/project`）

- **路径**：[../crates/project/](../crates/project/)
- **定位**：实现 `ProjectService` Trait，负责鸿蒙工程识别与多模板脚手架创建、目录树安全读写、`$r()` 资源索引、结构大纲提取、工作区全文检索、OHPM 仓库检索与多作用域 `oh-package.json5` 依赖管理、SQLite 持久化（最近项目、设置与本地历史记录）、系统 `git` CLI 隔离封装、工具链自动探测与磁盘监听。
- **关键依赖**：`open-deveco-core`、`rusqlite`（`bundled`）、`json5`、`serde`、`serde_json`、`ureq`（`rustls`）、`notify`、`dirs`、`encoding_rs`、`log`。

---

宿主可通过 `ProjectManager::with_project_directory` 设置默认项目目录。目录选择器通过 `ProjectService::child_directories` 列出当前目录的直接子目录，按路径排序，不递归遍历，也不跟随子目录符号链接。应用能访问的路径由宿主的文件权限决定。

欢迎页通过 `ProjectService::project_template_hint` 读取内置工程模板的标记。先检查 `AppScope/app.json5` 中的元服务类型，再识别 CloudProgram、Rust、仓颉、C++ 清单和 ArkTS 源目录。只探测模板约定的位置，无法识别时返回 `None`。此操作不打开工程、不递归扫描，也不写入历史记录。

## IP 连接历史

`ProjectService::wireless_history` 和 `save_wireless_history` 在本地用户配置中读写最近成功连接的设备地址。按最近使用时间排列，最多保留 12 个去重的 IP 和端口组合，历史地址不代表设备在线或已授权。

## 1. 文件结构

| 文件 | 职责 |
| :--- | :--- |
| [../crates/project/src/lib.rs](../crates/project/src/lib.rs) | `ProjectManager` 封装及完整 `ProjectService` 实现与集成日志埋点 |
| [../crates/project/src/scanner/mod.rs](../crates/project/src/scanner/mod.rs) | `scanner` 子模块声明、公共函数 re-export 与共享 `parse_json5` 解析 helper |
| [../crates/project/src/scanner/detect.rs](../crates/project/src/scanner/detect.rs) | 工程解析（`detect_project`）、最近项目模板提示（`project_template_hint`）与 `build-profile.json5` / `module.json5` 模块、元数据解析 |
| [../crates/project/src/scanner/files.rs](../crates/project/src/scanner/files.rs) | 文件树扫描与安全路径 CRUD（`list_project_files`、`read_project_file`、`write_project_file`、`write_project_file_bytes`、`rename_project_file`、`create_project_entry`、`delete_project_entry`）；为模块与目录根标注 `module_kind`/`directory_role`/`modified_ms`，并管理工程外的草稿文件（`list_scratch_files`、`create_scratch_file`、`rename_scratch_file`、`delete_scratch_file`） |
| [../crates/project/src/scanner/resources.rs](../crates/project/src/scanner/resources.rs) | `$r()` 资源索引（`index_resources` / `resolve_resource`） |
| [../crates/project/src/scanner/outline.rs](../crates/project/src/scanner/outline.rs) | 大纲提取（`extract_outline`） |
| [../crates/project/src/scanner/templates.rs](../crates/project/src/scanner/templates.rs) | 8 套工程模板脚手架（`create_project` / `create_project_with_progress`）、包名/目录校验与失败目录回滚 |
| [../crates/project/src/scanner/search.rs](../crates/project/src/scanner/search.rs) | 工作区检索与替换预览 |
| [changes.rs](../crates/project/src/scanner/changes.rs) | 检查写入目标、暂存内容和保存本地历史 |
| [resource_edit.rs](../crates/project/src/scanner/resource_edit.rs) | 资源目录、引用、JSON5 编辑、多限定符对照表与删除、媒体预览（栅格/SVG）及分层图标生成 |
| [image_convert.rs](../crates/project/src/scanner/image_convert.rs) | 纯 Rust WebP/PNG 图片转换：单文件与目录批处理、体积预估与预览、无损/有损质量编码 |
| [../crates/project/src/db.rs](../crates/project/src/db.rs) | `ProjectDb`：SQLite `recent_projects`（含 `remove_recent_project`）、`settings`（工具链、`ui.locale`、`log.level`、`ohpm.custom_host`）、`bookmarks`（按工程保存位置、描述、助记符与列表）与 `local_history`（单文件最多保留 50 条快照，保存时事务裁剪） |
| [../crates/project/src/toolchain.rs](../crates/project/src/toolchain.rs) | `detect_toolchain_settings` 自动探测 SDK、`JAVA_HOME`、内置 `ohpm-core`、`arkdown`、`hdc`、`node`，并从 `<sdk>/API*` 回填 NDK/Previewer 路径 |
| [../crates/project/src/sdk_manager.rs](../crates/project/src/sdk_manager.rs) | OpenHarmony SDK Manager：扫描多 API 版本与组件状态、从华为云镜像版本目录（或自定义 JSON 清单）拉取在线包列表（支持镜像源与 HTTP 代理）、流式下载与 Range 断点续传、SHA-256 校验、`.zip`/`.tar.gz` 跨平台安全解压、卸载与配置持久化；`ProjectManager` 通过 `SdkService` 暴露 |
| [../crates/project/src/ohpm.rs](../crates/project/src/ohpm.rs) | 多模块 `oh-package.json5` 扫描与按 `OhpmDepScope`（`dependencies` / `devDependencies` / `dynamicDependencies`）增删改、官方/自建 OHPM 在线仓库搜索分页、`tech-map` 分类树与优选包元数据、包详情元数据（声明的源码仓库地址与历史版本）、指定版本更新日志与 README 读取（参考 `dove-ohos/ohpm_dashboard`） |
| [../crates/project/src/git.rs](../crates/project/src/git.rs) | 系统 `git` CLI 安全封装（`git_branch` / `git_clone` / `git_file_history` / `git_diff_file` / `git_show_file_at_commit` / `git_rollback_file`），含命令超时、URL/Commit 参数注入防护与工作区边界校验 |
| [../crates/project/src/watcher.rs](../crates/project/src/watcher.rs) | `WorkspaceWatcher` 基于 `notify` 的工作区监听与构建缓存过滤 |

---

## 2. 关键能力与安全约束

工程树与磁盘监听均排除 Hvigor 生成的 `.test` 目录，避免[本地测试](module-test.md)的临时入口和报告触发源码刷新。模块下的 `src/test` 与 `src/ohosTest` 仍参与工程索引。

- **EditorConfig 解析缓存**：`ProjectManager::editorconfig_for_file` 按 `(root, file)` 缓存最终 `EditorConfigOptions`，并按 `.editorconfig` 路径缓存解析后的节与实际编译好的 glob 匹配器（缺失或不可读的配置也缓存为不存在，数字范围正则只编译一次）。编辑器缩进、制表宽度、行尾和状态栏等视图求值命中缓存时只做内存查表，不遍历父目录、不读盘也不重新编译匹配器；首次解析或缓存失效后仍按原有规则从文件向上查找到根目录并处理 `root = true` 与覆盖优先级。`.editorconfig` 被修改、增删或重命名/移动时，从该配置所在目录向下失效对应已解析配置与最终结果；文件树和批量操作（写入、创建模板、重命名、删除、移动/复制、比较同步）完成后同步失效受影响路径，磁盘监听批次按配置路径或目录子树失效且空批次视为全量失效，`watch_workspace`/`watch_folders` 切换或重建工作区时清空缓存。缓存条目设有上限，超出时整体清空并重新加载。

- **SQLite 数据库路径**：默认位于 `<data_local_dir>/open-deveco/open-deveco.db`（由 `db::default_db_path()` 生成）。[便携配置](module-core.md)使用 `OPEN_DEVECO_HOME/data/open-deveco.db`。首次打开旧库时按规范路径迁移，重复工程保留最近一次名称和打开时间，历史快照保留原有 ID。单元测试请使用 `ProjectManager::with_db_path(...)` 指向临时目录，避免污染本机用户配置。
- **路径与命令安全边界**：
  - `create_project_entry`、`delete_project_entry`、`local_history` 及 `git.rs` 均会严格校验相对路径与符号链接，禁止逃逸 `workspace_root`。
  - `git.rs` 禁用交互式终端提示（`GIT_TERMINAL_PROMPT=0`）、强制添加 `--` 分隔符，校验克隆 URL 协议白名单（拒绝 `ext::` / `fd::` / `-` 开头参数注入）与 commit ref，并施加超时限制（普通命令 15s，`git clone` 120s）。
- **多模板脚手架（`create_project`）**：内置 8 套模板（`EmptyAbility`、`AtomicService` 元服务卡片、`NativeCpp` C++ NAPI、`RustNative` `napi-ohos`、`CangjieInterop` 仓颉 `@Interop[ArkTS]`、`WebAbility`、`ServiceWidget` 和 `CloudProgram`），自动校验工程名与反向域名 `bundleName` 并在创建后写入最近项目历史。`create_project_with_progress` 接受 `TaskContext` 检查取消；根目录创建后由 RAII 守卫保护，任意写入或校验失败都会删除不完整的工程目录，避免残留空目录阻塞重试。
- **本地历史编码**：`ProjectService::write_history_bytes_document`、`write_history_encoded_document`、`save_local_history_bytes` 与 `save_local_history_encoded` 为 UTF-8、GBK/GB18030、UTF-16 LE/BE、ISO-8859-1 等文档统一记录保存前的原始字节与编码。历史修订的 `encoding` 用于解码预览与恢复；字节级回滚在替换现有文件前先写入“Before save / Before restoring local history”快照，并校验磁盘字节与编码。历史存储将编码写入 `history_details.kind`（0 为旧 UTF-8 文本、1 为二进制、2 为目录、3–9 为对应编码的文本），旧数据库无需迁移。
- **目录对比与同步**：`compare_directories` 递归读取两侧目录，按相对路径比较内容并返回仅左/仅右/修改/相同状态；`sync_comparison_entry` 复制文件或目录树到另一侧并创建缺失父目录；`write_compare_file` 为对比编辑器写回文件，保留普通 `write_project_file` 的日志与错误处理。`ProjectService::write_project_file_bytes` 写入原始字节（例如 UTF-8 BOM 或旧编码内容）；默认实现只接受合法 UTF-8 并委托 `write_project_file`，`ProjectManager` 与文件服务直接写入字节并沿用编辑器配置失效与错误日志。
- `search_workspace` 在磁盘上按相对路径排序检索。`WorkspaceSearchOptions::lexical_scope` 通过 `ProjectManager::attach_syntax` 注入的 `SyntaxService::lexical_ranges` 过滤注释与字符串字面量；未附加语法服务或文件语言无支持时按普通代码处理，且 `Anywhere` 不触发语法解析。搜索、复制行、替换预览与实际替换共用同一过滤条件，未保存缓冲区使用缓冲区文本分类。默认应用嵌套的 `.gitignore` 规则，跳过构建与依赖目录、符号链接、非 UTF-8、含 NUL 和大于 2 MiB 的文件。文件名模式（如 `*.ets`）匹配任意层级，含斜线的模式从根目录匹配，排除规则优先。行号与 UTF-16 列号从 1 开始。文件开头的 UTF-8 BOM 不计入列号，CR、LF、CRLF 都表示一次换行。替换沿用原文的字节区间，保留文件开头的 BOM 和未匹配的换行符。
- 搜索结果以短摘要展示。右键“复制当前行”时，`workspace_search_line` 优先核对尚未保存的编辑器内容，否则重新读取对应文件。保留原行缩进、制表符和尾随空白，排除换行与文件开头的 BOM。若原位置已无对应匹配，则提示重新搜索并保留剪贴板内容。
- `preview_presets` 和 `save_preview_presets` 按工程根目录读写[预览器](module-preview.md)的自定义设备配置，存储在本机设置数据库。
- `preview_workspace_replace` 预览单个命中或全部匹配，返回每个文件的首处改动片段、总数和内容摘要。正则模式用 `$1` 或 `${name}` 引用捕获组。确认时 `replace_workspace_text` 重新计算并核对预览，单文件输出限 4 MiB，原文和结果合计限 128 MiB。每个原文件先存入本地历史，再逐个替换。写入失败时尝试恢复已写文件并报告恢复错误。
- `resource_catalog` 枚举 AppScope 和模块资源目录，扫描静态资源表达式。动态拼接的名称可能漏报，注释和同名资源也可能影响判断。`upsert_resource` 在指定目录和限定符下新增或更新 string、color、float。更新要求原值匹配，保留 JSON5 注释和其他字段。`create_translation_file` 在已有语言目录中按资源类型创建缺失的翻译文件，检查同目录重名条目和符号链接，用禁止覆盖的原子写入保护已存在的文件。`resource_thumbnail` 只解码资源目录内的 PNG 和 JPEG，返回最大 160 × 100 的 RGBA 图像。
- `resource_table` 汇总指定目录下 string/color/float 在各限定符 `element/{kind}.json(.json5)` 的值（base 列优先，缺失值留空），`delete_resource` 在核对原值后删除单个限定符条目并写入本地历史。`read_media_preview` 仅读取工作区内文件（单文件上限 64 MiB）：PNG/JPEG/WebP/GIF 解码为 RGBA，SVG 返回原文并按 `width`/`height` 或 `viewBox` 推断尺寸。`create_layered_icon` 校验 `media_dir` 位于资源目录的限定符 `media` 下，将前景与可选背景（或纯色背景）栅格化为 512 × 512 的 `{name}_foreground.png` / `{name}_background.png` 并写入 `layered_image.json`，二进制与配置均经统一写入校验与历史记录。
- `estimate_image_conversion`、`convert_images` 与 `preview_image_conversion` 提供 PNG/JPG/WebP 的批量转换。请求中的文件或 `media` 目录会展开为工作区内文件，目录只处理直接包含的图片，跳过符号链接、目标格式同名文件与已有目标路径。WebP 编码由 `image-webp` 纯 Rust 实现：Lossy 使用 VP8 质量参数，Lossless 使用 VP8L，含透明通道的图片写入扩展容器；PNG 输出重新编码为 PNG。`skip_non_beneficial` 会在输出字节数不小于原文件时保留原图并标记跳过。转换写入复用禁止覆盖的暂存二进制提交，单个文件失败会记录在报告中而不会覆盖其他结果；预估与预览不会写入磁盘。
- **SDK Manager（`sdk_manager.rs`）**：
  - `scan_installed_versions` 递归扫描 `API*` 版本目录（兼容 `<sdk>/APIxx` 与 `<sdk>/default/openharmony/APIxx`），根据 `ets`/`js`/`native`/`toolchains`/`previewer`/`cangjie` 子目录与 `oh-uni-package.json` 推断组件并统计磁盘占用；
  - `fetch_packages` 默认访问 `https://repo.huaweicloud.com/openharmony/os` 目录索引，并行探测 `-Release`/`-LTS` 版本目录下的 `ohos-sdk-windows_linux-public.tar.gz`（macOS 为 `ohos-sdk-mac-public.tar.gz`）与 `.sha256` 生成整包条目（`SdkComponentKind::Bundle`）；传入以 `.json` 结尾的地址时仍兼容 JSON 清单（`packages` / `items` 数组）并解析相对 URL；
  - `install_packages` 将文件缓存到 `<sdk_root>/.sdk-downloads`，以最多 2 个并发工作线程下载（失败或取消时中止其余任务），`Range` 续传，校验 SHA-256 后安全解压：整包 `.tar.gz` 解出当前平台组件 `.zip` 并安装到 `<sdk_root>/<APIxx>`，单组件 `.zip` 仍安装到 `<sdk_root>/<APIxx>/<component>`；逐条检查绝对路径/`..`/符号链接/空条目与解压总量上限，保留可执行权限位并在完成后删除缓存；
  - `uninstall_sdk_package` 支持按组件或整个 API 版本目录卸载；配置通过 SQLite `settings` 表键 `sdk.install_dir` / `sdk.mirror_url` / `sdk.proxy_url` / `sdk.active_version` 持久化；
  - `detect_toolchain_settings` 递归扫描 SDK 根目录下的 `API*` 版本（优先最新版本），自动回填 `hdc`、`ndk_path`、`previewer_path` 以及 `toolchains` 搜索路径；`ToolchainSettings` 持久化新增 `ndk_path` / `previewer_path`；
  - 单元测试覆盖多版本扫描、安全解压防穿越、Mock HTTP 下载+Range 续传+SHA-256+卸载、错误校验与取消、版本化 SDK 工具链探测。

- **测试命令**：`cargo test -p open-deveco-project`

### 项目清单与外部库

[目录扫描](../crates/project/src/scanner/files.rs)保留常规工程目录的完整清单，并根据 `build-profile.json5` / `module.json5` 标记 Entry/Feature HAP、HSP、HAR 模块根以及 Source、Test、Resources、Generated、Excluded 目录根，供工程树徽章与着色使用。项目树视图（`View::ProjectTree`）默认展示 `.idea`、`.hvigor` 与 `oh_modules` 以对齐 DevEco Studio，同时继续隐藏 `build`、`target`、`.cxx`、`.preview`、`.test`、`node_modules`、`.git` 与 `.DS_Store`；`list_project_files` 与工作区全文检索继续跳过这些构建与依赖目录。排除目录和外部库通过单层目录接口按需读取。外部库按实际安装位置聚合 OHPM 包、SDK 声明和 NDK 头文件，解析依赖链接时限制在对应库根之内。草稿文件保存在应用配置目录的 `scratches/` 下，只接受扁平文件名校验，创建不覆盖、重命名不覆盖、删除只处理目录内的普通文件。

[批量文件操作](../crates/project/src/scanner/entries.rs)使用同一工程根下的相对路径。移动和复制先校验整个批次，拒绝重叠源、越界路径和已有目标。复制通过临时目录准备内容，发布过程中目标发生冲突时回退已移动的条目。

## 插件 API 1.6

`ProjectService::git_vcs` 处理[本地 Git 操作](../crates/project/src/git/vcs.rs)。读取状态、历史和差异时限制输出量。暂存、提交和分支操作使用[两阶段复核](../crates/project/src/git/vcs/review.rs)，将用户选中的操作与仓库状态绑定。冲突可在三栏合并窗口处理，也可以从列表选取一侧的完整文件。两条路径均需要预览和确认。

## 偏好与项目结构

[主题服务](../crates/project/src/theme.rs)在 SQLite 的 `ide.appearance` 中保存工作台模式、编辑器和终端方案、跟随系统时的深色偏好以及用户选择的 JSON 路径。首次读取时若没有该项，使用 `ide.welcome` 中的 `dark` 字段。未选过主题时跟随系统。

主题文件必须是用户指定的绝对路径，扩展名为 `.json`，上限为 256 KiB。服务拒绝符号链接和非普通文件。导出时先校验整份文档，再将同目录的临时文件原子替换到指定位置。`cssVars` 只识别内置明暗配色角色以及 `editor-*`、`terminal-*` 独立表面角色，`syntax` 接受已知捕获名称及其 `function.method` 等分段作用域，`ansi` 接受 16 或 256 项。仅含未知角色或语法作用域且没有其他可识别设置的文件会被拒绝并报告未知键；同时含合法与未知键的文件按合法键生效。导入或热重载失败时，应用保留上一次有效文件与配色。配色字段与示例见[主题和配色方案](module-ui.md#主题和配色方案)。

检查方案文件沿用相同的交换约束：`ProjectService::read_inspection_profile` 与 `write_inspection_profile` 只接受用户选择的绝对 `.json` 路径、256 KiB 以内的常规文件，拒绝符号链接，导出先校验 `InspectionProfileDocument` 再原子替换目标文件。读取失败、未知格式标签、版本不符、未知字段或无效规则作用域都会返回错误，由界面预览对话框显示且不修改已保存方案。

`ProjectService` 通过 `load_preferences` 和 `save_preferences` 管理 SQLite 中的 `ide.preferences`。原有工具链、语言、日志和键盘映射继续沿用各自的配置键。每个工程服务按需缓存 Git 可执行文件、代理与拉取策略。保存偏好后，各窗口的下一次 Git 操作会从各自的配置库重新读取这些设置。环境变量只传递给子进程。

[工程结构服务](../crates/project/src/scanner/structure.rs) 读取根目录及各模块的 JSON5 清单，返回带版本摘要的 `ProjectStructureSnapshot`。保存前校验版本、相对路径、签名引用、构建目标和依赖环，通过 [JSON5 编辑器](module-json5-edit.md) 修改对应字段。工程级依赖按 `dependencies`、`devDependencies` 和 `dynamicDependencies` 分组。模块新增关联以 `@module:` 表示，HSP 写入动态依赖，已有文件引用保持原写法。快照同时包含工程构建模式的 `build_mode_options`、模块级 `buildOption` 和目标的 `source`/`resource`/`runtimeOS`/`config.deviceType`；保存时仅更新发生变化的字段，保留未知字段、注释与原有格式。

`ProjectService::archived_releases(root)` 扫描 `build/releases/<批次>/<产品>/<模块>` 中的 `sourceMaps.map` 和 `nameCache.json`，按修改时间倒序返回 `ArchivedRelease`，并关联产品目录下的未裁剪原生符号目录；`release_symbol_dir` 解析该符号目录。

## Git 工作流

[Issue #11](https://github.com/harmony-contrib/open-deveco/issues/11) 跟踪工作区 Git 改造。入口参考 [DevEco Studio 文件提交说明](https://developer.huawei.com/consumer/cn/doc/doccenter-tools-faq/faqs-coding-3)、[IntelliJ 分支管理](https://www.jetbrains.com/help/idea/manage-branches.html)和[历史与行追溯](https://www.jetbrains.com/help/idea/investigate-changes.html)。实际交互见 [Git 双入口](module-ui.md#git-双入口)。

- [仓库发现与初始化](../crates/project/src/git/roots.rs)按打开的目录查找上层工作树与嵌套仓库，识别 `.git` 文件和目录，以 `rev-parse --show-toplevel` 核实根路径，跳过目录符号链接和工程扫描器排除项。只对用户确认的普通目录执行 `git init -b main`。不自动暂存、提交或设置远端。
- [状态与差异](../crates/project/src/git/vcs.rs)通过 NUL 分隔的 porcelain 记录读取路径。一个文件在索引和工作树都存在变更时显示两次。重命名取消暂存会同时处理原路径和目标路径。文件撤销以索引为基线，保留已暂存内容，未跟踪文件不支持直接删除。
- `git_lint_changes` 在每个仓库中读取状态，将暂存区和工作树的同路径变更合并，按重命名前的 HEAD 内容和当前磁盘快照计算 Histogram 行差异。新增和未跟踪源码包含所有行，纯删除不产生可定位行，未保存的编辑器内容留给全量检查。每份源码沿用 Git 文本检查的 1 MiB 上限。符号链接不会被跟随。
- 内置 Git 的[批量暂存](../crates/project/src/git/vcs/stage.rs)只处理同一暂存状态下的精确路径。验证重命名来源、嵌套仓库归属和索引快照后再写入。回滚、推送和外部提供方的写操作仍需用户确认。
- [编辑器行块](../crates/project/src/git/vcs/editor_hunk.rs)按原文、已保存内容和索引核对变更范围。无法唯一定位时不允许写入。相邻变更分别处理，避免暂存或撤销同一补丁中的其他修改。
- [分块与行标记](../crates/project/src/git/vcs/changes.rs)仅对普通文本修改开放分块暂存、取消暂存和撤销。选择时保留完整补丁，确认时重新生成并比对后将选中块传给 `git apply`。编辑器通过 Histogram 比较 HEAD 和未保存的缓冲区。按需用 `git blame --contents -` 追溯内存中的行；`AnnotateOptions` 可追加 `-w`、`-M` 或 `-M -C`，并解析作者/提交时间、`previous` 修订及重命名前路径。`annotate_revision` 按合法提交 ID 读取历史正文与逐行追溯结果，供编辑器回溯父修订。
- [提交与合并](../crates/project/src/git/vcs/review.rs)支持暂存区提交、修改上次提交和已跟踪文件的单文件提交。单文件模式使用 `git commit --only`，包含该文件已保存的修改，其他暂存文件保留。新文件应先暂存，重命名从暂存区提交。切换和合并需干净工作树。可快进时直接快进，分叉时内置合并停在 `--no-commit` 状态。插件提供方 v1 的 `mergeBranch` 仍只允许快进。删除分支只使用 `-d` 并检查已合入 HEAD。
- [冲突解决](../crates/project/src/git/vcs/merge.rs)读取索引各阶段和当前文件。支持普通文本冲突、diff3、逐块选择、保留双方、手动修改和接受删除。预览后若文件或索引阶段变化，旧结果失效。确认后写入并暂存，解决所有冲突后提交，或预览并中止合并。二进制冲突按索引阶段读取对象，能预览的图片按尺寸限制生成缩略图。采纳一侧时使用对应对象原始内容。文本冲突按祖先版本定位双方编辑，仅对可以无歧义合并的块提供自动结果。`ResolveNonConflicting` 在确认快照中重新读取全部冲突文件，仅写入并暂存每个冲突区都可自动合并的文件，其余文件保持不变并列入预览说明。
- [具名变更列表](../crates/project/src/git/vcs/change_lists.rs)保存在工作树的 Git 元数据目录内。活动列表接收新修改，文件可整体移动，文本块可以单独归类。提交或搁置先生成审阅快照，确认时校验当前修改，避免把其他列表的内容一起写入。
- [联合操作](../crates/project/src/git/vcs/sync.rs)在执行前收集每个选中根的分支、提交和预览信息。按顺序执行，某个仓库失败时停止，保留已完成的仓库并报告失败项。涉及远端推送时不能保证跨仓库原子回滚。
- [历史](../crates/project/src/git/vcs/history.rs)先按提交说明、正则或变更文本调用 `git log --grep` 或 `-S`，按哈希或引用跳转时只读取目标提交。每个仓库按拓扑顺序每次加载 150 条。分支或标签、作者或邮箱、最近天数、路径、合并类型传递给 Git 后再分页。多仓库按提交时间合并各队列，保证仓库内拓扑顺序。默认以提交的第一父节点比较，根提交显示新增内容，也可指定两个提交比较。
- [远端](../crates/project/src/git/vcs/remote.rs)按当前分支上游同步，缺省为 `origin` 同名分支。Fetch 更新引用，Pull 核对远端提交和策略后默认仅快进，也可选择合并或变基，[指定分支的推送](../crates/project/src/git/vcs/workflows/branches.rs)允许选择远端与目标分支、新建上游关系。强制推送和删除远端分支必须提供审阅时的跟踪提交作为显式租约，跟踪分支不存在时需要先抓取。「抓取所有远程仓库」同时清理失效的远程跟踪引用。复用 Git 凭据助手和 SSH agent。普通请求超时 15 秒，传输超时 120 秒。同步错误不回显远端 URL。

- [历史操作](../crates/project/src/git/vcs/workflows.rs)复核 HEAD、分支、目标提交和选中的操作。交互式变基使用 Git 自带的序列器和桌面宿主提供的专用编辑入口，只接受已经审阅的提交及操作。暂停时从 Git 工作树元数据重新识别合并、变基、拣选或还原状态。子模块按 Git 记录的提交初始化和递归检出，禁用来自项目配置的本地文件传输。
- [提交级操作](../crates/project/src/git/vcs/workflows/commits.rs)包括按提交创建分支、撤销最近提交并保留暂存更改、修改当前分支历史中的提交说明、创建 `fixup!`/`squash!` 提交并按 `--autosquash` 合并、丢弃当前分支中的提交（需要干净工作树）、推送至选定提交以及导出提交补丁。重写历史前固定分支、目标提交与工作树快照，非快进推送只发送选中提交。修改非 HEAD 提交时保留原作者信息并重放后续提交。
- [分支级操作](../crates/project/src/git/vcs/workflows/branches.rs)支持从分支、标签或提交新建分支并可选检出、检出并变基到当前分支（远程分支会先创建跟踪分支）、将远程或本地引用合并到当前分支、仅快进更新其他本地分支、按远端抓取更新远程跟踪引用以及推送至指定提交。分支比较提供缺失提交列表、文件列表与文件差异；工作树比较按修订解析结果对比当前工作树。
- [本地变更](../crates/project/src/git/vcs/workflows/changes.rs)把搁置内容存放在每个工作树的 Git 元数据目录中。先写入补丁再反向应用，保留未勾选的文件和索引。恢复成功后才移除记录。导出补丁只创建新文件，导入前检查路径、符号链接和补丁适用性。储藏和搁板按补丁段落提供文件清单与单文件差异；`RestoreSelected` 仅应用或移除选定文件，`UnstashBranch` 支持 `git stash branch` 或基于当前提交创建分支后应用搁板，`ClearStashes` 在预览后清空储藏。`Ignore` 将转义后的仓库相对模式追加到根 `.gitignore`，`DeleteUntracked` 与 `Discard` 绑定当前未跟踪/未暂存快照后删除或恢复选中路径。
- [远端与关联工作树](../crates/project/src/git/vcs/workflows/management.rs)校验名称、传输方式、仓库根路径和工作树状态。含凭据的地址不回显。更新项目使用 Git 的 `--autostash`，恢复若发生冲突，请先处理冲突并核对 Git 储藏列表。

### 验证范围

支持打开子目录、附加文件夹和嵌套工作树。向下发现仓库的深度上限为 10 层。Git 审阅输出按流读取，每条命令的标准输出和错误输出各最多 32 MiB，状态最多 100000 条。过大的输出会被排空并明确报错，不提交截断的补丁。逐行追溯仍限制为 4096 行，搁板文件和冲突文本保留原有保护。控制台仅在内存中保留最近 512 次调用，按仓库筛选，标准输出和错误输出各展示前 8 KiB，标出省略内容、隐藏传输 URL，且不记录标准输入。预览在确认前重新校验，外部 Git 进程仍可能在校验后改变仓库。监听打开的文件夹下的索引和引用。父级工作树和链接工作树的元数据可能位于监听范围外，需要手动刷新。单个超大文件、非 UTF-8 内容和符号链接不支持内置文本审阅。

运行 `cargo test -p open-deveco-project -- --test-threads=1` 和 `cargo test -p open-deveco-ui -- --test-threads=1`。临时仓库测试覆盖部分暂存、过期确认、单文件提交、上游变化、分支检出、冲突中止、双父提交及编辑缓冲区。桌面复测时可建 `feature/ui/sidebar` 和 `feature/ui/tree`，折叠 `feature/ui`，再切换分支过滤和提交比较。

## 未使用资源

在「问题」中检查工程，可按规则 `ohos-unused-resource` 筛选资源。检查器读取已保存的清单、源码及资源间引用，按资源种类和名称保留不同语言与设备的变体。主工程有未保存修改时先保存再扫描。动态拼接和外部消费者不能靠静态扫描完全识别，移除前请核对预览中的名称与路径。

单条移除使用问题行的操作按钮或编辑器的 `Alt+Enter`。工具栏的批量操作只处理当前筛选结果中的未使用资源。确认前可以取消。执行时重新核对磁盘内容和引用，拒绝变更过的文件和符号链接。文本改动写入本地历史，原文件按相对路径备份到应用数据目录中的 `resource-backups`，可按相同相对路径复制回工程。

## 增量创建

[生成器](../crates/project/src/scaffold/mod.rs)在已有工程中按模板规划文件，生成结果供 Arkdown 使用。无需执行构建命令或安装依赖。

- 模块写入根 `build-profile.json5` 的 `modules`，记录 `srcPath`、目标及所选产品。根 `oh-package.json5` 通过 OHPM 的 `@module:名称` 引用模块。HAR、HSP 和原生 HAR 写入 `dependencies`，应用和卡片模块只写入 `overrides`，避免将 HAP 安装为库。
- 新工程和新增模块共用 [Hvigor 脚手架](../crates/project/src/scaffold/hvigor.rs)。根 `hvigorfile.ts` 注册 `appTasks`，`hvigor/hvigor-config.json5` 声明模型版本。应用与卡片模块使用 `hapTasks`，静态库与原生库使用 `harTasks`，动态共享库使用 `hspTasks`。新增模块时只补齐缺失的工程级文件，保留原有脚本、配置与 `.gitignore`。默认 Stage 模板保留最低兼容版本，由本机 SDK 提供编译版本。选择其他编译版本时将其写入产品配置。`ohosTest` 仅供设备测试使用，不参与普通构建和发布目标选择。
- 模块的 `build-profile.json5` 在业务目标之外声明 `ohosTest`。Stage 测试入口是 `src/ohosTest/ets/test/List.test.ets`，FA 空白工程的测试入口是 `src/ohosTest/js/test/List.test.js`。工程通过外部工具链执行 Hvigor。
- 页面在 `module.pages` 指向的配置中注册不带扩展名的相对路由，默认使用 `main_pages.json`。页面模板覆盖 Empty Page、Navigation、Shared Page（HSP）、Page Package（HAR）、Map、Payment 与 IAP；Page Package 生成导出的 ArkUI 组件而不注册路由，Shared Page 使用 HSP 的 `main_pages` 配置。组件导出 ArkUI 结构体。UIAbility 生成独立的启动页，卡片扩展生成卡片源文件和对应的 `forms` 配置。两类 Ability 分别写入 `abilities` 和 `extensionAbilities`。HAR/HSP 模块支持 UIAbility、EmbeddedUIExtensionAbility 与 WorkSchedulerExtensionAbility；Agent 与 AgentUI 扩展不进入 HAR/HSP 菜单。
- [Stage 向导](../crates/project/src/scaffold/stage.rs)在所选模块的 `src/main/ets/workers/` 下创建 Worker，并将源码相对路径追加至该模块 `build-profile.json5` 的 `buildOption.sourceOption.workers`。名称以英文字母开头，限定为 1 至 31 个英文字母、数字或下划线。
- 启动任务写入 `ets/startup/`，按 `module.appStartup` 查找配置。首次创建时补充 `$profile:startup_config` 和 `AppStartupConfig.ets`，后续保留现有配置入口并追加任务。
- 每个意图在 `ets/insightintent/<名称>/` 内生成独立的 `IntentExecutorImpl.ets`。模块的 `ohos.insightIntent` 元数据默认指向 `$profile:insight_intent`。执行模式决定绑定已有的前台或后台 UIAbility、UIExtensionAbility 或 ServiceExtensionAbility。输入和输出参数为 JSON 对象数组。
- 扩展模板支持 EmbeddedUI、UI、Backup、WorkScheduler、Service、DataShare、Driver、RemoteNotification、Agent 与 AgentUI。Agent 扩展写入 `type: "agent"` 和 `ohos.extension.agent` 元数据，并在 `resources/base/profile/agent_config.json`（重名时递增编号）生成 Agent Card；AgentUI 注册页面路由并加载 `agentUI` 会话内容。备份扩展通过 `ohos.extension.backup` 关联 `$profile:backup_config`。Service 与 DataShare 需要系统 SDK 和系统应用权限，其他扩展也需遵循目标设备、API 版本和对应 Kit 的权限要求。
- Kit 与 NAPI 创建器分别生成 `NewKitConfig` 的 AVSession 类（`KitTemplateKind::AvSession`）和 `NewNapiConfig` 的 C++ 库文件：`.d.ts` 声明、`oh-package.json5`、`CMakeLists.txt` 目标、模块 `build-profile.json5` 的 `externalNativeOptions` 与 `oh-package.json5` 依赖一并通过写入计划提交。
- [写入计划](../crates/project/src/scaffold/plan.rs)先检查路径、重复注册、文件冲突和配置格式，再按文件发布。新文件禁止覆盖，已有配置在替换前比对原文。失败时尝试恢复已写文件，只清理本次创建且仍为空的目录。多文件提交期间若进程崩溃，磁盘可能保留部分新文件。

执行 `cargo test -p open-deveco-project scaffold` 覆盖六种模板、路由和 Ability 注册、非法目录、配置冲突与回滚。

## 跨工程导入、导出与迁移

从文件菜单或项目树选择模块、AppScope 后可导出 ZIP 或目录。模块包含描述模型、模块名和最低 SDK 的清单。导入也能识别没有附加清单的模块目录和单层包装的 ZIP。导入时先校验工程模型、产品兼容性、模块目标、相对依赖和重名，再向 `build-profile.json5` 注册模块。重名时可改名并重新检查。导出跳过构建目录、依赖、密钥库和本地环境配置。

- `ProjectService::review_transfer` 在内存中生成变更列表，AppScope 按 JSON 属性、资源名或二进制文件产生冲突。目录和 ZIP 共用路径、重复项及容量限制，拒绝符号链接、路径穿越和大小写冲突。最多接受 8192 项，解包后总计不超过 128 MiB。
- `ProjectService::apply_transfer` 重新读取输入、目标和工程配置，校验预览版本和每项冲突的选择。已有可编辑文本在覆盖前写入本地历史。写入失败时按逆序回滚已发布的文件。导入模块后可同步工程以安装依赖。
- 通过“导入产品兼容性 ID”选择模块和一个或多个 `.sc` 文件。仅通过已配置 SDK 的 `syscap_tool` 解码 PCID。文件主名作为自定义设备名，写入模块 `src/main/syscap.json` 的 `devices.custom`，保留其他设备与注释。
- 同步时检测仍使用 npm 管理依赖的鸿蒙工程。迁移向导按模块预检依赖和注册表设置，版本冲突、凭据或不支持的配置会阻止迁移。确认后先在 `.open-deveco/` 备份原配置及锁文件，再迁移至 `oh-package.json5`、`.ohpmrc` 和 `hvigor/hvigor-config.json5`。旧构建目录移入备份旁同名的 `.outputs` 目录，以便恢复。请勿将本地备份提交至版本库。

## 服务卡片与 Stage 清单

[服务卡片创建器](../crates/project/src/scaffold/widget.rs)接受 Entry 或 Feature 模块，生成 ArkTS 页面或动态卡片的 HML、CSS 与数据文件。创建器复用同名的表单扩展，通过 `ohos.extension.form` 元数据定位配置文件。新扩展默认使用 `$profile:form_config`。当该配置已属于其他扩展时，新建独立配置。默认规格必须包含在所选规格中。同一配置只在尚无默认卡片时把新卡片设为默认。独立卡片（`standalone`）从 HSP 共享库模块生成，模块清单写入 `formExtensionModule` 指向宿主模块，宿主模块清单写入 `formWidgetModule` 指向卡片库。

[清单服务](../crates/project/src/manifest.rs)以编辑器提供的文本为准。它解析 JSON5 清单或严格 JSON 配置，检查名称、规格、路由字段和系统能力冲突，调用增量编辑器后重新解析并核对结果。权限名称、授权模式和设备能力来自 SDK 中的 `PermissionDefinitions.json`、`sysCapSchema.json` 和 `ets/api/device-define`。用途说明资源读取模块的 `resources/base/element/string.json`。缺少 SDK 时仍可手动编辑字段。

### ArkUI-X 工程与工具链

[工程扫描](../crates/project/src/scanner/detect.rs)检测根目录的 `.arkui-x/` 或 `arkui-x-config.json5`。配置文件优先从桥接目录读取路径。Android 和 iOS 目录分别记录，允许只存在一个平台。工程窗口标题使用 `[ArkUI-X]` 标识，保留已有鸿蒙运行配置。

在设置的 ArkUI-X 页指定 SDK 目录并检查组件，按需设置 ACE、Android SDK、adb、Xcode 和 xcrun。SDK 位置向导只检查已安装的本地组件。应用后可从环境诊断进入对应的工具链设置。

新建项目时选择带有 [ArkUI-X] 标记的模板和至少一个目标平台。兼容版本从 API 10 起，且不能超过编译版本。可指定模块名称。保存 Stage 工程后，从工程树的模块菜单选择 Android、iOS 或两个平台进行转换。已有桥接目录的工程沿用原平台，可先在模块向导新建 HAR 或 HSP，再转换该库模块。转换要求 ACE 支持该模块并生成对应的 Hvigor 任务。工程服务在独立临时目录中调用外部 ACE，校验桥接文件和目标路径后再写入，转换出错时回滚对原工程的修改。

## 工程变体和运行配置

全局构建后端由 SQLite 的 `toolchain.build_backend` 保存，未设置时使用 Arkdown。运行配置可在 `build_backend` 中覆盖后端，并通过 `auto_apply` 选择保存时自动应用增量补丁。旧配置默认跟随全局后端并关闭自动推送。

读取各产品的签名、包名、SDK 与运行系统，以及 `buildModeSet`。按 `srcPath` 定位模块，合并根与模块声明的 `targets`，同名目标保留 `applyToProducts` 约束。共享库模块按 HSP 处理。读取清单时解析 `file:` 与 `@module:` 依赖路径，供多包部署匹配本地 HSP。

配置按工程根路径保存在 SQLite。勾选存储为项目文件时，仅将共享项写入 `.run/open-deveco.json`。本机环境变量、符号目录与附加构建参数只留在本地。首次打开工程且没有本地记录时读取项目文件，之后优先使用 SQLite。注意启动和安装参数会随配置共享，避免在其中填写密钥。

## 工作区会话、命名布局和键盘映射

[ProjectDb](../crates/project/src/db.rs) 在打开 SQLite 数据库时创建 `workspace_sessions` 表，以规范化工程根目录 `workspace_root` 为主键，单次写入替换该工程的 JSON 快照 `snapshot`。已有数据库按需补表。首次打开返回 `None`，与用户关闭了所有标签后保存的空会话区分。

`bookmarks` 表同样以规范化 `workspace_root` 区分工程，条目保存文件路径、从 1 开始的行列、描述、可选助记符 `0-9`/`A-Z` 和所属列表。`ProjectService::load_bookmarks` 按路径与行号排序读取；`save_bookmarks` 在单个 SQLite 事务中替换该工程的完整集合，并拒绝空路径、无效行号、重复位置或重复助记符。界面在切换书签、编辑描述、移动或重命名文件时更新内存集合并回写，工程打开时重新载入。

`ProjectService::load_layouts` 和 `save_layouts` 通过 `settings` 表的 `workbench.layouts` 键读写同一应用配置下各工程共享的命名布局。读写时均检查 ID、名称唯一性和当前选择是否有效。选择内置默认布局时，当前 ID 为 0，命名布局列表可为空。

保存时在 SQLite 写事务中比对草稿和数据库的修订号。修订一致时，一并写入布局列表、当前布局 ID、下一可用 ID 和新修订号。修订冲突时返回 `Ok(None)`，由调用方重新加载。保存失败时保留上次成功写入的方案，工程会话独立保存。

`settings` 表中的 `workbench.keymap` 保存全局键位预设和各预设下的自定义绑定，切换工程时沿用当前预设。加载和保存都经过 [ProjectService](../crates/core/src/services.rs)，读写或反序列化失败时向调用方返回错误。

## 仅格式化 Git 变更行

编辑器使用文件所属的仓库，将未保存的缓冲区与 HEAD 对比，再从格式化结果中选择完全处于变更范围内的差异块。跨边界的纯空白修改可按行拆分，跨越未改行的结构性重写则整块保留原文。

## 调试监视表达式、断点与异常偏好

`ProjectService::load_watches` 和 `save_watches` 按工程根路径在本地 SQLite 设置表中读写有序表达式列表，键为 `debug.watches.<工程根路径>`。清空列表会删除该键。变量值和调试会话引用只在内存中保留。

`ProjectService::load_breakpoints` 和 `save_breakpoints` 通过 `debug_breakpoints` 表以规范化 `workspace_root` 持久化每个工程的 `DebugBreakpoints`（行/列/符号/指令断点、条件、命中次数、日志表达式、启用状态、挂起/一次性/前置依赖策略，以及 ArkTS/JS 与 C++ 异常暂停偏好），并对工作区内路径保存相对形式以兼容符号链接别名。重新打开工程或刷新文件树时会自动移除指向已删除文件的断点及悬空依赖、回写清理结果并通知用户。

### 创建选项

`ProjectService::project_input_error` 和 `create_project` 使用同一套校验规则。前者只检查草稿，后者再次检查并独占创建目标目录。已有文件、目录或链接均会阻止创建，只有成功创建的项目才会加入最近列表。

`NewProjectConfig.options` 中的编译版本和兼容版本写入根构建配置。向导从 SDK 组件清单和本地版本映射读取发行版名称及 API 级别，配置中的 SDK 值保留字符串形式。自定义完整保存路径时，`directory_name` 仅指定最后一级目录名，项目显示名称仍来自包清单。模块名决定模块相对路径、清单和原生库名称。Stage 模型使用 `module.json5` 的 `deviceTypes`。空白模板可为旧版 API 选择 FA 模型，生成 `config.json` 和 JS 页面。指定 Node.js 版本会写入 `.nvmrc`；原生 C++ 项目选择工具链默认标准时不写入 `cppFlags` 或 `CMAKE_CXX_STANDARD`，显式标准才写入原生编译选项与 CMake；仓颉编译器版本写入 `cjpm.toml`。Rust 模板使用 `ohpm-rs build` 构建原生库。

### 外部模板清单

在模板市场输入含 `templates.json` 的目录、JSON 文件的绝对路径或清单的 HTTPS 地址，点击加载。清单使用 UTF-8，大小不超过 1 MiB，包含 1 到 100 个预设。HTTPS 请求超时为 15 秒，不跟随重定向。只有主动加载时才读取外部清单。

```json
{
  "templates": [
    {
      "id": "watch",
      "name": "Watch",
      "description": "A single-page app for wearables.",
      "template": "empty_ability",
      "devices": ["wearable"],
      "greeting": "Hello Watch"
    }
  ]
}
```

`id` 在清单内唯一，仅含 ASCII 字母、数字、连字符和下划线。`template` 可选 `empty_ability`、`atomic_service`、`native_cpp`、`rust_native`、`cangjie_interop`、`web_ability` 或 `service_widget`。`devices` 至少包含 `phone`、`tablet`、`2in1`、`car`、`wearable`、`tv` 之一。仅空白模板可设置可选的 `greeting`。生成器对该字符串转义。清单不能提供文件路径、脚本或命令。

### 开发环境诊断

[环境检查器](../crates/project/src/diagnostics.rs)在临时目录中探测工具版本，不运行工程内的构建脚本。检查 Git、Rust、ohpm-rs 和仓颉时优先使用已配置的工具路径。网络探测优先使用 SDK 代理，留空时沿用 IDE 的 HTTP 代理。它检查操作系统与内存、工具链版本、SDK 中的 ArkTS API、NDK、预览器和设备工具，探测 OHPM 仓库 HTTP 响应及本机常用端口。已占用的端口也可能属于正在运行的 HDC 服务或调试器。

导出的 ZIP 包含结构化检查结果 `environment.json` 和 `diagnostic.log`。环境快照只记录检查项、状态和版本或测量结果，不收集完整环境变量、工具路径、仓库和代理地址。日志保留检查状态及可识别日志的时间与级别，移除消息正文。

### OHPM 锁文件分析

[依赖解析器](../crates/project/src/ohpm/analysis.rs)读取根目录和模块的 `oh-package-lock.json5`，通过 `specifiers` 和 `packages` 将声明映射到实际解析版本。树保留传递依赖、循环边和未解析节点，重复子树只展开一次。多个声明范围指向同一个版本时不会产生版本冲突。

选择已解析版本后，工程服务重新核对冲突状态，以增量 JSON5 编辑方式更新根目录 `oh-package.json5` 的 `overrides`。锁文件由 OHPM 安装流程重新生成。涉及本地依赖、Git 源或复杂覆盖规则时应手动检查依赖来源。

分析结果同时按 `name@version` 收集包元数据：从工程内安装的 `oh_modules`（含 `.ohpm` 存储布局）读取 `oh-package.json5`/`package.json` 的 `license`、`description`、`homepage`，只读读取有大小上限的 `README.md` 与 `CHANGELOG.md`，并统计安装目录体积。所有锁文件记录的同名版本合并为版本列表。工程根目录存在 `.open-deveco/advisories.json` 或 `ohpm-advisories.json`（与 OHPM audit feed 相同的 `version: 1` 结构）时，按 semver 范围匹配安全公告并附加到对应包；读取过程不访问网络、不跟随符号链接。

在线仓库分类由 `ProjectService::fetch_ohpm_categories` 通过注册表 `tech-map` 与 `tech-map/ide-page` 元数据读取，复用与搜索相同的仓库解析、代理、TLS 与凭据规则。解析结果保留可展开的分类树、分类直属包名和优选包卡片信息；`ide-page` 的 60 天下载量与评分映射到包卡片的 likes 与 popularity，关键词兼容数组和括号分隔字符串。仓库返回 404/405/501 或未提供有效分类与包元数据时返回 `available = false`，由界面显示提示并保持关键词搜索可用。

在线仓库包详情由注册表详情接口读取，保留声明源码仓库地址，并按发布时间倒序或 semver 整理历史版本。指定版本更新日志先请求该版本的详情元数据，再按界面语言选择英文或中文日志地址，最后读取 Markdown 原文。日志地址只接受绝对网页地址，不跟随重定向；自定义私服凭据只会发往注册表自身来源，不会带给外部日志域名。未声明日志地址返回空内容，由界面区分缺失、空内容、加载中与读取失败状态。 README 采用同一版本元数据与语言选择流程读取 `readmeUrl` / `readmeEnUrl` / `readmeCnUrl`，响应携带实际 Markdown 源地址，供界面限定远程图片来源。

### 迁移计划与应用

`ProjectService::migration_model_versions` 读取根目录 `hvigor/hvigor-config.json5`（缺失时回退旧 `hvigor-config.json5`）与 `oh-package.json5` 的 `modelVersion`，并按当前版本列出受支持且不早于当前值的目标版本。`ProjectService::plan_migration` 根据模块、API 范围与类别生成可审阅的 `MigrationPlan`，每个 `MigrationChange` 带有完整文件前后内容、类别、严重度、模块、位置和稳定 ID。显式 `to_model_version` 必须是受支持的版本且不得低于任一当前清单；未知目标、降级目标、缺失或无法解析的清单都会直接返回错误，不会静默只生成单个清单的变更。配置类变更包括 Hvigor 与 OHPM 根清单的 `modelVersion` 升级和 `compileSdkVersion` 提升；依赖类变更把 `package.json` 中的依赖同步到 `oh-package.json5`，或为其生成新的 OHPM 清单并保留原 `package.json`；模型与权限类变更以 `manual` 标记提示 FA 模块迁移和缺失的权限理由，不会被自动应用。

`ProjectService::apply_migration` 要求每个目标文件仍与预览中的 `before` 一致且不存在多个变更写同一文件，先保存本地历史快照，再通过交换模块的原子写入与回滚流程提交；任一清单写入失败时会回滚已写入的其余清单。`MigrationPlan::render_report` 输出 Markdown 或 HTML 迁移总结，包含按类别计数、每条变更的已应用/待处理/手动状态和备注。

### 欢迎页与示例库

最近项目的分组名与路径归属分别保存，移走最后一个项目后仍可继续使用该分组。清理失效记录时，`remove_missing_recent_projects` 重新确认目录状态并在数据库事务内移除记录，保留仍可用的项目和磁盘上的文件。[系统终端入口](../crates/project/src/project_terminal.rs)将工程目录作为启动参数或工作目录传给平台终端，路径不参与命令拼接。

[示例服务](../crates/project/src/samples.rs)内置可离线浏览的目录。手动刷新会从 [OpenHarmony 应用示例库](https://github.com/openharmony/applications_app_samples)读取索引，解析成功后才替换 SQLite 缓存。仓颉互操作工程来自 [OpenHarmony 仓颉互操作仓库](https://github.com/openharmony/arkcompiler_cangjie_ark_interop)，Rust 示例标注为 [harmony-contrib 社区工程](https://github.com/harmony-contrib/openharmony-ability)。

克隆使用限定的仓库和经过校验的相对路径，普通示例使用浅克隆和稀疏检出。Rust 示例保留它依赖的 Cargo 工作区。在临时目录确认清单后再发布到新目录，同名目标会阻止导入。示例工程保留上游 Git 仓库结构，可在工程目录的上级找到检出根目录 `source`。

## ArkGuard 规则

[混淆配置](../crates/project/src/scanner/obfuscation.rs)按模块读取 `build-profile.json5` 的 Release 变体，缺省时读取公共 `buildOption.arkOptions.obfuscation.ruleOptions`。保存只更新 `buildOptionSet` 中名为 `release` 的规则开关和文件列表，以及当前选中的规则文件。未指定规则路径时默认使用 `./obfuscation-rules.txt`。

编辑器保留多个自定义规则文件，允许引用工程内的共享文本文件。保存使用清单和规则的版本摘要校验并记录本地历史。发布计划根据产品筛选模块目标，逐个校验规则，拒绝关闭混淆的指令或含糊的目标映射。

## 系统能力预检

桌面端构建、运行、调试和生成热补丁前通过 `ProjectService::validate_syscap` 检查目标模块根目录及 `src/main` 中的 `syscap.json`、`rpcid.json` 和 `rpcid.sc`。清理任务跳过预检。产品可覆盖应用级编译与兼容版本。批量发布时，先按各产品的实际模块路径和目标逐项预检，全部通过后才开始构建。

工程服务检查系统能力配置，将生产环境的能力增删项和 API 等级转换为 RPCID 输入。配置的本地 SDK 提供 `syscap_tool` 时，在临时目录中执行编码和解码，已有二进制仅做解码。工具错误、超时和取消会中止当前流程。未安装该工具时只进行本地配置检查，最终产物仍由构建工具生成。

## 文件重构事务

`prepare_resource` 复用资源校验及 JSON/JSON5 补丁逻辑，预览阶段不会创建文件或目录。确认后，`apply_source_plan` 检查根目录边界、符号链接、目标重名和原文快照。源码、资源和路由配置一起写入，修改前保留本地历史。若文件在预览后发生变化，请刷新预览。撤销同样检查当前文本，只移除本次新建且仍与计划一致的文件。

## 端云一体化

“端云一体化应用”模板（`cloud_program`）生成 Stage 端侧模块、`CloudProgram/cloudconfig.json`、一个可本地调用的 `hello` 函数和 ArkTS 调用接口。已有工程可以在 CloudDev 工具窗口添加资源。模板由本项目生成，不依赖云账号。

[工程服务](../crates/project/src/cloud.rs)按以下目录识别云资源。新建时先检查名称、字段类型和目标冲突，再写入临时文件并以不覆盖方式发布。已有同名资源需要在编辑器中修改。

| 目录 | 内容 |
| --- | --- |
| `CloudProgram/cloudfunctions/<name>` | CommonJS 入口 `index.js` 与 `package.json` |
| `CloudProgram/clouddb/objecttypes` | 对象类型 JSON，例如 `{"id":"number","title":"string","read":"boolean"}` |
| `CloudProgram/clouddb/models` | 服务端 TypeScript 模型 |
| `CloudProgram/clouddb/data` | 与同名对象的字段和类型完全匹配的 JSON 数组 |
| `CloudProgram/arkdata/utd` | 以 JSON 对象描述的 ArkData UTD 定义 |
| `<module>/src/main/ets/cloud` | 当前模块的 ArkTS 类型与函数调用接口 |

端侧接口接受调用方提供的异步调用函数。`CloudProject::generate_models` 从现有 `clouddb/objecttypes` 重新生成服务端与客户端模型，覆盖旧模型文件前检查路径不跟随符号链接。`New` 菜单与 `CloudProgram` 目录右键菜单可部署程序或资源、同步数据库架构、生成模型以及部署 ArkData。实际部署、目标应用和认证由[外部适配器](module-build.md#agc-云服务适配器)管理。项目中不写入登录令牌。

## Kit 目录与插入条件

目录从所选 SDK 的 `ets/kits` 声明读取公开导出。HMS 扩展依赖相应 SDK，OpenHarmony 产品不展示 HMS 分类。随 IDE 提供的示例位于 `crates/project/src/kit/snippets.toml`。每个示例指定所属 Kit、导出符号、成员、插入位置、支持的设备和 API 范围。片段按 Stage 工程、元服务、卡片配置、设备类型、产品最低 API 及 `syscap.json` 的排除列表检查。

权限只按模板明确列出的需求补齐。现有权限条目会保留，新条目使用模块现有的 `src/main/resources/base/element/string.json`。当同名理由已有其他内容时，会分配新的资源名。请先补齐缺失的基础资源文件，再预览需要权限的片段。

## 合作伙伴 SDK 目录

在用户配置目录下的 `open-deveco/partner-sdks.toml` 中维护 `[[partners]]` 列表。目录由本机用户提供，工程不能通过同名文件自动注册 SDK。每个包名只能出现一次。以下条目展示字段格式，实际接入时请替换为可信仓库和对应产品的信息。

```toml
[[partners]]
name = "Maps"
publisher = "Example"
category = "Maps"
package = "@example/maps"
version = "1.0.0"
description = "Map components for ArkUI"
guide = "Add the package to the module that displays the map."
permissions = ["ohos.permission.INTERNET"]
compatibility = "Stage, API 12+"
api = "MapView"
registry = "https://packages.example.org/ohpm/"
```

`permissions`、`compatibility`、`api` 和 `registry` 可以省略。未指定仓库时使用 OHPM 默认来源。自定义仓库使用无凭据的 HTTPS 地址，回环测试服务也支持 `http://127.0.0.1`。安装前核对包的实际来源，确认后将其追加到工程根目录 `.ohpmrc` 的 `registry` 列表。已有顺序、作用域、注释和其他配置会保留。

## 助手对话

[会话存储](../crates/project/src/db/chats.rs)使用工程根路径和会话 ID 隔离本地问答。较旧的异步保存不会覆盖更新版本。模型连接、凭据和工具授权由[助手服务](module-ai.md)单独管理。
