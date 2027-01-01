# 模块文档：`open-deveco-core`（`crates/core`）

- **路径**：[../crates/core/](../crates/core/)
- **定位**：全工作区唯一共享抽象层，**不得依赖任何业务模块**。
- **外部依赖**：使用 `serde` 和 `serde_json` 描述共享数据，`ide` 特性通过 `dirs` 查找平台目录。Core 没有工作区内部依赖。

---

## 设备连接检查

`DeviceService::check_hdc` 接收工具链、单个 `HdcStep` 和取消标记，返回 `HdcCheck`。结果携带状态、路径、受限长度的输出与设备列表。调用方按客户端、服务、设备的顺序显示结果，使用单独的重启接口执行已确认的操作。

## 应用目录与路径

[AppPaths](../crates/core/src/path/app.rs) 为桌面宿主解析目录。默认使用系统的用户配置、本地数据和缓存目录，各自追加 `open-deveco`。日志位于本地数据目录下的 `logs`。新项目默认放在用户文档目录的 `DevEcoProjects`，无法获取文档目录时使用用户主目录。鸿蒙宿主用 `AppPaths::harmonyos` 保持 Ability 沙箱内原有目录。

桌面启动前设置 `OPEN_DEVECO_HOME` 可切换独立配置。推荐使用绝对路径。该目录下的 `data` 保存 SQLite、插件、签名材料、默认模拟器目录与安装的 CLI 工具（`data/tools`），`config` 存放工具和插件来源配置，`logs`、`cache`、`DevEcoProjects` 分别用于日志、缓存与新项目。切换目录不会自动复制原配置。项目内文件与外部 SDK 的目录仍由项目和工具自身决定。

`OPEN_DEVECO_RESOURCES` 指向包含 `locales` 的资源根目录。macOS 应用包从 `Contents/Resources` 加载。其他桌面布局查找可执行文件所在目录、旁边的 `resources` 和安装前缀下的 `share/open-deveco`。调试构建还支持源码树中的资源。外部语言文件缺失时保留内置文案。

[路径工具](../crates/core/src/path.rs)区分工程标识、执行入口和显示文本。工程标识解析软链接。启动程序时保留用户选择的文件名，供按命令名分派的工具使用。相对文件名使用正斜杠，拒绝上级目录和绝对前缀，写入时仍需校验真实路径的归属。[文件 URI](../crates/core/src/path/uri.rs)在语言服务和调试器之间共享，支持盘符、UNC 和 UTF-8 百分号转义。

## 工程目录选择

`ProjectService::create_translation_file(root, file, contents)` 供国际化快速修复创建尚不存在的语言资源文件。默认返回 `NotImplemented`，具体实现负责核对工程边界和资源内容。

`ProjectService::project_directory()` 默认返回 `None`，UI 沿用系统文件选择器。在需要应用内目录选择器的宿主中，服务返回起始目录，并实现 `child_directories(&Path)` 供用户逐级浏览。选择目录后继续复用工程检测与文件树加载流程。

## 工程资产交换

[交换模型](../crates/core/src/transfer.rs)定义 `ProjectTransfer`、`TransferReview`、`TransferChoice` 与 `TransferReport`。宿主可通过 `ProjectService::needs_ohpm_migration` 在同步前检测旧工程，使用 `review_transfer` 预检请求，再以原预览和冲突选择调用 `apply_transfer`。两次调用都接受取消令牌，服务端在提交时重新检查预览。

## 构建分析

[文本与目录差异模型](../crates/core/src/diff.rs)提供纯 Rust 行级 Myers 比较、零基差异块、双向块合入、行内 UTF-16 高亮区间及递归目录状态/计数与同步契约，供可编辑对比编辑器在本地实时计算，不依赖外部进程。目录对比与同步的磁盘实现位于 `open-deveco-project` 的编辑支持模块。

[分析模型](../crates/core/src/analysis.rs)通过 `BuildService` 向工作台提供只读报告。`build_history` 与 `analyze_trace` 返回含时序、缓存状态和日志的构建记录。`analyze_package` 返回文件树、图像预览、模块摘要、分类字节数、签名状态与 `.p7b` Profile 摘要。`compare_packages` 对两个报告按归档路径计算 `PackageComparison` 差异，默认组合各宿主的 `analyze_package`；`extract_package_entry` 将单个条目写入目标路径。`BuildReport::append_timings` 按执行顺序偏移各阶段的时间轴，未记录时间戳的任务保留空值。

## 环境与依赖诊断

[诊断模型](../crates/core/src/health.rs)区分环境检查的分组、结果和修复入口。`ProjectService::diagnose_environment` 接收工具链、仓库、代理和取消标志，返回 `EnvironmentReport`。`export_diagnostics` 将报告和经过筛选的日志写入 ZIP。`analyze_ohpm` 返回各模块的锁定依赖、版本冲突以及按 `name@version` 索引的 `OhpmPackageInfo`（体积、协议、README/Changelog、版本列表与本地 advisory 命中），`pin_ohpm_version` 根据当前冲突设置根清单版本覆盖。`ApiEntry::official_docs_url` 生成官方参考文档链接。

## 工作区代码检查

`LspService` 为工程检查提供以下可选方法。未实现的服务默认返回 `CoreError::NotImplemented`。

- `fn lint_workspace(&self, root: &Path) -> CoreResult<Vec<Diagnostic>>` 检查指定根目录下的脚本、C/C++ 源码和模块清单。已打开文件优先读取编辑器快照。诊断中的 `line` 和 `column` 从 1 开始，供问题面板跳转。
- `fn lint_changes(&self, root: &Path, changes: &[LintChange]) -> CoreResult<Vec<Diagnostic>>` 仅检查快照中的文件，按变更行筛选诊断。
- `fn generate_lint_config(&self, root: &Path) -> CoreResult<PathBuf>` 创建配置，已存在时返回错误。
- `fn export_lint(&self, root: &Path, rows: &[Diagnostic], format: LintFormat) -> CoreResult<String>` 生成报告文本。`LintFormat` 支持 `Sarif`、`Checkstyle`、`Junit` 和 `Html`。
- `fn import_sarif(&self, root: &Path, text: &str) -> CoreResult<Vec<Diagnostic>>` 将报告中的本地位置映射到工程文件。
- `fn fix_document(&self, path: &Path, content: &str) -> CoreResult<Vec<TextEdit>>` 针对传入文本返回按位置排序、互不重叠的编辑。`TextRange` 行列从 0 开始，列按 UTF-16 计数。调用方通过 `TextEdit::apply_all` 应用到同一快照并管理撤销与保存。

## 迁移计划契约

[migration.rs](../crates/core/src/migration.rs)定义 `MigrationCategory`、`MigrationChange`、`MigrationPlanRequest`、`MigrationPlan`、`MigrationApplyReport`、`MigrationModelVersions` 与 `MigrationReportFormat`。`MigrationChange` 携带完整 `before`/`after` 预览及 `manual` 标记；`manual` 或前后相同的项不可自动应用。`MODEL_VERSIONS` 列出工具链支持的目标 `modelVersion`，`supported_model_version`、`compare_model_versions` 与 `model_version_targets` 统一校验版本并生成不早于当前清单的目标列表。`MigrationPlanRequest::to_model_version` 指定 Hvigor 与 OHPM 清单的目标版本，空值保留旧调用的默认目标。`ProjectService::migration_model_versions` 返回当前两个清单的版本与可选目标，`plan_migration` 与 `apply_migration` 默认返回未实现，由工程服务实现计划生成与原子提交；`MigrationPlan::render_report` 生成 Markdown 或 HTML 总结。`ApiMigrationReport.changes` 复用同一变更类型汇总 LSP 生成的代码修复预览。

## Gutter 标记契约

`crates/core/src/model/gutter.rs` 定义 `GutterTestMarker`、`GutterPreviewMarker`、`GutterNavigationMarker`、`GutterTarget` 及对应的种类枚举。`LspService` 暴露 `gutter_tests`、`gutter_previews` 与 `gutter_navigation`，`SyntaxService` 暴露 `gutter_tests` 与 `gutter_previews`，默认返回空列表；所有坐标为从零开始的行号和 UTF-16 列号，UI 只负责渲染与触发布局/服务调用。

## 编辑器查询与保存动作

`LspService` 通过 `DocumentHighlight`、`LinkedEditingRanges` 和 `CodeLens` 返回当前文档的范围和提示。光标查询接收取消标记。`CodeLens::targets` 可携带本地目标范围，未提供时按提示类型调用 `references` 或 `implementations`。`IdePreferences::save_actions` 按工程根目录记录 `SaveActions`，没有覆盖配置时沿用全局 `format_on_save`。`ProjectService::git_format_changes` 负责选取 Git 变更范围内的格式化结果。

## 用法查询与重构预览模型

[references.rs](../crates/core/src/references.rs) 定义 Find Usages 与 Refactoring Preview 的公共 DTO 和纯逻辑，不包含协议解析或文件读写。

- `ReferenceUsage` 携带文件、UTF-16 范围、`UsageKind`（`Declaration` / `Read` / `Write` / `Import` / `TypeReference` / `Reference`）、命中代码行与上下文行。`LspService::reference_usages` 的默认实现由 `references` 的 `LocationLink` 结果转换，语言实现可补充标注与代码上下文。
- `ReferenceFilter` 按用法类型、文件和位置排除结果；`reference_tree` 生成 `Module -> File -> Usage Type -> Usage` 树或平铺列表，折叠节点后不输出其子行。`reference_group_ids` 与 `reference_group_usages` 供全部展开/折叠及分组勾选使用；`ReferenceSelection` 和 `tri_state` 提供复选框全选、半选和未选状态。`export_references` 生成与界面无关的文本导出。
- `RenameOptions` 控制重命名是否额外搜索注释/字符串与文本出现位置。`LspService::rename_with_options` 默认复用 `rename`，语言实现可按范围扩展 `WorkspaceEdit`。
- `build_refactor_preview` 根据 `WorkspaceEdit` 与编辑前源码生成逐文件 `before`/`after` 和 `RefactorConflict`（只读文件、同名声明、移除导出、过期源码、无效编辑）。`build_source_plan_preview` 为 `SourcePlan` 生成同一结构。`selected_workspace_edit` 只保留用户勾选文件的编辑，同时保留快照数据供插件编辑校验。

