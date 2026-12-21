//! Local control-flow checks. A branch only protects a use it dominates.
//! Never carry permission/capability checks through a callback boundary.
use super::*;

#[derive(Clone, Copy)]
pub(super) enum Guard<'a> {
    Permission(&'a str),
    Capability(&'a str),
}

impl Guard<'_> {
    fn accepts(self, lit: &str) -> bool {
        match self {
            Self::Permission(module) => match module {
                "pasteboard" => lit == "ohos.permission.READ_PASTEBOARD",
                "geoLocationManager" => matches!(
                    lit,
                    "ohos.permission.LOCATION" | "ohos.permission.APPROXIMATELY_LOCATION"
                ),
                "camera" => lit == "ohos.permission.CAMERA",
                "contact" => lit == "ohos.permission.READ_CONTACTS",
                "calendarManager" => lit == "ohos.permission.READ_CALENDAR",
                "call" => lit == "ohos.permission.PLACE_CALL",
                _ => false,
            },
            Self::Capability(module) => match module {
                "vibrator" => lit.starts_with("SystemCapability.Sensors.MiscDevice"),
                "userAuth" => lit.starts_with("SystemCapability.UserIAM.UserAuth"),
                "nfcController" => lit.starts_with("SystemCapability.Communication.NFC"),
                "ble" => lit.starts_with("SystemCapability.Communication.Bluetooth"),
                _ => false,
            },
        }
    }
    fn checks(self, call: &CallExpression<'_>) -> bool {
        match self {
            Self::Capability(_) => {
                call.callee.is_specific_id("canIUse")
                    && matches!(call.arguments.first(),
                    Some(Argument::StringLiteral(lit)) if lit.value.as_str().is_some_and(|s|self.accepts(s)))
            }
            Self::Permission(_) => {
                let name = match &call.callee {
                    Expression::StaticMemberExpression(m) => m.property.name.as_str(),
                    Expression::Identifier(id) => id.name.as_str(),
                    _ => return false,
                };
                if !matches!(
                    name,
                    "checkAccessToken"
                        | "checkAccessTokenSync"
                        | "requestPermissionsFromUser"
                        | "verifyAccessToken"
                        | "verifyAccessTokenSync"
                ) {
                    return false;
                }
                call.arguments.iter().any(|arg|match arg{
                    Argument::StringLiteral(lit)=>lit.value.as_str().is_some_and(|s|self.accepts(s)),
                    Argument::ArrayExpression(arr)=>arr.elements.iter().any(|el|matches!(el,
                        ArrayExpressionElement::StringLiteral(lit) if lit.value.as_str().is_some_and(|s|self.accepts(s)))),
                    _=>false,
                })
            }
        }
    }

    fn condition(self, expr: &Expression<'_>, positive: bool) -> bool {
        match expr.without_parentheses() {
            Expression::AwaitExpression(a) => self.condition(&a.argument, positive),
            Expression::CallExpression(c) => positive && self.checks(c),
            Expression::UnaryExpression(u) if u.operator.as_str() == "!" => {
                self.condition(&u.argument, !positive)
            }
            Expression::LogicalExpression(op) => {
                let conjunction = match op.operator.as_str() {
                    "&&" => true,
                    "||" => false,
                    _ => return false,
                };
                let left = self.condition(&op.left, positive);
                let right = self.condition(&op.right, positive);
                if positive == conjunction {
                    left || right
                } else {
                    left && right
                }
            }
            Expression::BinaryExpression(binary) => {
                let (a, b) = (&binary.left, &binary.right);
                let op = binary.operator.as_str();
                let version = |e: &Expression<'_>| {
                    matches!(e,Expression::StaticMemberExpression(m)
                    if m.object.is_specific_id("deviceInfo") && matches!(m.property.name.as_str(),"sdkApiVersion"|"apiVersion"))
                };
                if matches!(self, Self::Capability(_)) && (version(a) || version(b)) {
                    let (value, ascending) = if version(a) { (b, true) } else { (a, false) };
                    return matches!(value, Expression::NumericLiteral(_))
                        && match op {
                            ">" | ">=" => positive == ascending,
                            "<" | "<=" => positive != ascending,
                            _ => false,
                        };
                }
                let equal = match op {
                    "===" | "==" => positive,
                    "!==" | "!=" => !positive,
                    _ => return false,
                };
                let expected = |expr: &Expression<'_>| match expr {
                    Expression::BooleanLiteral(lit) => Some(lit.value == equal),
                    Expression::NumericLiteral(n)
                        if matches!(self, Self::Permission(_)) && n.value == 0. =>
                    {
                        Some(equal)
                    }
                    Expression::StaticMemberExpression(m)
                        if matches!(self, Self::Permission(_))
                            && m.property.name.as_str() == "PERMISSION_GRANTED" =>
                    {
                        Some(equal)
                    }
                    _ => None,
                };
                expected(b).is_some_and(|value| self.condition(a, value))
                    || expected(a).is_some_and(|value| self.condition(b, value))
            }
            _ => false,
        }
    }

    fn prior(self, body: &[Statement<'_>], at: u32) -> bool {
        fn exits(statement: &Statement<'_>) -> bool {
            match statement {
                Statement::ReturnStatement(_) | Statement::ThrowStatement(_) => true,
                Statement::BlockStatement(block) => block.body.last().is_some_and(exits),
                _ => false,
            }
        }
        body.iter()
            .take_while(|statement| statement.span().end <= at)
            .any(|statement| match statement {
                Statement::IfStatement(branch) => {
                    exits(&branch.consequent) && self.condition(&branch.test, false)
                }
                // A direct request/check in this same block precedes the API call.
                Statement::ExpressionStatement(s) if matches!(self, Self::Permission(_)) => {
                    let expr = s.expression.without_parentheses();
                    let expr = if let Expression::AwaitExpression(awaited) = expr {
                        awaited.argument.without_parentheses()
                    } else {
                        expr
                    };
                    matches!(expr,Expression::CallExpression(call) if self.checks(call))
                }
                _ => false,
            })
    }
    pub(super) fn covers(self, sem: &Semantic<'_>, call: &CallExpression<'_>) -> bool {
        let at = call.span.start;
        let contains = |span: Span| span.start <= at && span.end >= call.span.end;
        for ancestor in sem.nodes().ancestor_kinds(call.node_id.get()) {
            let covered = match ancestor {
                AstKind::IfStatement(branch) => {
                    if contains(branch.consequent.span()) {
                        self.condition(&branch.test, true)
                    } else {
                        branch
                            .alternate
                            .as_ref()
                            .is_some_and(|alt| contains(alt.span()))
                            && self.condition(&branch.test, false)
                    }
                }
                AstKind::ConditionalExpression(branch) => {
                    (contains(branch.consequent.span()) && self.condition(&branch.test, true))
                        || (contains(branch.alternate.span())
                            && self.condition(&branch.test, false))
                }
                AstKind::LogicalExpression(op) if contains(op.right.span()) => {
                    match op.operator.as_str() {
                        "&&" => self.condition(&op.left, true),
                        "||" => self.condition(&op.left, false),
                        _ => false,
                    }
                }
                AstKind::BlockStatement(block) => self.prior(&block.body, at),
                AstKind::FunctionBody(block) => self.prior(&block.statements, at),
                AstKind::Program(program) => self.prior(&program.body, at),
                AstKind::Function(_)
                | AstKind::ArrowFunctionExpression(_)
                | AstKind::Class(_)
                | AstKind::StructStatement(_) => break,
                _ => false,
            };
            if covered {
                return true;
            }
        }
        false
    }
}

