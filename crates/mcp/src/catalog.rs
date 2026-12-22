//! One inventory drives discovery, validation, settings and actual dispatch.
use open_deveco_core::mcp::{Settings, Tool};
use serde_json::{Value, json};

pub(crate) struct Spec {
    pub tool: Tool,
    pub description: &'static str,
    required: &'static [&'static str],
    optional: &'static [&'static str],
    output: &'static [(&'static str, &'static str)],
}

macro_rules! spec {
    ($group:ident, $name:ident, $ask:literal, $help:literal, [$($key:ident),*], [$($opt:ident),*], [$($out:ident:$ty:ident),+]) => {
        Spec {
            tool: Tool { group:stringify!($group), name:stringify!($name), requires_approval:$ask },
            description:$help,
            required:&[$(stringify!($key)),*],
            optional:&[$(stringify!($opt)),*],
            output:&[$((stringify!($out), stringify!($ty))),+],
        }
    }
}

pub(crate) const TOOLS: &[Spec] = &[
    spec!(FileToolset, create_new_file, true, "Create a UTF-8 source file in an existing project folder without overwriting.", [path,text], [], [path:string]),
    spec!(FileToolset, find_files_by_glob, false, "Match project-relative paths using a glob.", [glob], [], [files:array]),
    spec!(FileToolset, find_files_by_name_keyword, false, "Find files by a case-insensitive substring of their name.", [keyword], [], [files:array]),
    spec!(FileToolset, get_all_open_file_paths, false, "List open editors in this project.", [], [], [files:array]),
    spec!(FileToolset, list_directory_tree, false, "List project files and directories below an optional relative path.", [], [path], [entries:array]),
    spec!(ReadToolset, read_file, false, "Read a project-relative UTF-8 source file from disk.", [path], [], [text:string]),
    spec!(SearchToolset, search_text, false, "Find a literal substring in project files.", [query], [], [matches:array]),
    spec!(SearchToolset, search_regex, false, "Find matches of a Rust regular expression in project files.", [query], [], [matches:array]),
    spec!(TextToolset, get_file_text_by_path, false, "Get saved text for a project-relative path.", [path], [], [text:string]),
    spec!(TextToolset, replace_text_in_file, true, "Replace one unique literal in the live buffer with undo, or a closed source file with local history.", [path,oldText,newText], [], [path:string]),
    spec!(FileToolset, delete_file, true, "Remove a closed project source document and save local history.", [path], [], [path:string]),
    spec!(FileToolset, rename_file, true, "Move a closed source document to an unused project path.", [path,newPath], [], [path:string]),
    spec!(TextToolset, get_editor_text, true, "Read an open editor, including unsaved changes.", [path], [], [text:string]),
    spec!(FormattingToolset, format_file, true, "Format a source document with the IDE formatter.", [path], [], [path:string]),
    spec!(RefactoringToolset, rename_symbol, true, "Rename a symbol at a zero-based UTF-16 position. Reject changes outside this document.", [path,line,column,newName], [], [path:string]),
    spec!(PreviewToolset, preview_document, true, "Inspect a saved ArkUI source document as a structured component tree.", [path], [], [nodes:array]),
    spec!(DeviceToolset, get_ui_inspector, true, "Capture layout structure on a selected device without returning screenshots or widget text.", [device], [], [nodes:array]),
    spec!(DebugToolset, get_debug_state, true, "Read the active debugger state and source frames without evaluating expressions.", [], [], [status:string,frames:array]),
    spec!(AnalysisToolset, get_project_problems, false, "List workspace diagnostics currently reported by the IDE.", [], [], [problems:array]),
    spec!(VcsToolset, git_status, true, "List Git changes under project-visible paths.", [], [], [branch:string,changes:array]),
    spec!(VcsToolset, git_diff, true, "Show the Git diff of one project source document.", [path], [staged], [patch:string]),
    spec!(AnalysisToolset, get_project_modules, false, "Inspect modules, products, targets and abilities.", [], [], [modules:array,products:array]),
    spec!(AnalysisToolset, get_project_dependencies, false, "Read root and module OHPM dependency declarations.", [], [], [dependencies:array]),
    spec!(AnalysisToolset, get_file_problems, false, "Run diagnostics including the Code Linter for a saved source file.", [path], [], [problems:array]),
    spec!(AnalysisToolset, get_build_log, false, "Return the most recent build messages for this workspace.", [], [], [lines:array]),
    spec!(AnalysisToolset, build_project, true, "Build a saved run configuration or the active profile without deployment.", [], [configuration], [success:boolean,logs:array]),
    spec!(CodeInsightToolset, get_symbol_info, false, "Inspect hover, definition and references at a zero-based UTF-16 position.", [path,line,column], [], [references:array]),
    spec!(ExecutionToolset, get_run_configurations, false, "List launch profiles without credentials or environment overrides.", [], [], [configurations:array]),
    spec!(ExecutionToolset, execute_run_configuration, true, "Build and launch a named configuration on one explicitly selected online device.", [configuration,device], [], [success:boolean]),
    spec!(ExecutionToolset, run_tests, true, "Run local Hypium tests in a module, or instrument tests when a device is specified.", [module], [device], [success:boolean,tests:array]),
    spec!(TerminalToolset, execute_terminal_command, true, "Execute one command in a dedicated local IDE terminal. This has full user privileges.", [command], [], [output:string]),
    spec!(DeviceToolset, list_devices, false, "List connected devices and their states.", [], [], [devices:array]),
    spec!(DeviceToolset, get_hilog, true, "Read a HiLog snapshot and filter by process, minimum level, tag and text.", [device], [limit,pid,level,tag,query], [lines:array]),
];