## 工作台设置和会话

[外观模型](../crates/core/src/theme.rs)将工作台的 `ThemeMode` 与编辑器、终端的 `ColorScheme` 分开。工作台默认跟随系统，编辑器默认继承工作台，终端默认继承编辑器。`ProjectService::load_theme` 和 `save_theme` 读写应用级 `ThemeSettings`。旧服务可沿用 `WelcomeSettings.dark` 的读取逻辑。`THEME_BASE_JSON` 和 `THEME_SURFACE_ROLES` 提供内置明暗配色及独立编辑器、终端表面角色，供界面合成与主题文件校验共同使用。

`ProjectService::read_theme` 接收文件路径和可选的上次修改时间、文件长度，返回包含版本信息与 `ThemeDocument` 的 `ThemeUpdate`。版本未变化时返回 `Ok(None)`。`export_theme` 将配色写到用户选定的路径。这些接口不依赖图形平台的颜色类型。

[检查方案交换文档](../crates/core/src/model/preferences/editor.rs) `InspectionProfileDocument` 以 `format = "open-deveco-inspection-profile"` 与 `version = 1` 描述单个检查方案：名称、默认禁用新增规则策略以及按规则编码保存的启用状态、严重级别和文件作用域覆盖。`InspectionProfileDocument::parse_json` 与 `to_json` 先反序列化并校验格式标签、版本、名称、规则数量和规则/作用域模式，拒绝未知字段与控制字符。`ProjectService::read_inspection_profile` 和 `write_inspection_profile` 只处理绝对路径的 `.json` 常规文件，上限 256 KiB，拒绝符号链接，导出通过同目录临时文件原子替换。便携设置中的工程级检查方案仍不参与全局设置迁移。

[工作台模型](../crates/core/src/workbench.rs) 与 `ProjectService` 一起从 `open_deveco_core` 导出。

