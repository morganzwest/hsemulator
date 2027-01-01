# Running actions

There are two ways to run an action:

- `hsemulate run` is for working on it.
- `hsemulate test` is for CI, and for checking everything before you deploy.

Both really run your code. If it calls HubSpot or another service, those calls are real.

## `hsemulate run`

```bash
hsemulate run
```

This runs the action once for each fixture in `config.yaml`, applies your checks and shows every result, even if one fails. If the action needs editing, add `--watch`.

Flags replace the matching setting in `config.yaml` for that run:

| Flag | Replaces |
| --- | --- |
| `--config <file>`, `-c` | Which config file to use (default `config.yaml`) |
| `--action <file>` | `action.entry` |
| `--fixture <file>` | `fixtures`. Repeat the flag for several files. |
| `--assert <file>` | `assertions` and `assertions_file` |
| `--snapshot` | Turns `snapshots.enabled` on |
| `--watch` | Turns `watch` on |
| `--repeat <n>` | `repeat` |
| `--timeout <ms>` | `timeout_ms` |
| `--budget-time <ms>` | `budgets.duration_ms` |
| `--budget-mem <mb>` | `budgets.memory_mb` |

`config.yaml` itself must still be valid, including the parts you replace.

### Watch mode

```bash
hsemulate run --watch
```

This runs the action again whenever you save `config.yaml`, the action, a fixture or your assertions file. If a save leaves one of them invalid, it shows the error and waits for the next save. Press `Ctrl+C` to stop.

It does not watch other files that your action imports.

### Repeat runs

```bash
hsemulate run --repeat 25
```

This runs each fixture 25 times and fails if any run fails. With snapshots on, it also fails if the output varies between runs, which makes it a good way to find flaky actions.

## `hsemulate test`

```bash
hsemulate test
```

`test` differs from `run` in four ways:

- It tests every `config.yaml` in the current folder and those below it, skipping `node_modules`, `target` and folders starting with a dot. Use `--config <file>` to test just one.
- Snapshots are always on.
- It stops at the first failing run in each config, then moves on to the next config. Fix that failure and test again to see any others.
- It always prints one line of JSON, whatever `output.mode` says.

Formatted for reading, that line looks like this:

```json
{
  "ok": false,
  "results": [
    {
      "config": "./config.yaml",
      "failures": [
        "[fixtures/event.json] Snapshot mismatch (snapshots/action.event.snapshot.json):\n  outputFields.success: expected true, got false"
      ],
      "max_duration_ms": 83,
      "max_memory_kb": 57940,
      "ok": false,
      "runs": 1,
      "snapshots_ok": false
    }
  ]
}
```

`runs` is the number of runs per fixture. If a config can't be loaded or the action can't start, its entry only has `config`, `ok` and `failures`.

`test` also saves a summary to `.hsemulator/last-test.json`, which [`promote`](cicd-promotion.md#the-test-gate) checks.

## What happens in a run

1. The fixture is passed to `main` in a new Node or Python process.
2. The action's logs are shown as they arrive, including anything printed by programs it starts.
3. The result is checked in this order: the action succeeded, [assertions](assertions.md), [budgets](budgets.md), then the [snapshot](snapshots.md).

Every kind of check is applied, so one run can report several failures.

### When an action is finished

- **JavaScript:** hsemulator waits for `main` to finish. If it returned no `outputFields`, it also waits for `callback`. Remaining timers and requests are left to finish too.
- **Python:** the run ends when `main` returns.

### Time limit

A run that takes longer than 60 seconds is stopped, along with the processes the action started. It counts as a failed run, and its logs so far are shown:

```text
failures:
- Action returned ok=false: Stopped after 60000 ms, before the action returned a result
```

The limit applies to each run separately. To change it, set `timeout_ms` in `config.yaml`, or use a flag for one `run`:

```bash
hsemulate run --timeout 120000
```

HubSpot itself stops an action after [20 seconds](https://developers.hubspot.com/docs/api-reference/latest/automation/workflow-actions/custom-code-actions), so a higher limit is mostly useful on slow machines.

`0` turns the limit off. Do that to use a debugger that reads what you type, such as Python's `breakpoint()`: while there is a limit, the action's standard input is empty.

On Linux and macOS, a process that was started in its own session or process group, such as with `detached: true` in Node, isn't stopped.

### When an action fails

A run fails if the action:

- throws an error, even in a timer after it returned its result
- calls `process.exit()` or `sys.exit()` before it has returned a result
- can't be loaded, for example because of a syntax error or a missing package
- waits for a promise that never resolves
- reaches the [time limit](#time-limit), even if it had already returned its result
- returns something that isn't valid JSON, including `NaN` or infinity from Python
- ends before it has returned a result, such as when it crashes or runs out of memory

## Exit codes

| Code | Meaning |
| --- | --- |
| `0` | Everything passed |
| `1` | A run or check failed, or something couldn't be loaded |
| `2` | The command was typed incorrectly, such as an unknown flag |
