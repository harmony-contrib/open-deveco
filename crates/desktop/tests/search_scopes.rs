//! End-to-end workspace lexical scope filtering with the real syntax service.
use open_deveco_core::{
    ProjectService, SearchLexicalScope, SyntaxService, WorkspaceReplaceRequest,
    WorkspaceSearchOptions,
};
use open_deveco_project::ProjectManager;
use open_deveco_syntax::SyntaxManager;
use std::{collections::BTreeMap, fs, path::Path, sync::Arc};

const ALL_SCOPES: [SearchLexicalScope; 6] = [
    SearchLexicalScope::Anywhere,
    SearchLexicalScope::InComments,
    SearchLexicalScope::InStringLiterals,
    SearchLexicalScope::ExceptComments,
    SearchLexicalScope::ExceptStringLiterals,
    SearchLexicalScope::ExceptCommentsAndStringLiterals,
];

fn fixture() -> (tempfile::TempDir, ProjectManager, std::path::PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap().join("demo");
    fs::create_dir_all(&root).unwrap();
    let project = ProjectManager::with_db_path(tmp.path().join("project.db"));
    let syntax: Arc<dyn SyntaxService> = Arc::new(SyntaxManager::default());
    project.attach_syntax(syntax);
    (tmp, project, root)
}

fn options(query: &str, lexical_scope: SearchLexicalScope) -> WorkspaceSearchOptions {
    WorkspaceSearchOptions {
        query: query.into(),
        lexical_scope,
        ..Default::default()
    }
}

fn counts(project: &ProjectManager, root: &Path, query: &str) -> Vec<usize> {
    ALL_SCOPES
        .iter()
        .map(|scope| {
            project
                .search_workspace(root, &options(query, *scope))
                .unwrap()
                .len()
        })
        .collect()
}

#[test]
fn lexical_scope_filters_match_deveco_sample_for_search_preview_and_replace() {
    let (_tmp, project, root) = fixture();
    let file = root.join("entry/src/main/ets/Index.ets");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let source = "const count = 1\nconst label = \"count\"\n// count\n";
    let expected = [
        (
            SearchLexicalScope::Anywhere,
            3,
            "const total = 1\nconst label = \"total\"\n// total\n",
        ),
        (
            SearchLexicalScope::InComments,
            1,
            "const count = 1\nconst label = \"count\"\n// total\n",
        ),
        (
            SearchLexicalScope::InStringLiterals,
            1,
            "const count = 1\nconst label = \"total\"\n// count\n",
        ),
        (
            SearchLexicalScope::ExceptComments,
            2,
            "const total = 1\nconst label = \"total\"\n// count\n",
        ),
        (
            SearchLexicalScope::ExceptStringLiterals,
            2,
            "const total = 1\nconst label = \"count\"\n// total\n",
        ),
        (
            SearchLexicalScope::ExceptCommentsAndStringLiterals,
            1,
            "const total = 1\nconst label = \"count\"\n// count\n",
        ),
    ];
    for (scope, count, replaced) in expected {
        fs::write(&file, source).unwrap();
        let opts = options("count", scope);
        let hits = project.search_workspace(&root, &opts).unwrap();
        assert_eq!(hits.len(), count, "search {scope:?}");
        let request = WorkspaceReplaceRequest {
            options: opts.clone(),
            replacement: "total".into(),
            selection: None,
        };
        let preview = project.preview_workspace_replace(&root, &request).unwrap();
        assert_eq!(preview.occurrences, count, "preview {scope:?}");
        let report = project
            .replace_workspace_text(&root, &request, &preview)
            .unwrap();
        assert_eq!(report.replacements, count, "replace {scope:?}");
        assert_eq!(fs::read_to_string(&file).unwrap(), replaced, "{scope:?}");
    }
}

#[test]
fn lexical_scope_handles_unsaved_buffers_escapes_templates_blocks_unicode_and_multiline() {
    let (_tmp, project, root) = fixture();
    let file = root.join("entry/Edge.ets");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let source = concat!(
        "const count = 1\n",
        "const quoted = \"count \\\"count\\\"\"\n",
        "const tpl = `count ${count} count`\n",
        "/* count\n",
        " count */\n",
        "const zh = \"计数\" // 计数\n",
        "const multi = `count\n",
        "count`\n",
    );
    fs::write(&file, source).unwrap();
    assert_eq!(counts(&project, &root, "count"), [10, 2, 6, 8, 4, 2]);
    assert_eq!(counts(&project, &root, "计数"), [2, 1, 1, 1, 1, 0]);
    assert_eq!(counts(&project, &root, "count\n count"), [1, 1, 0, 0, 1, 0]);
    assert_eq!(counts(&project, &root, "count\ncount"), [1, 0, 1, 1, 0, 0]);

    let buffer = concat!(
        "const count = 1\n",
        "const label = \"count\"\n",
        "// count\n",
        "const extra = \"count\"\n",
    );
    let buffers = BTreeMap::from([(file.clone(), buffer.to_owned())]);
    let buffered: Vec<usize> = ALL_SCOPES
        .iter()
        .map(|scope| {
            project
                .search_workspace_buffers(&root, &options("count", *scope), &buffers)
                .unwrap()
                .len()
        })
        .collect();
    assert_eq!(buffered, [4, 1, 2, 3, 2, 1]);
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        source,
        "buffer search never writes disk"
    );

    let text = root.join("notes.txt");
    fs::write(&text, "count // count\n\"count\"\n").unwrap();
    assert_eq!(counts(&project, &root, "count"), [13, 2, 6, 11, 7, 5]);
    // The `.ets` file still contributes its scoped matches; `.txt` is plain code.
    let plain = root.join("plain");
    fs::create_dir_all(&plain).unwrap();
    fs::write(plain.join("notes.txt"), "count // count\n\"count\"\n").unwrap();
    assert_eq!(counts(&project, &plain, "count"), [3, 0, 0, 3, 3, 3]);
}
