# Project structure

After `hsemulate init js` and a first `hsemulate run`, a project looks like this:

```text
.
├── config.yaml
├── assertions.json
├── actions/
│   └── action.js
├── fixtures/
│   └── event.json
└── snapshots/
    └── action.event.snapshot.json
```

| Path | Purpose |
| --- | --- |
| `config.yaml` | Says which action to run, with which events and checks. See [Configuration](configuration.md). |
| `actions/` | Your action, exactly as you paste it into HubSpot. |
| `fixtures/` | Sample events. Each JSON file is passed to the action as `event`. |
| `assertions.json` | Checks on the output. Not used until you uncomment `assertions_file` in `config.yaml`. See [Assertions](assertions.md). |
| `snapshots/` | Saved output that later runs are compared with. Created by the first passing run. See [Snapshots](snapshots.md). |

Only `config.yaml`, an action and one fixture are required. `hsemulate init` never overwrites existing files. Without a language, it leaves out the action for you to fill in.

Other commands add a `.hsemulator/` folder:

| Path | Purpose |
| --- | --- |
| `.hsemulator/cicd.yaml` | Where to deploy, created by `hsemulate cicd init`. See [Promotion](cicd-promotion.md). |
| `.hsemulator/last-test.json` | The latest `hsemulate test` result, which `promote` checks. |

## What to commit

Commit everything except `.env`, `node_modules/` and `.hsemulator/last-test.json`. The snapshots matter most: without them, CI has nothing to compare with.

## Several actions in one repository

Give each action its own folder and `config.yaml`:

```text
.
├── rename-contact/
│   ├── config.yaml
│   ├── rename-contact.js
│   └── rename-event.json
└── score-lead/
    ├── config.yaml
    ├── score_lead.py
    └── lead-event.json
```

Then run everything from the top folder:

```bash
hsemulate test                                     # tests every config.yaml it finds
hsemulate run --config rename-contact/config.yaml  # runs one
```

- Paths inside each `config.yaml` start from the folder you run the command in, not from the config file. Here, write `entry: rename-contact/rename-contact.js`.
- All snapshots go in one `snapshots/` folder, named after the action and fixture files. Don't use the same pair of file names in two projects, or they will share a snapshot.
