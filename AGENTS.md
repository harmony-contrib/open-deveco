# AGENTS.md — Open-DevEco 工程规范与架构约束

本文档为面向 `open-deveco` 仓库的开发者与 AI Agent 协作指南。所有新增代码、重构、验证、依赖引入与 Pull Request 提交流程均须遵守以下原则。

---

## 1. 许可证规范（GPL-3.0）

- 本项目采用 **GNU General Public License v3.0 (GPL-3.0)** 开源协议，完整文本见根目录 [LICENSE](./LICENSE)。
- 引入第三方依赖（Crate、NPM 包、二进制工具或衍生修改代码）时，必须核对许可证兼容性（避免引入与 GPL-3.0 冲突的闭源或互斥协议代码）。
- 如需对接闭源官方组件（如华为专有 SDK、HarmonyOS NEXT 闭源工具链、AGC 服务等），**严禁将闭源二进制或专有代码直接混入核心源码**，必须通过独立的外部进程调度 / 协议接口 / Trait 适配层解耦。

---

## 2. 核心架构原则：功能按独立模块隔离

> **核心要求：每个功能域必须做成完全独立的模块（Cargo Workspace 独立 Crate 或明确边界的独立子包），禁止把多领域逻辑混写在一个单体 crate 中。**

### 2.1 模块化目录结构

```text
open-deveco/
├── .github/
│   └── pull_request_template.md  # Pull Request 模板（对齐 NSH 规范）
├── Cargo.toml                    # Workspace 根配置
├── LICENSE                       # GPL-3.0 版权文件
├── AGENTS.md                     # 本规范文件
├── CONTRIBUTING.md               # 贡献指南与 PR 评审标准
├── DEPENDENCIES.md               # 依赖调研与占位清单
├── PLAN.md                       # 分阶段开发计划与路线图
├── docs/                         # 协同开发文档中心（按 Phase 与按独立 Crate 一一对应拆分）
├── locales/                      # 四国语言 YAML 资源（zh-CN / en / zh-TW / ru）
└── crates/
    ├── core/                     # 公共抽象层：领域模型 DTO、Service Trait、事件类型、CoreError（零业务依赖）
    ├── ui/                       # 【独立模块】基于 NSH (nsh-core + nsh-base) 的跨平台 IDE 视图、窗口、面板与状态仓库（只依赖 core，不直接绑定平台后端）
    ├── lsp/                      # 【独立模块】多语言 LSP：oxc_parser/oxc_codegen、tree-sitter-arkts 折叠、json5 校验、@arkts/language-server 与 clangd Sidecar
    ├── cj/                       # 【独立模块】仓颉（Cangjie）工具链探测、cjpm.toml 识别与 @Interop 互操作适配
    ├── rs/                       # 【独立模块】Rust 鸿蒙原生开发工具链（ohrs / cargo-ohos / rust-analyzer / openharmony-ability）适配
    ├── cpp/                      # 【独立模块】C/C++ Native NDK（clang++ / cmake / clangd / compile_commands.json）适配
    ├── project/                  # 【独立模块】Hvigor 工程识别、5 套模板、全文检索、SQLite（最近项目/配置/本地历史）、Git CLI、OHPM 多作用域管理、$r() 资源索引与磁盘监听
    ├── build/                    # 【独立模块】hvigorw / ohpm / ohpm-rs 构建流程与纯 Rust hapsigner 本地签名流水线（预留 AGC 外部签名接口）
    ├── test/                     # 【独立模块】Hypium 测试发现、本地与设备执行、结果和覆盖率解析
    ├── device/                   # 【独立模块】hdc CLI 通信、设备管理、hilog 采集、uitest dumpLayout 检查器、FaultLog 拉取与 portable-pty 终端
    ├── dap/                      # 【独立模块】arkts-dap / lldb-dap 与内置 ArkJS CDP WebSocket 双模式调试会话管理
    ├── log/                      # 【独立模块】三级文件日志（Error/Warning/Info）与按天/体积轮转模块
    ├── preview/                  # 【独立模块】ArkUI 声明式 AST 结构化预览与 SDK rich_previewer/lite_previewer 探测（Phase 7 深化像素帧流）
    ├── profiler/                 # 【独立模块】采样会话管理、.cpuprofile 热点聚合与 FaultLog 解析（Phase 7 深化 Heap/HiTrace）
    └── desktop/                  # 桌面版宿主入口（macOS / Windows / Linux，统一基于 nsh-platform-gpui 装配后端服务；未来鸿蒙版可新增 crates/harmonyos）
```