pub(super) fn reads_want(expr: &Expression<'_>) -> bool {
    match expr.without_parentheses() {
        Expression::StaticMemberExpression(m) => {
            (m.object.is_specific_id("want") && m.property.name.as_str() == "parameters")
                || reads_want(&m.object)
        }
        Expression::ComputedMemberExpression(m) => {
            reads_want(&m.object)
                || (m.object.is_specific_id("want")
                    && matches!(&m.expression,Expression::StringLiteral(s) if s.value.as_str()==Some("parameters")))
        }
        Expression::ChainExpression(c) => match &c.expression {
            ChainElement::StaticMemberExpression(m) => {
                (m.object.is_specific_id("want") && m.property.name.as_str() == "parameters")
                    || reads_want(&m.object)
            }
            ChainElement::ComputedMemberExpression(m) => reads_want(&m.object),
            _ => false,
        },
        Expression::TSAsExpression(c) => reads_want(&c.expression),
        Expression::TSNonNullExpression(c) => reads_want(&c.expression),
        _ => false,
    }
}

/// A similarly named model property is not a TLS transport option.
pub(crate) fn tls_option(sem: &Semantic<'_>, prop: &ObjectProperty<'_>) -> bool {
    let mut parents = sem.nodes().ancestor_kinds(prop.node_id.get());
    if !matches!(parents.next(), Some(AstKind::ObjectExpression(_))) {
        return false;
    }
    let callee = match parents.next() {
        Some(AstKind::CallExpression(call)) => &call.callee,
        Some(AstKind::NewExpression(ctor)) => &ctor.callee,
        _ => return false,
    };
    callee.is_specific_member_access("https", "request")
        || callee.is_specific_member_access("https", "get")
        || callee.is_specific_member_access("https", "Agent")
        || callee.is_specific_member_access("tls", "connect")
        || callee.is_specific_member_access("tls", "createSecureContext")
}
