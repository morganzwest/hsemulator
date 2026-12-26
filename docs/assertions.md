# Assertions

Assertions check specific values in an action's output. If one doesn't match, the run fails.

## Add assertions

`hsemulate init` creates an `assertions.json` that matches the example action:

```json
{
  "callback.outputFields.success": { "eq": true },
  "language": { "eq": "node" }
}
```

Change it to suit your action, then uncomment this line in `config.yaml`:

```yaml
assertions_file: assertions.json
```

For a few checks, you can write them in `config.yaml` instead. Use one or the other, not both:

```yaml
assertions:
  callback.outputFields.success:
    eq: true
```

To try a different file for one run, use `hsemulate run --assert other.json`. It replaces both of the above.

## What you can check

The left side of an assertion is a path into the result, which has these parts:

| Path | Contains |
| --- | --- |
| `outputFields` | Output fields the action **returned** |
| `callback` | What a JavaScript action passed to `callback()` |
| `result` | Everything a Python action returned |
| `language` | `node` or `python` |
| `ok` | `true` if the action ran without an error |
| `error` | `null`, or the error's `type`, `message` and `stack` |

So the path to an output field depends on how your action gives its result:

| Action | Path |
| --- | --- |
| JavaScript or Python `return` | `outputFields.score` |
| JavaScript `callback()` | `callback.outputFields.score` |

For items in a list, use `outputFields.items[0].id` or `outputFields.items.0.id`.

## Operators

| Operator | Passes when the value | Example |
| --- | --- | --- |
| `eq` | is exactly equal | `{ "eq": "hot" }` |
| `gt` | is a number greater than this | `{ "gt": 50 }` |
| `lt` | is a number less than this | `{ "lt": 3 }` |
| `regex` | is text that matches this pattern | `{ "regex": "@example\\.com$" }` |
| `exists` | is present and not `null` (or, with `false`, is missing or `null`) | `{ "exists": true }` |

- Use **one operator per path**. If you write two, only one of them is checked, and there is no warning.
- `eq` treats `5` and `5.0` as different. This can catch you out in Python, where division gives `5.0`.
- `regex` matches any part of the text. Add `^` and `$` to match all of it. It uses [Rust's syntax](https://docs.rs/regex/latest/regex/#syntax), which has no look-ahead.
- Except with `"exists": false`, a missing path fails.

## When an assertion fails

```text
failures:
- Assertion failed: Assertion failed at 'callback.outputFields.success': expected true, got false
```

Assertions are checked in alphabetical order of path. Only the first failure in each run is reported, so fix it and run again to see the next.

An action that throws an error always fails the run, whatever your assertions say.

## Assertions or snapshots?

Use assertions for rules that must always hold, such as "score is below 101". Use [snapshots](snapshots.md) to notice any change at all. They work well together.
