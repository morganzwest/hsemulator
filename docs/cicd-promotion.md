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

### 3. Select a supported version in HubSpot

Promoting keeps the Node or Python version selected in the HubSpot action, so choose one that HubSpot still [accepts changes to](https://developers.hubspot.com/docs/api-reference/latest/automation/workflow-actions/custom-code-actions):

| Version | HubSpot accepts changes |
| --- | --- |
| Node.js 24 | Yes. Your action must [return its result](getting-started.md#return-the-result-in-javascript) instead of using `callback()`. |
| Node.js 20 and earlier | Not since 17 November 2026 |
| Python 3.14 | Yes |
| Python 3.9 | Until 5 January 2027 |

If `cicd.yaml` has a `runtime` line with `NODE20X` or `PYTHON39`, from version 0.4.2 or earlier, delete it. Otherwise each promotion asks HubSpot to switch the action back to that version.

#### Set the version from `cicd.yaml`

To switch the version when you promote, add `runtime` to the target with HubSpot's API name for it. HubSpot doesn't document the names for Node.js 24 or Python 3.14, so hsemulator can't suggest or check them. To find the name, select the version in HubSpot, save, then read the workflow and look for `runtime` in the action:

```bash
curl -H "Authorization: Bearer $HUBSPOT_TOKEN" https://api.hubapi.com/automation/v4/flows/<workflow_id>
```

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

HubSpot's API replaces the whole workflow on every update, so hsemulator sends everything else in it back unchanged.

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
| `runtime` | unchanged | HubSpot's API name for the [version to switch the action to](#3-select-a-supported-version-in-hubspot). |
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

It also stops if the code below the comment was edited in HubSpot since the last promotion, even if your local file hasn't changed. Different line endings, blank lines at the end and a byte order mark at the start don't count. Then either:

- **Keep the edit:** copy the code from HubSpot into your local file, then run `hsemulate test` and `hsemulate promote` again.
- **Discard the edit:** promote with `--force`.

Only the action's code is checked. Edits to the rest of the workflow are kept, because hsemulator sends them back unchanged.

If someone saves the workflow while `promote` is running, their change isn't overwritten: the update names the revision that `promote` read, and HubSpot only accepts the latest one.

## `--force`

`--force` skips the test gate, including the `safety` limits, and overwrites code hsemulator didn't write, including edits made in HubSpot. It prints a warning when it does. You need it for the first promotion. After that, save it for emergencies.

## Dry run

With `dry_run: true`, `promote` reads the workflow from HubSpot, does every check and prints a summary, but changes nothing. It still needs a token.

## When promotion fails

| Message | What to do |
| --- | --- |
| `Promotion is test-gated` | Run `hsemulate test` first, in the same folder. |
| `this version of the action has not been tested` | The code changed. Run `hsemulate test` again. |
| `does not appear to be managed by hsemulator` | Expected the first time. See [step 5](#5-promote-for-the-first-time). |
| `The action was edited in HubSpot` | Copy the edit into your local file, or discard it. See [Protection against overwriting](#protection-against-overwriting). |
| `No CUSTOM_CODE action found` | No action in the workflow uses the secret in `selector.value`. |
| `matched 2 actions` | Several actions use that secret. Choose a name only one of them uses. |
| `HubSpot GET flow failed` | Check the token, its scope and `workflow_id`. |
| `HubSpot doesn't accept changes to … actions` | A warning that the update is likely to fail. Select a [supported version](#3-select-a-supported-version-in-hubspot). |
| `HubSpot PUT flow failed` | HubSpot rejected the update. If someone edited the workflow at the same moment, promote again. |

Nothing is retried automatically.