- `load_keymap()` 和 `save_keymap(&KeymapSettings)` 管理全局预设 `DevEco`、`VsCode`、`Eclipse`、`VisualStudio` 和分预设的命令 ID 映射（支持单键、双键序列与鼠标快捷键字符串）。缺少覆盖项时使用预设绑定，空字符串表示移除快捷键。
- `load_layouts()` 和 `save_layouts(&LayoutSettings)` 管理应用级命名布局。每个 `NamedLayout` 以稳定 ID 标识，保存显示名称和工具窗口的 `WorkspaceDock` 快照。首次读取返回 `None` 时，界面通过 `LayoutSettings::new` 提供初始布局。
- `LayoutSettings::validate_name` 检查空名和重名。`add` 在草稿中加入并选中新布局。`deletion_target` 与 `delete` 仅允许删除非当前活动的命名布局（`active != id` 且 `id != 0`），保留其余布局与 `next_id`。`rename` 按稳定 ID 修改名称，保留 ID、工具区快照和当前选择；空名、与其他布局重名或目标不存在时返回 `LayoutRenameError`，与自身同名视为无修改。切换时更新草稿的 `active`，写入成功后再应用。正数 ID 对应命名布局。`active = 0` 表示选择内置默认布局，此时 `active_layout()` 返回 `None`。布局中不包含工程路径、编辑器标签或光标位置。
- 草稿沿用最近一次读取或保存返回的 `revision`。`save_layouts` 成功时返回 `Ok(Some(saved))`，调用方保留包含新修订号的 `saved`。收到 `Ok(None)` 表示其他进程已更新布局，需要重新读取最新方案并提示用户。
- `load_workspace_session(root)` 和 `save_workspace_session(root, &WorkspaceSession)` 记录有序标签、固定状态、活动文件、从 1 开始的行列、分屏目标及比例，以及工具窗口布局。`WorkspaceSession::dock` 使用稳定的工具标识，记录六个停靠位置、独立窗口模式、固定项、可见工具、逻辑点尺寸和分隔比例。旧会话缺少该字段时，界面按原有的左侧、右侧和底部面板信息恢复。
- `IdePreferences::font_weight` 与 `bold_font_weight`（`u16`，缺省兼容旧配置，默认 `DEFAULT_FONT_WEIGHT = 400` 与 `DEFAULT_BOLD_FONT_WEIGHT = 700`）保存编辑器主字重与粗体字重；便携设置 `PortableEditorSettings` 同步携带这两个字段，旧导出缺失时按相同默认值读取，导入校验限定在 `100..=900`。界面与编辑器通过 `open-deveco-ui` 的字体支持表解析最近可用字重，不修改原始偏好值，因此字体切换与取消操作可逆。
- `LanguageStyle` 为每种语言分别保存 `tab_width`（制表符显示宽度）与 `indent_width`（每级缩进量）；未提供 `indent_width` 的旧版配置在反序列化时继承 `tab_width`，两者均限定在 `1..=16`，并随编辑器偏好、便携设置及格式/保存/重开流程保持一致。ArkTS 专用空格选项保存声明/调用/控制条件圆括号前、运算符两侧与左大括号前空格，旧版配置缺失时回退到现有格式化输出对应的默认值以保持序列化兼容。`BlankLineRules` 与 `LanguageStyle` 的空行设置对齐 DevEco Studio 的 ArkTS Blank Lines：`keep_blank_lines_in_code`（默认 2）、`blank_lines_after_imports`（1）、`blank_lines_around_class`（1）、`blank_lines_around_field`（0）、`blank_lines_around_method`（1）、`blank_lines_around_function`（1）、`blank_lines_around_field_in_interface`（0）、`blank_lines_around_method_in_interface`（1）、`blank_lines_around_field_in_struct`（0）、`blank_lines_around_method_in_struct`（1），取值范围均为 `0..=10`；缺少新字段的旧配置按默认值加载。`normalize_blank_lines` 与 `encode_blank_lines` 为预览和格式化器提供同一套空行归一化实现，跳过块注释与模板字面量内的空行。 `LanguageStyle` 为每种语言分别保存 `tab_width`（制表符显示宽度）与 `indent_width`（每级缩进量）；未提供 `indent_width` 的旧版配置在反序列化时继承 `tab_width`，两者均限定在 `1..=16`，并随编辑器偏好、便携设置及格式/保存/重开流程保持一致。 `array_wrapping`、`object_wrapping`、`variable_wrapping`、`import_wrapping` 与 `union_wrapping` 保存 ArkTS/TypeScript 的分语法换行策略（不换行、必要时换行、过长时逐项换行、始终换行）以及数组括号位置/对齐和联合与相交类型对齐；缺少这些字段的旧配置使用与既有格式化器一致的默认值，未知策略值在反序列化时被拒绝，换行规则随 `LanguageStyle::valid()` 一并校验。`code_style_preview` 使用同一组规则与渲染辅助函数生成设置页实时预览样例。
- `EditorTabs::appearance_enabled` 判断标签栏外观选项是否有可见目标，`TabPosition::None` 隐藏标签栏时为 `false`；`EditorTabs::layout_enabled` 在 Left/Right 纵向位置或标签栏隐藏时禁用水平布局，`EditorTabs::effective_layout` 对纵向位置返回 `Scroll`、隐藏位置保留已配置布局；序列化的 `layout`、图标、标题与路径字段始终不被改写，恢复可见位置后原选择生效。`TabPosition::is_vertical` 与 `TabPosition::is_hidden` 分别判断纵向和隐藏位置。`EditorTabs::close_button_position`（`CloseButtonPosition`，缺省 `Right` 以兼容旧配置）决定标签关闭按钮位于标题左侧、右侧或隐藏（`None`）；隐藏时保留未保存标记，关闭操作仍由快捷键与右键菜单提供，界面固定保留关闭槽位以避免标题在悬停、编辑或切换设置时跳动。`EditorTabs::insertion`（`TabInsertion`，缺省 `End` 以兼容旧配置）保存新标签插入策略：`End` 将新标签追加到分组末尾，`NextToCurrent` 将其放在分组当前活动标签之后；旧配置缺少该字段时保持末尾追加。`EditorTabs::pinned_separate_row` 保存「在单独一行中显示固定标签页」开关，缺省关闭以兼容旧配置；`EditorTabs::pinned_row_enabled` 仅在 Top/Bottom 且开关开启时返回真，Left/Right 与隐藏标签栏的 `None` 禁用该选项但保留已保存值，`TabPosition::is_horizontal` 判断可显示水平标签栏的位置。`EditorTabs::mark_modified`（缺省开启以兼容旧配置）控制编辑器标签是否显示未保存圆点；关闭后仅隐藏视觉标记，不改写标签脏状态、分栏同步或关闭确认，隐藏时标签仍保留未保存状态的无障碍描述，关闭槽位与标题布局保持不变。
- `FileTypeRule` 的默认语言为规范标识 `plaintext`（`DEFAULT_FILE_TYPE_LANGUAGE`），与文件类型页默认显示的纯文本一致；读取旧配置时缺失或空白的 `language` 在反序列化中迁移为 `plaintext`，`EditorOptions::normalize_file_types` 与 `IdePreferences::normalize_file_types` 为反序列化之外的加载路径提供同样迁移，显式语言值原样保留。扩展名在反序列化、加载与保存前由 `FileTypeRule::normalize_extension` 归一化：去除首尾空白，接受 `*.ets` 或 `.ets` 等前导写法并折叠 ASCII 大小写；`normalized_file_type_extension` 与 `valid_file_type_extension`（及 `FileTypeRule::has_valid_extension`）要求归一化结果是非空且不含点号、通配符、路径分隔符、空白或控制字符的单个扩展名，因此 `*.d.ts`、`d.ts` 等复合模式不会被静默保存，`*.ets` 会规范化为 `ets`。 `file_type_conflicts` 按归一化扩展名与 `normalize_file_type_language`（合并 `ts`/`typescript` 等别名）报告映射到不同语言的后续关联并保留首条关联的语言与索引；映射到相同语言的重复关联视为一致，不视为冲突。
- `IdePreferences::fallback_font`（`String`，`#[serde(default)]` 兼容旧配置，空字符串表示仅使用平台回退）保存主字体缺失字符的回退字体；`PortableEditorSettings::fallback_font` 随便携设置导出导入，旧导出缺失时为空。导入校验与编辑器主字体一致（长度上限 256、不含路径分隔符与控制字符）。界面将主字体与回退字体组合为按优先级排列的 CSS `font-family` 列表，首选家族保留在前，NSH 按字符选择首个已安装家族并在名称不可用时跳过该家族回退到平台字体。
- `IdePreferences::pinned_stripe_tools`（`Option<BTreeSet<String>>`，`#[serde(default)]`）记录用户自定义固定的工具条入口键；为 `None` 时沿用左侧和底部工具栏的精简默认固定布局。
- `CustomizationPreferences::live_templates` 使用显式 `LiveTemplateGroup` 保存用户命名分组，`LiveTemplate.group` 指向组名，`contexts` 保存适用语言上下文（`*` 表示 Everywhere），`reformat` 保存展开时是否按文档代码风格重新格式化（缺省关闭，兼容旧偏好），`variables` 保存用户定义 `$NAME$` 变量的默认值与停靠顺序；`template_variables` / `effective_template_variables` 从正文识别去重变量（忽略 `$END$`、内置变量与转义美元），`valid_template_variables` 校验空名、非法字符、保留名与重复名，`rename_template_variables` 在单次扫描中同步重命名正文变量并保留转义。读取旧版仅按 `language` 隐式分组的偏好时自动生成默认分组并补齐成员关系，序列化保留分组顺序、组内成员与变量配置。`LiveTemplates::has_all_defaults` 按内置上下文集与缩写判断默认模板是否齐全，`LiveTemplates::restore_missing_defaults` 仅追加缺失的内置分组与模板，不改动自定义项、已有分组或对现有模板的编辑。`live_template_contexts_overlap` 判断两个适用范围是否可能在同一语言生效；`live_template_abbreviation_taken` 与 `unique_live_template_abbreviation` 在重叠语境范围内为副本生成不含空格且非空的唯一缩写，沿用 `_copy`、`_copy1`、`_copy2` 递增并避免对已带 `_copy` 或数字后缀的名称重复叠加或解析超长数字。 `LiveTemplateItem` 随目录传递自定义模板的 `reformat` 标记。
- `CustomizationPreferences::file_templates` 以 `FileTemplates` 保存文件与代码模板。顶层 `header` / `items` 保留内置默认方案内容以兼容旧偏好，`active_scheme` 为空表示默认方案，`schemes` 保存命名项目方案（`FileTemplateScheme` 含名称、文件头、模板列表与包含列表），`includes` 保存命名复用片段（`FileTemplateInclude`）。`FileTemplates` 的 `header()` / `items()` / `includes()` 与对应 `_mut` 方法按当前方案读写，`select_scheme`、`create_scheme`、`delete_active_scheme` 管理方案切换与复制；新增字段均带 `serde(default)`。文件模板与子文件正文使用字面量 `#parse("Name")` 引用包含片段，`expand_file_template_includes` 按引用出现顺序深度优先展开并递归处理嵌套引用，返回结构化 `IncludeError::Missing` / `IncludeError::Cyclic`；`valid_include_name`、`valid_file_template_scheme_name` 与 `file_template_include_diagnostics` 提供名称校验和按模板/子文件/包含顺序去重的缺失、循环诊断，生成文件前据此拒绝无效引用。`available_file_template_name` 与 `FileTemplates::available_duplicate_name` 按当前方案的现有模板（去首尾空白、忽略大小写）生成唯一副本名：去掉已有 `(N)` 副本后缀后从最小的可用序号（从 2 开始）选择，重复复制不会嵌套后缀，删除中间副本后释放的序号可复用。
- `IdePreferences::application_agent` 保存独立的 `ApplicationAgentPreferences`，其中 `agreement_accepted` 只记录用户是否明确接受 Application Agent 首次使用合作协议；它与 AI 助手服务配置分离，拒绝、取消或未接受都不会修改助手设置。
- `IdePreferences::programming_agent` 保存独立的 `ProgrammingAgentPreferences`：`agreement_accepted` 记录左侧编程智能体的首次使用协议接受状态，`data_analysis_enabled` 是独立且默认关闭的数据分析选择；二者都不修改 AI 助手配置或 Application Agent 协议状态。
- `IdePreferences::inspection_highlighting`（`BTreeMap<String, EditorHighlightStyle>`，`#[serde(default)]`）按规则编码保存编辑器高亮样式，缺省与 `EditorHighlightStyle::Default` 均跟随诊断严重级别；`EditorHighlightStyle::effective_severity` 只用于编辑器渲染，无高亮返回 `None`，不修改 `Diagnostic`、导出结果或构建策略。
- `IdePreferences::power_save_mode`（`#[serde(default)]`）是 IDE 全局的省电模式开关，默认关闭；开启后界面延后自动文档分析、编辑器装饰、工作区索引、测试发现和 Git 状态刷新，并在退出时只刷新最新文档。显式构建、查找、检查、保存与文件冲突检测不受影响，且与模拟器电源设置相互独立。
- `IdePreferences::inspection_profiles` 按工程根目录保存检查方案（`InspectionProfiles`）。每个方案（`Project`、`Default` 与命名方案）除规则覆写快照外，还通过 `project_disable_new`、`default_disable_new` 与 `named_disable_new` 保存「默认禁用新增检查」策略，默认关闭且使用 `serde(default)` 兼容旧版已保存方案。策略开启时方案快照记录已有规则，后续新出现的规则默认禁用并可单独启用；切换方案、应用与取消保持各方案范围。便携设置导出与导入仍不包含工程级检查方案和该策略，单个方案的导出与导入使用上述 `InspectionProfileDocument` 交换格式。 单个方案的导出与导入使用上述 `InspectionProfileDocument` 交换格式。
- `IdePreferences::ide_inspection_profiles`（`IdeInspectionProfiles`，包含 `named` 与 `named_disable_new`）保存 IDE 级共享检查方案，可在所有工程中选用；`InspectionProfile::Ide(name)` 表示当前工程正在使用 IDE 级方案。方案名称在各自范围内大小写不敏感地唯一，保留名（`Project Default`、`Default` 及其本地化名称）不可用于命名方案；IDE 级方案与工程级方案分属独立命名空间，默认使用 `copy`、`copy1` 等后缀生成不冲突的建议名。从工程方案复制到 IDE 范围时保留原工程方案快照，IDE 级方案在应用时同步当前规则并在切换工程后可见；删除或重命名会同步其他工程中的活动引用。IDE 级方案同样不进入便携设置。
- `IdePreferences::new_project_inspection_profiles` 与 `new_project_inspection_scopes` 保存未打开工程时编辑的新工程默认检查方案与命名作用域，复用 `InspectionProfiles` / `InspectionScope` 结构且默认使用内置规则默认状态；它们只在 Welcome 状态的设置草稿中修改，应用后随新建工程写入工程级检查方案和 `code-linter.json5` 覆写，不修改当前或历史工程条目，也不进入便携设置。
- `ProjectService` 的默认读取方法返回默认键位和空缺的会话，未实现的保存方法返回 `CoreError::NotImplemented`。

## 工程变体与增量创建

`ProjectInfo.products` 保存 `Vec<ProductInfo>`。通过 `name` 选取产品后，可读 `signing_config`、`bundle_name`、`compile_sdk_version`、`compatible_sdk_version` 与 `runtime_os`。SDK 的数值和字符串统一以字符串表示。`ModuleInfo.targets` 改用 `Vec<ModuleTargetInfo>`，调用 `target.applies_to(product_name)` 判断可用性，空映射适用于全部产品。插件接口继续提供目标名称和首个适用产品的 SDK。

`ProjectService` 提供以下对象安全的方法，默认实现返回 `NotImplemented`。成功时 `ScaffoldResult` 包含重读的工程、应打开的源文件与本次实际变动的文件路径。

```rust
fn add_module(&self, root: &Path, config: &NewModuleConfig) -> CoreResult<ScaffoldResult>;
fn add_page(&self, root: &Path, config: &NewPageConfig) -> CoreResult<ScaffoldResult>;
fn add_ability(&self, root: &Path, config: &NewAbilityConfig) -> CoreResult<ScaffoldResult>;
```

`NewModuleConfig.directory` 是相对于工程根的父目录。`NewPageConfig` 和 `NewAbilityConfig` 通过模块名定位，`directory` 相对于该模块的 `src/main/ets`。调用方提供不含扩展名的名称。

### 服务卡片与清单契约

