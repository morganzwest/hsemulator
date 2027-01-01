# Contributing

Bug reports, ideas and pull requests are welcome. For anything large, please open an issue first so we can agree on the approach.

## Setup

You need [Rust](https://rustup.rs) 1.85 or later, plus Node.js and Python 3 on your `PATH`: the tests run real actions.

```bash
git clone https://github.com/morganzwest/hsemulator
cd hsemulator
cargo test
```

To try your build on a real project:

```bash
cd examples/javascript
cargo run --manifest-path ../../Cargo.toml -- run
```

## Before opening a pull request

CI runs these on every pull request, with the tests on Windows, macOS and Linux, and also builds the Docker image:

```bash
cargo fmt -- --check
cargo clippy --all-targets -- -D warnings
cargo test
```

CI also checks `Cargo.lock` against published advisories, on pull requests and once a week. To run it yourself, install [cargo-deny](https://github.com/EmbarkStudios/cargo-deny) and use `cargo deny check advisories`. If an advisory has no fix, add it to `deny.toml` with a reason.

On Windows, `.cargo/config.toml` builds the C runtime into `hsemulate.exe`, so it starts without the Visual C++ Redistributable. CI fails if the binary still needs a C runtime DLL. A `RUSTFLAGS` environment variable replaces that setting, so leave it unset, or add `-C target-feature=+crt-static` to it.

- Add a test for bug fixes and new behaviour. Unit tests sit beside the code, and end-to-end tests are in `tests/cli.rs`.
- Update `docs/` and the help text in `src/cli.rs` when a command, option or output changes. To preview the docs, run this and open `docs/_build/index.html`:

  ```bash
  pip install -r docs/requirements.txt
  sphinx-build docs docs/_build
  ```

- Add a line under **Unreleased** in `CHANGELOG.md`.

## Where things are

| Path | Purpose |
| --- | --- |
| `src/cli.rs` | Commands and flags |
| `src/config.rs` | The options in `config.yaml` |
| `src/runner.rs` | `init`, `run`, `test` and terminal output |
| `src/shim.rs` | The Node and Python wrappers that call an action |
| `src/checks.rs`, `src/snapshot.rs` | Assertions, budgets and snapshots |
| `src/promote.rs`, `src/cicd.rs` | Deploying to HubSpot, and CI scaffolding |
| `src/runtime.rs`, `src/engine/` | The HTTP server and its execution engine |
| `src/process.rs` | Stopping an action and the processes it started |

## Releasing

1. Update the version in `Cargo.toml`, `Cargo.lock` and `installer.iss`, and date the changelog entry.
2. Push a matching tag, such as `v0.4.2`. The release workflow refuses a tag that doesn't match.
3. Review the draft release. Check that `hsemulate.exe` from its Windows ZIP starts on a PC or virtual machine without the Visual C++ Redistributable, because GitHub's build machines have it installed.
4. Publish the release. Scoop updates automatically.
5. Submit the new installer to winget:
   1. Run `wingetcreate update MorganZWest.HSEmulate --version <version> --urls <installer URL> --out <folder>`.
   2. In the new `MorganZWest.HSEmulate.installer.yaml`, delete the `Dependencies` section if it lists `Microsoft.VCRedist.2015+.x64`. Versions after 0.4.2 don't need it, but it can be carried over from the previous version's manifest.
   3. Run `wingetcreate submit <folder with the new manifest files>`.
