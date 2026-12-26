# Promotion

`hsemulate promote` copies your tested action into a HubSpot workflow, so you don't have to paste it by hand.

It updates a custom code action that **already exists**. It doesn't create workflows or actions, and it changes the live workflow straight away.

## Set it up

### 1. Create the settings file

```bash
hsemulate cicd init js     # or: python
```

This creates `.hsemulator/cicd.yaml`. To create a GitHub workflow as well, see [GitHub Actions](github-actions.md).

### 2. Identify the action

Fill in two values in `cicd.yaml`:

- **`workflow_id`**: open the workflow in HubSpot and copy the second ID in the URL.
- **`selector.value`**: the name of a secret that only this action uses. hsemulator finds the action by it. If there isn't one, add a secret to the action in HubSpot, with a name such as `HS_ACTION__RENAME_CONTACT`. Its value isn't used.

### 3. Remove the `runtime` line

`runtime` sets the Node or Python version in HubSpot each time you promote. The generated value is `NODE20X` or `PYTHON39`, which HubSpot is [retiring](https://developers.hubspot.com/docs/api-reference/latest/automation/workflow-actions/custom-code-actions). Delete the line to keep the version selected in HubSpot.

If that version is Node.js 24, your action must [return its result](getting-started.md#return-the-result-in-javascript) instead of using `callback()`.

### 4. Provide a token

Create a HubSpot private app token with the `automation` scope. Set it as `HUBSPOT_TOKEN`, in your shell or in a `.env` file that you don't commit:

```text
HUBSPOT_TOKEN=pat-your-token-here
```

You can then delete the `hubspot` section of `cicd.yaml`. It can hold a token, used only when `HUBSPOT_TOKEN` isn't set, but it's easy to commit by accident.

### 5. Promote for the first time

hsemulator refuses to overwrite code it didn't put there. The first time, tell it to take over:

```bash
hsemulate test
hsemulate promote production --force
```

`--force` also skips the test gate, so make sure the test passed first. Keep a copy of the old code if you might need it.

## Promote a change

From then on, run both from the top folder of your project:

```bash
hsemulate test
hsemulate promote production
```

`production` is the name of a target in `cicd.yaml`. A successful promotion prints:

```json
{
  "new_hash": "1e98450be755af92…",
  "ok": true,
  "revision_id_after": "8",
  "revision_id_before": "7",
  "target": "production",
  "workflow_id": "3549922549"
}
```

If nothing changed, it says the action is already up to date and does nothing.

Only the file in `action.entry` is sent. Other files it imports are not, so keep the action in a single file. Packages must be ones that HubSpot provides.

## Settings

```yaml
version: 1

targets:
  production:
    workflow_id: "3549922549"

    selector:
      type: secret
      value: HS_ACTION__RENAME_CONTACT

    safety:
      require_clean_tests: true
      require_snapshot_match: true
      max_duration_ms: 4000
      max_memory_mb: 128

    deploy:
      dry_run: false
```

| Setting | Default | Purpose |
| --- | --- | --- |
| `version` | required | Always `1`. |
| `workflow_id` | required | The workflow to update. |
| `selector.type` | required | Always `secret`. |
| `selector.value` | required | A secret name used by exactly one custom code action in the workflow. |
| `runtime` | unchanged | HubSpot runtime to switch the action to. |
| `safety.require_clean_tests` | `true` | The latest test must have passed, with the current code. |
| `safety.require_snapshot_match` | `true` | The latest test must have no snapshot mismatches. |
| `safety.max_duration_ms` | none | Slowest run allowed in the latest test. |
| `safety.max_memory_mb` | none | Most memory allowed in the latest test. |
| `deploy.dry_run` | `false` | Check everything, but don't update HubSpot. |
| `hubspot.token` | none | Used when `HUBSPOT_TOKEN` isn't set. This goes at the top level, not in a target. |

The generated file also contains `portal`, `selector.require_unique` and `deploy.mode`. They currently make no difference.

Add more targets, such as `staging`, to deploy the same action to several workflows.

## The test gate

`promote` reads the result of your latest `hsemulate test` from `.hsemulator/last-test.json`. It refuses to continue if:

- there is no test result
- any test failed, or a snapshot didn't match
- the action has changed since it was tested
- a run went over a `safety` limit

Only the latest `hsemulate test` counts, and it must include the action you promote. If you use another config file, pass the same `--config` to `promote`.

## Protection against overwriting

Promoted code starts with a comment that identifies its version:

```js
// hsemulator-sha: 1e98450be755af92…
```

If the action in HubSpot doesn't have this comment, `promote` stops, because someone else may have written that code.

```{warning}
Changes made in HubSpot's editor to an action that was already promoted are **not** detected. The next promotion that changes the action replaces them, so always edit the local file.
```

## `--force`

`--force` skips the test gate, including the `safety` limits, and overwrites code hsemulator didn't write. You need it for the first promotion. After that, save it for emergencies.

## Dry run

With `dry_run: true`, `promote` reads the workflow from HubSpot, does every check and prints a summary, but changes nothing. It still needs a token.

## When promotion fails

| Message | What to do |
| --- | --- |
| `Promotion is test-gated` | Run `hsemulate test` first, in the same folder. |
| `this version of the action has not been tested` | The code changed. Run `hsemulate test` again. |
| `does not appear to be managed by hsemulator` | Expected the first time. See [step 5](#5-promote-for-the-first-time). |
| `No CUSTOM_CODE action found` | No action in the workflow uses the secret in `selector.value`. |
| `matched 2 actions` | Several actions use that secret. Choose a name only one of them uses. |
| `HubSpot GET flow failed` | Check the token, its scope and `workflow_id`. |
| `HubSpot PUT flow failed` | HubSpot rejected the update. If someone edited the workflow at the same moment, promote again. |

Nothing is retried automatically.