[卡片与清单模型](../crates/core/src/model/manifest.rs)定义 `NewWidgetConfig`、`WidgetTemplate`、`ManifestKind` 和 `ManifestCatalog`。`ProjectService::add_widget` 返回与其他增量创建操作相同的 `ScaffoldResult`。`read_manifest` 和 `patch_manifest` 在调用方提供的文本与结构化数据间转换，磁盘写入仍由编辑器的保存流程负责。`manifest_catalog` 按模块与 SDK 路径获取权限和设备能力。

## 1. 文件结构

| 文件 | 职责 |
| :--- | :--- |
| [../crates/core/src/lib.rs](../crates/core/src/lib.rs) | 导出错误类型、领域模型 DTO 与全部服务 Trait |
| [../crates/core/src/error.rs](../crates/core/src/error.rs) | 统一错误枚举 `CoreError`（`NotImplemented` / `InvalidInput` / `ProcessFailed` / `Internal`）与 `CoreResult<T>` |
| [../crates/core/src/model/mod.rs](../crates/core/src/model/mod.rs) | 声明领域子模块并统一重导出全部跨模块数据 DTO |
| [../crates/core/src/model/lsp.rs](../crates/core/src/model/lsp.rs) | LSP 领域 DTO（`LanguageId`、诊断、补全、位置范围、跳转、悬浮，以及 `WorkspaceEdit` / `TextEdit` / `FileEdit` / `CodeAction` / `SignatureHelp` / `InlayHint` / `FoldingRange` / `WorkspaceSymbol`） |
| [../crates/core/src/model/project.rs](../crates/core/src/model/project.rs) | 工程与工具链领域 DTO（模块、工程信息、模板配置、页面/扩展/Kit/NAPI 配置、全文检索、本地历史、Git 提交、资源索引、大纲、工具链设置、语言工具链报告、OHPM 分作用域依赖、仓库、分类树与分类包目录、包详情元数据、版本更新日志与 README） |
| [../crates/core/src/model/resource.rs](../crates/core/src/model/resource.rs) | 资源目录限定词模型（`ResourceQualifier` 及各枚举）与目录名生成/解析 |
| [../crates/core/src/model/build.rs](../crates/core/src/model/build.rs) | 构建与签名领域 DTO（`BuildTarget`、`BuildArtifact`、`SigningConfig`、`BuildRequest`、`BuildReport`） |
| [签名模型](../crates/core/src/model/signing.rs) | `SigningSettings` 与 `ProductSigning` 保存配置和产品映射，`KeyRequest`、`CertificateInfo` 和 `SignatureVerification` 描述密钥请求、证书和验签结果。可选 `SigningProvider` 暴露本地工具，`RemoteSigner` 由宿主注入。 |
| [../crates/core/src/model/device.rs](../crates/core/src/model/device.rs) | 设备与诊断领域 DTO（`HiLogLevel`、`HiLogEntry`、`LaunchConfig`、`DeviceState`、`DeviceInfo`、`UiRect`、`UiInspectorNode`、`UiInspectorSnapshot`、`hit_test_ui_nodes`、`FaultLogSummary`） |
| [../crates/core/src/model/debug.rs](../crates/core/src/model/debug.rs) | 调试领域 DTO（后端类型、断点、栈帧、作用域、变量与调试会话快照/配置/句柄） |
| [../crates/core/src/model/event.rs](../crates/core/src/model/event.rs) | 事件、预览与性能分析领域 DTO（`IdeEvent`、`LogRecordLevel`、`PreviewState`、`PreviewNode`、`PreviewSnapshot`、`ProfileSampleKind`、`ProfileHotspot`、`ProfileReport`） |
| [plugin/mod.rs](../crates/core/src/plugin/mod.rs) | `PluginService`、插件目录快照、条件、请求与响应 |
| [plugin/protocol.rs](../crates/core/src/plugin/protocol.rs) | `Dependency`、`DependencyState`、`Language`、`Extension` 与版本化消息 |
| [plugin/report.rs](../crates/core/src/plugin/report.rs) | Wasm 和本机工具共享的测试与版本控制报告 |
| [plugin/tools.rs](../crates/core/src/plugin/tools.rs) | `ToolService`、本地工具请求与调试结果 |
| [../crates/core/src/services.rs](../crates/core/src/services.rs) | 跨模块服务接口 Trait 与聚合容器 `AppServices` |

---

## 2. 核心领域模型与服务容器

### 2.1 `AppServices`（后端服务与插件服务）

`AppServices`（[../crates/core/src/services.rs](../crates/core/src/services.rs)）持有后端和插件服务引用，由宿主入口（如 `crates/desktop`）装配并注入 `crates/ui`：

- `plugins: Arc<dyn plugin::PluginService>` 提供快照、管理和分发。无插件环境可使用 `Arc::new(plugin::NoPlugins)`。
- `plugin_tools: Arc<dyn plugin::ToolService>` 负责列举和执行已授权的本机工具。无工具环境使用 `Arc::new(plugin::NoTools)`。
- `syntax: Arc<dyn SyntaxService>` 通过[独立语法契约](../crates/core/src/syntax.rs)提供文件识别、UTF-8 字节区间着色和文档结构。插件使用 `plugin:<id>` 选择语法，`PluginService::grammar_bytes` 只按当前代号与语言 ID 取得共享字节。无界面的测试宿主可注入 `NoSyntax`。
- `tests: Arc<dyn TestService>` 提供 [Hypium 测试生成、发现、运行事件、报告导出与覆盖率](module-test.md)。
- `lsp: Arc<dyn LspService>` — 文档同步、格式化、Lint、补全、Hover、定义跳转、查找引用（`references`）、符号重命名（`rename` → `WorkspaceEdit`）、Code Actions、签名帮助、Inlay Hints、折叠范围、工作区符号与 `$r()` 资源索引注入（`update_resource_index`）
- `ProjectService::project_template_hint(&self, root: &Path) -> Option<ProjectTemplateKind>` 为欢迎页提供最近项目的模板提示。默认返回 `None`，实现方可选择支持。
- `project: Arc<dyn ProjectService>` — 工程解析、多模板脚手架创建（`create_project`）、文件 CRUD（含原始字节写入 `write_project_file_bytes`、带保存前本地历史记录的 `write_history_bytes_document` / `write_history_encoded_document`）、`$r()` 索引、大纲、工作区检索与替换（`search_workspace`、`preview_workspace_replace`、`replace_workspace_text`）、资源编辑与缩略图（`resource_catalog`、`upsert_resource`、`resource_thumbnail`）、OHPM 模块与分作用域依赖读写（`update_ohpm_dependency_scoped`）、仓库搜索、分类树与分类包目录（`fetch_ohpm_categories`）、包详情元数据、指定版本更新日志与 README 读取（`fetch_ohpm_package_detail` / `fetch_ohpm_package_changelog` / `fetch_ohpm_package_readme`）及私服地址持久化、SQLite 历史/设置/本地历史快照（`save_local_history` / `save_local_history_bytes` / `save_local_history_encoded` / `list_local_history`）、Git 操作（`git_branch` / `git_clone` / `git_file_history` / `git_diff_file` / `git_show_file_at_commit` / `git_rollback_file`）、目录对比与同步（`compare_directories` / `sync_comparison_entry` / `write_compare_file`）及磁盘监听
- `build: Arc<dyn BuildService>` — `run_sync` / `run_build` / `run_sync_for` / `run_ohpm_rs` / `run_restool` / `drain_output` / `cancel_active` / `signing_provider`；`arkdown_version` 只读探测版本，`arkdown_install_plan` 返回 `ToolInstallPlan`（展示命令、目标目录、执行参数与可选前缀），构造计划不启动任何进程，`install_arkdown` 仅在用户授权后执行安装，`cancel_tool_installs` 供宿主退出时终止并回收已运行的安装进程树（不启动新安装，也不影响构建）
- `device: Arc<dyn DeviceService>` — `emulators` / `configure_toolchain` / `list_devices` / `install_package` / `launch_ability` / `port_forward` / `resolve_pid` / `start_hilog` / `drain_hilog` / `stop_hilog` / `dump_ui_layout` / `pull_fault_logs`
- `dap: Arc<dyn DapService>` — DAP/CDP 调试会话管理、断点与单步求值（Phase 5）
- `preview: Arc<dyn PreviewService>` — 通过 `render_snapshot` 解析目标，单视口可使用 `reload_preview`、`send_input` 和 `poll_preview`。多视口通过 `reload_profiles`、`send_profile_input` 和 `poll_profile` 按索引管理[预览请求、输入和像素帧](../crates/core/src/model/preview.rs)。`preview_entry_problem` 在启动前区分非模块文件与不支持的预览文件，`PreviewUpdate.failure` 携带分类原因、出错入口和关键错误行。工程服务的 `take_preview_changed` 用于消费合并后的源码和资源变更。
- `profiler: Arc<dyn ProfilerService>` — 性能采样启停、最新报告查询 `latest_report` 与 `.cpuprofile` 解析 `parse_cpuprofile`（Phase 6）
- `terminal: Arc<dyn TerminalService>` — PTY 会话开/写/调整尺寸/读取/关闭。通过 `open_terminal(TerminalLaunch)` 传入目录、工具链、环境与网格大小。`TerminalTarget` 区分本地 Shell 路径与 HDC 设备标识，旧服务仍可通过默认实现处理本地会话。
  - `shells(&self) -> Vec<PathBuf>` 提供可选择的 Shell。
  - `open_session(&self, cwd: &Path, shell: Option<&Path>, cols: u16, rows: u16) -> CoreResult<u64>` 在指定目录启动会话。传入 `None` 使用默认 Shell。
  - `drain_output(&self, session_id: u64) -> CoreResult<Option<Vec<u8>>>` 返回原始字节。空数组表示暂时无输出，`None` 表示所有尾部数据已读完且会话结束。