### 2.2 模块边界与依赖规则（强制）

1. **单向依赖、禁止循环依赖**：
   - `core` 不得依赖任何业务模块（`ui`、`lsp`、`build`、`device` 等）。
   - 各功能模块（`lsp`、`cj`、`rs`、`cpp`、`project`、`build`、`test`、`device`、`dap`、`log`、`preview`、`profiler`）之间**默认互相不可直接依赖**；若确需协作（例如 `dap` 需要调用 `device` 进行端口转发，`build` 需要读取 `project` 解析结果），应通过 `core` 中定义的 Trait / DTO / 事件通道解耦，或由最上层 `desktop`（或未来其它宿主 crate）进行编排。
2. **UI 与底层能力彻底分离**：
   - `crates/ui` **只负责界面渲染、交互状态与视图组件**，严禁在 `ui` 中直接执行 `hdc`、`hvigorw`、`git` 子进程、解析 AST 或直接处理底层 socket / LSP 协议细节。
   - `ui` 统一基于 **NSH（`nsh-core` + `nsh-base`）** 构建，不直接依赖具体平台的 `nsh-platform-*` crate；只能通过 `core` 定义的 Service Trait 与后端模块通信，从而做到：
     - 核心业务模块支持无头运行（CLI / 测试模式）；
     - `crates/desktop` 统一通过 **`nsh-platform-gpui`**（覆盖 macOS / Windows / Linux）负责桌面版运行；
     - 未来接入 `nsh-platform-harmonyos` 即可直接复用同一套 `crates/ui` 适配鸿蒙版。
3. **LSP 独立成块**：
   - 语法分析、Formatting/Lint（`oxc` + `tree-sitter-arkts`）、JSON-RPC 2.0 Sidecar 托管（`@arkts/language-server`、`clangd`）、JSON5 Schema 校验全部封装在 `crates/lsp` 内，对外仅暴露标准的 `LspService` 接口。
4. **可插拔与演进模块规范**：
   - 对 [DEPENDENCIES.md](./DEPENDENCIES.md) 中标注为占位或持续演进的能力（如 `preview` 像素帧流、`profiler` 内存/Trace、HarmonyOS NEXT 闭源 SDK 适配、AGC 云签名、QEMU 模拟器等），必须在对应独立 Crate 或 `core` Trait 中保持清晰接口边界，不得将临时硬编码逻辑散落到其他模块中。
5. **独立测试与可验证性**：
   - 每个功能 crate 必须能够独立编译与执行单元测试（`cargo test -p <crate-name> -j 1`），不依赖 GUI 窗口环境即可验证业务逻辑（`lsp`、`project`、`build`、`test`、`device`、`dap`、`preview`、`profiler` 等均需保持无头可测）。

---

## 3. 代码与工程协作约定

