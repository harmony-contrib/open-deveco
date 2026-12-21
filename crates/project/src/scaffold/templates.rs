use open_deveco_core::PageKind;

pub(super) fn page(name: &str, kind: PageKind) -> String {
    let (annotations, visibility) = match kind {
        PageKind::Navigation => {
            return format!(
                r#"@Builder
export function {name}Builder(_routeName: string, _routeParam: Object) {{
  {name}()
}}

@Component
struct {name} {{
  build() {{
    NavDestination() {{
      Text('Hello World')
    }}
    .title('{name}')
  }}
}}
"#
            );
        }
        PageKind::Page => ("@Entry\n@Component", ""),
        PageKind::Component => ("@Component", "export "),
    };
    format!(
        r#"{annotations}
{visibility}struct {name} {{
  build(): void {{
    Column() {{
      Text('Hello World')
        .fontSize(24)
    }}
    .width('100%')
    .height('100%')
    .justifyContent(FlexAlign.Center)
  }}
}}
"#
    )
}

pub(crate) fn ui_ability(name: &str, route: &str) -> String {
    format!(
        r#"import {{ UIAbility }} from '@kit.AbilityKit';
import {{ window }} from '@kit.ArkUI';

export default class {name} extends UIAbility {{
  onWindowStageCreate(windowStage: window.WindowStage): void {{
    try {{
      windowStage.loadContent('{route}', (error) => {{
        if (error.code) {{
          console.error(error.message);
        }}
      }});
    }} catch (error) {{
      console.error(JSON.stringify(error));
    }}
  }}
}}
"#
    )
}

pub(super) fn form(name: &str) -> String {
    format!(
        r#"import {{ FormExtensionAbility, formBindingData }} from '@kit.FormKit';
import {{ Want }} from '@kit.AbilityKit';

export default class {name} extends FormExtensionAbility {{
  onAddForm(want: Want): formBindingData.FormBindingData {{
    return formBindingData.createFormBindingData({{}});
  }}
}}
"#
    )
}
