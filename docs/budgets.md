# Budgets

Budgets fail a run that takes too long or uses too much memory. They help you notice when an action gets slower or heavier.

Set either or both in `config.yaml`:

```yaml
budgets:
  duration_ms: 5000
  memory_mb: 128
```

Or for one run, which replaces the values in `config.yaml`:

```bash
hsemulate run --budget-time 5000 --budget-mem 128
```

They apply to every run separately, including repeats. A run exactly on the limit passes.

## When a run goes over

```text
failures:
- Budget failed: Duration budget exceeded: 742ms (budget 500ms)
```

If a run is over both budgets, only the time budget is reported. Fix that first, then run again to check memory.

A budget is checked after the action ends, so it doesn't stop a slow action. The separate [time limit](running-actions.md#time-limit) does that, after 60 seconds by default. Keep `timeout_ms` above `budgets.duration_ms`, or runs are stopped before they reach the budget.

## What is measured

**Time** runs from starting Node or Python until the process ends, so it includes about 0.1 to 0.3 seconds of start-up.

**Memory** is the most the process used at once, including Node or Python itself. An empty Node action already uses about 55 MB. It is measured every 20 milliseconds, so a very short spike can be missed.

## Choosing limits

HubSpot allows an action [20 seconds and 128 MB of memory](https://developers.hubspot.com/docs/api-reference/latest/automation/workflow-actions/custom-code-actions). Your machine isn't HubSpot's, so a run that passes here can still be too slow there. Leave plenty of room, and allow extra time in CI, where machines are often slower.

You can also set limits that apply only when deploying. See [safety settings](cicd-promotion.md#settings).
