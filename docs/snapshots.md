# Snapshots

A snapshot is a saved copy of an action's output. Later runs are compared with it, and fail if anything changed.

## Turn snapshots on

Projects created with `hsemulate init` already use them. Otherwise, add this to `config.yaml`:

```yaml
snapshots:
  enabled: true
```

You can also use `hsemulate run --snapshot` for one run. `hsemulate test` always uses snapshots.

## How they work

The first run that passes all other checks saves its output in `snapshots/`. Failed runs are never saved.

After that, any difference fails the run and is listed:

```text
Snapshot mismatch (snapshots/score.lead.snapshot.json):
  callback.outputFields.score: expected 80, got 75
```

The whole [result](assertions.md#what-you-can-check) is compared, including values you didn't change on purpose, such as timestamps. The order of a list matters, but the order of keys in an object doesn't. Time, memory and logs are not part of a snapshot.

With `repeat`, all runs are compared with the same snapshot, so output that varies fails.

## Accept a change

If the new output is correct, delete that snapshot file and run again to save a new one. There is no update command.

## File names

Snapshots are named after the action and fixture files. `actions/score.js` with `fixtures/lead.json` becomes `snapshots/score.lead.snapshot.json`.

Folders are not part of the name, so `a/event.json` and `b/event.json` would share a snapshot. Give fixtures different file names.

## Commit your snapshots

Keep `snapshots/` in version control. If it's missing in CI, `hsemulate test` saves new snapshots and passes without comparing anything.

## Output that always changes

Snapshots don't suit output that contains timestamps or random IDs. Turn them off for `run` and use [assertions](assertions.md) instead.

`snapshots.ignore` is accepted in `config.yaml`, but it has **no effect yet**: every value is compared. Because `hsemulate test` always uses snapshots, an action whose output always changes will fail there after its first run.
