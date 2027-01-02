# Getting started

This guide takes you from installing hsemulator to running your own action.

You need **Node.js** for JavaScript actions or **Python 3** for Python actions, available on your `PATH`. Ideally use the same version as your action uses in HubSpot.

## Install

The project is called hsemulator. The command is `hsemulate`.

### Windows

With winget, which is built into Windows:

```powershell
winget install MorganZWest.HSEmulate
```

Or with [Scoop](https://scoop.sh):

```powershell
scoop bucket add hsemulate https://github.com/morganzwest/scoop-hsemulate
scoop install hsemulate
```

Or download and run the installer from the [latest release](https://github.com/morganzwest/hsemulator/releases/latest). It adds `hsemulate` to your `PATH`.

```{note}
New versions reach winget later than Scoop and the installer, because Microsoft reviews each one. If `hsemulate --version` is older than the [latest release](https://github.com/morganzwest/hsemulator/releases/latest), use one of the other two.
```

### Linux

Download the file ending in `linux-x64` from the [latest release](https://github.com/morganzwest/hsemulator/releases/latest). It runs on any x64 distribution.

```bash
chmod +x hsemulate-*-linux-x64
sudo mv hsemulate-*-linux-x64 /usr/local/bin/hsemulate
```

### macOS, or from source

With [Rust](https://rustup.rs) 1.85 or later:

```bash
cargo install --locked --git https://github.com/morganzwest/hsemulator
```

### Check it works

Open a new terminal, so it finds the command, then run:

```bash
hsemulate --version
```

## Run the example

In an empty folder, create a project:

```bash
hsemulate init js     # or: hsemulate init python
hsemulate run
```

You should see the action's logs, followed by the result:

```text
OK /home/me/my-action/actions/action.js
fixture: fixtures/event.json
time: 121ms
memory: 56.6MB
output:
{
  "callback": null,
  "error": null,
  "language": "node",
  "ok": true,
  "outputFields": {
    "success": true
  }
}
```

That run also saved the output as a [snapshot](snapshots.md). Later runs fail if the output changes.

## Use your own action

1. Replace the code in `actions/action.js` (or `action.py`) with yours.
2. Install any packages it imports, such as `npm install @hubspot/api-client` or `pip install hubspot-api-client`.
3. Replace `fixtures/event.json` with a real event. To get one, add `console.log(JSON.stringify(event))` to the action in HubSpot (in Python, `print(json.dumps(event))`), test it there, and copy the log.
4. If the action needs a token or other secret, put it in a [`.env` file](configuration.md#env).
5. Delete the `snapshots/` folder, which holds the example's output.
6. Run `hsemulate run --watch`, which runs the action again each time you save.

When it works, paste the same code back into HubSpot, or let hsemulator [deploy it for you](cicd-promotion.md).

### Return the result in JavaScript

Older JavaScript actions pass their result to `callback()`. HubSpot's Node.js 24 runtime [doesn't support that](https://developers.hubspot.com/docs/api-reference/legacy/automation/workflow-actions/upgrade-custom-code-actions-to-node-24), and new HubSpot actions can no longer use Node.js 20. Return the result instead, as the example does:

```js
exports.main = async (event) => {
  return { outputFields: { success: true } };
};
```

hsemulator accepts both styles on every Node version, so it won't warn you about this.

## Upgrade

```powershell
winget upgrade MorganZWest.HSEmulate
scoop update hsemulate
```

Otherwise, install the new version over the old one.

### Coming from 0.4.2 or earlier

- **`.hsemulator/cicd.yaml`:** delete `runtime: NODE20X` or `runtime: PYTHON39`, and [select a supported version in HubSpot](cicd-promotion.md#3-select-a-supported-version-in-hubspot).
- **JavaScript actions that use `callback()`:** [return the result](#return-the-result-in-javascript) before you move them to Node.js 24. Then change `callback.outputFields.` to `outputFields.` in your assertions, and delete their snapshots.
- **Edits made in HubSpot:** `promote` now [stops if the action was edited there](cicd-promotion.md#protection-against-overwriting) since the last promotion, so a deployment that used to replace the edit, or ignore it, can fail.
- **Runs over 60 seconds:** they are now stopped and fail. [Raise or turn off the limit](running-actions.md#time-limit) if yours need longer.
- **HTTP runtime:** the server no longer starts without `HSEMULATE_API_KEY`. See [HTTP runtime](runtime.md).
- **Action files saved as "UTF-8 with BOM":** run `hsemulate test` again before your next `hsemulate promote`. If a promoted Python action fails in HubSpot with `invalid non-printable character U+FEFF`, promoting again repairs it.

### Coming from 0.4.1 or earlier

- **GitHub workflow:** change `${ secrets.HUBSPOT_TOKEN }` to `${{ secrets.HUBSPOT_TOKEN }}`.
- **`config.yaml`:** remove the placeholder `HUBSPOT_TOKEN` under `env`. It replaces your real token.
- **Python `assertions.json`:** change `callback.outputFields.` to `outputFields.`.
- **Snapshots:** delete any that contain `"ok": false`. Failed runs used to be saved.
- **Promotion:** run `hsemulate test` again before your next `hsemulate promote`. If an earlier promotion broke a JavaScript action by adding a `#` comment, promoting again repairs it.

## Next steps

- [Project structure](project-structure.md): what each file is for
- [Configuration](configuration.md): every option in `config.yaml`
- [Assertions](assertions.md) and [snapshots](snapshots.md): check the output automatically
