// Compile only a changed subtree of the SDK's generated TypeScript. Never
// require or evaluate the application's code in the host Node process.
const fs = require('node:fs');
const ts = require(process.argv[1]);
const { before, after, nodes, percent, resize, live } = JSON.parse(fs.readFileSync(0, 'utf8'));
function unsupported(message) { throw Error(message); }
const rendered = /^(Text|TextInput|TextArea|Button|Span|Search|Toggle|Checkbox|Radio|Image|SymbolGlyph)$/;
function parse(text) {
    const file = ts.createSourceFile('Page.ts', text, ts.ScriptTarget.Latest, true);
    const methods = file.statements.filter(ts.isClassDeclaration)
        .flatMap(c => c.members.filter(m => m.name?.text === 'initialRender'));
    if (methods.length !== 1) unsupported('expected one render method');
    const body = methods[0].body;
    const calls = body.statements;
    const roots = [];
    const stack = [];
    for (const stmt of calls) {
        const expr = stmt.expression;
        if (!expr || !ts.isCallExpression(expr)) unsupported('non-declarative statement');
        if (expr.expression.name?.text === 'pop') {
            const item = stack.pop();
            if (!item || item.name !== expr.expression.expression.getText(file)) unsupported('unbalanced component');
            item.end = stmt.end;
            continue;
        }
        const name = expr.arguments[1]?.getText(file);
        const inner = expr.arguments[0]?.body;
        if (expr.expression.name?.text !== 'observeComponentCreation2' || !inner?.statements || !name)
            unsupported('unsupported render operation');
        const loc = inner.statements.find(s => s.expression?.expression?.name?.text === 'debugLine');
        const line = loc?.expression.arguments[0]?.text;
        if (!line) unsupported('missing source mapping');
        const item = { name, line, start:stmt.getStart(file), end:stmt.end, calls:inner.statements, children:[] };
        (stack.at(-1)?.children || roots).push(item);
        // Components without a closing call (TextInput, Image, etc.) are leaves.
        if (name==='Text' || name==='Button' || !rendered.test(name)) stack.push(item);
    }
    if (stack.length || roots.length !== 1) unsupported('expected a complete component');
    return { root:roots[0], other:text.slice(0,body.pos)+text.slice(body.end) };
}
const old = parse(before);
const next = parse(after);
if (old.other !== next.other) unsupported('code outside build changed');
const changes = [];
function locate(item) {
    const list = nodes.filter(n => n.line === item.line && n.name === item.name);
    return list.length === 1 ? list[0] : null;
}
function emit(a, b) {
    const node = locate(a);
    if (!node) unsupported('ambiguous component in this viewport');
    const edits = [];
    function scale(from,to) {
        const mapped = locate(from);
        const size = to.calls.find(s => s.expression?.expression?.name?.text === 'fontSize');
        if (size) {
            const argument = size.expression.arguments[0];
            const fp = argument?.getText().match(/^(?:[0-9.]+|['"][0-9.]+fp['"])$/);
            if (fp) {
                const n = parseFloat(fp[0].replace(/^['"]/,''));
                edits.push([argument.getStart(),argument.end,String(n * percent / 100)]);
            }
        } else if (/^(Text|TextInput|TextArea|Button|Span)$/.test(to.name) && mapped?.baseFont) {
            const pos = to.calls.at(-1).end;
            edits.push([pos,pos,to.name+'.fontSize('+(mapped.baseFont * percent / 100)+');']);
        }
        to.children.forEach((child,i) => scale(from.children[i] || child,child));
    }
    if (percent !== 100 || resize) scale(a,b);
    let source = after.slice(b.start,b.end);
    for (const [lo,hi,repl] of edits.sort((a,b)=>b[0]-a[0]))
        source = source.slice(0,lo-b.start)+repl+source.slice(hi-b.start);
    const code = '(function(){'+source+'}).call(GetRootView().findChildByIdForPreview('+node.view+'));';
    const result = ts.transpileModule(code, { compilerOptions:{target:ts.ScriptTarget.ES2019} });
    changes.push({ id:node.id, viewID:String(node.view), script:result.outputText });
}
function compare(a,b) {
    const local = list => list.map(s => s.getText()).join('\n');
    if (a.name !== b.name || a.children.length !== b.children.length || local(a.calls) !== local(b.calls)
        || (resize && /^(Text|TextInput|TextArea|Button|Span)$/.test(a.name))) emit(a,b);
    else for(let i=0;i<a.children.length;i++) compare(a.children[i],b.children[i]);
}
compare(old.root,next.root);
if (!changes.length && live) unsupported('no source-local replacement');
process.stdout.write(JSON.stringify(changes));
