//! Offline rule reference for the Code Linter help pane.
//!
//! Every rule in the catalog carries a description, remediation guidance and
//! at least one noncompliant/compliant example. The UI renders this metadata
//! without parsing diagnostics or knowing rule implementations.
use open_deveco_core::{DiagnosticSeverity, LintRuleDocumentation, LintRuleExample};

use super::policy::Rule;

const DOC_URL: &str =
    "https://developer.huawei.com/consumer/en/doc/harmonyos-guides/ide-code-linter";

struct RuleDoc {
    title: &'static str,
    description: &'static str,
    guidance: &'static str,
    bad: Option<&'static str>,
    good: Option<&'static str>,
    fixable: bool,
}

fn severity_name(level: DiagnosticSeverity) -> &'static str {
    match level {
        DiagnosticSeverity::Error => "error",
        DiagnosticSeverity::Warning => "warn",
        DiagnosticSeverity::Information => "info",
        DiagnosticSeverity::Hint => "hint",
    }
}

pub(crate) fn rule_docs() -> Vec<LintRuleDocumentation> {
    Rule::catalog()
        .iter()
        .map(|&(group, rule, code, level)| {
            let entry = entry(rule);
            let mut examples = Vec::new();
            for (compliant, code) in [(false, entry.bad), (true, entry.good)] {
                if let Some(code) = code {
                    examples.push(LintRuleExample {
                        compliant,
                        code: code.to_owned(),
                    });
                }
            }
            let configuration = format!("rules: {{\n  '{code}': '{}',\n}}", severity_name(level));
            LintRuleDocumentation {
                code: code.to_owned(),
                title: entry.title.to_owned(),
                group: group.label().to_owned(),
                default_severity: level,
                description: entry.description.to_owned(),
                guidance: entry.guidance.to_owned(),
                configuration,
                aliases: rule.codes().iter().skip(1).map(|&c| c.to_owned()).collect(),
                documentation_url: Some(DOC_URL.to_owned()),
                examples,
                fixable: entry.fixable,
            }
        })
        .collect()
}

