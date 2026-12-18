# 模块文档：`open-deveco-project`（`crates/project`）

- **路径**：[../crates/project/](../crates/project/)
- **定位**：实现 `ProjectService` Trait，负责鸿蒙工程识别与多模板脚手架创建、目录树安全读写、`$r()` 资源索引、结构大纲提取、工作区全文检索、OHPM 仓库检索与多作用域 `oh-package.json5` 依赖管理、SQLite 持久化（最近项目、设置与本地历史记录）、系统 `git` CLI 隔离封装、工具链自动探测与磁盘监听。
- **关键依赖**：`open-deveco-core`、`rusqlite`（`bundled`）、`json5`、`serde`、`serde_json`、`ureq`（`rustls`）、`notify`、`dirs`、`log`。

---

## 1. 文件结构

| 文件 | 职责 |
| :--- | :--- |
| [../crates/project/src/lib.rs](../crates/project/src/lib.rs) | `ProjectManager` 封装及完整 `ProjectService` 实现与集成日志埋点 |
| [../crates/project/src/scanner/mod.rs](../crates/project/src/scanner/mod.rs) | `scanner` 子模块声明、公共函数 re-export 与共享 `parse_json5` 解析 helper |
| [../crates/project/src/scanner/detect.rs](../crates/project/src/scanner/detect.rs) | 工程解析（`detect_project`）与 `build-profile.json5` / `module.json5` 模块、元数据解析 |
| [../crates/project/src/scanner/files.rs](../crates/project/src/scanner/files.rs) | 文件树扫描与安全路径 CRUD（`list_project_files`、`read_project_file`、`write_project_file`、`rename_project_file`、`create_project_entry`、`delete_project_entry`） |
| [../crates/project/src/scanner/resources.rs](../crates/project/src/scanner/resources.rs) | `$r()` 资源索引（`index_resources` / `resolve_resource`） |
| [../crates/project/src/scanner/outline.rs](../crates/project/src/scanner/outline.rs) | 大纲提取（`extract_outline`） |
| [../crates/project/src/scanner/templates.rs](../crates/project/src/scanner/templates.rs) | 5 套工程模板脚手架（`create_project`）与包名/目录校验 |
| [../crates/project/src/scanner/search.rs](../crates/project/src/scanner/search.rs) | 工作区全文检索（`search_workspace_text`，跳过缓存、符号链接与二进制文件） |
| [../crates/project/src/db.rs](../crates/project/src/db.rs) | `ProjectDb`：SQLite `recent_projects`（含 `remove_recent_project`）、`settings`（工具链、`ui.locale`、`log.level`、`ohpm.custom_host`）与 `local_history`（单文件最多保留 50 条快照，保存时事务裁剪） |
| [../crates/project/src/toolchain.rs](../crates/project/src/toolchain.rs) | `detect_toolchain_settings` 自动探测 SDK、`JAVA_HOME`、`ohpm`/`ohpm-rs`、`hvigorw`、`hdc`、`node` |
| [../crates/project/src/sdk_manager.rs](../crates/project/src/sdk_manager.rs) | OpenHarmony SDK Manager：扫描多 API 版本与组件状态、从华为云镜像版本目录（或自定义 JSON 清单）拉取在线包列表（支持镜像源与 HTTP 代理）、流式下载与 Range 断点续传、SHA-256 校验、`.zip`/`.tar.gz` 跨平台安全解压、卸载与配置持久化；`ProjectManager` 通过 `SdkService` 暴露 |
| [../crates/project/src/ohpm.rs](../crates/project/src/ohpm.rs) | 多模块 `oh-package.json5` 扫描与按 `OhpmDepScope`（`dependencies` / `devDependencies` / `dynamicDependencies`）增删改、官方/自建 OHPM 在线仓库搜索分页（参考 `dove-ohos/ohpm_dashboard`） |
| [../crates/project/src/git.rs](../crates/project/src/git.rs) | 系统 `git` CLI 安全封装（`git_branch` / `git_clone` / `git_file_history` / `git_diff_file` / `git_show_file_at_commit` / `git_rollback_file`），含命令超时、URL/Commit 参数注入防护与工作区边界校验 |
| [../crates/project/src/watcher.rs](../crates/project/src/watcher.rs) | `WorkspaceWatcher` 基于 `notify` 的工作区监听与构建缓存过滤 |