- `log: Arc<dyn LogService>` — 日志记录等级切换、目录查询、文件日志读写与最近错误读取
- `cj: Arc<dyn LanguageToolchainService>` — 仓颉（`open-deveco-cj`）工具链探测、构建和格式化
- `rs: Arc<dyn LanguageToolchainService>` — 鸿蒙 Rust（`open-deveco-rs`）工具链探测、构建和格式化
- `cpp: Arc<dyn LanguageToolchainService>` — C/C++ Native NDK（`open-deveco-cpp`）工具链探测、构建和格式化

`LanguageBuildRequest` 传递子工程目录、工具链设置、取消标志与逐行回调。`LanguageToolchainService::run` 接受 `LanguageBuildAction`，`run_build` 和 `run_clean` 为快捷入口。`LanguageBuildReport` 保留成功标志、诊断与产物。`format_file` 处理内存文本，`detect_bindings` 与 `generate_bindings` 分别检查和生成互操作文件。`clang_tidy_config` 与 `clang_tidy` 为 C/C++ 提供 `.clang-tidy` 发现和工程检查诊断。默认实现对未支持的操作返回 `NotImplemented`，检测不到绑定时返回空列表。`CppLanguage` 在成员生成之外暴露 `refactor`（`RefactorKind`）、`napi_binding` 与 `clang_tidy_config`，供 UI 和检查面板统一调用。

### 2.2 Phase 6 新增核心 DTO（`model/`）

- **OHPM 依赖作用域**：`OhpmDepScope`（`Dependencies` / `DevDependencies` / `DynamicDependencies`），`OhpmModuleDeps` 同步扩展 `dev_dependencies` 与 `dynamic_dependencies`。`OhpmCategory` 与 `OhpmCategoryCatalog` 描述仓库返回的分类树、分类直属包名、优选包卡片及 `available` 可用标志；`ProjectService::fetch_ohpm_categories` 在仓库未发布分类元数据时返回 `available = false`。
- **工程模板与新建**：`ProjectTemplateKind`（`EmptyAbility` / `AtomicService` / `NativeCpp` / `RustNative` / `CangjieInterop`）、`NewProjectConfig`；`ProjectOptions::cpp_std` 为 `0`（`CPP_STANDARD_DEFAULT`）时沿用工具链默认 C++ 标准，显式选项限定为 `CPP_STANDARD_CHOICES` 中的 `11 / 14 / 17 / 20 / 23`；`NewKitConfig` / `KitTemplateKind::AvSession`、`NewNapiConfig`、`ExtensionAbilityTemplateKind` 的 Agent/AgentUI 模板，以及 `PageKind` 的 Shared/Package/Map/Payment/IAP 类型。
- **资源限定词**：[资源模型](../crates/core/src/model/resource.rs) 的 `ResourceQualifier`、`ResourceOrientation`、`ResourceDevice`、`ResourceColorMode` 与 `ResourceDensity` 共同生成并校验 `mcc/mnc-language_script_region-orientation-device-mode-density` 顺序的目录名，项目扫描与 UI 向导共用同一实现。
- **可取消创建**：`ProjectService` 的 `*_with_progress` 方法、`create_project_with_progress` 与 `create_project_with_entry_with_progress` 接收 `TaskContext`，默认实现在运行前检查取消；`ProjectManager` 在脚手架写入阶段持续检查取消并回滚未完成目录。
- [检索和资源模型](../crates/core/src/model/search.rs) 中的 `WorkspaceSearchOptions` 描述查询条件（含 `SearchLexicalScope` 注释/字符串字面量范围），`WorkspaceReplaceRequest` 指定单项或全部替换，`WorkspaceReplacePreview` 按文件汇总待确认改动，`WorkspaceReplaceReport` 返回变更路径与替换次数。`ResourceCatalog`、`ResourceEdit` 和 `ResourceThumbnail` 分别描述目录与引用、按原值校验的写入和解码后的图像。
- [图片转换模型](../crates/core/src/model/media_convert.rs) 中的 `ImageConvertRequest`、`ImageConvertOptions`、`ImageConvertItem`、`ImageConvertReport` 与 `ImageConvertPreview` 描述 PNG/JPG/WebP 到 WebP 或 PNG 的批量转换。`ProjectService::estimate_image_conversion` 在内存中编码并返回单张与总体字节预估，`convert_images` 写入不覆盖已有目标的新文件并逐项报告失败，`preview_image_conversion` 返回单张候选输出的解码像素供对话框对照预览；不实现的服务默认返回 `NotImplemented`。
- **全文检索与版本控制**：`WorkspaceSearchMatch`、`LocalHistoryEntry`、`GitCommitEntry`。
- `DeviceService::watch_ui_inspector` 在工作线程接收选项和快照回调。选项返回 `None` 时结束会话。静态抓取、实时检查与 `load_ui_snapshot`、`save_ui_snapshot` 共用同一快照模型。
- **Previewer / Inspector / Profiler**：`PreviewNode`、`PreviewSnapshot`、`UiRect`、`UiInspectorNode`、`UiInspectorSnapshot`、`InspectorOptions`、`InspectorSource`、`StateBindingEntry`、`InspectorEvent`、`FaultLogSummary`、`ProfileHotspot`、`ProfileReport`。

---

### 2.3 编译与接口变更

组装 `AppServices` 时补充 `syntax`、`plugins` 与 `plugin_tools`。手写 `WorkspaceEdit` 时设置 `snapshot: None` 或使用 `..Default::default()`。插件批量编辑应保留 LSP 返回的快照。`LspService::set_workspace_files` 和 `LspService::index_workspace` 用于替换工作区文件清单和后台构建索引。`ToolResult::Report` 包含测试或 VCS 结果，`BottomTab::Reports` 是对应的工作台标签。

## 3. 协同修改约定

- **只放契约，不放实现**：禁止在 `crates/core` 中引入文件解析库、数据库驱动或子进程调用。
- **演进 Trait 时优先提供默认方法或同步更新所有实现方**：修改 Trait 签名后需检查 `crates/ui/src/services.rs` 中的 `FallbackStub` 以及对应业务 Crate。
- **测试命令**：`cargo test -p open-deveco-core`

## 4. 插件协议

`plugin::marketplace` 定义宿主市场契约。`PluginService::marketplace_settings`、`marketplace` 和 `marketplace_installation` 从内存返回仓库设置、筛选结果和已安装版本来源。`MarketplaceCatalog` 区分每个源的错误、可用性、分类、详情与需要重新授权的更新。`configure_marketplace`、`refresh_marketplace`、`marketplace_image`、`install_marketplace` 与 `rollback_marketplace` 可能阻塞，由宿主在后台调用。未启用市场的实现可保留默认方法。这些接口不进入插件 WIT 或来宾权限表。

`open_deveco_core::plugin` 统一定义共享 DTO 和服务契约。`ide` 特性默认启用，包含通用 IDE 领域模型、服务聚合和需要调试模型的 `ToolService`。工作区依赖关闭默认特性，各 IDE crate 显式启用 `ide`。独立[宿主](module-plugin.md)与 [SDK](module-plugin-sdk.md) 只使用插件协议，彼此独立。单独检查插件目标可避免桌面构建时的 Cargo 特性合并。

```bash
cargo test -p open-deveco-core --no-default-features
cargo tree -p demo-tools --target wasm32-wasip2 -e features
```

### 版本与数据流

- 清单的 `schema_version = 1` 约束 TOML 字段，`api_version` 约束宿主 API 的 SemVer 版本（当前 `1.7.0`），`version` 使用插件自己的 SemVer。新主版本需要保留受支持的旧版解码器或明确拒绝加载。
- `PluginService::catalog()` 返回 `Arc<Catalog>`。注册表变更会发布新一代快照。UI 与 LSP 从同一份快照取语言、命令、菜单、主题和扩展。停用的插件只保留管理信息。读取、筛选、菜单开合都不进入 Wasm。`PluginInfo.global_authorized`、`workspace_authorized`、`workspace_grants` 与 `workspace_only` 区分全局授权、当前项目授权和其他项目的授权；`enable_in_workspace` 只添加当前项目授权，`disable_in_workspace` 只撤销当前项目授权，`set_enabled` 管理全局授权并保留全量撤销语义。
- `PluginService::source_status` 返回 `PluginSourceStatus`：离线源配置路径、`file_error`、有效源数量及逐条 `PluginSourceIssue`。无效条目被隔离且不占用可解析 ID，使有效离线源、磁盘安装与其余插件管理继续工作。
- `Setting` 描述布尔、整数、浮点、字符串与数组字段，可声明 `kind`/`items`、数值与数量范围、`format`（密码、文件/目录/路径选择器）、`section`/`subsection` 与 `order`；`PluginManifest::migrate_settings` 提供温和 schema 迁移，`effective_scoped_settings` 合并全局与工作区覆盖。`PluginInfo` 同时发布有效值、全局值和当前工作区覆盖；`PluginService::set_workspace_settings` 写入工作区层，`subscribe_changes` 与 `take_catalog_change` 发布目录变更事件。
- [host.rs](../crates/core/src/plugin/host.rs) 定义 `HostCall`、`HostOptions`、`Project`、`SyntaxNode`、`HostEvent`，以及 API 1.7 的 `HttpMethod`、`HttpResponse`、`NotificationAction`、`PluginNotification`、`PluginTaskUpdate` 与 `PluginUiEvent`。`PluginService::set_project` 只接收当前根目录的工程模型。宿主和 SDK 共用协议，SDK 无需启用 `ide` 特性。
- `Catalog::language_targets` 返回文件所属语言族和具体语言。`providers_for_path` 枚举附加服务，不改变文件的主语言。内置插件用 `PluginInfo.builtin` 标识，禁用后 `Catalog.builtin_languages` 保持为真，以免独立模式的默认服务重新启用。
- 每次调用携带快照的 `generation`。宿主在任务开始前和返回后检查版本，UI 在应用编辑前还要核对文档、选区与内容。独立调用方传 0 时，宿主使用当前代。
- [WIT 接口](../crates/plugin-sdk/wit/extension.wit) 定义 `invoke-v1` 函数。SDK 在 JSON 中传递 `Request`、`Response` 及获准的私有存储快照。语言行列从零开始，列按 UTF-16 计算，语义高亮范围按 UTF-8 字节计算。插件无权持有编辑器的句柄。一次命令只能替换触发时选中的文本，宿主负责撤销与焦点。

