use open_deveco_core::PageKind;

pub(super) fn page(name: &str, kind: PageKind) -> String {
    let (annotations, visibility, body) = match kind {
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
        PageKind::Page | PageKind::Shared => ("@Entry\n@Component", "", "Hello World"),
        PageKind::Component | PageKind::Package => ("@Component", "export ", "Hello World"),
        PageKind::Map => ("@Entry\n@Component", "", "Map"),
        PageKind::Payment => ("@Entry\n@Component", "", "Payment"),
        PageKind::Iap => ("@Entry\n@Component", "", "In-App Purchase"),
    };
    match kind {
        PageKind::Map => format!(
            r#"import {{ MapComponent, mapCommon, map }} from '@kit.MapKit';
import {{ AsyncCallback, BusinessError }} from '@kit.BasicServicesKit';

@Entry
@Component
struct {name} {{
  private mapOptions?: mapCommon.MapOptions;
  private callback?: AsyncCallback<map.MapComponentController>;
  private mapController?: map.MapComponentController;

  aboutToAppear(): void {{
    const target: mapCommon.LatLng = {{ latitude: 39.9181, longitude: 116.3970193 }};
    this.mapOptions = {{ position: {{ target, zoom: 15 }} }};
    this.callback = (err: BusinessError | undefined, controller: map.MapComponentController | undefined) => {{
      if (!err) {{
        this.mapController = controller;
      }}
    }};
  }}

  build() {{
    Column() {{
      MapComponent({{ mapOptions: this.mapOptions, mapCallback: this.callback }})
        .width('100%')
        .height('100%')
    }}
    .width('100%')
    .height('100%')
  }}
}}
"#
        ),
        PageKind::Payment | PageKind::Iap => format!(
            r#"@Entry
@Component
struct {name} {{
  @State message: string = '{body}';

  build(): void {{
    Column() {{
      Text(this.message)
        .fontSize(24)
    }}
    .width('100%')
    .height('100%')
    .justifyContent(FlexAlign.Center)
  }}
}}
"#
        ),
        _ => {
            let _ = body;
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
    }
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

pub(crate) fn ui_ability_har(name: &str) -> String {
    format!(
        r#"import {{ AbilityConstant, UIAbility, Want }} from '@kit.AbilityKit';
import {{ window }} from '@kit.ArkUI';

export default class {name} extends UIAbility {{
  onCreate(want: Want, launchParam: AbilityConstant.LaunchParam): void {{
  }}

  onWindowStageCreate(windowStage: window.WindowStage): void {{
    // Shared library abilities are embedded by the caller. Load a page by
    // name with @Entry({{ routeName: 'xxxPage' }}) when needed.
  }}

  onDestroy(): void {{
  }}
}}
"#
    )
}

pub(crate) fn av_session(name: &str) -> String {
    format!(
        r#"import {{ avSession }} from '@kit.AVSessionKit';
import {{ BusinessError }} from '@kit.BasicServicesKit';

export default class {name} {{
  private session: avSession.AVSession | null = null;

  async createAVSession(context: Context): Promise<void> {{
    if (this.session) {{
      return;
    }}
    this.session = await avSession.createAVSession(context, '{name}', 'audio');
    await this.session.activate();
    await this.session.setAVMetadata({{ assetId: '{name}', title: '{name}' }});
    await this.session.setAVPlaybackState({{
      state: avSession.PlaybackState.PLAYBACK_STATE_PLAY
    }});
  }}

  async destroyAVSession(): Promise<void> {{
    if (!this.session) {{
      return;
    }}
    await this.session.destroy().catch((_err: BusinessError) => {{}});
    this.session = null;
  }}
}}
"#
    )
}
