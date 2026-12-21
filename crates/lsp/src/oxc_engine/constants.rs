pub(super) const ARKTS_DECORATORS: &[(&str, &str)] = &[
    ("@Entry", "Marks the root UI component of an ArkUI page."),
    (
        "@Component",
        "Defines a reusable ArkUI custom component struct (V1).",
    ),
    (
        "@ComponentV2",
        "Defines an ArkUI custom component using V2 state observation.",
    ),
    ("@State", "Reactive component-owned state variable."),
    (
        "@Prop",
        "One-way reactive property passed from parent component.",
    ),
    (
        "@Link",
        "Two-way reactive binding with parent component state.",
    ),
    (
        "@Provide",
        "Provides reactive state to descendant components.",
    ),
    (
        "@Consume",
        "Consumes reactive state provided by an ancestor component.",
    ),
    (
        "@Observed",
        "Enables deep property observation on a class (V1).",
    ),
    (
        "@ObjectLink",
        "Binds to an @Observed class instance from parent.",
    ),
    (
        "@Watch",
        "Registers a callback when a state variable changes.",
    ),
    (
        "@Builder",
        "Defines a lightweight reusable ArkUI UI builder function.",
    ),
    ("@Styles", "Defines reusable component style declarations."),
    (
        "@Extend",
        "Extends built-in ArkUI component style attributes.",
    ),
    ("@Local", "V2 reactive local component state."),
    ("@Param", "V2 reactive input parameter for @ComponentV2."),
    ("@Once", "Initialize a V2 @Param from its parent only once."),
    (
        "@Event",
        "A callback supplied by the parent of a V2 component.",
    ),
    ("@Provider", "Expose a V2 value to descendants."),
    (
        "@Consumer",
        "Read a value from an ancestor's matching @Provider.",
    ),
    (
        "@Monitor",
        "Observe changes to one or more paths in a V2 model or component.",
    ),
    (
        "@Computed",
        "Cache a getter until an observed dependency changes.",
    ),
    (
        "@ObservedV2",
        "Track individual @Trace properties of a class.",
    ),
    ("@Trace", "Track changes to this @ObservedV2 property."),
    (
        "@Require",
        "Require the caller to initialize this property.",
    ),
    ("@BuilderParam", "Receive a UI builder from a caller."),
    ("@LocalBuilder", "Define a builder bound to this component."),
    (
        "@AnimatableExtend",
        "Define an animatable extension of an ArkUI component.",
    ),
    ("@Reusable", "Enable reuse of a V1 component."),
    ("@ReusableV2", "Enable reuse of a V2 component."),
    ("@CustomDialog", "Declare a custom dialog."),
    ("@Preview", "Mark a component for preview."),
    ("@Concurrent", "Allow a function to run in a task pool."),
    (
        "@Sendable",
        "Mark an object as transferable across concurrent contexts.",
    ),
    ("@StorageLink", "Bind a V1 property to AppStorage."),
    (
        "@StorageProp",
        "Observe an AppStorage key from a V1 component.",
    ),
    ("@LocalStorageLink", "Bind a V1 property to LocalStorage."),
    (
        "@LocalStorageProp",
        "Observe a LocalStorage key in a V1 component.",
    ),
    (
        "@Track",
        "Observe a selected property of an @Observed class.",
    ),
];

