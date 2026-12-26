# Examples

Each folder is a complete project with an action, sample events, assertions and saved snapshots.

| Example | What it does |
| --- | --- |
| [`javascript`](javascript) | Tidies names, emails and phone numbers from a form |
| [`python`](python) | Scores a lead so a workflow can branch on the grade |

Run each one from inside its own folder:

```bash
cd javascript
hsemulate run
```

Change the action and run it again to see a snapshot failure.

The JavaScript example uses `callback()`, which HubSpot's Node.js 24 runtime doesn't support. See [how to return the result instead](https://hsemulator.readthedocs.io/en/latest/getting-started.html#return-the-result-in-javascript).