pub(crate) fn find(name: &str) -> Option<&'static Spec> {
    TOOLS.iter().find(|s| s.tool.name == name)
}

impl Spec {
    pub fn known(&self, k: &str) -> bool {
        self.required.contains(&k) || self.optional.contains(&k)
    }
    pub fn schema(&self) -> Value {
        let mut inputs = json!({});
        for key in self.required.iter().chain(self.optional) {
            inputs[key] = match *key {
                "line" | "column" => json!({"type":"integer","minimum":0,"maximum":u32::MAX}),
                "limit" => json!({"type":"integer","minimum":1,"maximum":1000}),
                "pid" => json!({"type":"integer","minimum":1,"maximum":u32::MAX}),
                "level" => json!({"type":"string","enum":["D","I","W","E","F"]}),
                "staged" => json!({"type":"boolean"}),
                "oldText" => json!({"type":"string","minLength":1,"maxLength":65536}),
                "newText" | "text" => json!({"type":"string","maxLength":65536}),
                _ => json!({"type":"string","minLength":1,"maxLength":1024}),
            };
        }
        let mut outputs = json!({});
        for (name, ty) in self.output {
            outputs[name] = json!({"type":ty});
        }
        json!({
            "name":self.tool.name,"description":self.description,
            "inputSchema":{"type":"object","additionalProperties":false,"properties":inputs,"required":self.required},
            "outputSchema":{"type":"object","properties":outputs,"required":self.output.iter().map(|(key,_)|key).collect::<Vec<_>>()},
            "annotations":{"readOnlyHint":!self.tool.requires_approval}
        })
    }
    pub fn valid(&self, args: &Value) -> bool {
        args.as_object().is_some_and(|params| {
            self.required.iter().all(|k| params.contains_key(*k))
                && params.iter().all(|(k, v)| {
                    if !self.known(k) {
                        return false;
                    }
                    match k.as_str() {
                        "line" | "column" => v.as_u64().is_some_and(|n| n <= u32::MAX.into()),
                        "limit" => v.as_u64().is_some_and(|n| (1..=1000).contains(&n)),
                        "pid" => v
                            .as_u64()
                            .is_some_and(|n| (1..=u64::from(u32::MAX)).contains(&n)),
                        "level" => matches!(v.as_str(), Some("D" | "I" | "W" | "E" | "F")),
                        "staged" => v.is_boolean(),
                        "oldText" => v.as_str().is_some_and(|s| {
                            !s.is_empty() && s.len() <= 65536 && !s.contains('\0')
                        }),
                        "newText" | "text" => v
                            .as_str()
                            .is_some_and(|s| s.len() <= 65536 && !s.contains('\0')),
                        _ => v.as_str().is_some_and(|s| {
                            !s.is_empty() && s.len() <= 1024 && !s.chars().any(char::is_control)
                        }),
                    }
                })
        })
    }
}

pub(crate) fn validate(settings: &Settings) -> Result<(), String> {
    if settings.hidden.iter().any(|name| find(name).is_none())
        || settings.allow.iter().any(|name| {
            !find(name).is_some_and(|s| s.tool.requires_approval) || settings.hidden.contains(name)
        })
    {
        return Err("Unknown, hidden or read-only tool in the MCP permission list".into());
    }
    Ok(())
}

/// Ordered exposure rules never grant permission to execute an operation.
pub(crate) fn filter(settings: &mut Settings, rules: &str) -> Result<(), String> {
    for rule in rules.split(',').map(str::trim) {
        let (visible, key) = match rule.as_bytes().first() {
            Some(b'+') => (true, &rule[1..]),
            Some(b'-') => (false, &rule[1..]),
            _ => return Err("Expected an MCP filter beginning with + or -".into()),
        };
        let mut matched = false;
        for spec in TOOLS {
            let tool = spec.tool;
            if key == "*" || key == tool.name || key.strip_suffix(".*") == Some(tool.group) {
                matched = true;
                if visible {
                    settings.hidden.remove(tool.name);
                } else {
                    settings.hidden.insert(tool.name.to_owned());
                }
            }
        }
        if !matched {
            return Err(format!("Unknown tool selector: {key}"));
        }
    }
    Ok(())
}
