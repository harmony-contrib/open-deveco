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
    (
        "@EntryV2 template",
        "@Entry\n@ComponentV2\nstruct ${1:Index} {\n  @Local ${2:message}: string = '${3:Hello}'\n\n  build() {\n    Column() {\n      Text(this.${2:message})\n    }\n  }\n}",
        "Create a page with local V2 state.",
    ),
    (
        "@ComponentV2 template",
        "@ComponentV2\nstruct ${1:MyComponent} {\n  @Param ${2:title}: string = ''\n\n  build() {\n    Text(this.${2:title})\n  }\n}",
        "Create a V2 component with a parent parameter.",
    ),
    (
        "@Local template",
        "@Local ${1:value}: ${2:string} = ${3:''}",
        "Declare a local V2 property.",
    ),
    (
        "@Param template",
        "@Param ${1:title}: ${2:string} = ${3:''}",
        "Receive a V2 parameter.",
    ),
    (
        "@Once template",
        "@Once @Param ${1:initial}: ${2:number} = ${3:0}",
        "Initialize from an input once.",
    ),
    (
        "@Monitor template",
        "@Monitor('${1:value}')\n${2:onValueChange}(monitor: IMonitor): void {\n  $0\n}",
        "React to changes to an observed path.",
    ),
    (
        "@Computed template",
        "@Computed\nget ${1:displayValue}(): ${2:string} {\n  return ${3:this.value}\n}",
        "Cache a value derived from V2 state.",
    ),
    (
        "@ObservedV2 template",
        "@ObservedV2\nclass ${1:Model} {\n  @Trace ${2:value}: ${3:number} = ${4:0}\n}",
        "Declare an observable model.",
    ),
    (
        "Repeat template",
        "Repeat<${1:string}>(this.${2:items})\n  .each((row: RepeatItem<${1:string}>) => {\n    Text(row.item)\n  })\n  .key((item: ${1:string}) => item)",
        "Render items with stable keys.",
    ),
];
