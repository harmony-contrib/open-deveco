# 贡献指南（Contributing Guide）

欢迎参与 **Open-DevEco** 的开发！无论是修复缺陷、完善文档，还是按路线图补全 DevEco Studio 对标能力，都欢迎提交 Issue 或 Pull Request。

请始终保证代码清晰、结构与现有模块保持一致，并通过全工作区检查与测试。**请坚持“一个 PR 只解决一个问题”**，保持变小、清晰、易于评审与合入。

开始编写代码前，请先阅读 [AGENTS.md](./AGENTS.md)（架构约束、验证命令与 PR/Commit 规范）以及对应模块在 [docs/README.md](./docs/README.md) 中的说明文档。

---

## 1. 贡献范围与架构边界

1. **开源协议（GPL-3.0）**：本项目采用 **GNU General Public License v3.0**（见 [LICENSE](./LICENSE)）。引入第三方 Crate、NPM 包或外部工具时必须核对许可证兼容性；闭源官方 SDK 或闭源工具链只能通过外部进程、协议或 Trait 适配解耦，严禁混入核心源码。
2. **严格按 Crate 隔离领域逻辑**：
   - `crates/core` 仅放共享 DTO、错误类型与 Service Trait，不依赖任何业务模块；
   - 业务模块之间禁止直接互引，跨模块协同一律通过 `crates/core` 抽象或由宿主 `crates/desktop` 编排；
   - `crates/ui` 基于 `nsh-core` + `nsh-base` 保持跨平台纯粹性，严禁在 UI 中直接调用子进程、操作原始 Socket 或解析底层 AST。
