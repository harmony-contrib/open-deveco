//! Plain text build inputs shared by the project and module wizards.
//! Hvigor and its plugin are supplied by the selected toolchain.
use serde_json::{Value, json};

pub(crate) const MODEL_VERSION: &str = "5.0.0";
pub(crate) const MODULE_IGNORE: &str = "/build/\n/.preview/\n/.cxx/\n/.native/\n/oh_modules/\n";

pub(crate) fn script(tasks: &str) -> String {
    format!(
        "import {{ {tasks} }} from '@ohos/hvigor-ohos-plugin';\n\nexport default {{\n  system: {tasks},\n  plugins: []\n}};\n"
    )
}

pub(crate) fn root_files(version: &str) -> [(&'static str, String); 3] {
    let config = json!({"modelVersion": version, "dependencies": {}});
    [
        ("hvigorfile.ts", script("appTasks")),
        ("hvigor/hvigor-config.json5", format!("{config:#}\n")),
        (
            ".gitignore",
            "/.hvigor/\n/.idea/\n/.ohpm/\n/oh_modules/\n/node_modules/\n/build/\n/local.properties\n".into(),
        ),
    ]
}

pub(crate) fn profile(api: &str, target: &str, options: Value) -> Value {
    json!({
        "apiType": api,
        "buildOption": options,
        "targets": [{"name": target}, {"name": "ohosTest"}]
    })
}

pub(crate) fn stage_tests(
    name: &str,
    devices: &[impl serde::Serialize],
) -> [(&'static str, String); 2] {
    let manifest = json!({"module": {
        "name": format!("{name}_test"),
        "type": "feature",
        "deviceTypes": devices,
        "deliveryWithInstall": true,
        "installationFree": false
    }});
    [
        ("src/ohosTest/module.json5", format!("{manifest:#}\n")),
        (
            "src/ohosTest/ets/test/List.test.ets",
            "export default function testsuite(): void {\n}\n".into(),
        ),
    ]
}
