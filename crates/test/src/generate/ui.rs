//! UI tests use the instrument runner. Prefer the selected component's stable
//! literal id, then a literal text label. Never execute a user expression.
use super::{CoreResult, Expression, Function, Path, Statement, Target, invalid, read};
use open_deveco_core::ModuleInfo;
use oxc_ast::ast::{Argument, ArkUIChild};
use serde_json::{Value, json};

fn literal(args: &[Argument<'_>]) -> Option<String> {
    match args.first()? {
        Argument::StringLiteral(literal) => literal
            .value
            .as_str()
            .filter(|v| !v.is_empty())
            .map(|s| json!(s).to_string()),
        _ => None,
    }
}

pub(super) fn selector(build: &Function<'_>) -> Option<String> {
    let mut components = vec![];
    for statement in &build.body.as_ref()?.statements {
        if let Statement::ExpressionStatement(statement) = statement
            && let Expression::ArkUIComponentExpression(component) = &statement.expression
        {
            components.push(component.as_ref());
        }
    }
    let mut label = None;
    let mut widget = None;
    while let Some(c) = components.pop() {
        for modifier in &c.chain_expressions {
            if let Expression::StaticMemberExpression(m) = &modifier.callee
                && m.property.name.as_str() == "id"
                && let Some(id) = literal(&modifier.arguments)
            {
                return Some(format!("ON.id({id})"));
            }
        }
        if c.callee.is_specific_id("Text") || c.callee.is_specific_id("Button") {
            if let Some(text) = literal(&c.arguments) {
                label = Some(format!("ON.text({text})"));
            }
            widget = Some(
                if c.callee.is_specific_id("Text") {
                    "ON.type('Text')"
                } else {
                    "ON.type('Button')"
                }
                .to_owned(),
            );
        }
        for child in &c.children {
            if let ArkUIChild::Component(component) = child {
                components.push(component.as_ref());
            }
        }
    }
    label.or(widget)
}

pub(super) fn render(
    root: &Path,
    module: &Path,
    info: &ModuleInfo,
    target: &Target,
    suite: &str,
) -> CoreResult<String> {
    let config = read(root, &module.join("src/main/module.json5"))?
        .map(|text| json5::from_str::<Value>(&text))
        .transpose()
        .map_err(invalid)?;
    let ability = config
        .as_ref()
        .and_then(|v| v["module"]["mainElement"].as_str())
        .filter(|s| !s.trim().is_empty())
        .or_else(|| info.abilities.first().map(String::as_str));
    let launch = if let Some(name) = ability {
        format!(
            "      const bundleName = abilityDelegatorRegistry.getArguments().bundleName;\n      await delegator.startAbility({{ bundleName: bundleName, moduleName: {}, abilityName: {} }});",
            json!(info.name),
            json!(name)
        )
    } else {
        "      // This module has no launchable ability. Open its page in the host application first.\n      await delegator.getCurrentTopAbility();".to_string()
    };
    let selector = target.selector.as_deref().unwrap_or("ON.enabled(true)");
    Ok(format!(
        r#"import {{ describe, it, expect }} from '@ohos/hypium';
import {{ Driver, ON, abilityDelegatorRegistry }} from '@kit.TestKit';

export default function {suite}() {{
  describe('{suite}', () => {{
    it('shows{target}', 0, async () => {{
      const delegator = abilityDelegatorRegistry.getAbilityDelegator();
{launch}
      const driver = Driver.create();
      // Navigate to the page here if it is not the initial screen.
      const selector = {selector};
      const component = await driver.waitForComponent(selector, 5000);
      expect(component).not().assertUndefined();
      await driver.assertComponentExist(selector);
    }});
  }});
}}
"#,
        target = target.name
    ))
}
