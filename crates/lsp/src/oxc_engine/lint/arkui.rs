//! ArkUI checks use the enclosing struct and OXC's component modifier lists.
//! A modifier on another component or a delayed event handler is not part of build().
pub(super) mod v2;
use super::*;
use std::collections::BTreeSet;

fn decorated(list: &[Decorator<'_>], name: &str) -> bool {
    list.iter().any(|d| d.expression.is_specific_id(name)
        || matches!(&d.expression,Expression::CallExpression(c) if c.callee.is_specific_id(name)))
}

pub(super) fn random_key(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    secret_key(&name)
        || ["token", "nonce", "password", "sessionid", "otp"]
            .iter()
            .any(|suffix| name.ends_with(suffix))
}

#[derive(Default)]
pub(super) struct Components {
    ordinary: BTreeSet<String>,
    bindings: std::collections::BTreeMap<String, BTreeSet<String>>,
    observed: BTreeSet<String>,
}

impl Components {
    pub(super) fn collect(sem: &Semantic<'_>) -> Self {
        let mut result = Self::default();
        for node in sem.nodes().iter() {
            if let AstKind::StructStatement(s) = node.kind()
                && decorated(&s.decorators, "ComponentV2")
            {
                let mut params = BTreeSet::new();
                let mut events = BTreeSet::new();
                for field in &s.body.body {
                    if let StructElement::PropertyDefinition(p) = field
                        && let Some(name) = p.key.static_name().and_then(|v| v.into_cow_str())
                    {
                        if decorated(&p.decorators, "Param") {
                            params.insert(name.to_string());
                        }
                        if decorated(&p.decorators, "Event")
                            && let Some(key) = name.strip_prefix('$')
                        {
                            events.insert(key.to_owned());
                        }
                    }
                }
                params.retain(|v| events.contains(v));
                result.bindings.insert(s.id.name.to_string(), params);
            }
            match node.kind() {
                AstKind::StructStatement(s)
                    if !decorated(&s.decorators, "Reusable")
                        && !decorated(&s.decorators, "ReusableV2") =>
                {
                    result.ordinary.insert(s.id.name.to_string());
                }
                AstKind::Class(c)
                    if (decorated(&c.decorators, "Observed")
                        || decorated(&c.decorators, "ObservedV2"))
                        && let Some(id) = &c.id =>
                {
                    result.observed.insert(id.name.to_string());
                }
                _ => {}
            }
        }
        result
    }
}

fn container(c: &ArkUIComponentExpression<'_>) -> bool {
    let Expression::Identifier(id) = &c.callee else {
        return false;
    };
    matches!(
        id.name.as_str(),
        "Row"
            | "Column"
            | "Stack"
            | "Flex"
            | "RelativeContainer"
            | "Grid"
            | "Scroll"
            | "List"
            | "WaterFlow"
    )
}

impl Checker<'_> {
    pub(super) fn check_ui(
        &mut self,
        sem: &Semantic<'_>,
        kind: AstKind<'_>,
        components: &Components,
    ) {
        self.check_state_model(sem, kind, components);
        match kind {
            AstKind::StructStatement(s) => {
                if decorated(&s.decorators, "Reusable")
                    && !s.body.body.iter().any(|el| {
                        matches!(el, StructElement::MethodDefinition(m)
                        if m.key.is_specific_static_name("aboutToReuse") && m.value.body.is_some())
                    })
                {
                    self.emit(
                        Rule::ReuseHook,
                        s.id.span,
                        "Reset reused state in aboutToReuse() before presenting a new item.",
                        None,
                    );
                }
                if s.id.name.as_str().starts_with(char::is_lowercase) {
                    self.emit(
                        Rule::ComponentName,
                        s.id.span,
                        "Start component names with an uppercase letter.",
                        None,
                    );
                }
            }
            AstKind::StaticMemberExpression(m) => {
                let id = m.node_id.get();
                match sem.nodes().parent_kind(id) {
                    AstKind::AssignmentExpression(a) if a.left.span() == m.span => {}
                    AstKind::UpdateExpression(u) if u.argument.span() == m.span => {}
                    _ => return,
                }
                let mut root = m;
                let mut depth = 0;
                while let Expression::StaticMemberExpression(inner) = &root.object {
                    root = inner;
                    depth += 1;
                }
                if !matches!(&root.object, Expression::ThisExpression(_)) {
                    return;
                }
                let Some(body) = sem.nodes().ancestor_kinds(id).find_map(|k| match k {
                    AstKind::StructBody(s) => Some(s),
                    _ => None,
                }) else {
                    return;
                };
                let Some(field) = body.body.iter().find_map(|el| match el {
                    StructElement::PropertyDefinition(p)
                        if p.key.is_specific_static_name(root.property.name.as_str())
                            && (decorated(&p.decorators, "State")
                                || decorated(&p.decorators, "Local")
                                || decorated(&p.decorators, "Param")
                                || decorated(&p.decorators, "Provider")
                                || decorated(&p.decorators, "Consumer")) =>
                    {
                        Some(p)
                    }
                    _ => None,
                }) else {
                    return;
                };
                if depth == 0
                    && decorated(&field.decorators, "Param")
                    && !decorated(&field.decorators, "Once")
                {
                    self.emit(
                        Rule::StateParam,
                        m.span,
                        "A synchronized @Param is read-only. Notify the parent through an @Event.",
                        None,
                    );
                } else if in_build(sem, id) {
                    self.emit(
                        Rule::StateWrite,
                        m.span,
                        "Move this state update from build() to an event callback.",
                        None,
                    );
                } else if depth >= 2
                    && !decorated(&field.decorators, "ObjectLink")
                    && !decorated(&field.decorators, "Trace")
                    && !field.type_annotation.as_ref().is_some_and(|t| {
                        components
                            .observed
                            .contains(t.type_annotation.span().source_text(self.text))
                    })
                {
                    self.emit(
                        Rule::DeepWrite,
                        m.span,
                        "Observe nested changes with @Observed/@ObjectLink or @ObservedV2/@Trace.",
                        None,
                    );
                }
            }
            AstKind::ArkUIComponentExpression(c) => {
                if container(c)
                    && sem
                        .nodes()
                        .ancestor_kinds(c.node_id.get())
                        .filter(
                            |a| matches!(a,AstKind::ArkUIComponentExpression(p) if container(p)),
                        )
                        .take(6)
                        .count()
                        == 5
                {
                    self.emit(
                        Rule::LayoutDepth,
                        c.callee.span(),
                        "Flatten nested containers or use RelativeContainer to reduce layout work.",
                        None,
                    );
                }
                let mut files = None;
                let mut cross = BTreeSet::new();
                for modifier in &c.chain_expressions {
                    let Expression::StaticMemberExpression(m) = &modifier.callee else {
                        continue;
                    };
                    let arg = modifier.arguments.first();
                    match m.property.name.as_str() {
                        "javaScriptProxy" => {
                            self.check_js_proxy_args(m.property.span, &modifier.arguments);
                        }
                        "fileAccess" => {
                            files = matches!(arg,Some(Argument::BooleanLiteral(v)) if v.value)
                                .then_some(m.property.span)
                        }
                        "fileFromUrlAccess"
                        | "universalAccessFromFileURLs"
                        | "allowUniversalAccessFromFileURLs"
                        | "allowFileAccessFromFileURLs" => {
                            let key = m.property.name.as_str();
                            if matches!(arg, Some(Argument::BooleanLiteral(v)) if v.value) {
                                cross.insert(key);
                            } else {
                                cross.remove(key);
                            }
                        }
                        "width" | "height" if container(c) => {
                            let fixed = match arg {
                                Some(Argument::NumericLiteral(n)) => n.value >= 320.,
                                Some(Argument::StringLiteral(s)) => s
                                    .value
                                    .as_str()
                                    .and_then(|v| {
                                        v.strip_suffix("px").or_else(|| v.strip_suffix("vp"))
                                    })
                                    .and_then(|v| v.parse::<f64>().ok())
                                    .is_some_and(|v| v >= 320.),
                                _ => false,
                            };
                            let in_grid = || {
                                sem.nodes().ancestor_kinds(c.node_id.get()).any(|k| {
                                matches!(k, AstKind::ArkUIComponentExpression(g)
                                    if g.callee.is_specific_id("GridCol") || g.callee.is_specific_id("GridRow"))
                            })
                            };
                            if fixed && !in_grid() {
                                self.emit(
                                    Rule::FixedSize,
                                    modifier.arguments[0].span(),
                                    "Use a percentage, a grid or responsive breakpoints.",
                                    None,
                                );
                            }
                        }
                        _ => {}
                    }
                }
                if (c.callee.is_specific_id("Web") || c.callee.is_specific_id("ArkWeb"))
                    && !cross.is_empty()
                    && let Some(span) = files
                {
                    self.emit(
                        Rule::WebFiles,
                        span,
                        "Disable fileAccess or cross-origin file URL access on this Web component.",
                        None,
                    );
                }
            }
            AstKind::CallExpression(c)
                if let Expression::Identifier(name) = &c.callee
                    && components.ordinary.contains(name.name.as_str()) =>
            {
                let mut loop_body = false;
                let mut repeat = false;
                for parent in sem.nodes().ancestor_kinds(c.node_id.get()) {
                    match parent {
                        AstKind::CallExpression(p)
                            if p.callee.is_specific_id("ForEach")
                                || p.callee.is_specific_id("LazyForEach")
                                || p.callee.is_specific_id("Repeat") =>
                        {
                            repeat |= p.callee.is_specific_id("Repeat");
                            loop_body = true
                        }
                        AstKind::ArkUIComponentExpression(p)
                            if p.callee.is_specific_id("ForEach")
                                || p.callee.is_specific_id("LazyForEach")
                                || p.callee.is_specific_id("Repeat") =>
                        {
                            repeat |= p.callee.is_specific_id("Repeat");
                            loop_body = true
                        }
                        AstKind::ArkUIComponentExpression(p)
                            if loop_body
                                && (p.callee.is_specific_id("List")
                                    || p.callee.is_specific_id("WaterFlow")) =>
                        {
                            self.emit(
                                Rule::ReuseItem,
                                name.span,
                                if repeat {
                                    "Consider @ReusableV2 for a V2 template in a repeated list."
                                } else {
                                    "Consider @Reusable and aboutToReuse() for list items."
                                },
                                None,
                            );
                            break;
                        }
                        AstKind::MethodDefinition(_) => break,
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}