pub(super) const ARKUI_COMPONENTS: &[(&str, &str, &str)] = &[
    (
        "Column",
        "ArkUI Container",
        "Vertical linear layout container.",
    ),
    (
        "Row",
        "ArkUI Container",
        "Horizontal linear layout container.",
    ),
    (
        "Stack",
        "ArkUI Container",
        "Layered stack layout container.",
    ),
    ("Flex", "ArkUI Container", "Flexible box layout container."),
    ("List", "ArkUI Scrollable", "Scrollable list container."),
    (
        "ListItem",
        "ArkUI Scrollable",
        "Item inside a List container.",
    ),
    ("Grid", "ArkUI Scrollable", "2D grid layout container."),
    (
        "Scroll",
        "ArkUI Scrollable",
        "Scrollable single-child container.",
    ),
    ("Text", "ArkUI Basic", "Displays styled text content."),
    (
        "Button",
        "ArkUI Basic",
        "Interactive push button component.",
    ),
    (
        "Image",
        "ArkUI Basic",
        "Renders local/network/resource images.",
    ),
    ("TextInput", "ArkUI Input", "Single-line text input field."),
    (
        "Navigation",
        "ArkUI Router",
        "Root navigation container with NavPathStack.",
    ),
    (
        "NavDestination",
        "ArkUI Router",
        "Destination page inside Navigation.",
    ),
    ("Tabs", "ArkUI Container", "Tabbed page switcher container."),
    ("TabContent", "ArkUI Container", "Content page inside Tabs."),
    (
        "ForEach",
        "ArkUI Control",
        "Renders array items declaratively.",
    ),
    (
        "LazyForEach",
        "ArkUI Control",
        "Lazily renders large data sources via IDataSource.",
    ),
    (
        "FlexAlign",
        "ArkUI Enum",
        "Main-axis alignment enum (Start, Center, End, SpaceBetween).",
    ),
    (
        "FontWeight",
        "ArkUI Enum",
        "Text font weight enum (Normal, Medium, Bold).",
    ),
    ("Color", "ArkUI Enum", "Built-in color palette constants."),
    (
        "Repeat",
        "ArkUI Loop",
        "Build and reuse a template for a collection.",
    ),
    (
        "WaterFlow",
        "ArkUI Container",
        "Arrange FlowItems in a waterfall layout.",
    ),
    ("FlowItem", "ArkUI Container", "A child of WaterFlow."),
    (
        "RelativeContainer",
        "ArkUI Container",
        "Position children relative to anchors.",
    ),
    (
        "GridRow",
        "ArkUI Container",
        "Lay out responsive columns using breakpoints.",
    ),
    (
        "GridCol",
        "ArkUI Container",
        "A column of a responsive GridRow.",
    ),
    ("GridItem", "ArkUI Container", "A child of Grid."),
    (
        "Web",
        "ArkUI Component",
        "Embed a web view backed by a controller.",
    ),
    (
        "XComponent",
        "ArkUI Component",
        "Embed a custom native rendering surface.",
    ),
    (
        "SymbolGlyph",
        "ArkUI Component",
        "Display a symbol resource.",
    ),
    (
        "SymbolSpan",
        "ArkUI Component",
        "Embed a symbol inside text.",
    ),
    (
        "Swiper",
        "ArkUI Container",
        "Display a swipeable collection of pages.",
    ),
    (
        "Refresh",
        "ArkUI Container",
        "Support pull-to-refresh interaction.",
    ),
    (
        "ListItemGroup",
        "ArkUI Container",
        "Group entries in a list.",
    ),
    (
        "Search",
        "ArkUI Component",
        "Collect search text and handle submission.",
    ),
    ("TextArea", "ArkUI Component", "A multiline input control."),
];

pub(super) const ARKUI_CHAIN_METHODS: &[(&str, &str, &str)] = &[
    ("width", "width('100%')", "Sets component width."),
    ("height", "height('100%')", "Sets component height."),
    ("fontSize", "fontSize(16)", "Sets text font size in fp/vp."),
    (
        "fontWeight",
        "fontWeight(FontWeight.Medium)",
        "Sets text font weight.",
    ),
    (
        "fontColor",
        "fontColor(Color.Black)",
        "Sets text foreground color.",
    ),
    (
        "padding",
        "padding(12)",
        "Sets inner padding around content.",
    ),
    ("margin", "margin(8)", "Sets outer margin around component."),
    (
        "backgroundColor",
        "backgroundColor('#FFFFFF')",
        "Sets background fill color.",
    ),
    ("borderRadius", "borderRadius(8)", "Sets corner radius."),
    (
        "justifyContent",
        "justifyContent(FlexAlign.Center)",
        "Sets main-axis alignment.",
    ),
    (
        "alignItems",
        "alignItems(HorizontalAlign.Center)",
        "Sets cross-axis alignment.",
    ),
    (
        "onClick",
        "onClick(() => {\n  \n})",
        "Handles tap/click events.",
    ),
];