| 请求 | 选择方式 | 返回值 |
| --- | --- | --- |
| `command` | `command` 为具名 ID，`data.location` 为菜单位置，默认命令面板 | 可带 `message`、`replace_selection`、`data.panel` |
| 语言回调 | `kind` 是清单列出的提供方，`language` 是语言 ID | `data` 承载 LSP 风格的结果，格式化返回文本 |
| `editor` | `command` 是已声明的自定义编辑器 ID | 返回 `data.panel`，具有编辑权限的提交可携带 `data.editor.text` |
| `service`、`serviceResult` | 仅宿主可分发的服务调用与返回 | 服务端只收到显式输入，客户端通过 `data.result` 接收结果 |
| `extension` | `command` 为具体贡献 ID，`data` 为调用方显式传入的数据 | `data` 按扩展点约定解码 |

`ToolRequest.operation` 使用 [TestRequest](../crates/core/src/plugin/report.rs) 区分整组运行、发现和单个用例。测试结果采用 `ToolReport::Tests`，变更采用 `ToolReport::Changes`。`ToolAction` 的 `test_cases`、`test_debug` 和 `discovery_events` 分别描述用例操作、用户配置的调试绑定和允许触发发现的事件 ID。只有启用 `ide` 的宿主使用 `ToolService`，通用报告结构也可供 SDK 使用。

### 菜单表达式

`when` 控制可见性，`enable_when` 控制可用性。命令条件与菜单条件同时生效，宿主调度前复查。支持字符串、布尔与数字比较：`language == "demo"`、`resource.filename == "Demofile"`、`resource.extension == "ets"`、`resource.isDirectory`、`editor.hasSelection`、`editor.readOnly`、`editor.view == "example.demo-tools.editor"`、`workspace.open`、`workspace.hasFile`、`debug.active`、`debug.paused`、`build.running`、`os == "macos"`、`setting.<name>` 以及动态上下文键（裸 `key` 需要带命名空间，如 `example.ready`，或写成 `ready == true`）。插件通过 `host.context` 权限调用 `host::set_context` 发布动态值；内置命名空间 `workspace.`、`resource.`、`editor.`、`setting.`、`debug.`、`build.`、`host.`、`plugin.` 与 `language`/`os` 不可覆盖，旧代际的值随注册表变更失效。允许单个前置 `!`，先计算 `&&` 再计算 `||`。清单解析时校验，表达式上限 1024 字节，禁止任意脚本。

`editor.context`、`editorTab.context`、`projectTree.context`、`toolbar`、`statusBar` 按组、顺序、命令 ID 排列。`[[action_groups]]` 可在同一位置声明可嵌套子菜单（`parent` 引用同插件父组，`when`/`enable_when` 和顺序保存到目录快照）；命令可声明 `icon`、`description` 与多语言 `descriptions`。主菜单支持 `menu.file`、`menu.view`、`menu.code`、`menu.build`、`menu.run`、`menu.tools`、`menu.help`。所有命令默认出现在 `commandPalette`，显式菜单可以进一步限制。内置快捷键与系统保留组合优先。

`plugin::ui` 定义面向 shell 的 DTO：`ProjectViewDecoratorConfig`/`NodeDecoration`、`TreeProviderConfig`/`ProviderTreeNode`、`SearchEverywhereConfig`/`SearchEverywhereItem` 等，宿主校验回调结果的大小、字符、颜色和相对路径。`plugin::manifest` 提供 `ProjectTemplateV2`（多文件模块/项目、`fields` 向导字段与 `{{project}}`/`{{module}}`/`{{projectName}}`/`{{bundle}}` 占位符替换）及 `ProjectFileTemplateGroup`。`PluginService::context_values` 以只读内存快照提供当前代际的动态上下文。

## 插件 API 1.6

`plugin::psi` 和 `plugin::refactor` 定义节点身份、编辑动作、输入快照、修改计划和冲突。`plugin::coverage` 统一行、分支、函数位置与命中统计。`plugin::vcs` 定义读写操作和结果，确认凭证不跨 Wasm 边界。SDK 只依赖可移植协议。启用 IDE 功能后，通过 `SyntaxService::syntax_tree`、`LspService::refactor`、`ToolService::vcs` 和 `ProjectService::git_vcs` 连接实现。

## Git 工作区契约

内置 Git 与插件共享 [VCS 类型](../crates/core/src/plugin/vcs.rs)。宿主使用 `ProjectService::git_vcs(&self, workspace_root: &Path, request: &Request) -> CoreResult<Response>`。`Operation` 枚举覆盖读取、预览和确认。每个变更都用 `VcsChange` 表示，`staged` 区分索引与工作树，`previous` 保存重命名前路径。`GitRef` 区分本地分支、远程跟踪分支与标签。`GraphRow` 提供提交、父提交 ID、提交时间戳和引用。`Operation::GraphPage` 接收 `LogFilter`，按作者、天数、合并状态和 `LogSearch` 过滤。`AuthorFilter` 区分所有作者、按各仓库邮箱匹配本人和字面文本。`MergeDocument` 包含当前与传入引用名、三方文本、工作文件快照和冲突区间。

[Git 工作流类型](../crates/core/src/plugin/vcs/workflows.rs)仅供宿主使用。`Operation::Query` 读取 `Response::Snapshot` 或差异。`Progress` 区分合并、变基、拣选和还原。`Query::Details` 按提交读取多行正文、真实父节点及包含它的引用，`Query::Console` 仅返回当前仓库的内存记录；`SavedFiles` 与 `SavedFileDiff` 展开每条储藏/搁板记录的文件清单及单文件补丁。`PushTarget` 定义源分支、远端、目标分支、设置上游和强制推送租约。`CommitOptions` 约束修改上次提交、作者、签署和跳过钩子等参数。变更列表的 `Request::Check` 和 `PreparedSources` 将检查输入绑定到私有索引树和列表版本。`Operation::Workflow` 复用预览确认契约，记录远端、储藏、补丁、引用和历史写操作的具体目标；`StashFiles`、`RestoreSelected`、`UnstashBranch`、`ClearStashes`、`Ignore`、`DeleteUntracked`、`Discard` 与 `ResolveNonConflicting` 覆盖选定文件储藏、逐文件恢复、储藏为分支、添加 `.gitignore`、删除未跟踪文件和批量合并非冲突冲突区。`CommitSource` 保存本次代码检查的文件名和正文。工作流请求、快照和确认凭据均不向扩展序列化。

- `ProjectService::watch_folders(&self, folders: &[PathBuf]) -> CoreResult<()>` 监听打开的目录。默认实现只支持单目录。
- `ProjectService::git_roots(&self, folders: &[PathBuf]) -> CoreResult<Vec<PathBuf>>` 返回去重的工作树根目录。内置 Git 访问这些根目录，插件授权范围仍限于主工程。
- `ProjectService::git_init(&self, folder: &Path) -> CoreResult<()>` 在指定目录初始化空仓库。
- `ProjectService::take_git_changed(&self) -> bool` 消费索引和引用变化。默认返回 `false`。
- `ProjectService::git_lint_changes(&self, root: &Path) -> CoreResult<Vec<LintChange>>` 返回 Git 工作树中相对 HEAD 的源码快照。`LintChange` 包含仓库相对路径 `relative_path: PathBuf`、已保存的文本 `source: String` 和从零开始、左闭右开的变更范围 `lines: Vec<Range<u32>>`。
- `ProjectService::git_line_changes(&self, workspace_root: &Path, relative_path: &str, buffer: &str, annotate: bool) -> CoreResult<GitEditorInfo>` 返回相对 HEAD 的零基行区间与可选的逐行作者信息。`BlameLine.line` 遵循 Git 的一基行号。`ProjectService::git_editor_info` 在一次比较中附带 `AnnotateOptions`（忽略空白、文件内/跨文件移动检测）；`BlameLine` 同时提供作者与提交时间戳、上一修订 `previous`、重命名路径 `previous_path` 和提交时的 `filename`。`ProjectService::git_annotate_revision` 读取指定历史提交的文件正文与逐行追溯结果 `AnnotatedRevision`，用于编辑器与 `Annotate Previous Revision` 的递归历史视图。
- 新增的本机操作和结果通过 `#[serde(skip)]` 与 Wasm 隔离。提供方 v1 的允许清单保持不变。Rust 侧穷举 `Operation` 或 `Response` 的调用方需处理新增变体，手工构建 `Preview` 时需补充 `patch: Option<String>`。插件不能传入确认或覆盖待执行补丁。

## 应用体检和绘制区域

[CodeScanner 契约](../crates/core/src/codescanner.rs) 与 [WhiteScan 契约](../crates/core/src/whitescan.rs) 由 `ide` 特性启用。前者定义扫描配置、类别、风险、`CodeScannerSeverity` 级别与风险到 Fatal/Error/Warn 的映射、发现项、建议修复、引擎上报的 `CodeScannerTrace` / `CodeScannerTraceStep` 执行轨迹、报告、导出格式与外部扫描器 Trait。`CodeScannerFinding::reported_trace` 仅在轨迹包含步骤时返回路径，缺失或空轨迹不得由结果位置推断；后者定义信任条目、人工确认项、模块选项、请求/报告与保留注释的规则合并函数。

