// Run with the same compiler package as the Previewer. No app code is run.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const { spawnSync } = require('node:child_process');
const script = require('node:fs').readFileSync(path.join(__dirname, '../src/quick.cjs'), 'utf8');
const sdk = path.join(process.env.OHOS_SDK_HOME, 'ets/build-tools/ets-loader/node_modules/typescript');
const nodes = [7, 8].map(id => ({ id, view: 3, name: 'Text', line: 'Card.ets(12:8)' }));
const page = `
class Other { initialRender() {} }
class Card {
    builder() {
        if (this.visible) {
            this.observeComponentCreation2((elmtId, isInitialRender) => {
                ForEach.create();
                const generator = item => {
                    this.observeComponentCreation2((elmtId, isInitialRender) => {
                        Text.create("before");
                        Text.debugLine("Card.ets(12:8)");
                    }, Text);
                    Text.pop();
                };
                this.forEachUpdateFunction(elmtId, this.items, generator);
            }, ForEach);
            ForEach.pop();
        }
    }
    initialRender() { this.builder(); }
}`;
function patch(after, options = {}) {
    return spawnSync(process.execPath, ['-e', script, sdk], { encoding:'utf8',
        input:JSON.stringify({ before:page, after, nodes, percent:100, live:true, ...options }) });
}
test('updates all live instances inside an unchanged conditional builder and loop', () => {
    const r = patch(page.replace('before','after'));
    assert.equal(r.status,0,r.stderr);
    const result = JSON.parse(r.stdout);
    assert.deepEqual(result.map(n=>n.id),[7,8]);
    assert.match(result[0].script,/Text\.create\("after"\)/);
    assert.doesNotMatch(result[0].script,/ForEach|initialRender|builder/);
});
test('a changed condition or a binding captured by the loop is not replayed out of scope', () => {
    for (const text of [page.replace('this.visible','false'), page.replace('"before"','item.label')]) {
        const r = patch(text);
        assert.notEqual(r.status,0);
        assert.match(r.stderr,/code outside mapped components changed|component captures a local binding/);
        assert.equal(r.stdout,'');
    }
});
