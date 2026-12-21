//! Check each owner independently. A decorator on a neighbouring class,
//! or a word in a comment or literal, cannot change the state model.
use super::*;

fn has(list: &[Decorator<'_>], names: &[&str]) -> bool {
    names.iter().any(|n| decorated(list, n))
}

fn owner(sem: &Semantic<'_>, node: oxc_semantic::NodeId) -> Option<(bool, bool)> {
    sem.nodes()
        .ancestor_kinds(node)
        .find_map(|kind| match kind {
            AstKind::StructStatement(s) => Some((true, decorated(&s.decorators, "ComponentV2"))),
            AstKind::Class(c) => Some((false, decorated(&c.decorators, "ObservedV2"))),
            _ => None,
        })
}

// Two trailing exclamation marks on a component input are a V2 binding,
// not two separate TypeScript non-null assertions.
fn binding(sem: &Semantic<'_>, expr: &TSNonNullExpression<'_>) -> Option<(String, String)> {
    let nodes = sem.nodes();
    let outer = match nodes.parent_kind(expr.node_id.get()) {
        AstKind::TSNonNullExpression(parent) => parent.node_id.get(),
        _ if matches!(expr.expression, Expression::TSNonNullExpression(_)) => expr.node_id.get(),
        _ => return None,
    };
    let AstKind::ObjectProperty(property) = nodes.parent_kind(outer) else {
        return None;
    };
    let key = property.key.static_name()?.into_cow_str()?;
    let AstKind::ObjectExpression(obj) = nodes.parent_kind(property.node_id.get()) else {
        return None;
    };
    let name = match nodes.parent_kind(obj.node_id.get()) {
        AstKind::CallExpression(call) => &call.callee,
        AstKind::ArkUIComponentExpression(call) => &call.callee,
        _ => return None,
    };
    let Expression::Identifier(id) = name else {
        return None;
    };
    id.name
        .as_str()
        .starts_with(char::is_uppercase)
        .then(|| (key.into_owned(), id.name.to_string()))
}

pub(in crate::oxc_engine::lint) fn two_way(
    sem: &Semantic<'_>,
    expr: &TSNonNullExpression<'_>,
) -> bool {
    binding(sem, expr).is_some()
}

impl Checker<'_> {
    pub(super) fn check_state_model(
        &mut self,
        sem: &Semantic<'_>,
        kind: AstKind<'_>,
        components: &Components,
    ) {
        match kind {
            AstKind::StructStatement(s) => {
                let v2 = decorated(&s.decorators, "ComponentV2");
                if v2 && has(&s.decorators, &["Component", "Reusable"])
                    || !v2 && decorated(&s.decorators, "ReusableV2")
                {
                    self.emit(Rule::StateVersion,s.id.span,"Use the same state management version for the component and its reuse decorator.",None);
                }
            }
            AstKind::Class(c)
                if decorated(&c.decorators, "ObservedV2")
                    && decorated(&c.decorators, "Observed") =>
            {
                self.emit(
                    Rule::StateVersion,
                    c.id.as_ref().map_or(c.span, |id| id.span),
                    "A model class cannot combine @Observed and @ObservedV2.",
                    None,
                );
            }
            AstKind::PropertyDefinition(field) if !field.decorators.is_empty() => {
                let Some((component, v2)) = owner(sem, field.node_id.get()) else {
                    return;
                };
                let decorators = &field.decorators;
                let span = field.key.span();
                if decorated(decorators, "Trace") && (component || !v2) {
                    self.emit(
                        Rule::StateVersion,
                        span,
                        "@Trace requires a property of an @ObservedV2 class.",
                        None,
                    );
                }
                let legacy = has(
                    decorators,
                    &[
                        "State",
                        "Link",
                        "Prop",
                        "Provide",
                        "Consume",
                        "Watch",
                        "ObjectLink",
                        "StorageLink",
                        "StorageProp",
                        "LocalStorageLink",
                        "LocalStorageProp",
                    ],
                );
                let modern = has(
                    decorators,
                    &["Local", "Param", "Once", "Provider", "Consumer", "Event"],
                );
                if legacy && v2 || modern && !(component && v2) {
                    self.emit(
                        Rule::StateVersion,
                        span,
                        "Use decorators from the enclosing component's state management version.",
                        None,
                    );
                }
                if decorated(decorators, "Once") && !decorated(decorators, "Param") {
                    self.emit(
                        Rule::StateParam,
                        span,
                        "@Once must be paired with @Param.",
                        None,
                    );
                }
                if decorated(decorators, "Event")
                    && !field.type_annotation.as_ref().is_some_and(|t| {
                        matches!(
                            &t.type_annotation,
                            TSType::TSFunctionType(_) | TSType::TSTypeReference(_)
                        )
                    })
                    && !matches!(
                        &field.value,
                        Some(
                            Expression::ArrowFunctionExpression(_)
                                | Expression::FunctionExpression(_)
                        )
                    )
                {
                    self.emit(
                        Rule::StateEvent,
                        span,
                        "@Event must declare a callback.",
                        None,
                    );
                }
                if has(decorators, &["Computed", "Monitor"]) {
                    self.emit(
                        Rule::StateObserver,
                        span,
                        "Use @Computed on a getter and @Monitor on a method.",
                        None,
                    );
                }
            }
            AstKind::MethodDefinition(method)
                if has(&method.decorators, &["Monitor", "Computed"]) =>
            {
                let v2 = owner(sem, method.node_id.get()).is_some_and(|(_, v2)| v2);
                let span = method.key.span();
                if decorated(&method.decorators, "Computed")
                    && (!v2
                        || method.kind != MethodDefinitionKind::Get
                        || method.r#static
                        || !method.value.params.items.is_empty())
                {
                    self.emit(Rule::StateObserver,span,"@Computed requires a non-static getter of an @ObservedV2 class or @ComponentV2.",None);
                }
                if decorated(&method.decorators, "Monitor") {
                    let valid=method.decorators.iter().any(|d|matches!(&d.expression,Expression::CallExpression(c) if c.callee.is_specific_id("Monitor") && !c.arguments.is_empty() && c.arguments.iter().all(|arg|matches!(arg,Argument::StringLiteral(value) if value.value.as_str().is_some_and(|s|!s.trim().is_empty())))));
                    if !valid
                        || !v2
                        || method.r#static
                        || method.kind != MethodDefinitionKind::Method
                        || method.value.params.items.len() > 1
                    {
                        self.emit(Rule::StateObserver,span,"@Monitor needs a non-empty observed path and a V2 instance method with at most one parameter.",None);
                    }
                }
            }
            AstKind::TSNonNullExpression(expr)
                if matches!(expr.expression, Expression::TSNonNullExpression(_)) =>
            {
                let Some((key, name)) = binding(sem, expr) else {
                    return;
                };
                if let Some(fields) = components.bindings.get(&name)
                    && !fields.contains(&key)
                {
                    self.emit(Rule::StateEvent,expr.span,"Two-way binding needs a matching @Param and an @Event named with the $ prefix.",None);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn codes(source: &str) -> Vec<String> {
        lint_arkts_or_ts(Path::new("Card.ets"), LanguageId::ArkTs, source)
            .into_iter()
            .filter_map(|d| d.code)
            .collect()
    }
    #[test]
    fn diagnoses_v2_members_by_owner_and_assignment_target() {
        let d = codes(
            "@ComponentV2\nstruct Card {\n @State old: number = 0\n @Once local: number = 1\n @Param count: number = 0\n @Event changed: number = 1\n @Computed bad(): number { return 1 }\n @Monitor('') noPath(): void {}\n update() { this.count++ }\n build() { Text('port') }\n}\nclass Plain { @Trace a: number = 0 }",
        );
        for code in ["state-version", "param", "event", "observer"] {
            assert!(d.iter().any(|v| v.ends_with(code)), "{code}: {d:?}");
        }
        assert!(
            d.iter().filter(|v| v.ends_with("param")).count() >= 2,
            "{d:?}"
        );
    }
    #[test]
    fn observed_models_and_once_inputs_do_not_cross_owner_boundaries() {
        let d = codes(
            "@ObservedV2\nclass Model { @Trace name: string = '' }\n@ComponentV2\nstruct Card {\n @Param @Once count: number = 0\n @Local title: string = 'not @State'\n @Computed get total(): number { return this.count }\n @Monitor('title') changed(): void {}\n build() { Button('tap').onClick(() => { this.count++ }) }\n}",
        );
        assert!(
            !d.iter().any(|v| v.contains("v2-")
                || v.ends_with("state-version")
                || v.ends_with("state-write-in-build")),
            "{d:?}"
        );
    }
}

#[cfg(test)]
mod binding_tests {
    use super::*;
    #[test]
    fn a_v2_binding_requires_matching_input_and_callback() {
        let code = |event: &str| {
            format!(
                "@ComponentV2\nstruct Counter {{\n @Param n: number = 0\n {event}\n build() {{ Text('ok') }}\n}}\n@ComponentV2\nstruct App {{\n @Local n: number = 0\n build() {{ Counter({{ n: this.n!! }}) }}\n}}"
            )
        };
        let check = |event: &str| {
            lint_arkts_or_ts(Path::new("Counter.ets"), LanguageId::ArkTs, &code(event))
                .iter()
                .any(|d| d.code.as_deref() == Some("@correctness/v2-event"))
        };
        assert!(check(""));
        assert!(!check("@Event $n: (value: number) => void = () => {}"));
    }
}