- **先查清单再引库**：新增依赖前请先对照 [DEPENDENCIES.md](./DEPENDENCIES.md)，优先复用已规划的组件（如 `oxc-ark` / `oxc_*`、`tree-sitter-arkts`、`hapsigner-rs`、`hdc_rs`、`arkts-dap` 等），优先在根目录 `Cargo.toml` 的 `[workspace.dependencies]` 中统一声明版本，并在引入后同步更新 `DEPENDENCIES.md`。
- **外部进程隔离**：调用 `hvigorw`、`ohpm`、`ohpm-rs`、`hdc`、`git`、`@arkts/language-server`、`clangd` 等外部 CLI / Sidecar 时，统一收口在各自模块的 runner 封装中，做好超时、取消（Cancellation）、防参数注入、标准输出/错误流解析与跨平台路径处理。
- **四语言本地化同步**：`crates/ui` 内任何面向用户的界面文案变更，必须同步维护 `locales/{zh-CN,en,zh-TW,ru}.yaml` 四个语言文件中的全部对应键值，并通过 `open-deveco-ui` 的 locale key 一致性测试。
- **根因修复与代码质量纪律**：
  - 复现缺陷并追踪错误状态至源头；与修复该根因直接相关的重构属于本次改动范围（需同步迁移调用方并清理废弃内部路径），避免附带无关清理或格式化改动。
  - 禁止用无依据的重试、吞掉错误或盲目防御性判断掩盖真实故障；保留边界与不变量清晰的有效校验。
  - 仅在确实必要时使用 `unsafe`，并附带 `// SAFETY:` 说明满足的前提条件；库内日志统一使用 `log` crate（由 `open-deveco-log` 接管输出）。
- **分阶段与分模块同步沉淀文档（`docs/`）**：每完成一个阶段（Phase）或新增/重构一个独立模块（Crate），必须在 [docs/README.md](./docs/README.md) 索引下按「一阶段一个 `.md` 文件（`phase-<N>-*.md`）、一模块一个 `.md` 文件（`module-<name>.md`）」的原则新增或更新对应文档，并同步维护 [PLAN.md](./PLAN.md)。
- **仓库文档只保留可长期复用的内容**。可记录功能、架构、配置、使用方法和通用测试入口。禁止在 `docs/`、根目录文档或仓库其他位置提交以下材料，也不得在文档中引用这些材料：
  - 单次本地验证的环境、机器路径、操作记录、日志、通过数量、耗时、结果和未覆盖项。
  - 仅供某次 PR 评审使用的截图、录屏、前后对比、说明草稿、检查清单和报告。
- **PR 材料存放在仓库外的临时目录**。验证结果和评审说明写入 PR 正文，图片和录屏通过 GitHub 附件提供。无法上传时在 PR 中说明缺口，禁止通过提交文件来获取链接。
- **构建与测试并发限制**：在本地执行 `cargo build`、`cargo check`、`cargo test`、`cargo clippy` 等命令时，默认附加 `-j 1` 以避免并发编译导致内存溢出；磁盘空间紧张时推荐搭配 `CARGO_PROFILE_DEV_DEBUG=0`。

---

## 4. 验证规范与并行 Agent 约束（对齐 NSH）

### 4.1 改动验证命令

根据改动范围执行对应验证，禁止虚报未运行的测试；如果某些目标环境在当前机器不可用，如实报告验证边界与缺口：

```bash
# 全工作区编译检查（含测试目标）
cargo check --workspace --tests -j 1

# 全工作区单元测试（含 NSH 无头 UI 测试，串行执行避免单机资源争抢）
cargo test --workspace -j 1 -- --test-threads=1

# 与 CI 一致的格式和静态检查
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -j 1 -- -D warnings

# 桌面宿主构建与无头服务装配自检
cargo build -p open-deveco-desktop -j 1 && ./target/debug/open-deveco --headless
```

- **纯文档修改**（`README.md`、`AGENTS.md`、`CONTRIBUTING.md`、`PLAN.md`、`DEPENDENCIES.md`、`docs/` 等）：重点核查相对链接有效性、命令与符号名拼写准确性以及文档与现状一致性，无需为纯文档修改全量重编无关代码。
- **涉及 `crates/ui` 或桌面宿主交互变更**：除运行 `cargo test -p open-deveco-ui -j 1 -- --test-threads=1` 无头组件测试外，还应在实际桌面端验证渲染与键鼠/焦点交互，并在 PR 中附带截图（无头通过不代表真实窗口渲染无误）。
- **单模块改动**：可先运行 `cargo test -p <crate-name> -j 1` 快速回归，最终提交 PR 前须保证受影响工作区测试与 `--headless` 自检通过。

### 4.2 并行 Agent / Subagent 执行约束

