Closes #[issue number]

<!-- Keep run-specific results and review materials in this PR. Upload screenshots and recordings as GitHub attachments. Do not commit these files or add the review record to project documentation. -->

## Description

Describe in English the changes made in this pull request and the problem it solves.
Please keep **1 PR to solve 1 problem**, and keep **small improvements small** to make the PR easier to review and merge.

## Screenshot

| Platform | Before                       | After                       |
| -------- | ---------------------------- | --------------------------- |
| macOS    | [Put Before Screenshot here] | [Put After Screenshot here] |
| Windows  | [Put Before Screenshot here] | [Put After Screenshot here] |
| Linux    | [Put Before Screenshot here] | [Put After Screenshot here] |

## Public API

List every public item this pull request adds, changes, or removes, grouped by crate or module, with its exact signature and one line on what it is for: `open-deveco-core` traits/DTOs, service methods, configuration keys, CLI flags, and locale schema contracts. If none, remove this section.

- `open-deveco-core`: `PreviewService::render_arkui_ast(&self, file: &Path) -> CoreResult<PreviewSnapshot>` — parses ArkUI declarative AST nodes into a structured preview tree.

## Breaking Changes

Describe any breaking changes introduced by this pull request. If none, remove this section. Existing public service contracts and saved config formats should stay compatible wherever possible; show old and new usage with a `diff` block.

```diff
- Old usage or signature
+ New usage or signature
```

## Performance

For changes to a hot path (editor rendering/highlighting, LSP parse/lint, workspace scan/search, preview AST parse, profiler aggregation): provide before/after measurements and methodology. If none, remove this section.

## How to Test

Describe the checks and reproduction steps you ran to verify your changes:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -j 1 -- -D warnings
cargo check --workspace --tests -j 1
cargo test --workspace -j 1 -- --test-threads=1
cargo build -p open-deveco-desktop -j 1 && ./target/debug/open-deveco --headless
```

## Checklist

- [ ] I have read [CONTRIBUTING](../CONTRIBUTING.md) and [AGENTS](../AGENTS.md) and followed all architecture boundaries (`open-deveco-core` isolation, no CLI/LSP protocol logic in `crates/ui`, GPL-3.0 compatibility).
- [ ] PR title follows `<area>: <What the change does>` (single lowercase area, imperative English sentence, no `feat:`/`fix:`/`chore:` prefix, no trailing period).
- [ ] Reviewed all changes in this PR and verified any AI-generated code is accurate, root-cause focused, and free of unrelated cleanup.
- [ ] Passed the workspace formatting and Clippy checks above with no warnings.
- [ ] Passed `cargo check --workspace --tests -j 1`, `cargo test --workspace -j 1 -- --test-threads=1`, and `./target/debug/open-deveco --headless`.
- [ ] Synchronized all four locale files (`locales/{zh-CN,en,zh-TW,ru}.yaml`) if user-facing UI strings changed.
- [ ] Updated `docs/` (`module-*.md` / `phase-*.md`), `PLAN.md`, or `DEPENDENCIES.md` if module interfaces, phases, or dependencies changed.
- [ ] Attached Before/After desktop screenshots or recordings if the change alters visible UI or interaction.
