# Configuration

`config.yaml` tells hsemulator what to run and how to check it. The smallest useful file is:

```yaml
version: 1

action:
  type: js
  entry: actions/action.js

fixtures:
  - fixtures/event.json
```

## All options

| Option | Default | Purpose |
| --- | --- | --- |
| `version` | | Always `1`. |
| `action.type` | required | `js` or `python`. |
| `action.entry` | required | The action file: `.js`, `.mjs` or `.cjs` for `js`, and `.py` for `python`. |
| `fixtures` | required | One or more JSON event files. The action runs once for each. |
| `env` | none | Environment variables for the action. See [below](#env). |
| `runtime.node` | `node` | Command or full path used to run JavaScript. |
| `runtime.python` | `python` | Command or full path used to run Python. If there is no `python`, `python3` is used. |
| `output.mode` | `simple` | How results are shown. See [below](#output). |
| `output.file` | none | Where to write results. Required when `output.mode` is `file`. |
| `assertions` | none | Checks written directly in this file. See [Assertions](assertions.md). |
| `assertions_file` | none | A JSON file of checks. Use this or `assertions`, not both. |
| `snapshots.enabled` | `false` | Compare output with saved [snapshots](snapshots.md). `hsemulate init` turns this on. |
| `snapshots.ignore` | none | Accepted, but has **no effect yet**. |
| `timeout_ms` | `60000` | Stop a run that takes longer than this. `0` means no limit. See [Time limit](running-actions.md#time-limit). |
| `budgets.duration_ms` | none | Fail runs slower than this. See [Budgets](budgets.md). |
| `budgets.memory_mb` | none | Fail runs that use more memory than this. |
| `repeat` | `1` | Runs per fixture, to find [flaky actions](running-actions.md#repeat-runs). |
| `watch` | `false` | Same as `hsemulate run --watch`. |
| `mode` | `normal` | `ci` makes `hsemulate run` stop at the first failure and print no results, only errors. `hsemulate test` sets it for you. |

Options with misspelled names are ignored without a warning, so check the spelling if one seems to do nothing.

```{important}
All paths are relative to the folder you run `hsemulate` from, not to `config.yaml`. Run it from the top folder of your project.
```

## `env`

```yaml
env:
  HUBSPOT_BASE_URL: "https://api.hubapi.com"
```

Your action reads these like any environment variable, just as it reads secrets in HubSpot. If the same variable is set in several places, the first of these wins:

1. `env` in `config.yaml`
2. Your shell or CI
3. A `.env` file in the current folder or one above it

Keep tokens out of `config.yaml`. Locally, put them in `.env` and add that file to `.gitignore`:

```text
HUBSPOT_TOKEN=pat-your-token-here
```

## `output`

| `mode` | Result |
| --- | --- |
| `simple` | A readable summary: pass or fail, time, memory and output. |
| `stdout` | One line of JSON per run, for other tools to read. |
| `pretty` | The same JSON, indented. |
| `file` | Indented JSON written to `output.file` instead of the terminal. With several runs, the file holds a list. |

```yaml
output:
  mode: file
  file: results.json
```

The JSON looks like this. `failures` is added when a run fails, and `run` and `runs` are added to `meta` when `repeat` is above 1. The `output` part is explained in [Assertions](assertions.md#what-you-can-check).

```json
{
  "meta": {
    "action": "/home/me/my-action/actions/action.js",
    "duration_ms": 77,
    "fixture": "fixtures/event.json",
    "max_rss_kb": 58100
  },
  "ok": true,
  "output": {
    "callback": null,
    "error": null,
    "language": "node",
    "ok": true,
    "outputFields": { "success": true }
  }
}
```

The action's own logs always go to standard error, so they never mix with the JSON. Set the `NO_COLOR` environment variable to turn colours off.

## Check your configuration

```bash
hsemulate validate
hsemulate validate --config path/to/config.yaml
```

This checks required options, file types, that the action and fixtures exist, and that fixtures are valid JSON. It doesn't run the action, open `assertions_file`, or check that Node or Python is installed.

It prints `Config is valid`, or explains the problem and exits with code `1`.