[质量契约](../crates/core/src/quality.rs) 由 `ide` 特性启用。`AppQualityRequest` 捕获启动目标、模块、可选 HAP 和本次 `QualitySettings`。`ProfilerService::analyze_quality` 接收请求和原子取消标志。`AppQualityReport` 的检查项包含阈值、观测值、结论和可选工程相对位置，`UxViolation` 引用报告内页码及对应节点。页码与节点索引从 0 开始，源码行列从 1 开始。序列化时跳过原始页面及图片。

`capture_graphics` 生成 `GraphicsFrameCapture`，`overdraw` 按前 N 个绘制步骤返回 `OverdrawRegion`。未实现采集的宿主可沿用默认方法。详见[性能模块](module-profiler.md)。

## 故障日志

[FaultLog 模型](../crates/core/src/faultlog.rs) 中，`FaultLogOptions` 指定符号目录、Source Map 和取消标记。`ProfilerService::symbolicate_faultlog` 返回 `SymbolicatedFaultLog`，每个 `CrashStackFrame` 保留原始帧、符号及可用的 1 基行列。`in_project` 表示该文件已解析到当前工程内。

## 构建与部署契约

`BuildBackend` 区分默认的 Arkdown 和兼容工程脚本的 Hvigor。运行配置通过 `build_backend` 覆盖工具链默认值，`auto_apply` 控制是否在保存后自动推送补丁。任务面板通过 `BuildService::hvigor_tasks` 和 `BuildService::run_hvigor_task` 读取及执行 `HvigorTask`。设备绑定签名请求使用 `DeviceService::signing_udid` 与 `RemoteSigner::provision_debug`。

`BuildTask` 区分构建、清理、重建和热重载监听，`BuildTarget` 区分 HAP、HSP、HAR、APP。`RunConfigurations` 同时持有运行配置和活动索引。`BeforeLaunchStep` 的启动前步骤覆盖构建、同步、清理、Hvigor 任务、外部工具和其他运行配置；Hvigor 任务步骤只保存任务名（工程级）或任务名与模块名（模块级），模块目标在配置产品下解析；外部工具步骤保存工作区已配置工具的 ID（`ide.external:<name>`），执行时仍兼容旧配置中的工具标题，并只接受当前工作区已授权的工具。引用其他运行配置的步骤会递归执行目标的启动前步骤，再执行应用、原生、Hvigor 任务或插件目标本身一次，并传递失败与取消；其他配置类型不能作为嵌套目标。`ProjectService` 加载与保存配置，`BuildService` 接收请求快照，`OhpmOperation` 明确区分模块安装、全工程同步、指定包安装、更新和卸载。`DeviceService::install_packages` 一次接收路径列表、替换策略和安装选项。

`DeviceService::emulators(&self) -> Option<&dyn EmulatorService>` 向支持本地模拟器的宿主开放可选服务。[`EmulatorInventory`](../crates/core/src/model/emulator.rs) 保存实例、镜像、目录、下载进度和扫描警告。`inventory` 读取内存快照，`execute` 接收 `EmulatorCommand` 并在后台执行，`cancel_download` 请求中止传输，`startup_log` 读取日志尾部，`shutdown` 结束托管会话。`EmulatorSpec` 保存持久化的硬件配置，`EmulatorInstance` 补充当前进程和连接状态。

