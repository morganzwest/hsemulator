# Configuration (`config.yaml`)

`config.yaml` defines how hsemulator runs your action.

It is declarative and explicit by design—there is no hidden or global configuration.

---

## Minimal Example

```yaml
version: 1

action:
  type: js
  entry: actions/action.js

fixtures:
  - fixtures/event.json

runtime:
  node: node

output:
  mode: stdout
```

This is the smallest valid configuration.

---

## Full Example

```yaml
version: 1

action:
  type: js
  entry: actions/action.js

fixtures:
  - fixtures/event.json

env:
  HUBSPOT_TOKEN: "pat-your-token-here"
  HUBSPOT_BASE_URL: "https://api.hubapi.com"

runtime:
  node: node
  python: python

output:
  mode: stdout

snapshots:
  enabled: true

budgets:
  duration_ms: 500
  memory_mb: 128
```

---

## Top-Level Fields

### `version`

Configuration schema version.

Set this to `1`, the only version so far.

---

## `action`

Defines the custom code action to execute.

```yaml
action:
  type: js | python
  entry: actions/action.js
```

* `type` determines which runtime shim is used
* `entry` is the file executed for each fixture

The code should be identical to what is pasted into HubSpot.

---

## `fixtures`

List of event payloads to execute.

```yaml
fixtures:
  - fixtures/event.json
```

* Each fixture is run independently
* Multiple fixtures result in multiple executions
* Failures are aggregated into the final result

---

## `env`

Environment variables injected at runtime.

```yaml
env:
  HUBSPOT_TOKEN: "pat-..."
```

* Values are exposed to the action exactly as environment variables
* Useful for tokens, base URLs, or feature flags
* Values here **replace** variables of the same name from your shell or CI. Leave `HUBSPOT_TOKEN` out if it is set as an environment variable
* Secrets should **not** be committed to version control

---

## `runtime`

Defines how the action is executed on your system.

```yaml
runtime:
  node: node
  python: python
```

* Values must resolve via your system `PATH`
* Only the runtime matching `action.type` is used
* No sandboxing is applied beyond the process boundary
* HubSpot currently only uses Python 3.9, this is not enforced locally

---

## `output`

Controls how execution output is emitted.

```yaml
output:
  mode: stdout
  # file: results.json
```

---

### `mode`

Determines how logs and the final execution summary are written.

Supported modes:

* **`simple`** (default)
  Human-readable pass/fail status, timing, memory and output.

* **`stdout`**
  The full result as one line of JSON, for piping into other tools.

* **`pretty`**
  The full result as indented JSON.

* **`file`**
  Writes output to a file instead of stdout.
  Requires `file` to be specified.

Example:

```yaml
output:
  mode: file
  file: results.json
```

---

### Notes

* The action's own logs always go to standard error, so standard output stays parseable
* Exit codes are consistent across all modes
* For CI, use `hsemulate test`, which always prints one line of JSON

---

## `snapshots`

Controls snapshot testing behaviour.

```yaml
snapshots:
  enabled: true
```

* When enabled, output is compared to stored snapshots
* An `ignore` list is accepted but **not applied yet**: every value is compared
* Snapshot mismatches fail the run

---

## `budgets`

Defines execution limits.

```yaml
budgets:
  duration_ms: 500
  memory_mb: 128
```

* Violations cause the run to fail
* Useful for detecting performance regressions
* Applied per execution, per fixture
* Memory budgets are **experimental** and may result in unexpected behavior.


---

## `assertions` and `assertions_file`

Checks applied to the output. Set one or the other, not both. See [Assertions](assertions.md).

```yaml
assertions_file: assertions.json
```

---

## `repeat` and `watch`

```yaml
repeat: 5    # run each fixture five times
watch: true  # same as `hsemulate run --watch`
```

---

## Paths

All paths are relative to the directory you run `hsemulate` from, not to the location of `config.yaml`. Run it from the project root.

---

## Configuration Validation

You can validate your configuration without running any code using:

```bash
hsemulate validate
```

By default, this validates `./config.yaml`. To validate a different file:

```bash
hsemulate validate --config path/to/config.yaml
```

### What validation checks

The validation command loads the configuration and performs all structural and semantic checks, including:

* Required fields (for example, `action.type` and `action.entry`)
* Action type and file extension compatibility
* Existence and validity of fixture files
* Runtime configuration sanity
* Output, budget, and assertion consistency

If validation succeeds, the command exits with status `0` and prints a confirmation message.
If validation fails, a clear, human-readable error is shown and the command exits non-zero.
