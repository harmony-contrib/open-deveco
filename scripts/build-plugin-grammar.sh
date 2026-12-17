#!/bin/sh
# Generate only the local Tree Notes grammar. No npm, Docker or binary downloads.
set -eu
cd "$(dirname "$0")/../examples/plugins/tree-notes"

# The Tree-sitter CLI uses Emscripten if available. This parser has no
# scanner or libc calls, so LLVM can also link it as a freestanding side module.
if command -v emcc >/dev/null 2>&1; then
    set -- emcc
else
    if [ -z "${CLANG:-}" ] && [ -x /opt/homebrew/opt/llvm/bin/clang ]; then
        CLANG=/opt/homebrew/opt/llvm/bin/clang
    fi
    set -- llvm "${CLANG:-clang}" "${WASM_LD:-wasm-ld}"
fi

# Node is already required by tree-sitter generate. Keep generated C, headers
# and intermediate objects in a private directory and publish only after validation.
node --input-type=commonjs - "$@" <<'JS'
const fs = require('node:fs');
const path = require('node:path');
const {execFileSync} = require('node:child_process');
const [backend, clang, linker] = process.argv.slice(2);
const example = process.cwd();
const output = 'tree-sitter-tree-notes.wasm';
const build = fs.mkdtempSync(path.join(example, '.parser-'));
const run = (cmd, args) => execFileSync(cmd, args, {cwd: build, stdio: 'inherit'});

try {
  fs.copyFileSync('grammar.js', path.join(build, 'grammar.js'));
  run('tree-sitter', ['generate', '--abi', '14', '--no-bindings']);
  if (backend === 'emcc') {
    run('tree-sitter', ['build', '--wasm', '-o', output]);
  } else {
    // The generated parser only needs NULL and size_t from stdlib.h.
    fs.writeFileSync(path.join(build, 'src', 'stdlib.h'), '#include <stddef.h>\n');
    run(clang, [
      '--target=wasm32-unknown-unknown', '-ffreestanding', '-fPIC', '-Oz',
      '-Isrc', '-c', 'src/parser.c', '-o', 'parser.o',
    ]);
    run(linker, [
      '--shared', '--experimental-pic', '--no-entry', '--strip-all',
      '--export=tree_sitter_tree_notes', 'parser.o', '-o', output,
    ]);
  }

  const parser = path.join(build, output);
  const wasm = new WebAssembly.Module(fs.readFileSync(parser));
  const symbols = WebAssembly.Module.exports(wasm);
  if (!WebAssembly.Module.customSections(wasm, 'dylink.0').length) {
    throw new Error('Missing Tree-sitter side-module linking information');
  }
  for (const name of ['tree_sitter_tree_notes', '__wasm_apply_data_relocs']) {
    if (!symbols.some(item => item.name === name && item.kind === 'function')) {
      throw new Error('Missing grammar export ' + name);
    }
  }
  fs.renameSync(parser, path.join(example, output));
  console.log('Built ' + output + ' using ' + backend);
} finally {
  fs.rmSync(build, {recursive: true});
}
JS