pub(super) const ARKTS_KEYWORDS: &[(&str, &str)] = &[
    ("struct", "ArkUI custom component declaration."),
    ("build", "Component UI declaration method."),
    ("const", "Immutable binding declaration."),
    ("let", "Mutable block-scoped variable declaration."),
    ("function", "Function declaration."),
    ("class", "Class declaration."),
    ("interface", "Interface type declaration."),
    ("enum", "Enumeration declaration."),
    ("import", "ES module import statement."),
    (
        "from",
        "Specifies the source module or package specifier in an import/export declaration.",
    ),
    (
        "as",
        "Creates an import/export alias or performs a type assertion.",
    ),
    ("export", "ES module export statement."),
    ("async", "Asynchronous function modifier."),
    ("await", "Awaits a Promise result."),
];

pub(super) const HARMONY_KIT_MODULES: &[(&str, &str, &str)] = &[
    (
        "@kit.AbilityKit",
        "HarmonyOS AbilityKit",
        "Provides UIAbility, common, Want, Context and stage ability lifecycle APIs.",
    ),
    (
        "@kit.ArkUI",
        "HarmonyOS ArkUI Kit",
        "Provides declarative UI components, KeyboardAvoidMode, window, router, promptAction and animations.",
    ),
    (
        "@kit.ArkTS",
        "HarmonyOS ArkTS Kit",
        "Provides ArkTS containers, collections, worker/taskpool, buffer, xml and utility modules.",
    ),
    (
        "@kit.ArkData",
        "HarmonyOS ArkData Kit",
        "Provides relationalStore, preferences, distributedDataObject and UDMF data APIs.",
    ),
    (
        "@kit.NetworkKit",
        "HarmonyOS NetworkKit",
        "Provides http, socket, webSocket, connection and netQuality networking APIs.",
    ),
    (
        "@kit.CoreFileKit",
        "HarmonyOS CoreFileKit",
        "Provides fileIo (fs), fileUri, picker, environment and storage statistics APIs.",
    ),
    (
        "@kit.BasicServicesKit",
        "HarmonyOS BasicServicesKit",
        "Provides pasteboard, deviceInfo, emitter, power, settings and request upload/download APIs.",
    ),
    (
        "@kit.PerformanceAnalysisKit",
        "HarmonyOS PerformanceAnalysisKit",
        "Provides hilog, hiTraceMeter, hiAppEvent and faultLogger diagnostics APIs.",
    ),
    (
        "@kit.MediaKit",
        "HarmonyOS MediaKit",
        "Provides AVPlayer, AVRecorder, soundPool and media session APIs.",
    ),
    (
        "@kit.ImageKit",
        "HarmonyOS ImageKit",
        "Provides image decoding, PixelMap and image packing APIs.",
    ),
    (
        "@kit.NotificationKit",
        "HarmonyOS NotificationKit",
        "Provides notificationManager, reminderAgent and badge APIs.",
    ),
    (
        "@kit.PushKit",
        "HarmonyOS PushKit",
        "Provides pushService token and notification messaging APIs.",
    ),
    (
        "@kit.LocationKit",
        "HarmonyOS LocationKit",
        "Provides geoLocationManager positioning and geocoding APIs.",
    ),
    (
        "@kit.AccountKit",
        "HarmonyOS AccountKit",
        "Provides Huawei ID authentication, login button and quick login APIs.",
    ),
    (
        "@kit.ShareKit",
        "HarmonyOS ShareKit",
        "Provides systemShare, knock share and gesture share capabilities.",
    ),
    (
        "@kit.ScanKit",
        "HarmonyOS ScanKit",
        "Provides scanBarcode, scanCore and customScan QR/barcode APIs.",
    ),
    (
        "@kit.MapKit",
        "HarmonyOS MapKit",
        "Provides MapComponent, mapController and POI/route services.",
    ),
    (
        "@kit.CryptoArchitectureKit",
        "HarmonyOS CryptoArchitectureKit",
        "Provides cryptoFramework cipher, digest, MAC and key generation APIs.",
    ),
];

