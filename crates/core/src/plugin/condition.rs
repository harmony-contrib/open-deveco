use serde::Deserialize;

#[derive(Clone, Debug, Default)]
pub struct Context {
    pub language: String,
    pub filename: String,
    /// Set only while evaluating buttons in this custom editor.
    pub editor_view: String,
    pub is_dir: bool,
    pub has_selection: bool,
    pub read_only: bool,
}

/// Restricted, pre-parsed menu predicates. No script execution at menu-open time.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(try_from = "String")]
pub struct Condition(Vec<Vec<Predicate>>);

#[derive(Clone, Debug)]
enum Predicate {
    Language(String),
    Filename(String),
    EditorView(String),
    Selection,
    Directory,
    ReadOnly,
    Not(Box<Predicate>),
}

impl Predicate {
    fn parse(term: &str) -> Result<Self, String> {
        let term = term.trim();
        let negated = term.starts_with('!');
        let term = term.strip_prefix('!').unwrap_or(term).trim();
        let predicate = match term {
            "editor.hasSelection" => Self::Selection,
            "editor.readOnly" => Self::ReadOnly,
            "resource.isDirectory" => Self::Directory,
            _ => {
                let (key, value) = term
                    .split_once("==")
                    .ok_or_else(|| format!("Invalid predicate: {term}"))?;
                let value: String = serde_json::from_str(value.trim())
                    .map_err(|e| format!("Expected quoted value: {e}"))?;
                match key.trim() {
                    "language" => Self::Language(value),
                    "editor.view" => Self::EditorView(value),
                    "resource.filename" => Self::Filename(value),
                    key => return Err(format!("Unknown predicate: {key}")),
                }
            }
        };
        Ok(if negated {
            Self::Not(Box::new(predicate))
        } else {
            predicate
        })
    }

    fn matches(&self, ctx: &Context) -> bool {
        match self {
            Self::Language(value) => &ctx.language == value,
            Self::EditorView(value) => &ctx.editor_view == value,
            Self::Filename(value) => &ctx.filename == value,
            Self::Selection => ctx.has_selection,
            Self::Directory => ctx.is_dir,
            Self::ReadOnly => ctx.read_only,
            Self::Not(predicate) => !predicate.matches(ctx),
        }
    }
}

impl TryFrom<String> for Condition {
    type Error = String;
    fn try_from(value: String) -> Result<Self, String> {
        if value.trim().is_empty() {
            return Ok(Self::default());
        }
        if value.len() > 1024 {
            return Err("Menu predicate too long".into());
        }
        value
            .split("||")
            .map(|group| group.split("&&").map(Predicate::parse).collect())
            .collect::<Result<Vec<_>, _>>()
            .map(Self)
    }
}

impl Condition {
    pub fn matches(&self, ctx: &Context) -> bool {
        self.0.is_empty() || self.0.iter().any(|and| and.iter().all(|p| p.matches(ctx)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn precedence_and_invalid_predicates() {
        let c = Condition::try_from(
            r#"language == "demo" && !editor.readOnly || resource.isDirectory"#.to_owned(),
        )
        .unwrap();
        let mut ctx = Context {
            language: "demo".into(),
            ..Default::default()
        };
        assert!(c.matches(&ctx));
        let editor = Condition::try_from(r#"editor.view == "demo.editor""#.to_owned()).unwrap();
        assert!(!editor.matches(&ctx));
        ctx.editor_view = "demo.editor".into();
        assert!(editor.matches(&ctx));
        ctx.read_only = true;
        assert!(!c.matches(&ctx));
        ctx.is_dir = true;
        assert!(c.matches(&ctx));
        for expr in [
            "x",
            "editor.hasSelection && ",
            "os.exec()",
            "language == nope",
        ] {
            assert!(Condition::try_from(expr.to_owned()).is_err());
        }
    }
}