fn entry(rule: Rule) -> RuleDoc {
    use Rule::*;
    match rule {
        ClangTidy => RuleDoc {
            title: r#"Clang-Tidy diagnostic"#,
            description: r#"The C/C++ Clang-Tidy inspection reported a finding for this file."#,
            guidance: r#"Resolve the reported C++ issue or adjust the project .clang-tidy configuration, then rerun the inspection."#,
            bad: Some(r#"clang-tidy reports a potential bug in the selected C++ code"#),
            good: Some(r#"fix the reported C++ issue before rerunning clang-tidy"#),
            fixable: true,
        },
        Missing => RuleDoc {
            title: r#"Translation key missing"#,
            description: r#"The current locale does not define an entry present in the base resource table."#,
            guidance: r#"Add the missing translation to every target locale or remove the unused base key, then rerun the inspection."#,
            bad: Some(r#"resource base defines greeting but a locale file omits it"#),
            good: Some(r#"add the missing string to string.json"#),
            fixable: false,
        },
        Redundant => RuleDoc {
            title: r#"Redundant translation"#,
            description: r#"A locale defines an entry that does not exist in the base resource table."#,
            guidance: r#"Remove the redundant entry or restore the base key when it is still needed."#,
            bad: Some(r#"{ "name": "obsolete", "value": "Old" }"#),
            good: Some(r#"{ "name": "title", "value": "Welcome" }"#),
            fixable: false,
        },
        FormatArgs => RuleDoc {
            title: r#"Inconsistent format arguments"#,
            description: r#"Placeholder order, types or counts differ between translations of the same key."#,
            guidance: r#"Keep the same placeholder sequence in every locale, or use positional specifiers such as %1$s when grammar requires reordering."#,
            bad: Some(r#""%s saved %d items" vs "%d 个条目已保存 %s""#),
            good: Some(r#""%1$s saved %2$d items" / "%2$d 个条目已由 %1$s保存""#),
            fixable: false,
        },
        Quantity => RuleDoc {
            title: r#"Missing plural categories"#,
            description: r#"A target locale omits one or more CLDR plural categories required by its language."#,
            guidance: r#"Provide every plural category reported by CLDR for the target language, or mark the resource as single form when it does not vary."#,
            bad: Some(r#""one": "%d item", "other": "%d items" for a zero category locale"#),
            good: Some(r#"Add the missing zero/few/many category entries."#),
            fixable: false,
        },
        ArrayLength => RuleDoc {
            title: r#"Inconsistent array length"#,
            description: r#"The translated string array has a different number of entries from the base array."#,
            guidance: r#"Keep the same item count and order as the base array so index-based lookups remain valid."#,
            bad: Some(r#"["One", "Two"] in base vs ["一"] in translation"#),
            good: Some(r#"["一", "二"] matches the base array length"#),
            fixable: false,
        },
        Hybrid => RuleDoc {
            title: r#"Hybrid string"#,
            description: r#"A translation mixes target-language text with text from another language."#,
            guidance: r#"Translate the whole message or add product names and terms to the rule allow list."#,
            bad: Some(r#""确认cancel?""#),
            good: Some(r#""确认取消？""#),
            fixable: false,
        },
        LeftRight => RuleDoc {
            title: r#"Physical direction attribute"#,
            description: r#"The layout uses left/right properties that do not mirror correctly in right-to-left locales."#,
            guidance: r#"Use start and end alignment or padding so the layout follows the active text direction."#,
            bad: Some(r#"margin({ left: 12 })"#),
            good: Some(r#"margin({ start: 12 })"#),
            fixable: true,
        },
        Symmetry => RuleDoc {
            title: r#"Asymmetric padding or margin"#,
            description: r#"Horizontal padding or margin values differ on the start and end sides."#,
            guidance: r#"Use equal start/end values, or intentionally set each side with a direction-aware layout."#,
            bad: Some(r#"padding({ left: 8, right: 16 })"#),
            good: Some(r#"padding({ left: 8, right: 8 })"#),
            fixable: false,
        },
        Var => RuleDoc {
            title: r#"No var declarations"#,
            description: r#"`var` is function-scoped and can be hoisted or redeclared. ArkTS code uses block-scoped declarations."#,
            guidance: r#"Replace var with let, or const when the binding is never reassigned."#,
            bad: Some(r#"var count = 1;"#),
            good: Some(r#"const count = 1;"#),
            fixable: true,
        },
        Any => RuleDoc {
            title: r#"Avoid any and unknown"#,
            description: r#"Explicit any or unknown types bypass static checking and are restricted in ArkTS."#,
            guidance: r#"Name the concrete type or interface used by the value."#,
            bad: Some(r#"function load(data: any) {}"#),
            good: Some(r#"function load(data: Payload) {}"#),
            fixable: true,
        },
        Equality => RuleDoc {
            title: r#"Use strict equality"#,
            description: r#"Loose equality applies implicit conversions and can hide type mismatches."#,
            guidance: r#"Compare with === or !==, normalizing operand types first when needed."#,
            bad: Some(r#"if (value == 1) {}"#),
            good: Some(r#"if (value === 1) {}"#),
            fixable: true,
        },
        Ignore => RuleDoc {
            title: r#"Avoid @ts-ignore"#,
            description: r#"Suppressing type errors with @ts-ignore hides defects from the compiler."#,
            guidance: r#"Fix the underlying type error and remove the suppression comment."#,
            bad: Some(
                r#"// @ts-ignore
const n: number = text;"#,
            ),
            good: Some(r#"const n: number = Number(text);"#),
            fixable: true,
        },
        Entry => RuleDoc {
            title: r#"Invalid @Entry build method"#,
            description: r#"An @Entry component must expose a build() method so the page can render."#,
            guidance: r#"Add a build() method to the @Entry struct or remove the decorator from helper components."#,
            bad: Some(
                r#"@Entry
@Component
struct Page {}"#,
            ),
            good: Some(
                r#"@Entry
@Component
struct Page { build() { Column() {} } }"#,
            ),
            fixable: false,
        },
        Debugger => RuleDoc {
            title: r#"No debugger statements"#,
            description: r#"A debugger statement pauses execution and should not ship in production code."#,
            guidance: r#"Remove the debugger statement or replace it with structured logging."#,
            bad: Some(r#"debugger;"#),
            good: Some(r#"logger.info('reached');"#),
            fixable: true,
        },
        Unknown => RuleDoc {
            title: r#"Avoid unknown types"#,
            description: r#"ArkTS requires concrete types instead of the unknown escape hatch."#,
            guidance: r#"Model the value with a concrete type or a validated union."#,
            bad: Some(r#"let raw: unknown;"#),
            good: Some(r#"let raw: Payload;"#),
            fixable: false,
        },
        NonNull => RuleDoc {
            title: r#"Avoid non-null assertions"#,
            description: r#"The postfix ! assertion bypasses null checks and can fail at runtime."#,
            guidance: r#"Narrow the value with an if check or optional chaining."#,
            bad: Some(r#"const name = user!.name;"#),
            good: Some(r#"const name = user?.name;"#),
            fixable: false,
        },
        Unused => RuleDoc {
            title: r#"Remove unused declarations"#,
            description: r#"A local variable or import is declared but never referenced."#,
            guidance: r#"Remove the unused declaration or use it in the intended expression."#,
            bad: Some(
                r#"import { helper } from './util';
const x = 1;"#,
            ),
            good: Some(r#"const x = 1;"#),
            fixable: false,
        },
        Const => RuleDoc {
            title: r#"Prefer const"#,
            description: r#"A let binding is never reassigned and can communicate immutability."#,
            guidance: r#"Declare the binding with const."#,
            bad: Some(r#"let total = 0;"#),
            good: Some(r#"const total = 0;"#),
            fixable: true,
        },
        Delete => RuleDoc {
            title: r#"Avoid delete operator"#,
            description: r#"Deleting object properties deoptimizes hidden classes and is restricted in ArkTS."#,
            guidance: r#"Use a nullable field, omit the property, or rebuild the object without it."#,
            bad: Some(r#"delete user.name;"#),
            good: Some(r#"const { name: _, ...rest } = user;"#),
            fixable: false,
        },
        With => RuleDoc {
            title: r#"Avoid with statements"#,
            description: r#"The with statement makes identifier resolution ambiguous and is disallowed."#,
            guidance: r#"Reference the object explicitly."#,
            bad: Some(r#"with (config) { color = 'red'; }"#),
            good: Some(r#"config.color = 'red';"#),
            fixable: false,
        },
        ForIn => RuleDoc {
            title: r#"Avoid for-in loops"#,
            description: r#"for-in iterates inherited enumerable keys and is restricted in ArkTS."#,
            guidance: r#"Iterate an array of keys or use Object.keys/entries with a for-of loop."#,
            bad: Some(r#"for (const k in map) { use(k); }"#),
            good: Some(r#"for (const k of Object.keys(map)) { use(k); }"#),
            fixable: false,
        },
        Intersection => RuleDoc {
            title: r#"Avoid intersection types"#,
            description: r#"Intersection types are not supported by ArkTS."#,
            guidance: r#"Declare a single interface that contains the combined members."#,
            bad: Some(r#"type Both = A & B;"#),
            good: Some(r#"interface Both extends A, B {}"#),
            fixable: false,
        },
        Mapped => RuleDoc {
            title: r#"Avoid mapped types"#,
            description: r#"Mapped types are not supported by ArkTS."#,
            guidance: r#"Write the resulting interface explicitly or use a generic helper with concrete members."#,
            bad: Some(r#"type Flags = { [K in keyof T]: boolean };"#),
            good: Some(r#"interface Flags { name: boolean; active: boolean; }"#),
            fixable: false,
        },
        TypeLiteral => RuleDoc {
            title: r#"Avoid object literals as types"#,
            description: r#"Inline object literal types are restricted in ArkTS."#,
            guidance: r#"Extract the shape into a named interface or class."#,
            bad: Some(r#"let point: { x: number; y: number };"#),
            good: Some(
                r#"interface Point { x: number; y: number; }
let point: Point;"#,
            ),
            fixable: false,
        },
        Symbol => RuleDoc {
            title: r#"Avoid Symbol"#,
            description: r#"Symbol values are not supported by ArkTS."#,
            guidance: r#"Use a string key, enum or dedicated class field instead."#,
            bad: Some(r#"const key = Symbol('id');"#),
            good: Some(r#"const key = 'id';"#),
            fixable: false,
        },
        EmptyArray => RuleDoc {
            title: r#"Prefer array literal"#,
            description: r#"Calling new Array() allocates through a constructor and is less clear than a literal."#,
            guidance: r#"Use an empty array literal with an explicit element type when needed."#,
            bad: Some(r#"const items = new Array<string>();"#),
            good: Some(r#"const items: string[] = [];"#),
            fixable: true,
        },
        EmptyObject => RuleDoc {
            title: r#"Prefer object literal"#,
            description: r#"Creating objects with new Object() is less clear than an object literal."#,
            guidance: r#"Use an object literal or a typed class instance."#,
            bad: Some(r#"const value = new Object();"#),
            good: Some(r#"const value: Record<string, string> = {};"#),
            fixable: true,
        },
        InsecureTls => RuleDoc {
            title: r#"Verify TLS certificates"#,
            description: r#"Disabling certificate verification exposes network traffic to interception."#,
            guidance: r#"Enable certificate verification and install the proper CA bundle when testing."#,
            bad: Some(r#"tlsVerify = false;"#),
            good: Some(r#"tlsVerify = true;"#),
            fixable: true,
        },
        WebDebugging => RuleDoc {
            title: r#"Disable WebView debugging"#,
            description: r#"WebView debugging exposes page content and script execution in distributed builds."#,
            guidance: r#"Disable debugging or gate it behind a debug-only build flag."#,
            bad: Some(r#"webview.WebviewController.setWebDebuggingAccess(true);"#),
            good: Some(r#"webview.WebviewController.setWebDebuggingAccess(false);"#),
            fixable: true,
        },
        WildcardMessage => RuleDoc {
            title: r#"Restrict postMessage origin"#,
            description: r#"A wildcard target origin lets any frame receive posted messages."#,
            guidance: r#"Choose the exact target origin expected by the receiving page."#,
            bad: Some(r#"port.postMessage(data, '*');"#),
            good: Some(r#"port.postMessage(data, 'https://example.com');"#),
            fixable: false,
        },
        SyncInBuild => RuleDoc {
            title: r#"Avoid synchronous work in build"#,
            description: r#"Synchronous file, network or sleep calls in build() block frame production and cause jank."#,
            guidance: r#"Move the work into an async task started from aboutToAppear() and update state when it completes."#,
            bad: Some(r#"build() { readFileSync('a.txt'); Column() {} }"#),
            good: Some(
                r#"aboutToAppear() { this.load(); }
async load() { await readFile('a.txt'); }"#,
            ),
            fixable: false,
        },
        NewInBuild => RuleDoc {
            title: r#"Avoid allocating objects in build"#,
            description: r#"Constructing large objects inside build() repeats allocation on every render pass."#,
            guidance: r#"Create the object once in state or a field and reference it from build()."#,
            bad: Some(r#"build() { Column() { Text(new Date().toString()) } }"#),
            good: Some(
                r#"private now: string = '';
build() { Column() { Text(this.now) } }"#,
            ),
            fixable: false,
        },
        ForEach => RuleDoc {
            title: r#"Prefer LazyForEach"#,
            description: r#"Rendering a large collection with ForEach creates every item up front."#,
            guidance: r#"Use LazyForEach with an IDataSource so off-screen items are created on demand."#,
            bad: Some(r#"ForEach(this.items, (item) => { ItemCard({ item }) })"#),
            good: Some(r#"LazyForEach(this.source, (item) => { ItemCard({ item }) })"#),
            fixable: false,
        },
        Key => RuleDoc {
            title: r#"Provide ForEach keys"#,
            description: r#"Each ForEach child needs a stable, unique key so updates reuse the right item."#,
            guidance: r#"Return a stable identifier from the key generator instead of the array index or a stringified object."#,
            bad: Some(r#"ForEach(this.items, (item) => { Row() {} })"#),
            good: Some(r#"ForEach(this.items, (item) => { Row() {} }, (item) => item.id)"#),
            fixable: false,
        },
        Credential => RuleDoc {
            title: r#"No hardcoded credentials"#,
            description: r#"Hardcoded passwords, tokens or keys can be extracted from the application package."#,
            guidance: r#"Read secrets from a secure configuration or an authenticated service at runtime."#,
            bad: Some(r#"const token = 'sk-live-123456';"#),
            good: Some(r#"const token = await secureStore.get('apiToken');"#),
            fixable: false,
        },
        Crypto => RuleDoc {
            title: r#"Avoid weak cryptography"#,
            description: r#"Broken hash, cipher or key sizes do not provide meaningful protection."#,
            guidance: r#"Use current algorithms such as AES-GCM, SHA-256 and RSA keys of at least 2048 bits."#,
            bad: Some(r#"cryptoFramework.createSymKeyGenerator('DES');"#),
            good: Some(r#"cryptoFramework.createSymKeyGenerator('AES256');"#),
            fixable: false,
        },
        NewFunction => RuleDoc {
            title: r#"Avoid new Function"#,
            description: r#"The Function constructor compiles strings into executable code and bypasses static analysis."#,
            guidance: r#"Define a normal function or use a data-driven mapping."#,
            bad: Some(r#"const add = new Function('a', 'b', 'return a + b');"#),
            good: Some(r#"const add = (a: number, b: number) => a + b;"#),
            fixable: false,
        },
        ImpliedEval => RuleDoc {
            title: r#"Avoid implied eval"#,
            description: r#"Timers and string arguments that execute code behave like eval and widen the attack surface."#,
            guidance: r#"Pass a callback to the timer or call the target function directly."#,
            bad: Some(r#"setTimeout('run()', 100);"#),
            good: Some(r#"setTimeout(() => run(), 100);"#),
            fixable: false,
        },
        StateWrite => RuleDoc {
            title: r#"No state writes in build"#,
            description: r#"Writing @State during build() mutates state while the component tree is being created and causes unstable renders."#,
            guidance: r#"Move the assignment into an event handler, aboutToAppear() or a lifecycle callback."#,
            bad: Some(r#"build() { this.count = 1; Column() {} }"#),
            good: Some(
                r#"aboutToAppear() { this.count = 1; }
build() { Column() {} }"#,
            ),
            fixable: false,
        },
        StateVersion => RuleDoc {
            title: r#"State version mismatch"#,
            description: r#"A state decorator version does not match the component's observed version."#,
            guidance: r#"Use V1 decorators with V1 components and V2 decorators with V2 components consistently."#,
            bad: Some(
                r#"@ComponentV2
struct Card { @State value: number = 0; }"#,
            ),
            good: Some(
                r#"@ComponentV2
struct Card { @Local value: number = 0; }"#,
            ),
            fixable: false,
        },
        StateParam => RuleDoc {
            title: r#"Invalid V2 parameter decorator"#,
            description: r#"A V2 component receives a parameter that must be declared with @Param."#,
            guidance: r#"Declare incoming V2 values with @Param and keep local mutable state in @Local."#,
            bad: Some(
                r#"@ComponentV2
struct Card { value: number = 0; }"#,
            ),
            good: Some(
                r#"@ComponentV2
struct Card { @Param value: number = 0; }"#,
            ),
            fixable: false,
        },
        StateEvent => RuleDoc {
            title: r#"Invalid V2 event declaration"#,
            description: r#"V2 component events must follow the @Event callback pattern."#,
            guidance: r#"Declare callback parameters with @Event and pass a function from the parent."#,
            bad: Some(
                r#"@ComponentV2
struct Card { onSave: () => void = () => {}; }"#,
            ),
            good: Some(
                r#"@ComponentV2
struct Card { @Event onSave: () => void = () => {}; }"#,
            ),
            fixable: false,
        },
        StateObserver => RuleDoc {
            title: r#"Invalid V2 observer"#,
            description: r#"A V2 observer method or decorator is used in an unsupported position."#,
            guidance: r#"Use @Monitor or @Computed on state members of a V2 component as required."#,
            bad: Some(
                r#"@Component
struct Card { @Monitor('x') changed() {} }"#,
            ),
            good: Some(
                r#"@ComponentV2
struct Card { @Monitor('x') changed() {} }"#,
            ),
            fixable: false,
        },
        DeepWrite => RuleDoc {
            title: r#"Avoid nested state mutation"#,
            description: r#"Mutating a nested object of an observed state value may not notify V2 observers."#,
            guidance: r#"Assign a new object or mark the nested field with the appropriate V2 decorator."#,
            bad: Some(r#"this.user.name = 'Ada';"#),
            good: Some(r#"this.user = { ...this.user, name: 'Ada' };"#),
            fixable: false,
        },
        ReuseHook => RuleDoc {
            title: r#"Invalid reusable lifecycle hook"#,
            description: r#"A reusable component declares a lifecycle hook that is not supported in that context."#,
            guidance: r#"Use aboutToReuse(params) and aboutToRecycle() for @Reusable components."#,
            bad: Some(
                r#"@Reusable
@Component
struct Row { aboutToAppear() {} }"#,
            ),
            good: Some(
                r#"@Reusable
@Component
struct Row { aboutToReuse(params: Record<string, Object>) {} }"#,
            ),
            fixable: false,
        },
        ReuseItem => RuleDoc {
            title: r#"Make list items reusable"#,
            description: r#"List items that repeat in a scrolling list allocate new components on each scroll."#,
            guidance: r#"Mark custom list item components with @Reusable and restore their state in aboutToReuse."#,
            bad: Some(
                r#"@Component
struct Row { build() { Text('row') } }"#,
            ),
            good: Some(
                r#"@Reusable
@Component
struct Row { build() { Text('row') } }"#,
            ),
            fixable: false,
        },
        LayoutDepth => RuleDoc {
            title: r#"Avoid deep layout nesting"#,
            description: r#"Deeply nested containers increase layout passes and slow down frame production."#,
            guidance: r#"Flatten the container tree with Flex or Grid or combine adjacent wrappers."#,
            bad: Some(
                r#"Column() { Column() { Column() { Column() { Column() { Column() { Text('x') } } } } } }"#,
            ),
            good: Some(r#"Column() { Text('x') }"#),
            fixable: false,
        },
        FixedSize => RuleDoc {
            title: r#"Avoid fixed screen sizes"#,
            description: r#"Fixed pixel or vp widths and heights do not adapt to different screen sizes or orientations."#,
            guidance: r#"Use percentage, layout weight or responsive grid constraints instead of a fixed size."#,
            bad: Some(r#"Row().width(720).height(1280)"#),
            good: Some(r#"Row().width('100%').constraintSize({ maxWidth: 720 })"#),
            fixable: false,
        },
        WebFiles => RuleDoc {
            title: r#"Restrict WebView file access"#,
            description: r#"Allowing file URL access from WebView lets loaded pages read local application files."#,
            guidance: r#"Disable file access or restrict allowed origins to trusted local content."#,
            bad: Some(r#"webview.WebviewController.setAllowFileAccess(true);"#),
            good: Some(r#"webview.WebviewController.setAllowFileAccess(false);"#),
            fixable: false,
        },
        Random => RuleDoc {
            title: r#"Avoid insecure random"#,
            description: r#"Math.random() is predictable and unsuitable for tokens or security decisions."#,
            guidance: r#"Use a cryptographically secure random generator from the platform crypto API."#,
            bad: Some(r#"const token = Math.random().toString(36);"#),
            good: Some(r#"const token = cryptoFramework.generateRandomSync(16);"#),
            fixable: false,
        },
        Ability => RuleDoc {
            title: r#"Review exported abilities"#,
            description: r#"An exported ability without permission checks can be started by other applications."#,
            guidance: r#"Declare permissions or verify caller identity before handling sensitive actions."#,
            bad: Some(r#"{ "exported": true }"#),
            good: Some(
                r#"{ "exported": true, "permissions": ["com.example.permission.INTERNAL"] }"#,
            ),
            fixable: false,
        },
        ComponentName => RuleDoc {
            title: r#"PascalCase component names"#,
            description: r#"Custom component names should start with an uppercase letter and use PascalCase."#,
            guidance: r#"Rename the struct and its usages to PascalCase."#,
            bad: Some(r#"struct itemCard { build() { Row() {} } }"#),
            good: Some(r#"struct ItemCard { build() { Row() {} } }"#),
            fixable: false,
        },
        Scope => RuleDoc {
            title: r#"Release native handles in scope"#,
            description: r#"Native handles opened in a block must be closed before leaving that scope."#,
            guidance: r#"Close every acquired handle on all exit paths, including early returns."#,
            bad: Some(
                r#"napi_value open(napi_env env) { napi_handle_scope s; napi_open_handle_scope(env, &s); return value; }"#,
            ),
            good: Some(
                r#"napi_value open(napi_env env) { napi_handle_scope s; napi_open_handle_scope(env, &s); auto result = value; napi_close_handle_scope(env, s); return result; }"#,
            ),
            fixable: false,
        },
        Environment => RuleDoc {
            title: r#"Avoid shared environment state"#,
            description: r#"Sharing a mutated napi_env across threads is unsafe."#,
            guidance: r#"Move native work to the owning thread or use napi_threadsafe_function for cross-thread calls."#,
            bad: Some(
                r#"static napi_env shared; void run() { napi_create_int32(shared, 1, &v); }"#,
            ),
            good: Some(r#"void run(napi_env env) { napi_create_int32(env, 1, &v); }"#),
            fixable: false,
        },
        Status => RuleDoc {
            title: r#"Check Node-API status"#,
            description: r#"Ignoring a Node-API call result can hide failures and leave invalid handles."#,
            guidance: r#"Check the returned napi_status and handle errors before continuing."#,
            bad: Some(r#"napi_create_object(env, &obj);"#),
            good: Some(r#"if (napi_create_object(env, &obj) != napi_ok) return nullptr;"#),
            fixable: false,
        },
        Eval => RuleDoc {
            title: r#"Avoid eval"#,
            description: r#"eval() executes arbitrary strings and defeats static analysis and code signing assumptions."#,
            guidance: r#"Replace dynamic evaluation with direct functions or a whitelist-based dispatcher."#,
            bad: Some(r#"eval(userInput);"#),
            good: Some(r#"const actions = { save: save }; actions[name]();"#),
            fixable: false,
        },
        WebJsProxy => RuleDoc {
            title: r#"Avoid unsafe JS proxy"#,
            description: r#"Exposing arbitrary Java or native objects as JavaScript proxies can leak privileged capabilities."#,
            guidance: r#"Expose only the methods required by the page through a narrow, validated interface."#,
            bad: Some(r#"webview.WebviewController.setWebJavascriptProxy(proxy);"#),
            good: Some(r#"registerProxy(new SafeBridge());"#),
            fixable: false,
        },
        WantDeserialization => RuleDoc {
            title: r#"Validate Want parameters"#,
            description: r#"Deserialized Want parameters can contain unexpected values from another application."#,
            guidance: r#"Validate required fields, types and ranges before using the values."#,
            bad: Some(r#"const device = want.parameters.deviceId;"#),
            good: Some(
                r#"const device = String(want.parameters.deviceId ?? '');
if (!isValidDevice(device)) return;"#,
            ),
            fixable: false,
        },
        PrivacyApi => RuleDoc {
            title: r#"Check privacy permissions"#,
            description: r#"A privacy-sensitive API is called without a declared purpose or user permission."#,
            guidance: r#"Declare the required permission and purpose in module.json5 and check the result at runtime."#,
            bad: Some(r#"camera.createCameraInput();"#),
            good: Some(r#"const permission = await requestPermission('ohos.permission.CAMERA');"#),
            fixable: false,
        },
        PreviewerTopLevelSideEffect => RuleDoc {
            title: r#"Avoid top-level side effects"#,
            description: r#"Top-level side effects run during preview rendering and make previews unstable or fail."#,
            guidance: r#"Move initialization into a lifecycle method or guard it behind the preview environment check."#,
            bad: Some(
                r#"fetchData();
@Entry
@Component
struct Page {}"#,
            ),
            good: Some(
                r#"@Entry
@Component
struct Page { aboutToAppear() { fetchData(); } }"#,
            ),
            fixable: false,
        },
        PreviewerUnsupportedApi => RuleDoc {
            title: r#"Unsupported API in preview"#,
            description: r#"An import or API is unavailable in the previewer runtime."#,
            guidance: r#"Provide a preview-safe fallback or move the API behind an environment check."#,
            bad: Some(r#"import sensor from '@ohos.sensor';"#),
            good: Some(
                r#"try { import sensor from '@ohos.sensor'; } catch { /* preview fallback */ }"#,
            ),
            fixable: false,
        },
        CompatDeprecatedApi => RuleDoc {
            title: r#"Deprecated API usage"#,
            description: r#"The project uses an API deprecated in the selected target SDK."#,
            guidance: r#"Replace the deprecated call with its documented replacement and verify the minimum compatible API level."#,
            bad: Some(r#"featureAbility.getWant();"#),
            good: Some(r#"abilityAccessCtrl.createAtManager();"#),
            fixable: false,
        },
        CompatApiGuard => RuleDoc {
            title: r#"Guard device API calls"#,
            description: r#"A device API may be unsupported on some devices or API versions."#,
            guidance: r#"Check the device capability or API version before calling the API."#,
            bad: Some(r#"sensor.on(sensor.SensorId.ACCELEROMETER, cb);"#),
            good: Some(
                r#"if (canIUse('SystemCapability.Sensors.Sensor')) sensor.on(sensor.SensorId.ACCELEROMETER, cb);"#,
            ),
            fixable: false,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_catalog_rule_has_complete_documentation() {
        let docs = rule_docs();
        assert_eq!(docs.len(), Rule::catalog().len());
        for doc in &docs {
            assert!(!doc.title.is_empty(), "{}", doc.code);
            assert!(!doc.description.is_empty(), "{}", doc.code);
            assert!(!doc.guidance.is_empty(), "{}", doc.code);
            assert!(doc.configuration.contains(&doc.code), "{}", doc.code);
            assert!(doc.documentation_url.is_some(), "{}", doc.code);
            assert!(
                doc.examples.iter().any(|e| !e.compliant),
                "{} needs a noncompliant example",
                doc.code
            );
            assert!(
                doc.examples.iter().any(|e| e.compliant),
                "{} needs a compliant example",
                doc.code
            );
        }
    }

    #[test]
    fn performance_and_security_rules_show_contrasting_examples_and_aliases() {
        let docs = rule_docs();
        let doc = |code: &str| {
            docs.iter()
                .find(|doc| doc.matches_code(code))
                .unwrap_or_else(|| panic!("missing documentation for {code}"))
        };
        for code in [
            "@performance/prefer-array-literal",
            "@security/no-tls-verification-bypass",
        ] {
            let doc = doc(code);
            assert_eq!(doc.examples.len(), 2);
            assert_ne!(doc.examples[0].code, doc.examples[1].code);
            assert!(doc.fixable);
        }
        assert_eq!(doc("no-var").code, "arkts-no-var");
        assert_eq!(doc("eslint(no-debugger)").code, "no-debugger");
        assert_eq!(
            doc("@performance/prefer-lazy-for-each").code,
            "@performance/prefer-lazy-foreach"
        );
    }
}