pub(super) const HARMONY_OHOS_MODULES: &[(&str, &str, &str)] = &[
    (
        "@ohos.hilog",
        "OpenHarmony HiLog",
        "Provides structured system/app logging (debug, info, warn, error, fatal).",
    ),
    (
        "@ohos.router",
        "OpenHarmony Router",
        "Provides page navigation (pushUrl, replaceUrl, back, getParams).",
    ),
    (
        "@ohos.window",
        "OpenHarmony Window",
        "Provides window creation, immersive mode, orientation and avoidArea management.",
    ),
    (
        "@ohos.promptAction",
        "OpenHarmony PromptAction",
        "Provides showToast, showDialog and custom dialog APIs.",
    ),
    (
        "@ohos.arkui.UIContext",
        "OpenHarmony UIContext",
        "Provides UIContext-scoped router, promptAction, window and focus controllers.",
    ),
    (
        "@ohos.app.ability.UIAbility",
        "OpenHarmony UIAbility",
        "Provides Stage model UIAbility base class and lifecycle callbacks.",
    ),
    (
        "@ohos.app.ability.common",
        "OpenHarmony Ability Common",
        "Provides UIAbilityContext and AbilityStageContext definitions.",
    ),
    (
        "@ohos.app.ability.Want",
        "OpenHarmony Want",
        "Provides Want parameter object for cross-ability launching.",
    ),
    (
        "@ohos.file.fs",
        "OpenHarmony FileIO",
        "Provides synchronous and asynchronous file/directory read, write and stat APIs.",
    ),
    (
        "@ohos.net.http",
        "OpenHarmony HTTP",
        "Provides HTTP client request creation and response handling.",
    ),
    (
        "@ohos.data.preferences",
        "OpenHarmony Preferences",
        "Provides lightweight key-value persistent storage.",
    ),
    (
        "@ohos.data.relationalStore",
        "OpenHarmony RDB Store",
        "Provides SQLite-backed relational database operations.",
    ),
    (
        "@ohos.base",
        "OpenHarmony Base",
        "Provides BusinessError, AsyncCallback and ErrorCallback types.",
    ),
    (
        "@ohos.deviceInfo",
        "OpenHarmony DeviceInfo",
        "Provides device model, OS version, SDK API version and ABI queries.",
    ),
    (
        "@ohos.pasteboard",
        "OpenHarmony Pasteboard",
        "Provides system clipboard read and write APIs.",
    ),
    (
        "@ohos.i18n",
        "OpenHarmony i18n",
        "Provides system locale, language and calendar utilities.",
    ),
    (
        "@ohos.intl",
        "OpenHarmony Intl",
        "Provides locale-aware DateTimeFormat and NumberFormat APIs.",
    ),
    (
        "@ohos.multimedia.image",
        "OpenHarmony Image",
        "Provides ImageSource, PixelMap and ImagePacker APIs.",
    ),
    (
        "@ohos.notificationManager",
        "OpenHarmony Notification",
        "Provides local notification publishing and slot management.",
    ),
    (
        "@ohos.geoLocationManager",
        "OpenHarmony Location",
        "Provides GNSS/network location and reverse geocoding APIs.",
    ),
    (
        "@ohos.worker",
        "OpenHarmony Worker",
        "Provides multi-thread WebWorker-style background actor execution.",
    ),
    (
        "@ohos.taskpool",
        "OpenHarmony TaskPool",
        "Provides thread-pool concurrent task scheduling for @Concurrent functions.",
    ),
    (
        "@ohos.util",
        "OpenHarmony Util",
        "Provides TextEncoder, TextDecoder, LRUCache and ArkTS helpers.",
    ),
    (
        "@ohos.buffer",
        "OpenHarmony Buffer",
        "Provides binary byte buffer allocation and encoding conversions.",
    ),
    (
        "@ohos.uri",
        "OpenHarmony URI",
        "Provides RFC-compliant URI parsing and query manipulation.",
    ),
    (
        "@ohos.url",
        "OpenHarmony URL",
        "Provides WHATWG URL and URLSearchParams utilities.",
    ),
];

pub(super) fn find_harmony_kit(spec: &str) -> Option<(&'static str, &'static str)> {
    HARMONY_KIT_MODULES
        .iter()
        .chain(HARMONY_OHOS_MODULES.iter())
        .find(|(name, _, _)| *name == spec)
        .map(|(_, detail, doc)| (*detail, *doc))
}
