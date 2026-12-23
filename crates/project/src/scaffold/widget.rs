//! Stage widgets share a provider and a profile when the provider already exists.
use super::*;
use open_deveco_core::{NewWidgetConfig, WidgetTemplate as Template};
use std::collections::BTreeSet;

fn validate(c: &NewWidgetConfig) -> CoreResult<()> {
    identifier(&c.name)?;
    identifier(&c.ability)?;
    if c.name.len() > 127
        || !(1..=30).contains(&c.display_name.trim().chars().count())
        || !(1..=255).contains(&c.description.trim().chars().count())
        || !c.dimensions.contains(&c.default_dimension)
        || c.dimensions.iter().collect::<BTreeSet<_>>().len() != c.dimensions.len()
        || c.dimensions
            .iter()
            .any(|d| !NewWidgetConfig::DIMENSIONS.contains(&d.as_str()))
        || c.javascript && !c.dynamic
        || c.dynamic
            && matches!(
                c.template,
                Template::ControlButton | Template::ControlSearch
            )
        || !c.dynamic && matches!(c.template, Template::List | Template::MusicControl)
    {
        return Err(invalid("Invalid widget name, dimensions or template"));
    }
    Ok(())
}

pub(crate) fn add_widget(root: &Path, c: &NewWidgetConfig) -> CoreResult<ScaffoldResult> {
    add_widget_with_task(root, c, None)
}

pub(crate) fn add_widget_with_task(
    root: &Path,
    c: &NewWidgetConfig,
    task: Option<&open_deveco_core::TaskContext>,
) -> CoreResult<ScaffoldResult> {
    validate(c)?;
    let project = scanner::detect_project(root)?;
    let m = project
        .modules
        .iter()
        .find(|m| {
            m.name == c.module
                && if c.standalone {
                    m.kind == ModuleKind::Hsp
                } else {
                    matches!(m.kind, ModuleKind::Entry | ModuleKind::Feature)
                }
        })
        .ok_or_else(|| {
            invalid(if c.standalone {
                "Standalone widgets require a shared library (HSP) module"
            } else {
                "Widgets require an entry or feature module"
            })
        })?;
    let host = if c.standalone {
        let selected = c.host_module.as_deref().filter(|name| {
            project.modules.iter().any(|m| {
                m.name == *name && matches!(m.kind, ModuleKind::Entry | ModuleKind::Feature)
            })
        });
        let host = selected.map(str::to_owned).or_else(|| {
            project
                .modules
                .iter()
                .find(|m| matches!(m.kind, ModuleKind::Entry | ModuleKind::Feature))
                .map(|m| m.name.clone())
        });
        host.ok_or_else(|| {
            invalid("Select an entry or feature host module for the standalone widget")
        })?
    } else {
        String::new()
    };
    let main = m.root.join("src/main");
    let mut plan = Plan::new(&project.root);
    let mut registration = None;
    plan.edit(main.join("module.json5"), None, |doc| {
        if c.standalone {
            doc["module"]["formExtensionModule"] = json!(host.clone());
        }
        registration = Some(register_widget(doc, &main, &c.ability)?);
        Ok(())
    })?;
    if c.standalone {
        let host_root = project
            .modules
            .iter()
            .find(|m| m.name == host)
            .map(|m| m.root.clone())
            .ok_or_else(|| invalid("Unknown host module"))?;
        plan.edit(host_root.join("src/main/module.json5"), None, |doc| {
            let module = manifest(doc)?;
            if let Some(existing) = module.get("formWidgetModule")
                && existing != &json!(c.module)
            {
                return Err(invalid("A standalone widget module is already linked"));
            }
            module.insert("formWidgetModule".into(), json!(c.module));
            Ok(())
        })?;
    }
    let (profile, provider) = registration.ok_or_else(|| invalid("Missing widget registration"))?;
    if let Some(path) = provider {
        plan.create(path, templates::form(&c.ability))?;
    }
    let name = &c.name;
    let (file, src, syntax) = if c.javascript {
        let path = main.join("js").join(name);
        let file = path.join("pages/index/index.hml");
        let (markup, data) = javascript(c.template);
        plan.create(file.clone(), markup)?;
        plan.create(path.join("pages/index/index.css"), ".card { width: 100%; height: 100%; flex-direction: column; align-items: center; justify-content: center; background-color: #eef4ff; }\n.title { font-size: 16px; color: #1e4480; }\n")?;
        plan.json(
            path.join("pages/index/index.json"),
            json!({"data":{"title":data}}),
        )?;
        plan.create(path.join("app.js"), "export default {}\n")?;
        (file, format!("./js/{name}/pages/index/index"), "hml")
    } else {
        let src = format!("./ets/{name}/pages/{name}.ets");
        let file = main.join(&src);
        plan.create(file.clone(), arkts(c))?;
        (file, src, "arkts")
    };
    if matches!(c.template, Template::Image | Template::Immersive) {
        let image = if c.javascript {
            main.join("js").join(name).join("common/picture.svg")
        } else {
            main.join(format!(
                "resources/base/media/{}_picture.svg",
                name.to_ascii_lowercase()
            ))
        };
        plan.create(image, include_str!("../../../../assets/app-icon.svg"))?;
    }
    let config = main.join(format!("resources/base/profile/{profile}.json"));
    plan.edit(config, Some(json!({})), |doc| {
        let forms = list(doc, "forms")?;
        if forms.iter().any(|f| f["name"] == c.name || f["src"] == src) {
            return Err(invalid(format!("Duplicate widget: {name}")));
        }
        let first = !forms.iter().any(|f| f["isDefault"] == true);
        forms.push(json!({
            "name":name, "displayName":c.display_name, "description":c.description,
            "src":src, "uiSyntax":syntax, "isDynamic":c.dynamic,
            "isDefault":first, "colorMode":"auto", "updateEnabled":false,
            "supportDimensions":c.dimensions, "defaultDimension":c.default_dimension
        }));
        Ok(())
    })?;
    match task {
        Some(task) => plan.commit_with_task(file, task),
        None => plan.commit(file),
    }
}