---

## 2. 关键能力与安全约束

- **SQLite 数据库路径**：默认位于 `<data_local_dir>/open-deveco/open-deveco.db`（由 `db::default_db_path()` 生成）。单元测试请使用 `ProjectManager::with_db_path(...)` 指向临时目录，避免污染本机用户配置。
- **路径与命令安全边界**：
  - `create_project_entry`、`delete_project_entry`、`local_history` 及 `git.rs` 均会严格校验相对路径与符号链接，禁止逃逸 `workspace_root`。
  - `git.rs` 禁用交互式终端提示（`GIT_TERMINAL_PROMPT=0`）、强制添加 `--` 分隔符，校验克隆 URL 协议白名单（拒绝 `ext::` / `fd::` / `-` 开头参数注入）与 commit ref，并施加超时限制（普通命令 15s，`git clone` 120s）。
- **多模板脚手架（`create_project`）**：内置 5 套模板（`EmptyAbility`、`AtomicService` 元服务卡片、`NativeCpp` C++ NAPI、`RustNative` `napi-ohos`、`CangjieInterop` 仓颉 `@Interop[ArkTS]`），自动校验工程名与反向域名 `bundleName` 并在创建后写入最近项目历史。
- **工作区全文检索（`search_workspace_text`）**：递归扫描工作区，自动跳过构建/依赖目录、符号链接与常见二进制扩展名，支持大小写敏感切换与结果上限控制。
- **后续扩展点**：
  - 引入 `ohosvscode/project-detector` 或更精细的 `resources/` 限定符匹配时，只需替换 `scanner` 目录（如 `scanner/detect.rs`、`scanner/resources.rs`）内部实现，保持 `ProjectService` 不变；
  - 全局搜索后续可按需接入 `ignore` / `grep-searcher` 支持 `.gitignore` 与正则替换。
- **SDK Manager（`sdk_manager.rs`）**：
  - `scan_installed_versions` 递归扫描 `API*` 版本目录（兼容 `<sdk>/APIxx` 与 `<sdk>/default/openharmony/APIxx`），根据 `ets`/`js`/`native`/`toolchains`/`previewer`/`cangjie` 子目录与 `oh-uni-package.json` 推断组件并统计磁盘占用；
  - `fetch_packages` 默认访问 `https://repo.huaweicloud.com/openharmony/os` 目录索引，并行探测 `-Release`/`-LTS` 版本目录下的 `ohos-sdk-windows_linux-public.tar.gz`（macOS 为 `ohos-sdk-mac-public.tar.gz`）与 `.sha256` 生成整包条目（`SdkComponentKind::Bundle`）；传入以 `.json` 结尾的地址时仍兼容 JSON 清单（`packages` / `items` 数组）并解析相对 URL；
  - `install_packages` 将文件缓存到 `<sdk_root>/.sdk-downloads`，以 `Range` 续传，校验 SHA-256 后安全解压：整包 `.tar.gz` 解出当前平台组件 `.zip` 并安装到 `<sdk_root>/<APIxx>`，单组件 `.zip` 仍安装到 `<sdk_root>/<APIxx>/<component>`；逐条检查绝对路径/`..`/符号链接/空条目与解压总量上限，保留可执行权限位并在完成后删除缓存；
  - `uninstall_sdk_package` 支持按组件或整个 API 版本目录卸载；配置通过 SQLite `settings` 表键 `sdk.install_dir` / `sdk.mirror_url` / `sdk.proxy_url` 持久化；
  - 单元测试覆盖多版本扫描、安全解压防穿越、Mock HTTP 下载+Range 续传+SHA-256+卸载、错误校验与取消。

- **测试命令**：`cargo test -p open-deveco-project -j 1`

## 插件 API 1.6

`ProjectService::git_vcs` 处理[本地 Git 操作](../crates/project/src/git/vcs.rs)。读取状态、历史和差异时限制输出量。暂存、提交和分支操作使用[两阶段复核](../crates/project/src/git/vcs/review.rs)，将用户选中的操作与仓库状态绑定。冲突文件须在编辑器中处理并保存后再确认标记。