- **禁止 Subagent 并发执行重型构建与测试**：Subagent / 协作 Worker **不要**执行 `cargo build`、`cargo test`、`cargo clippy` 或全工作区检查（多进程并发会迅速耗尽内存并触发磁盘争用）；仅在必要时执行单 crate 的 `cargo check -p <crate-name> -j 1` 确认编译通过。
- 由主控会话（或单一协调流程）在集成完毕后按顺序逐个运行全量 `cargo check`、`cargo test` 与 `--headless` 自检。
- 若多 Agent 并行编辑代码，应通过独立 Git worktree 或明确不相交的文件/Crate 边界隔离修改。

---

## 5. 交付与 PR / Commit 格式规范（对齐 NSH）

本仓库的代码交付、Commit 风格与 Pull Request 结构完全对齐 **NSH** 规范（细节与评审顺序见 [CONTRIBUTING.md](./CONTRIBUTING.md) 与 [.github/pull_request_template.md](./.github/pull_request_template.md)）。

### 5.1 分支与合并流程

- **所有变更必须通过主题分支（topic branch）与 Pull Request 合入 `main`**（包括功能开发、缺陷修复、文档更新、版本发布与 CI 修复）。
- **禁止**直接向 `main` 强推或跳过必要的 CI / Review 检查。
- **一个 PR 只解决一个问题**，可包含为修正根因所必需的重构。
- **合入 `main` 必须使用 Squash and merge**。每个 PR 在 `main` 只产生一个 squash commit。禁止使用 **Create a merge commit**、**Rebase and merge** 或绕过 PR 直接合并。若仓库不允许 squash，停止合并并说明原因。
- 使用 GitHub CLI 合并时必须指定 `gh pr merge <编号> --squash --subject "<PR 标题> (#<编号>)"`，并用 `--body` 或 `--body-file` 显式指定经核对的提交正文。无正文时使用 `--body ""`。禁止使用 `--merge`、`--rebase` 或 `--admin`。

### 5.2 Commit 标题与 PR 标题格式

分支上的每一条 commit 主题行与 PR 标题都必须使用以下格式：

```text
<area>: <What the change does>
```

1. **`<area>` 规则**：
   - 使用**单个小写领域名**，严禁使用逗号拼接多个领域（例如 `core, ui:` 不符合规范）；若改动跨越多处，从整体判断最核心的归属领域。
   - **严禁使用 Conventional Commits 前缀**（禁止 `feat:`、`fix:`、`chore:`、`docs(x):`、`feat(ui):` 等格式）。
   - Open-DevEco 推荐 `<area>` 取值如下：
     - **Workspace Crate（去掉 `open-deveco-` 前缀）**：`core`、`ui`、`lsp`、`cj`、`rs`、`cpp`、`project`、`build`、`test`、`device`、`dap`、`log`、`preview`、`profiler`、`desktop`（未来包含 `harmonyos`）
     - **UI 细分子域（改动聚焦单一视图/机制时使用，对应具体能力而非泛称）**：`editor`、`terminal`、`welcome`、`ohpm`、`settings`、`theme`
     - **横切领域**：`locales`、`docs`、`ci`、`assets`、`workspace`
2. **`<What the change does>` 规则**：
   - 英文祈使句，**首字母大写**，**末尾不加句号**，连同 `<area>: ` 总长度**不得超过 72 个字符**。仅合并时追加的 PR 编号不计入此限制。
   - 描述对 IDE 用户或开发者带来的行为/能力变化，而非简单罗列改动的文件名。
3. **正文（Body）规则**：
   - 较小的改动可省略正文；需要说明背景与设计取舍时，正文每行按 72 列换行，说明**为什么改、采用的方案与权衡代价**。
   - 涉及性能热路径（如编辑器高亮、LSP 解析、工作区检索、预览 AST、Profiler 聚合）的改动，将测量方法和前后对比数据写入 PR 的 `## Performance`，提交正文只说明设计取舍。

**正确示例**：

