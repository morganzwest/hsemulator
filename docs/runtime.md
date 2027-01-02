# HTTP runtime

`hsemulate runtime` starts a small web server that runs actions sent to it as JSON. Use it to run actions from another app. For working on an action yourself, [`hsemulate run`](running-actions.md) is simpler.

[Assertions](assertions.md), [budgets](budgets.md) and [snapshots](snapshots.md) are not applied over HTTP.

## Start the server

Choose an API key and start the server:

```bash
export HSEMULATE_API_KEY=choose-a-long-random-value
hsemulate runtime
```

In PowerShell:

```powershell
$env:HSEMULATE_API_KEY = "choose-a-long-random-value"
hsemulate runtime
```

You can also put the key in a `.env` file. The server doesn't start if the key is missing or blank, and reads it only once, so restart the server after changing it.

The server listens on `127.0.0.1:8080`. To change that, give an IP address and port. Names such as `localhost` don't work here:

```bash
hsemulate runtime --listen 127.0.0.1:9000
```

```{warning}
Anyone with the key can run any code on the machine. Keep the server on `127.0.0.1` or a private network. It has no HTTPS.
```

### Time limit

The server stops a run that takes longer than 60 seconds. To change that, give a limit in milliseconds, or `0` for no limit:

```bash
hsemulate runtime --timeout 30000
```

A request can set a lower limit with `config.timeout_ms`, but can't raise the server's limit or turn it off. The limit applies to each run separately, so a request with several fixtures or repeats can take longer in total.

## Requests

