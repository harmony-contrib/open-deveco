/// ArkUI 常用 Live Templates（LSP snippet 语法，由 NSH Editor 原生展开占位符）。
pub(super) const ARKUI_SNIPPETS: &[(&str, &str, &str)] = &[
    (
        "@Entry @Component",
        "@Entry\n@Component\nstruct ${1:Index} {\n  @State ${2:message}: string = '${3:Hello}'\n\n  build() {\n    ${4:Column}() {\n      ${5:Text}(this.${2:message})\n    }\n    .width('100%')\n    .height('100%')\n  }\n}",
        "ArkUI page entry component skeleton.",
    ),
    (
        "@Component",
        "@Component\nstruct ${1:MyComponent} {\n  build() {\n    ${2:Column}() {\n      ${3}\n    }\n  }\n}",
        "Reusable ArkUI custom component.",
    ),
    (
        "@State",
        "@State ${1:value}: ${2:string} = ${3:''};",
        "Declares component-owned reactive state.",
    ),
    (
        "ForEach",
        "ForEach(${1:items}, (${2:item}: ${3:string}) => {\n  ${4:Text}(${2:item})\n}, (${2:item}: ${3:string}) => ${2:item})",
        "Declarative ForEach loop.",
    ),
    (
        "LazyForEach",
        "LazyForEach(${1:dataSource}, (${2:item}: ${3:string}) => {\n  ${4:ListItem}() {\n    ${5:Text}(${2:item})\n  }\n}, (${2:item}: ${3:string}) => ${2:item})",
        "LazyForEach over an IDataSource.",
    ),
    (
        "aboutToAppear",
        "aboutToAppear(): void {\n  ${1}\n}",
        "Component lifecycle callback before build().",
    ),
    (
        "@Builder",
        "@Builder\nfunction ${1:MyBuilder}() {\n  ${2:Column}() {\n    ${3}\n  }\n}",
        "Reusable lightweight ArkUI builder.",
    ),
];