```text
lsp: Add folding ranges powered by tree-sitter-arkts
build: Sign HAP archives with pure-Rust hapsigner
device: Pull FaultLog summaries over HDC
editor: Scroll active diagnostics into view on jump
docs: Align README, AGENTS.md, and PR format with NSH
ci: Add workspace headless test workflow on Linux and macOS
```

**错误示例（请勿使用）**：

```text
feat(lsp): add folding ranges              # 错误：使用了 feat(...) 前缀且未大写
core, project: update models and scanner   # 错误：多个 area 逗号拼接且未描述用户行为
ui: Update workspace.rs.                   # 错误：只说改了文件名且末尾有句号
```

#### 5.2.1 提交消息与合并前检查（强制）

- **提交前**用 `git diff --cached --check` 和 `git diff --cached --stat` 检查暂存内容，确保提交消息准确概括本次变更。禁止使用 `WIP`、`fixup!`、`squash!`、分支名或文件列表代替正式主题行。
- 对照暂存文件清单和文档差异，确认没有新增本地验证记录、PR 专用材料或相关引用。
- **创建或更新 PR 前**用 `git log --format='%s' <base>..HEAD` 逐条检查本分支的主题行。PR 标题须概括完整改动。使用 `gh pr create` 时显式传入 `--title` 和 `--body` 或 `--body-file`，禁止用 `--fill` 自动拼接提交记录。
- **合并前**核对最终的 PR 标题、编号、目标分支、CI 与评审结果。squash commit 的主题行必须是最终 PR 标题加一个空格和 `(#<编号>)`，编号只出现一次。正文只保留必要的动机、取舍、迁移说明和署名，不得照搬分支提交列表、PR 模板或检查清单。
- **消息或合并方式不合规时不得继续**。先修正对应内容，再执行提交、创建 PR 或合并。不得擅自改写已发布的分支历史。

| 阶段 | 合规主题行示例 |
| --- | --- |
| 分支提交 | `project: Add a three-way Git merge editor` |
| PR 标题 | `project: Add a multi-repository Git workbench` |
| 最终 squash commit | `project: Add a multi-repository Git workbench (#123)` |

### 5.3 PR 描述结构与评审要求

新建 PR 时严格按 [.github/pull_request_template.md](./.github/pull_request_template.md) 填写并清理不适用章节：

- `Closes #<issue>`：关联被关闭的 Issue（无对应关闭目标时移除该行）。
- `## Description`：用简洁清晰的英文说明该 PR 解决的问题与改动范围。
- `## Screenshot`：当改动涉及桌面 UI 展示或交互变化时，给出 `macOS` / `Windows` / `Linux` 的 `Before` / `After` 截图或录屏表格；纯后端/文档 PR 移除本节。
- `## Public API`：**任何新增、修改或删除公开接口的 PR 必须列出**（包括 `open-deveco-core` 的 Trait/Method/DTO、公开配置键、CLI 参数、`locales` 结构契约等），按 Crate 分组给出真实签名与一行用途说明，确保评审者不看 diff 即可评估 API 设计；无则移除本节。
- `## Breaking Changes`：当修改已有公开接口、配置格式或对外行为时，必须附带 `diff` 代码块展示新旧用法对比（向后兼容的增量调整不视为破坏性变更，但行为变化亦应说明）；无则移除本节。
- `## Performance`：热路径性能优化附前后基准或耗时/内存对比；无则移除本节。
- `## How to Test`：列出实际执行的检查命令（如 `cargo test --workspace -j 1 -- --test-threads=1`、`./target/debug/open-deveco --headless`）与复现步骤。
- `## Checklist`：勾选架构合规、AI 代码人工复核、全量单测、四语言同步、文档与截图要求。

**PR 评审标准与输出顺序**：
1. 先审**范围与架构红线**（GPL-3.0 协议兼容、Crate 单向隔离、UI 不含子进程/底层协议、单一问题范围）；
2. 再按顺序给出评审结论：
   1. PR 目标与改动范围简述；
   2. 需求与技术方案合理性判断；
   3. 具体问题、边界遗漏与改进建议；
   4. 已执行验证及其局限性/未覆盖目标说明。