`EmulatorService::capabilities` 返回当前托管实例的 `EmulatorCapabilities`。`control` 接收 `EmulatorControl` 命令，参数包括位置、轨迹文件、设备状态和快照操作。`playback` 读取 `GpxPlayback` 的进度、暂停状态与错误，`display_size` 查询当前屏幕宽高。调用方只传实例 ID，由[模拟器后端](module-device.md#扩展控制)选择进程和设备端点。

## 设备工具契约

`DeviceService` 以设备 ID 标识文件、应用管理和屏幕操作的目标，连接和断开使用 IP 与端口。文件列表返回 `DeviceFileEntry`，预览为 `DeviceFilePreview::Text` 或 `DeviceFilePreview::Png`。`DeviceScreen` 同时携带 PNG 数据和设备的原始像素尺寸。`save_device_screenshot` 将全分辨率截图保存为 PNG 并返回同一帧。镜像回调返回 `false` 时停止采集并完成可选的 GIF 文件。`DeviceInput` 传递原始坐标或导航键，具体命令由设备后端生成。

## 调试会话与运行中更新

`DeviceProcessInfo` 描述设备上的 PID、进程名和用户。`DeviceService` 提供进程枚举、文件推送、命令执行与端侧服务句柄 `DebugServer`。`DebugSessionConfig` 可通过 `native_symbol_dirs` 补充符号目录、通过 `lldb_remote_port` 指定设备端口。启用 `dual_mode` 后，`DapService::select_debug_engine` 切换活动引擎，快照的 `peer_status` 提供另一引擎的状态。

`ViewDebuggingFeature` 选择实时视图调试开关。`DeviceService::view_debugging_enabled(device_id, feature)` 读取设备当前状态，`set_view_debugging(device_id, feature, enabled)` 发送修改并等待设备确认。当前定义 `Overdraw`（`debug.graphic.overdraw`，匹配 `true`）、`ShowViewBoundary`（`persist.ace.debug.boundary.enabled`，匹配 `true`）、`ShowViewUpdates`（`rosen.dirtyregiondebug.enabled`，匹配 `6`）和 `ColorCache`（`rosen.drawingCache.enabledDfx`，匹配 `1`）；设置结果需包含 `success`。

`SourceBreakpoint` 以文件和从 1 开始的行号标识源码位置，默认启用。调试服务使用 `DebugSessionConfig` 接收初始断点、异常模式、产品与 Watch 表达式。`DebugSessionSnapshot` 包含线程、选中帧、作用域、变量树、Watch 结果及 `revision`，调用方只在当前暂停上下文使用变量引用。`FrameOrigin` 区分活动引擎帧和异步来源。`DapService::debug_command` 使用会话标识和快照版本校验步入目标、数据断点、内存与反汇编请求。

`BuildService::run_reloadable` 在 `BuildReport::reload_ready` 标记符号表是否可用。`BuildService::build_patch` 返回 `HotReloadPatch`，其中 `package` 交给 `DeviceService::apply_patch`，可选的 `source_map` 交给 `DapService::update_source_map`。三个服务通过宿主编排协作。

### 创建工程

[创建模型](../crates/core/src/model/creation.rs) 定义 `ProjectOptions`、`ProjectModel`、`ProjectDevice`、`ProjectSdkVersion`、`ProjectTemplateMeta` 和 `ProjectInputError`。构造 `NewProjectConfig` 时可用 `options: ProjectOptions::default()` 获取默认的 Stage 工程选项。`ProjectService` 提供 `project_sdk_versions`、`project_templates`、`project_input_error` 和可选的 `api_version_distribution`，向导通过这些接口查询本机 SDK、加载预设、校验草稿并按运行时查询带来源与更新时间戳的分发快照。`ApiVersionDistribution` 与 `ApiVersionShare` 校验来源、时间、API 唯一性和占比范围，拒绝不完整或矛盾的数据；默认实现返回 `None`，不发起网络请求，离线创建不受影响。

### 应用检查

[检查接口](../crates/core/src/inspection.rs)以设备和调试包为作用域。`DeviceService::inspect_app` 返回 `AppInspection`，数据库查询通过独立的 `SandboxDatabase` 快照完成。偏好设置修改需携带原始 `PreferencesEntry`。`ProfilerService::inspect_network` 将设备提供的 `NetworkLog` 转换为仅包含请求详情的 `NetworkCapture`。

### 欢迎页数据

`ProjectService` 通过 `load_welcome` 和 `save_welcome` 读写 `WelcomeSettings` 中的打开方式、外观、置顶和分组状态，通过 `project_directory_exists` 检查最近项目目录。`samples` 返回 `SampleProject` 元数据，`sample_readme` 按需读取说明，`clone_sample` 接收取消标记并返回可打开的工程根路径。

## 发布服务

工程服务通过 `Obfuscation` 传递模块的混淆编辑快照，通过 `ReleasePlan` 描述一个产品的模块与目标。构建服务的 `release` 接收计划列表和工具链，返回包含归档目录、模块、权限、已签名包（`packages`）与原生符号目录（`symbols`）的 `ReleaseArchive` 列表。`ProjectService::archived_releases` 返回带 `sourceMaps.map`、`nameCache.json` 和符号目录的 `ArchivedRelease` 列表，`release_symbol_dir` 解析目录对应的符号位置。`ModuleBuildOptions` 与 `StructureTarget` 描述工程结构中可编辑的模块构建选项、目标和工程构建模式选项。密钥和口令不进入发布计划或归档结果。

## 可取消的后台任务

[TaskContext](../crates/core/src/task.rs)在一次操作的调用方和后台线程之间共享进度与取消状态。独立任务创建各自的上下文，分阶段操作复用同一个上下文。服务在处理下一个文件或轮询外部进程前检查取消信号。总量未知时无需预测进度。Git 传输在进入本地收尾阶段前调用 `begin_finalization`，避免中断已经开始的合并。

语言服务与工程服务的 `*_with_progress` 方法为现有实现保留默认行为。支持增量反馈的实现通过 `report` 更新进度并响应取消请求。

## 工程树与结构导航

`ProjectService::list_project_children` 按工程相对路径返回直接子项。`external_library_roots` 返回 `ExternalLibraryRoot`，`list_library_children` 只读取指定库下的一层目录。`transfer_project_entries` 接收同一根目录中的源和目标路径对，`delete_project_entries` 接收相对路径列表。

`LspService::structure_symbols` 读取包含未保存编辑的文档，返回 `StructureSymbol`。声明范围用于判断光标所在层级，选择范围用于跳转，补充信息可显示参数或类型。

## 源码重构与导航

`LspService::breadcrumbs` 根据编辑器的文本快照提供带 UTF-16 范围的 `BreadcrumbSymbol`。由编辑器按光标位置筛选所属符号，并根据范围嵌套关系计算兄弟项、子节点和浏览历史。导航栏位置和是否显示成员分别保存在 `IdePreferences::breadcrumbs` 和 `breadcrumb_members`。`Bookmark` 描述工作区书签的位置、描述、唯一助记符与列表，`bookmark_mnemonic` 校验 `0-9`/`A-Z` 键；`ProjectService::load_bookmarks` 和 `save_bookmarks` 负责按工程持久化。


[`source`](../crates/core/src/source.rs) 定义 `ArkAction`、`SourcePlan` 和 `SymbolSite`。语言服务生成计划时保留每个文档的原文和目标文本，`before = None` 表示只能新建文件。移动计划使用移动前的路径，`workspace_edit()` 返回文本替换，路径变化在 `rename` 字段单独表示。含 `ResourceEdit` 的计划需先交给 `ProjectService::prepare_resource` 补全，再展示预览。

`LspService` 用 UTF-16 坐标定位实现、类型、父方法与调用关系。文档导出通过 `DocExport` 指定范围、排除路径、输出目录和格式，沿用 `LanguageBuildRequest` 的取消和输出回调。

`LspService::api_reference_for(query, sdk, api)` 按已保存的 SDK 路径和可选 API 等级查询，返回 `CoreResult<Option<Vec<ApiEntry>>>`。没有可用的 SDK 声明时返回 `Ok(None)`，可查询但无匹配项时返回 `Ok(Some(vec![]))`，文件读取失败时返回错误。原有的 `api_reference(query)` 继续使用语言服务的工作区配置。

## Stage 组件与 Lite 语言

`ProjectService` 的 `add_worker`、`add_insight_intent` 和 `add_startup_task` 分别接收 `NewWorkerConfig`、`NewInsightIntentConfig` 和 `NewStartupTaskConfig`，返回包含主文件、已变更文件和新工程快照的 `ScaffoldResult`。扩展能力通过 `AbilityKind::Extension(ExtensionAbilityTemplateKind)` 传入 `add_ability`。

`ProjectInfo.arkui_x` 记录可选的桥接目录、配置及 Android、iOS 子目录。普通工程使用 `None`。`LanguageId::Hml` 和 `LanguageId::Css` 供工程扫描、编辑器和语言服务共享。

## 鸿蒙宿主与远程开发

`BuildService::companion()` 可选返回 `CompanionService`，提供连接、断开、当前配对工程和本地终端能力。工程路径和会话凭据分别由宿主与客户端管理。 连接过程和适用范围见[远程开发节点](module-companion.md)。

## [MCP 服务端](module-mcp.md)

`mcp::Service` 负责列出客户端和工具、启动单个工作区的服务。`mcp::Session` 在 IDE 和协议工作线程之间传递快照、一次性审批和调用摘要。服务端凭据不进入共享设置模型。

## 端云服务边界

[cloud](../crates/core/src/cloud.rs) 定义 `CloudProject`、`CloudRuntime`、`CredentialStore`、`CloudProvider`、`ApmProvider` 和 `AppDistributionProvider`。`ProjectService::cloud_project` 与 `BuildService::cloud_runtime` 是可选入口。运行时可以只提供本地执行，返回 `None` 表示没有远程提供者。主机仅传递外部进程报告的本机调试端口和目标标识。界面通过 `DapService::attach_node` 和 `ProfilerService::symbolicate_cloud_fault` 复用调试与反解能力。

[cloud_test](../crates/core/src/cloud_test.rs) 定义 AppAnalyzer 云测试的 `CloudTestRequest`、`CloudTestScope`、`CloudTestPreflight`、`CloudTestState`、`CloudTestTask` 与密封的 `CloudTestConfirmation`。`CloudTestScope::resolve` 从工程模型校验产品、模块、目标和构建模式并归纳检查范围；`CloudTestPreflight::evaluate` 区分未配置、适配器不支持、兼容 SDK 过高、未登录、权限不足和无设备等状态。确认凭证只能由就绪的预检生成，启动前再次校验请求与范围。云测试外部能力由 `CloudTestProvider` 暴露，`CloudRuntime::cloud_test_provider` 为可选入口；测试编排通过 `TestService` 的 `cloud_test_preflight`、`cloud_test_sign_in`、`cloud_test_start` 和 `cloud_test_status` 暴露，未提供的宿主默认报告未配置。AppAnalyzer 远程真机选择器通过 `TestService::remote_real_device_state` 读取 `CloudTestState` 形式的只读连接与授权状态，并以 `remote_real_device_sign_in` 触发提供方登录；无提供方的宿主默认返回未配置，界面上不构造替代设备。

## Kit 与依赖来源

`kit` 模块中的 `KitCatalog` 描述可用分类、片段和合作伙伴 SDK。`ProjectService::kit_catalog` 读取配置的 SDK，`LspService::kit_metadata` 补充声明约束。`KitTarget` 保留活动产品、目标文件、光标和打开的缓冲区。`ProjectService::kit_plan` 生成适用性原因和资源编辑，`LspService::kit_code` 生成 ArkTS 编辑。两步都只修改 `KitPlan`，调用方负责确认和应用其中的 `WorkspaceEdit`。

`ProjectService::ohpm_repository` 检查当前工程是否已配置指定来源。只检查时返回 `false` 表示需用户确认。只有针对已确认地址的调用才允许更新配置。

## 调试会话契约

`DebugExecutionControl` 使用当前暂停时的帧标识和从 1 起的源码行号。`DebugCapabilities` 与 `VariableDisplayOptions` 随会话快照返回。`LaunchJsonImport` 封装本机运行配置、程序、工作目录、入口暂停和忽略字段。`PreviewService::start_debug_preview` 发起异步调试预览，`preview_debug_target` 返回就绪的本机端口和 `DebugSessionHandle`。

## 桌面维护接口

`MaintenanceSettings.show_tips_on_startup` 控制是否在启动时显示每日提示，默认关闭。`MaintenanceSettings.tip_feedback` 按命令标识保存在本机给出的评价，缺少键表示尚未评价。

`MaintenanceSettings.satisfaction_survey_url` 由发行版在构建时通过 `OPEN_DEVECO_SATISFACTION_SURVEY_URL` 配置，不写入用户偏好文件。`MaintenanceSettings::survey_url` 仅接受不带凭据、空白或控制字符的 HTTPS 地址；未配置或无效时返回 `None`，界面据此说明满意度调查不可用，避免指向其他产品。

`AppMaintenanceService::memory_snapshot` 返回可选的 `MemorySnapshot` 实现。调用方先征得用户同意，再在后台执行 `capture`。采集范围限于 IDE 自身。成功时返回本地文件路径，取消时返回 `Ok(None)`。

`AppMaintenanceService` 供桌面宿主提供更新检查、诊断包导出、上次崩溃报告和进程内存采样。`memory_sampling` 返回 `MemorySamplingCapability`，缺省为 `Unsupported(ServiceUnsupported)`；界面在宿主未注入维护服务时视为 `Unsupported(NoMaintenanceService)`。只有 `Supported` 的宿主才启用状态栏内存监视与阈值提醒并调用 `memory_bytes`，避免无采样能力的宿主显示占位值或保留无效开关。`MemorySamplingUnavailableReason` 区分缺少维护服务与维护服务不支持采样，供界面说明能力原因。最近错误由文件日志服务 `LogService::recent_errors` 提供，`supports_recent_errors` 用于区分宿主是否具备读取能力。`AppUpdateInfo` 传递版本、说明与发布页地址，`DiagnosticBundle` 返回文件路径、条目数和字节数。`IdePreferences.maintenance` 持久化更新通道、自动检查、忽略版本、内存显示与提醒阈值；无采样能力的宿主保存其他设置时保留已有的内存键值，不改写其他宿主写入的配置。`PluginService::diagnostics` 按当前安装实例返回 `PluginDiagnostic`，缺省实现返回空列表。

## ArkUI-X 服务边界

`arkui_x` 模块定义目标平台、SDK 路径、工具检测结果及部署请求。工程服务负责探测与桥接生成，构建服务接收 `BuildTarget::ArkUiX`，设备服务只接收对应平台的产物和已选设备。调用方通过取消标记终止探测或部署。

## 性能会话扩展

性能报告包含能耗样本，堆快照保留强引用图和最短保留路径。Inspector 事件由调试服务提供，性能服务负责将其组装为请求列表与分阶段时间。设备服务提供原始堆转储和能耗计数。

### Git 变更列表和多仓库审阅

`ProjectService::git_change_lists` 接收 [change_lists::Request](../crates/core/src/change_lists.rs)，返回活动列表、文件和块的归属与待确认操作。`git_sync_plan` 和 `git_sync_apply` 分离联合操作的预览与执行，使用 [git_sync](../crates/core/src/git_sync.rs) 记录仓库顺序、版本及部分完成状态。插件只能请求已声明并授权的单仓库操作。

## 工程信任与安全模式

`DeveloperToolPreferences.trusted_workspaces` 保存用户明确信任的规范化工程根目录。`is_workspace_trusted`、`trust_workspace` 与 `revoke_workspace_trust` 仅对精确目录生效，不向父目录或子目录继承；撤销信任后需要重新确认才能执行工程脚本与任务。
