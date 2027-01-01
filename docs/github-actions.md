# GitHub Actions

hsemulator can create a GitHub workflow that tests your action on every push, then [promotes](cicd-promotion.md) it to HubSpot if the tests pass.

## Set it up

1. Create the workflow, using the branch you deploy from (`main` if you leave out `--branch`):

   ```bash
   hsemulate cicd init js action --branch main     # or: python
   ```

   This creates `.github/workflows/hsemulator.yml`, and `.hsemulator/cicd.yaml` if you don't have one.

2. Follow [the promotion setup](cicd-promotion.md#set-it-up), including the first promotion with `--force`. The workflow never uses `--force`, so it can't take over an action by itself, and it fails if someone [edited the action in HubSpot](cicd-promotion.md#protection-against-overwriting).

3. In GitHub, go to **Settings → Secrets and variables → Actions → New repository secret** and add your token as `HUBSPOT_TOKEN`.

4. If your action imports packages, [install them in the workflow](#install-packages).

5. Commit the workflow, `.hsemulator/cicd.yaml` and your `snapshots/` folder. Without the snapshots, CI has nothing to compare with.

```{note}
The test step runs your action with your real `HUBSPOT_TOKEN`. If the action changes HubSpot records, use fixtures that point to test records.
```

## Install packages

The generated workflow doesn't install packages or choose a Node or Python version. Add these steps after `actions/checkout`.

For JavaScript, with a committed `package-lock.json`:

```yaml
      - uses: actions/setup-node@v4
        with:
          node-version: 24
      - run: npm ci
```

For Python, with a `requirements.txt`:

```yaml
      - uses: actions/setup-python@v5
        with:
          python-version: "3.14"
      - run: pip install -r requirements.txt
```

Use the same version as your action uses in HubSpot.

## The generated workflow

```yaml
name: hsemulator

on:
  push:
    branches: ["main"]

jobs:
  test-and-promote:
    runs-on: ubuntu-latest

    steps:
      - uses: actions/checkout@v4

      - name: Install hsemulator (latest Linux)
        shell: bash
        run: |
          set -e

          echo "Fetching latest hsemulator Linux release…"

          DOWNLOAD_URL=$(curl -s https://api.github.com/repos/morganzwest/hsemulator/releases/latest \
            | jq -r '.assets[] | select(.name | test("linux-x64")) | .browser_download_url')

          if [ -z "$DOWNLOAD_URL" ]; then
            echo "❌ Linux x64 asset not found in latest release"
            exit 1
          fi

          curl -L "$DOWNLOAD_URL" -o hsemulator
          chmod +x hsemulator

      - name: Verify binary
        shell: bash
        run: |
          ls -lh hsemulator
          ./hsemulator --version || true

      - name: Run tests
        shell: bash
        run: ./hsemulator test
        env:
          HUBSPOT_TOKEN: ${{ secrets.HUBSPOT_TOKEN }}

      - name: Promote
        shell: bash
        run: ./hsemulator promote production
        env:
          HUBSPOT_TOKEN: ${{ secrets.HUBSPOT_TOKEN }}
```

It always installs the latest release. In this workflow the command is `./hsemulator`, because that's the name it gives the download.

If your file has `${ secrets.HUBSPOT_TOKEN }` with single braces, it came from version 0.4.1 or earlier and the token won't work. Use `${{ secrets.HUBSPOT_TOKEN }}`.

## Time limits in CI

`cicd.yaml` limits each run to 4 seconds by default. CI machines are often slower than yours, so if promotion is refused for being too slow, raise `max_duration_ms` in the target's [`safety` settings](cicd-promotion.md#settings).

## Staging and production

Add a target for each environment to `cicd.yaml`:

```yaml
targets:
  staging:
    workflow_id: "123"
    selector: { type: secret, value: HS_ACTION__RENAME_CONTACT }

  production:
    workflow_id: "456"
    selector: { type: secret, value: HS_ACTION__RENAME_CONTACT }
```

Then change the last step to promote the one you want, such as `./hsemulator promote staging`. Use a separate workflow file for each branch.

## Check pull requests

To test pull requests without deploying, add a second workflow that runs on `pull_request`. Copy the generated one and remove the **Promote** step.