fn form_profile(entry: &Value) -> Option<&str> {
    entry["metadata"]
        .as_array()?
        .iter()
        .find(|meta| meta["name"] == "ohos.extension.form")?["resource"]
        .as_str()?
        .strip_prefix("$profile:")
}

fn register_widget(
    doc: &mut Value,
    main: &Path,
    ability: &str,
) -> CoreResult<(String, Option<PathBuf>)> {
    let fields = manifest(doc)?;
    if fields
        .get("abilities")
        .and_then(Value::as_array)
        .is_some_and(|a| a.iter().any(|e| e["name"] == ability))
    {
        return Err(invalid("A UIAbility already has this name"));
    }
    let entries = list(&mut doc["module"], "extensionAbilities")?;
    if let Some(entry) = entries.iter().find(|e| e["name"] == ability) {
        if entry["type"] != "form" {
            return Err(invalid("Incompatible extension ability"));
        }
        let profile = form_profile(entry).ok_or_else(|| invalid("Missing form profile"))?;
        if profile.is_empty()
            || !profile
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Err(invalid("Invalid form profile"));
        }
        return Ok((profile.to_owned(), None));
    }
    let mut profile = "form_config".to_owned();
    if entries
        .iter()
        .filter_map(form_profile)
        .any(|p| p == profile)
    {
        profile = format!("form_config_{}", ability.to_ascii_lowercase());
        if entries
            .iter()
            .filter_map(form_profile)
            .any(|p| p == profile)
        {
            return Err(invalid("Form profile already in use"));
        }
    }
    let path = format!("./ets/{}/{ability}.ets", ability.to_ascii_lowercase());
    entries.push(json!({
        "name":ability, "srcEntry":path, "type":"form", "exported":true,
        "metadata":[{"name":"ohos.extension.form","resource":format!("$profile:{profile}")}]
    }));
    Ok((profile, Some(main.join(path))))
}

fn arkts(c: &NewWidgetConfig) -> String {
    let picture = format!("$r('app.media.{}_picture')", c.name.to_ascii_lowercase());
    let body = match c.template {
        Template::HelloWorld => {
            "Text('Hello World').fontSize(16).fontWeight(FontWeight.Medium)".into()
        }
        Template::Image => format!(
            "Image({picture}).width('60%').height('58%').objectFit(ImageFit.Contain)\n      Text('Today').fontSize(14)"
        ),
        Template::Immersive => format!(
            "Stack({{ alignContent: Alignment.BottomStart }}) {{\n        Image({picture}).width('100%').height('100%').objectFit(ImageFit.Cover)\n        Text('Today').fontColor(Color.White).margin(10)\n      }}"
        ),
        Template::List => ["Today", "Tomorrow", "This week"]
            .map(|s| format!("Text('{s}').fontSize(14).width('80%')"))
            .join("\n      Divider().width('80%')\n      "),
        Template::MusicControl => r#"Text('Track ' + this.track).fontSize(14)
      Row({ space: 12 }) {
        Text('◀').onClick(() => { this.track = this.track === 1 ? 3 : this.track - 1 })
        Text(this.playing ? 'Ⅱ' : '▶').onClick(() => { this.playing = !this.playing })
        Text('▶▶').onClick(() => { this.track = this.track === 3 ? 1 : this.track + 1 })
      }"#
        .into(),
        Template::ControlButton | Template::ControlSearch => {
            let header = if c.template == Template::ControlButton {
                "Text('Quick actions').fontSize(14)"
            } else {
                "Text('Search…').fontSize(14).onClick(() => { postCardAction(this, { action: 'router', params: { action: 'search' } }) })"
            };
            let buttons = ["A", "B", "C", "D"]
                .map(|s| {
                    format!(
                        r#"Text('{s}').fontColor('#356BDD').onClick(() => {{
          postCardAction(this, {{ action: 'router', params: {{ action: '{s}' }} }})
        }})"#
                    )
                })
                .join("\n        ");
            format!("{header}\n      Row({{ space: 14 }}) {{\n        {buttons}\n      }}")
        }
    };
    let state = if c.template == Template::MusicControl {
        "  @State playing: boolean = false\n  @State track: number = 1\n"
    } else {
        ""
    };
    format!(
        "@Entry\n@Component\nstruct {}Card {{\n{state}  build() {{\n    Column({{ space: 6 }}) {{\n      {body}\n    }}\n    .width('100%')\n    .height('100%')\n    .justifyContent(FlexAlign.Center)\n    .backgroundColor('#EEF4FF')\n  }}\n}}\n",
        c.name
    )
}

fn javascript(template: Template) -> (String, &'static str) {
    let (title, content) = match template {
        Template::Image | Template::Immersive => (
            "Today",
            r#"<image style="width:60px;height:60px;" src="common/picture.svg"></image>"#,
        ),
        Template::List => ("Today", "<text>Tomorrow</text><text>This week</text>"),
        Template::MusicControl => ("Now playing", "<text>◀　▶　▶▶</text>"),
        _ => ("Hello World", ""),
    };
    (
        format!("<div class=\"card\">{content}<text class=\"title\">{{{{title}}}}</text></div>\n"),
        title,
    )
}
