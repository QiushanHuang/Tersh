# Contributing to Tersh

Small, focused changes that improve local and SSH terminal work are welcome.
For a new workflow or a change to file-operation semantics, describe the use
case and failure behavior in an issue before implementing a large change.

## Development

Use Rust 1.88 or newer. The Python reference tests use only the standard
library; Python 3.12 is used in CI.

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
python3 -m unittest discover -s scripts/tests -p 'test_*.py'
```

For layout changes, inspect wide and 40-column views, no-color mode, and the
effective keymap. The offline gallery needs Pillow only for PNG rendering:

```sh
cargo run --example ui_gallery -- target/ui-gallery
python3 scripts/render-gallery.py target/ui-gallery
```

The README animation uses synthetic data. Rebuild the GIF and static opening
frame with `python3 scripts/render-banner.py` using Pillow and the fonts listed
in the script. For a review copy, pass `--output target/banner-preview`.
The renderer checks the loop flag, total duration and first/last frame match.

`scripts/verify-workflow-pty.py` exercises real terminal workflows on local
macOS using temporary fixtures. It must not be pointed at real project data.

For a local performance comparison, retain two separate release binaries.
The paired harness alternates their order on the same temporary fixtures.
It never contacts configured hosts. The default run creates 100,000 empty
files, writes temporary copies and takes several minutes.

```sh
cargo build --locked --release --bin tersh
python3 scripts/verify-product-pty.py target/release/tersh target/product-pty.json
python3 scripts/compare-workbench.py /path/to/previous/tersh target/release/tersh target/paired.json --rounds 4 --runs 30
```

Use `--cases small files typing copy hosts` or `--cases log` to isolate a
workload. Compare the medians of the per-round measurements. Separate time to
the first matching screen from time to completed work. Darwin child-process
energy counters exclude the terminal emulator and the rest of the machine.

Run `python3 scripts/verify-ssh-pty.py --self-test` to validate the screen decoder
and SSH target guard offline. In a live test, the harness restricts Tersh to
the requested SSH alias. The real client uses its original PATH so configured
jump helpers can run. Follow the script's fixture requirements before using
an authorized test host.

## What to preserve

- No-clobber defaults, explicit destructive confirmations and identity checks.
- Cooperative cancellation with accurate partial results and ownership-aware
  cleanup. Never treat cancellation as undo.
- Bounded worker concurrency, preview caches, history, probe output and timeouts.
- ASCII/no-color fallbacks and usable narrow-terminal controls.
- Keybinding hints generated from actual bindings, not a second key list.
- Existing user configuration and SSH trust decisions.

Include a regression test for a bug and explain how it fails before the fix.
Tests should check behavior and rendered cells rather than incidental paths,
timing, test counts or exact narrative wording.

## Pull requests and attribution

Keep the PR scoped, describe the user-visible change, record relevant checks,
and update the changelog for behavior changes. Use synthetic examples; do not
commit personal host inventories, private deployment receipts, credentials,
build output or unrelated local notes.

Use **your own** Git name and a verified email or your GitHub noreply email.
Do not copy the maintainer's identity. Add co-author trailers only for actual
contributors who should receive credit. Historical authorship is preserved;
`.mailmap` only normalizes verified aliases for display.

Contributor identities are recorded in Git and on the repository's
[contributors page](https://github.com/QiushanHuang/Tersh/graphs/contributors).
The existing [MIT copyright notice](LICENSE) must remain intact.
