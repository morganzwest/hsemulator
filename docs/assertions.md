# Assertions

Assertions validate that an action’s output matches expected conditions.

They are evaluated **after execution** and **before snapshots**, and any failure causes the run to fail.

---

## What Assertions Apply To

Assertions are evaluated against the **parsed JSON output** produced by the runtime shim.

This is the same structured output used for snapshots and file output.

---

## Assertion Sources and Precedence

Assertions can come from one of three places, resolved in this order:

1. **CLI override**

   ```bash
   hsemulate run --assert assertions.json
   ```

2. **`assertions_file` in `config.yaml`**

   ```yaml
   assertions_file: assertions.json
   ```

3. **Inline assertions in `config.yaml`**

   ```yaml
   assertions:
     callback.outputFields.success:
       eq: true
   ```

If no assertions are provided, no assertion checks are performed.

---

## Basic Example

`assertions.json`:

```json
{
  "callback.outputFields.success": { "eq": true }
}
```

This asserts that:

- `callback.outputFields.success` exists
- Its value is exactly `true`

---

## Assertion Structure

Assertions are defined as a JSON object:

```json
{
  "<json-path>": { "<operator>": <value> }
}
```

- The key is a **dot-separated JSON path**
- The value defines one assertion operator

---

## Supported Operators

### Equality

```json
{
  "language": { "eq": "node" }
}
```

Fails if the value is not exactly equal.

---

### Regex Match

```json
{
  "language": { "regex": "node|python" }
}
```

Fails if the value does not match the regex.

---

### Greater Than / Less Than

```json
{
  "callback.outputFields.score": { "gt": 50 },
  "callback.outputFields.retries": { "lt": 3 }
}
```

Both are exclusive, and fail if the value is not a number.

---

### Exists

```json
{
  "callback.outputFields.contactId": { "exists": true }
}
```

Fails if the value is missing or `null`. Use `"exists": false` to check the opposite.

---

## JavaScript and Python Paths

The two languages report results in different places:

| Action returns through | Path to an output field |
| --- | --- |
| JavaScript `callback({ outputFields })` | `callback.outputFields.<name>` |
| JavaScript `return { outputFields }` | `outputFields.<name>` |
| Python `return {"outputFields": ...}` | `outputFields.<name>` |

---

## JSON Path Resolution

Paths are resolved using simple dot notation:

```text
callback.outputFields.success
```

This resolves to:

```json
{
  "callback": {
    "outputFields": {
      "success": true
    }
  }
}
```

Rules:

- Paths must exist
- Missing paths cause an assertion failure
- Arrays are indexed as `items.0.id` or `items[0].id`

---

## Multiple Assertions

Each run checks assertions in alphabetical order of path.

```json
{
  "callback.outputFields.success": { "eq": true },
  "language": { "regex": "node|python" }
}
```

- All assertions must pass
- The first failure is reported, and the rest of that run's assertions are skipped

---

## Failure Behaviour

When an assertion fails:

- The failure is recorded with context:

  - Fixture path
  - Assertion error

- The run is marked as failed
- In CI mode, execution stops immediately

Example failure message:

```
[fixtures/event.json] Assertion failed: Assertion failed at 'callback.outputFields.success': expected true, got false
```

---

## Assertions vs Snapshots

Assertions and snapshots serve different purposes:

- **Assertions**: explicit, intentional correctness checks
- **Snapshots**: regression detection for broader output changes

Best practice:

- Use assertions for invariants
- Use snapshots for complex or evolving output

---

## When Assertions Run

Assertions are evaluated:

1. After the action completes
2. After `ok` is checked
3. Before budgets and snapshots are enforced

If the action returns `ok=false`, assertions are still evaluated.

---

## Default Scaffolded Assertions

When running `hsemulate init`, an `assertions.json` matching the example action is created. For JavaScript:

```json
{
  "callback.outputFields.success": { "eq": true },
  "language": { "eq": "node" }
}
```

It is **not applied by default**. Adapt it to your own action, then uncomment `assertions_file` in `config.yaml`.

---

## Summary

- Assertions are strict and fatal
- CLI assertions override all others
- Missing paths fail
- All assertions must pass
- Assertions are evaluated per fixture and per repeat
