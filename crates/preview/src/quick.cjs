// Compile only a changed subtree of the SDK's generated TypeScript. Never
// require or evaluate the application's code in the host Node process.
const fs = require('node:fs');
const ts = require(process.argv[1]);
const { before, after, nodes, percent, resize, live } = JSON.parse(fs.readFileSync(0, 'utf8'));
function unsupported(message) { throw Error(message); }
const rendered = /^(Text|TextInput|TextArea|Button|Span|Search|Toggle|Checkbox|Radio|Image|SymbolGlyph)$/;
// Only the mapped subtrees are executed. Keep the rest of every class,
// branch and loop as a structural guard against changes to page logic.
function parse(text) {
    const file = ts.createSourceFile('Page.ts', text, ts.ScriptTarget.Latest, true);
    if (file.parseDiagnostics.length) unsupported('invalid compiler output');
    const roots = [];
    function visit(block) {
        if (!ts.isBlock(block)) return ts.forEachChild(block, visit);
        const stack = [];
        for (const stmt of block.statements) {
            const expr = stmt.expression;
            const op = expr && ts.isCallExpression(expr) && expr.expression.name?.text;
            if (op === 'pop') {
                const index = stack.map(i => i.name).lastIndexOf(expr.expression.expression.getText(file));
                if (index >= 0) {
                    stack[index].end = stmt.end;
                    stack.length = index;
                }
                continue;
            }
            const inner = op === 'observeComponentCreation2' && expr.arguments[0]?.body;
            const loc = inner?.statements?.find(s => s.expression?.expression?.name?.text === 'debugLine');
            const line = loc?.expression.arguments[0]?.text;
            const name = inner && expr.arguments[1]?.getText(file);
            if (!line || !name || /^(If|ForEach|LazyForEach|Repeat)$/.test(name)) {
                ts.forEachChild(stmt,visit);
                continue;
            }
            const item = { name, line, start:stmt.getStart(file), head:stmt.end,
                end:stmt.end, stmt, calls:inner.statements, children:[] };
            roots.push(item);
            if (name==='Text' || name==='Button' || !rendered.test(name)) stack.push(item);
        }
    }
    visit(file);
    roots.sort((a,b)=>a.start-b.start);
    // Enclose children only when the SDK supplied an actual matching pop.
    const parents = [];
    const outer = [];
    for (const item of roots) {
        while (parents.length && parents.at(-1).end < item.end) parents.pop();
        (parents.at(-1)?.children || outer).push(item);
        parents.push(item);
    }
    function scaffold(begin, end, children) {
        let result = '';
        for (const item of children) {
            item.other = scaffold(item.head,item.end,item.children);
            result += text.slice(begin,item.start);
            begin = item.end;
        }
        return result + text.slice(begin,end);
    }
    return { roots:outer, other:scaffold(0,text.length,outer) };
}
// A patch executes on the original view, outside the builder/loop lexical
// scope. Do not submit bytecode with references to captured local variables.
function checkScope(item) {
    const locals = new Set();
    function bind(node) {
        if (!node) return;
        if (ts.isIdentifier(node)) locals.add(node.text);
        else node.elements?.forEach(e=>bind(e.name));
    }
    for (let node=item.stmt.parent;node;node=node.parent) {
        if (ts.isFunctionLike(node)) node.parameters.forEach(p=>bind(p.name));
        if (ts.isBlock(node) || ts.isSourceFile(node)) {
            for (const s of node.statements) {
                if (ts.isVariableStatement(s)) s.declarationList.declarations.forEach(d=>bind(d.name));
                if (ts.isImportDeclaration(s)) {
                    bind(s.importClause?.name);
                    const named = s.importClause?.namedBindings;
                    bind(named?.name);
                    named?.elements?.forEach(e=>bind(e.name));
                }
            }
        }
    }
    function check(node, scope = locals) {
        if (ts.isFunctionLike(node)) {
            // SDK callbacks commonly reuse elmtId and isInitialRender.
            scope = new Set(scope);
            for (const p of node.parameters) scope.delete(p.name.text);
        }
        if (ts.isIdentifier(node) && scope.has(node.text)
            && !(ts.isPropertyAccessExpression(node.parent) && node.parent.name === node))
            unsupported('component captures a local binding');
        ts.forEachChild(node,child=>check(child,scope));
    }
    for (const stmt of item.stmt.parent.statements) {
        if (stmt.getStart() >= item.start && stmt.end <= item.end) check(stmt);
    }
}
const old = parse(before);
const next = parse(after);
if (old.other !== next.other || old.roots.length !== next.roots.length)
    unsupported('code outside mapped components changed');
const changes = [];
function locate(item) {
    return nodes.filter(n => n.line === item.line && n.name === item.name);
}
function emit(a, b, node) {
    const edits = [];
    function scale(from,to) {
        const mapped = from === a ? node : locate(from).find(n => n.view === node.view);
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
        || (resize && /^(Text|TextInput|TextArea|Button|Span)$/.test(a.name))) {
        if (a.other !== b.other && a.children.length === b.children.length && a.name === b.name)
            unsupported('render logic changed');
        const instances = locate(a);
        if (!instances.length) unsupported('component not present in this viewport');
        checkScope(b);
        for (const node of instances) {
            if (changes.length >= 32) unsupported('too many component updates');
            emit(a,b,node);
        }
    } else {
        if (a.other !== b.other) unsupported('branch or builder logic changed');
        for(let i=0;i<a.children.length;i++) compare(a.children[i],b.children[i]);
    }
}
for(let i=0;i<old.roots.length;i++) compare(old.roots[i],next.roots[i]);
if (!changes.length && live) unsupported('no source-local replacement');
process.stdout.write(JSON.stringify(changes));
