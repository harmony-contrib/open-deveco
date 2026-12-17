use super::*;

#[test]
fn multiline_repository_scopes_and_inline_rules_are_composable() {
    let lang=Language {
            patterns:std::collections::BTreeMap::from([("constant.numeric".into(),r"[0-9]+".into())]),
            grammar_source:json!({
                "patterns":[{"include":"#comments"},{"name":"keyword.control","match":r"\b(let|def)\b"}],
                "repository":{"comments":{"patterns":[
                    {"name":"comment.block","begin":r"/\*","end":r"\*/","patterns":[{"name":"keyword.todo","match":"TODO"}]}
                ]}}
            }).to_string(),..Default::default()
        };
    let source = "let 2 /* def\nTODO */ def";
    let spans = Grammar::compile(&lang).unwrap().scan(source).unwrap();
    let result: Vec<_> = spans
        .iter()
        .map(|s| (&source[s.range.clone()], s.scope.as_str()))
        .collect();
    assert_eq!(
        result,
        vec![
            ("let", "keyword.control"),
            ("2", "constant.numeric"),
            ("/* def\n", "comment.block"),
            ("TODO", "keyword.todo"),
            (" */", "comment.block"),
            ("def", "keyword.control")
        ]
    );
}

#[test]
fn cyclic_includes_external_references_and_empty_matches_fail_closed() {
    for source in [
        json!({"patterns":[{"include":"#loop"}],"repository":{"loop":{"include":"#loop"}}}),
        json!({"patterns":[{"include":"other.grammar"}]}),
        json!({"patterns":[{"name":"keyword","match":"a*"}]}),
    ] {
        let lang = Language {
            grammar_source: source.to_string(),
            ..Default::default()
        };
        assert!(Grammar::compile(&lang).and_then(|g| g.scan("b")).is_err());
    }
}

fn build(source: Value) -> Grammar {
    Grammar::compile(&Language {
        grammar_source: source.to_string(),
        ..Default::default()
    })
    .unwrap()
}

fn expect(source: Value, text: &str, want: &[(&str, &str)]) {
    let grammar = build(source);
    let spans = grammar.scan(text).unwrap();
    assert!(spans.windows(2).all(|w| w[0].range.end <= w[1].range.start));
    let found: Vec<_> = spans
        .iter()
        .map(|s| (&text[s.range.clone()], s.scope.as_str()))
        .collect();
    assert_eq!(found, want);
}

#[test]
fn captures_lookbehind_lookahead_and_unicode_are_byte_accurate() {
    expect(
        json!({"patterns":[{
            "match":r"(?<=@)((\p{L}+)(:))(\d+)(?=!)",
            "captures":{
                "0":{"name":"meta.field"},
                "1":{"name":"property"},
                "2":{"name":"type.${2:/downcase}"},
                "4":{"name":"number"}
            }
        }]}),
        "🚀@Foo:42! @名:7! @no:3.",
        &[
            ("Foo", "type.foo"),
            (":", "property"),
            ("42", "number"),
            ("名", "type.名"),
            (":", "property"),
            ("7", "number"),
        ],
    );
}

#[test]
fn dynamic_end_is_literal_and_begin_end_captures_are_independent() {
    expect(
        json!({"patterns":[{
        "begin":r"^(<<)(\S+)$","end":r"^(\2)$",
        "name":"string","contentName":"string.body",
        "beginCaptures":{"1":{"name":"operator"},"2":{"name":"label.open"}},
        "endCaptures":{"1":{"name":"label.close"}}
    },{"match":"after","name":"keyword"}]}),
        "<<A.+\nAx\nA.+\nafter",
        &[
            ("<<", "operator"),
            ("A.+", "label.open"),
            ("\nAx\n", "string.body"),
            ("A.+", "label.close"),
            ("after", "keyword"),
        ],
    );
}

#[test]
fn recursively_nested_scopes_and_shadowed_repository_names() {
    expect(
        json!({
            "patterns":[{"include":"#pair"},{"include":"#word"}],
            "repository":{
                "pair":{"begin":r"\(","end":r"\)","name":"paren",
                    "repository":{"word":{"match":"x","name":"inner"}},
                    "patterns":[{"include":"#word"},{"include":"$self"}]
                },
                "word":{"match":"x","name":"outer"}
            }
        }),
        "x(x(x)x)x",
        &[
            ("x", "outer"),
            ("(", "paren"),
            ("x", "inner"),
            ("(", "paren"),
            ("x", "inner"),
            (")", "paren"),
            ("x", "inner"),
            (")", "paren"),
            ("x", "outer"),
        ],
    );
}

#[test]
fn while_prefix_ends_at_first_nonmatching_line() {
    expect(
        json!({"patterns":[{
        "begin":"^(> )","while":"^(> )","contentName":"quote",
        "beginCaptures":{"1":{"name":"first"}},
        "whileCaptures":{"1":{"name":"next"}},
        "patterns":[{"name":"number","match":r"\d+"}]
    },{"name":"word","match":"done"}]}),
        "> a\n> 2\ndone",
        &[
            ("> ", "first"),
            ("a\n", "quote"),
            ("> ", "next"),
            ("2", "number"),
            ("\n", "quote"),
            ("done", "word"),
        ],
    );
}

#[test]
fn end_last_retokens_captures_and_allows_escaped_delimiter() {
    expect(
        json!({"patterns":[
            {"name":"string","begin":"'","end":"'","applyEndPatternLast":true,
                "patterns":[{"name":"escape","match":"''"}]},
            {"match":"([a-z]+[0-9]+)","captures":{"1":{"name":"type","patterns":[{"name":"number","match":"[0-9]+"}]}}}
        ]}),
        "'a''b' name8",
        &[
            ("'a", "string"),
            ("''", "escape"),
            ("b'", "string"),
            ("name", "type"),
            ("8", "number"),
        ],
    );
}

#[test]
fn named_backreference_and_nested_same_delimiter_with_local_include() {
    expect(
        json!({
            "patterns":[{"include":"#tag"}],
            "repository":{"tag":{"begin":"<(?<tag>[a-z]+)>","end":r"</\k<tag>>","name":"tag","contentName":"text",
                "patterns":[{"include":"#tag"}]}}
        }),
        "<a>X<b>Y</b>Z</a>",
        &[
            ("<a>", "tag"),
            ("X", "text"),
            ("<b>", "tag"),
            ("Y", "text"),
            ("</b>", "tag"),
            ("Z", "text"),
            ("</a>", "tag"),
        ],
    );
}

#[test]
fn bounded_backtracking_recursion_and_input_limits() {
    let recursive =
        build(json!({"patterns":[{"begin":"x","end":"y","patterns":[{"include":"$base"}]}]}));
    assert!(recursive.scan(&"x".repeat(100)).is_err());
    assert!(recursive.scan(&"z".repeat(65536)).is_err());
    let empty_loop = build(json!({"patterns":[{"begin":"(?=x)","end":"(?=x)"}]}));
    assert!(empty_loop.scan("x").is_err());
    let hard = build(json!({"patterns":[{"match":r"^(a|aa)+$","name":"word"}]}));
    let text = format!("{}!", "a".repeat(128));
    assert!(hard.scan(&text).is_err());
    assert!(hard.scan("aa").is_ok());
}