3. **优先承接清晰任务**：
   - 修复现有模块的 Bug 或改进边界处理；
   - 按 [PLAN.md](./PLAN.md) 与 [Roadmap Issue #25](https://github.com/harmony-contrib/open-deveco/issues/25) 推进 Phase 7 对标特性；
   - 完善 `crates/ui` 界面交互、四语言国际化（`locales/*.yaml`）及配套文档。
   - 若拟新增较大架构能力或改动核心 Trait/依赖栈，请先在 Issue 中说明背景、Crate 归属与 [DEPENDENCIES.md](./DEPENDENCIES.md) 影响并取得维护者共识。

---

## 2. AI 辅助贡献规范

Open-DevEco 欢迎使用 AI 编程助手参与开发，包括完全由 AI 辅助生成的 Pull Request。但无论代码由谁编写，**贡献者本人对最终提交结果负全部责任**。发起 PR 前请确认：

- 问题真实存在、改动必要且严格落在对应 Crate 的职责边界内；
- 实现遵循既有模块分层与 [AGENTS.md](./AGENTS.md) 红线；
- 已完成亲自评审与实测验证（后端模块无头单测通过，UI 改动已做桌面端验证并附截图）；
- 改动聚焦单一问题、Diff 尽量精简：只做修复根因所必需的重构并清理废弃内部路径，避免无关重构、大面积重排或用重试/吞错掩盖根因。

---

## 3. 描述公开接口变更（`## Public API` 与 `## Breaking Changes`）

凡新增、修改或删除以下任意公开接口或外部契约：

- `open-deveco-core` 中的 Trait、Method、DTO Struct/Enum/Field
- 任何工作区 Crate 导出的 `pub` 类型、函数或常量
- 持久化配置格式（SQLite Schema、`ToolchainSettings`）、CLI 参数（如 `--headless`）或 `locales/*.yaml` 结构约定

必须在 PR 描述中补充：

1. **`## Public API`**：按 Crate 或模块分组，贴出与文档/源码一致的完整签名，并用一句话说明其用途，让评审者无需通读 diff 即可评估接口设计。
2. **`## Breaking Changes`**：若修改或移除了已有公开接口、配置格式或默认行为，必须给出 `diff` 代码块展示新旧用法对照（纯向后兼容的新增不属于破坏性变更，但仍需在 `## Public API` 中列出）。

若本次 PR 未涉及任何公开接口变更，请在提交前删除这两个模板章节。

---

## 4. Commit 与 Pull Request 规范（对齐 NSH）

本项目的工作流、Commit 标题与 PR 格式完全对齐 **NSH (Native Shell)** 规范，由维护者通过 **Squash Merge** 合入 `main`：

### 4.1 分支要求

- 所有变更（含代码、文档、依赖更新、发布与 CI 修复）均通过**主题分支（topic branch）+ Pull Request** 合入 `main`，严禁直接推送到 `main`。

### 4.2 标题与 Commit 主题行格式

```text
<area>: <What the change does>
```

- **`<area>`**：单个小写领域名，**禁止逗号拼接**多个领域（跨模块改动按主体归属择一命名），**禁止使用 `feat:`、`fix:`、`chore:`、`docs(x):` 等 Conventional Commits 前缀**：
  - Crate 名（去掉 `open-deveco-` 前缀）：`core`、`ui`、`lsp`、`cj`、`rs`、`cpp`、`project`、`build`、`device`、`dap`、`log`、`preview`、`profiler`、`desktop`（未来含 `harmonyos`）
  - 单一 UI 子模块：`editor`、`terminal`、`welcome`、`ohpm`、`settings`、`theme`
  - 横切领域：`locales`、`docs`、`ci`、`assets`、`workspace`
- **`<What the change does>`**：英文祈使句，**首字母大写**，**末尾不加句号**，连同 `<area>: ` 不得超过 **72 个字符**。概括对使用者或开发者的影响。
- **Body（可选）**：72 列换行，阐述问题背景、实现思路与权衡代价；若涉及性能热路径优化，请附带前后测试数据对比。

**示例**：

```text
lsp: Add folding ranges powered by tree-sitter-arkts
build: Sign HAP archives with pure-Rust hapsigner
device: Pull FaultLog summaries over HDC
editor: Keep active diagnostic visible on jump
docs: Align README, AGENTS.md, and PR format with NSH
```

每个 PR 必须通过 **Squash and merge** 合入 `main`，仅生成一个提交。合并前按 [AGENTS.md 第 5.2.1 节](./AGENTS.md#521-提交消息与合并前检查强制) 核对最终提交消息。主题行使用 PR 标题并在末尾保留一次编号，如 `lsp: Add folding ranges powered by tree-sitter-arkts (#39)`。编号不计入 72 字符限制。

---

## 5. 开发、测试与界面评审标准

### 5.1 本地必跑检查

[GitHub Actions](./.github/workflows/ci.yml) 在每个 PR 和推送到 `main` 时检查全仓格式，并在 Linux、macOS（Apple Silicon）和 Windows 上检查测试目标、运行 Clippy 与全量单测、构建桌面宿主并执行无头自检。任何格式差异或 Clippy 警告都会使对应检查失败。若本地工具链与 CI 不同，可在 `cargo` 后加上工作流中的工具链版本（如 `cargo +1.100.0 fmt --all -- --check`）复现检查。

本地和 CI 均由 Cargo 管理编译并发。工作区测试使用 `--test-threads=1` 串行执行用例。

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo check --workspace --tests
cargo test --workspace -- --test-threads=1
cargo build -p open-deveco-desktop && ./target/debug/open-deveco --headless
```

### 5.2 UI 与多语言改动要求

- **四语言同步**：改动界面可见文案时，同步更新 `locales/zh-CN.yaml`、`locales/en.yaml`、`locales/zh-TW.yaml` 与 `locales/ru.yaml`。
- **评审材料**：本地验证记录和本次改动的评审说明只写入 PR。界面或交互变更需在 [PR 模板](./.github/pull_request_template.md) 的 `## Screenshot` 中以 GitHub 附件提供实际验证平台的 Before / After 截图或录屏。材料存放在仓库外，禁止提交或写入项目文档。附件上传受限时在 PR 中注明。
- **独立模块回归与文档**：后端改动可先运行 `cargo test -p <crate-name>`；如改变模块职责、架构或依赖，须同步更新 [docs/README.md](./docs/README.md) 下的对应文档、[PLAN.md](./PLAN.md) 与 [DEPENDENCIES.md](./DEPENDENCIES.md)。

### 5.3 PR 评审顺序

评审者（人工与 AI Agent）将按以下顺序审阅 PR：

1. **范围与架构合规性**：确认是否遵循 GPL-3.0、单向模块隔离、`ui`/后端彻底分离与单一问题原则；
2. **PR 目标与范围**：概括本次 PR 要解决的问题及修改边界；
3. **需求与方案合理性**：判断设计思路、Crate 归属与接口形态是否恰当；
4. **具体发现与修改建议**：指出潜在 Bug、边界遗漏、跨平台兼容或 UI/i18n 缺口；
5. **验证情况与缺口**：对照实测记录说明哪些已验证、哪些平台或真实设备/SDK 路径尚未覆盖。