| Endpoint | Purpose |
| --- | --- |
| `GET /health` | Returns `ok`. No key needed. |
| [`POST /execute`](#post-execute) | Runs an action sent in the request. |
| [`POST /validate`](#post-validate) | Checks a config that uses files on the server. |
| [`POST /promote`](#post-promote) | Updates an action in HubSpot. |

All except `/health` need your key in a header:

```text
Authorization: Bearer <HSEMULATE_API_KEY>
```

Send JSON with `Content-Type: application/json`, up to 1 MB. The server supports HTTP/1.1 only, not HTTP/2. If a proxy or host connects to it, set that connection to HTTP/1.1.

## `POST /execute`

The code and events are part of the request, so nothing needs to exist on the server:

```json
{
  "mode": "execute",
  "config": {
    "version": 1,
    "action": {
      "language": "js",
      "entry": "actions/action.js",
      "source": "exports.main = async (event) => { console.log('hi'); return { outputFields: { success: true } }; };"
    },
    "fixtures": [
      {
        "name": "fixtures/event.json",
        "source": "{ \"inputFields\": {} }"
      }
    ],
    "env": { "HUBSPOT_BASE_URL": "https://api.hubapi.com" },
    "runtime": { "node": "node", "python": "python" },
    "repeat": 1
  }
}
```

| Field | Notes |
| --- | --- |
| `mode` | `execute` (default), or `validate` to check the request without running anything. |
| `config.version` | Required. Always `1`. |
| `config.action` | `language` is `js` or `python`. `entry` is a file name with a matching extension. `source` is the code. |
| `config.fixtures` | At least one. `source` is the event as a JSON **string**. |
| `config.timeout_ms` | Optional. Lowers the server's [time limit](#time-limit) for this request. A higher value, or `0`, has no effect. |
| `config.env`, `config.runtime`, `config.repeat` | Optional. They work as in [`config.yaml`](configuration.md). |

### Response

```json
{
  "summary": {
    "execution_id": "exec_c4229c3c-887b-4e8a-8c8d-130a8b287c25",
    "status": "Executed",
    "result": {
      "ok": true,
      "runs": 1,
      "failures": [],
      "max_duration_ms": 178,
      "max_memory_kb": 53024,
      "snapshots_ok": true,
      "outputFields": { "success": true }
    }
  },
  "events": [
    {
      "execution_id": "exec_c4229c3c-887b-4e8a-8c8d-130a8b287c25",
      "kind": "Stdout",
      "timestamp": { "secs_since_epoch": 1798240066, "nanos_since_epoch": 771089199 },
      "message": "hi"
    }
  ]
}
```

- `ok` is `false` if any run failed, and `failures` says why. The status is still `200`, including when the code has a syntax error or a run was stopped at the [time limit](#time-limit). `events` then has the logs so far.
- `runs` counts every run, across all fixtures and repeats.
- `outputFields` comes from the last run that produced any.
- `events` lists what happened in order. The example shows one of them. The kinds are `ExecutionCreated`, `ValidationStarted`, `ExecutionStarted`, `Stdout`, `Stderr` and `ExecutionFinished`. Lines the action logs are `Stdout`, or `Stderr` for `console.error` and `console.warn`. Lines printed by programs it starts are `Stdout`.

If the client disconnects before the response, or a run reaches the time limit, the action is stopped, along with the processes it started. On Linux and macOS, a process that was started in its own session or process group, such as with `detached: true` in Node, keeps running.

With `"mode": "validate"`, `status` is `ValidatedOnly` and `result` is `null`.

## `POST /validate`

Send the contents of a [`config.yaml`](configuration.md) as JSON. Paths are read from the folder the server was started in.

```json
{
  "version": 1,
  "action": { "type": "js", "entry": "actions/action.js" },
  "fixtures": ["fixtures/event.json"]
}
```

```json
{
  "execution_id": "exec_f7552de8-f4de-4254-9c54-cee0a18b73b0",
  "status": "ValidatedOnly",
  "result": null
}
```

If there is a problem, `status` is `ValidationFailed`, still with code `200`. The response doesn't say what is wrong. Run [`hsemulate validate`](configuration.md#check-your-configuration) on the server for the details. It also checks more, such as whether the language matches the file type.

## `POST /promote`

This updates an action in HubSpot, like [`hsemulate promote`](cicd-promotion.md), but **without any test gate**. Test the code before you call it.

```json
{
  "hubspot_token": "pat-your-token-here",
  "workflow_id": "3549922549",
  "selector": { "type": "secret", "value": "HS_ACTION__RENAME_CONTACT" },
  "source_code": "exports.main = async (event) => { … };",
  "force": false,
  "dry_run": false
}
```

| Field | Notes |
| --- | --- |
| `hubspot_token` | Required. A private app token with the `automation` scope. It isn't stored. |
| `workflow_id` | Required. |
| `selector` | Required. A [secret name](cicd-promotion.md#2-identify-the-action) used by exactly one custom code action in the workflow. |
| `source_code` | Required. |
| `runtime` | Optional. HubSpot's API name for the [version to switch to](cicd-promotion.md#3-select-a-supported-version-in-hubspot). Leave it out to keep the current one. |
| `force` | Overwrite code hsemulator didn't write, including edits made in HubSpot. Needed the first time. Default `false`. |
| `dry_run` | Check everything, but don't update HubSpot. Default `false`. |

The rules about [overwriting](cicd-promotion.md#protection-against-overwriting) are the same as on the command line. If the action was edited in HubSpot since the last promotion, the request is refused with code `400`, unless `force` is `true`.

### Response

Updated:

```json
{ "ok": true, "workflow_id": "3549922549", "hash": "1e98450be755af92…", "revision_id": "8" }
```

Already up to date:

```json
{ "ok": true, "status": "noop", "hash": "1e98450be755af92…" }
```

Dry run:

```json
{ "ok": true, "dry_run": true, "workflow_id": "3549922549", "hash": "1e98450be755af92…", "action_index": 4 }
```

When `force` replaces code that hsemulator didn't write, or would in a dry run, the response also has a `warning` that says so.

## Errors

| Code | Meaning |
| --- | --- |
| `400` | The request isn't valid, the action couldn't be started or was cut off, or a promotion was refused |
| `401` | The API key is missing or wrong |
| `413` | The request is over 1 MB |
| `415` | `Content-Type` isn't `application/json` |
| `422` | A required field is missing or has the wrong type |

Most errors are JSON:

```json
{ "ok": false, "error": "action.source must not be empty" }
```

Errors about the request body itself, such as broken JSON or a missing field, are plain text.
