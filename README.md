# hsemulator

[![CI](https://github.com/morganzwest/hsemulator/actions/workflows/ci.yml/badge.svg)](https://github.com/morganzwest/hsemulator/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/morganzwest/hsemulator)](https://github.com/morganzwest/hsemulator/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/morganzwest/hsemulator/total)](https://github.com/morganzwest/hsemulator/releases)
[![Docs](https://readthedocs.org/projects/hsemulator/badge/?version=latest)](https://hsemulator.readthedocs.io/)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE.txt)

**Run and test HubSpot custom code actions on your own machine.**

Paste the same JavaScript or Python you use in a HubSpot workflow, feed it a sample event, and get the result in your terminal. Add assertions and snapshots to catch regressions, then deploy to the workflow from CI.

![hsemulate creating a project, running it and catching a regression](docs/assets/demo.gif)

## Quick start

You need Node.js for JavaScript actions or Python 3 for Python actions. On Windows:

```powershell
winget install MorganZWest.HSEmulate
```

Open a new terminal so it finds the command, then in an empty folder:

```bash
hsemulate init js     # or: init python
hsemulate run         # run the action once
hsemulate run --watch # re-run whenever you save
```

To use your own action:

1. Replace `actions/action.js` (or `action.py`) with your code and `fixtures/event.json` with a real event.
2. Install any packages it imports, such as `npm install @hubspot/api-client` or `pip install hubspot-api-client`.
3. Delete the `snapshots/` folder, which holds the example's output, and run again.

The first passing run saves the output as a snapshot, and later runs fail if it changes. If a change is intentional, delete the snapshot and run again.

### Other ways to install

| Platform | Command |
| --- | --- |
| Windows (Scoop) | `scoop bucket add hsemulate https://github.com/morganzwest/scoop-hsemulate`<br>`scoop install hsemulate` |
| Windows (installer) or Linux x64 | Download from [Releases](https://github.com/morganzwest/hsemulator/releases/latest) |
| macOS, or from source | `cargo install --locked --git https://github.com/morganzwest/hsemulator` (needs Rust 1.85+) |

New versions can take longer to reach winget, because Microsoft reviews each one. If `hsemulate --version` is older than the latest release, use Scoop or the installer.

The command is `hsemulate`. The project is called hsemulator.

## What it does

- **Runs your code unchanged**, in JavaScript or Python, with any event you give it
- **Assertions** check specific output values
- **Snapshots** fail the run when output changes unexpectedly
- **Budgets** fail runs that are too slow or use too much memory
- **Repeat runs** expose flaky actions: `hsemulate run --repeat 25`
- **CI mode** prints one JSON result: `hsemulate test`
- **Promotion** updates an existing workflow action, but only after tests pass: `hsemulate promote production`
- **HTTP server** runs actions through an API: `hsemulate runtime`

It does not mock the HubSpot API or reproduce HubSpot's infrastructure. If your action calls HubSpot, it makes a real request with the token you provide.

> [!WARNING]
> Actions run as normal processes with your user's permissions. Only run code you trust, and don't expose `hsemulate runtime` to the public internet.

## Example

Assertions map a path in the output to a check:

```json
{
  "outputFields.email": { "regex": "@example\\.com$" },
  "outputFields.score": { "gt": 50 }
}
```

These paths are for actions that `return` their result. If yours uses `callback()`, start them with `callback.`, as in `callback.outputFields.email`.

See [`examples/`](examples) for complete JavaScript and Python projects.

## Documentation

Full guides are at **[hsemulator.readthedocs.io](https://hsemulator.readthedocs.io/)**:

- [Getting started](https://hsemulator.readthedocs.io/en/latest/getting-started.html)
- [Configuration](https://hsemulator.readthedocs.io/en/latest/configuration.html) and [running actions](https://hsemulator.readthedocs.io/en/latest/running-actions.html)
- [Assertions](https://hsemulator.readthedocs.io/en/latest/assertions.html), [snapshots](https://hsemulator.readthedocs.io/en/latest/snapshots.html) and [budgets](https://hsemulator.readthedocs.io/en/latest/budgets.html)
- [Promotion](https://hsemulator.readthedocs.io/en/latest/cicd-promotion.html) and [deploying from GitHub Actions](https://hsemulator.readthedocs.io/en/latest/github-actions.html)
- [HTTP runtime](https://hsemulator.readthedocs.io/en/latest/runtime.html)

## Contributing

Bug reports and ideas are welcome in [Issues](https://github.com/morganzwest/hsemulator/issues). See [CONTRIBUTING.md](CONTRIBUTING.md) to build and test locally, and [CHANGELOG.md](CHANGELOG.md) for what has changed.

## License

[MIT](LICENSE.txt). This is an independent project, not affiliated with or endorsed by HubSpot.
