# Changelog

This project follows [Semantic Versioning](https://semver.org). Releases before 1.0 may change behaviour between minor versions.

## 0.5.0 - 2027-01-02

### Fixed

- `promote` and the HTTP runtime's `/promote` send back everything HubSpot returns with the workflow, including fields hsemulator doesn't know about. Some fields used to be left out, such as `eventAnchor`, `suppressionFilterBranch` and `uuid`, and HubSpot removes whatever an update leaves out. Only `createdAt`, `updatedAt` and `dataSources` are left out now, as HubSpot recommends.
- `promote` no longer refuses a workflow because HubSpot returned no `name` or `startActionId`.
- `cicd init` no longer sets `runtime` to `NODE20X` or `PYTHON39`, which HubSpot is retiring, so promoting keeps the version selected in HubSpot. **If your `.hsemulator/cicd.yaml` has one of these, delete the line.** HubSpot stops accepting changes to Python 3.9 actions on 5 January 2027, and stopped for Node.js 20 on 17 November 2026.
- `init js` creates an action that returns its result, because HubSpot's Node.js 24 doesn't support `callback()`. Actions that use `callback()` still run locally.
- `cicd init <language> action` no longer warns about a missing target when `runtime` is left out.
- The Windows downloads start on a PC without the Microsoft Visual C++ Redistributable. Windows used to refuse to start them, unless you installed with winget, which adds it.
- Nothing an action prints can break its result any more, including output from programs it starts, such as with `subprocess.run` or `spawnSync(..., { stdio: "inherit" })`. That output is now shown in the logs.
- Python actions that use dataclasses with `from __future__ import annotations`, `pickle` with their own classes, or `multiprocessing` with their own functions no longer fail.
- A Python action that returns `NaN` or infinity fails with a message that says the output isn't valid JSON.
- An action that crashes or ends before returning a result counts as a failed run, so its logs are kept and later fixtures still run. `hsemulate run` used to stop, and the HTTP runtime answered `400` without the logs. It now answers `200` with `"ok": false`.
- HTTP runtime: when a client disconnects, the action is stopped, along with the processes it started. They used to keep running. Stopping the server with `Ctrl+C` or a termination signal on Linux and macOS stops them too.
- HTTP runtime: a log line that isn't valid UTF-8 no longer makes the request fail. The invalid bytes are replaced, as in `hsemulate run`.
- Files saved as "UTF-8 with BOM", as some Windows tools do, now work. JSON and YAML files with a byte order mark were refused, and a promoted Python action with one failed in HubSpot, although its tests passed. Promoting again repairs it. **If your action file has a byte order mark, run `hsemulate test` once more before you promote.**

### Added

- `timeout_ms` in `config.yaml`, and `--timeout <ms>` for `hsemulate run` and `hsemulate runtime`, set how long a run may take. An `/execute` request can lower the server's limit with `config.timeout_ms`.

### Changed

- **A run that takes longer than 60 seconds is now stopped and counts as failed**, in `run`, `test` and the HTTP runtime. There used to be no limit, so an action that never finished blocked everything after it. Its logs are kept, and the processes it started are stopped too. **If your runs need longer, set `timeout_ms` in `config.yaml` to a higher number of milliseconds, or to `0` for no limit. For the HTTP runtime, start the server with `--timeout`.**
- `run` and `test`: while there is a time limit, an action's standard input is empty. To use a debugger that reads what you type, such as Python's `breakpoint()`, run with `--timeout 0`.
- HTTP runtime: `max_duration_ms` no longer includes the wait for processes that an action left running.
- `promote` warns when HubSpot has retired, or is about to retire, the action's Node or Python version, even if the action is already up to date.
- **`promote` and the HTTP runtime's `/promote` stop if the action's code was edited in HubSpot since the last promotion.** The edit used to be overwritten without a warning, or reported as "already up to date" if the local code hadn't changed. A CI job that promotes such an action now fails until you copy the edit into your local file, or promote once with `--force` (`"force": true` over HTTP). Actions promoted by earlier versions are checked too.
- HTTP runtime: the `/promote` response has a `warning` when `force` replaces code that hsemulator didn't write.
- Python's `print` output is shown as it is printed, in order with other logs, instead of once `main` ends. Blank lines are kept.
- `--help` is clearer, and shows lists and examples on separate lines.
- HTTP runtime: **`hsemulate runtime` doesn't start until `HSEMULATE_API_KEY` is set to a value that isn't blank**, and says how to set it. A server without a key used to start and answer `500` to everything except `/health`. Set a key even if you only use `/health`.
- HTTP runtime: the key is read once, when the server starts.
- HTTP runtime: an action's standard input is always empty. It used to be the server's own.
- HTTP runtime: the server accepts HTTP/1.1 only. If a proxy or host is set to use HTTP/2 to reach it, switch that to HTTP/1.1.
- Updated the Rust dependencies that had published advisories and a compatible fix. Building from source still needs Rust 1.85 or later.

## 0.4.2 - 2026-12-26

### Fixed

- Memory was reported about 1,000 times too high, so any realistic memory budget failed.
- The workflow created by `cicd init <language> action` had invalid secret syntax and ignored `--branch`. **If you generated one before, replace `${ secrets.HUBSPOT_TOKEN }` with `${{ secrets.HUBSPOT_TOKEN }}`.**
- Promoting JavaScript containing the text `import ` added a Python-style comment, which broke the deployed action. Promoting again repairs it.
- `console.info`, `console.debug`, `console.dir` and direct writes to stdout no longer break a run. Neither does `print` at the top level of a Python file.
- `console.log` prints objects properly instead of `[object Object]`.
- The `assertions.json` created by `init python` now matches what Python actions return.
- JavaScript actions that call `callback` after `main` returns now finish properly.
- `process.exit()`, `sys.exit()` and errors thrown in timers are reported as failures with a clear message.
- An action that can't be loaded, never finishes or returns something that isn't valid JSON now says why.
- Failed runs are no longer saved as snapshots.
- `test` prints JSON even when a project can't be loaded, no longer leaves an old pass behind for `promote`, and ignores `config.yaml` files inside `node_modules`.
- `promote` refuses code that changed after it was tested, and deploys runtime-only changes.
- Watch mode notices saves from editors that replace the file, and survives invalid YAML or JSON.
- `{ "exists": false }` works in assertions.
- `cicd init <language> action` works when `cicd.yaml` already exists.
- The Windows installer makes `hsemulate` available in new terminals without signing out.
- HTTP runtime: `runtime` can be left out of `/execute` requests, and trailing log lines are no longer lost.

### Changed

- Terminal output no longer shows internal log tags or `\\?\` path prefixes, and shows memory in MB.
- Snapshot failures list only the values that changed, and `run` no longer prints each failure twice.
- A missing Node or Python installation gives a clear error, and `python3` is used if there is no `python`.
- HTTP runtime: an action with a syntax error returns `200` with `"ok": false`, like any other failing action.
- The Linux download is a static binary that runs on any x64 distribution, and building from source needs Rust 1.85 or later but no longer needs OpenSSL.
- `init` no longer adds a placeholder `HUBSPOT_TOKEN`, which overrode the real one in CI.

### Security

- Updated `rustls`, `rustls-webpki`, `quinn-proto`, `bytes` and `rand` to versions without known vulnerabilities.

### Added

- Example projects, a contributing guide and an automated test suite on Windows, macOS and Linux.

## 0.4.1 - 2026-01-27

- Added a `/promote` endpoint to the HTTP runtime.

## 0.4.0 follow-up - 2026-01-21

Published with the wrong number, as `v4.1.0`. It is older than 0.4.1.

- HTTP runtime: action logs are returned as stdout and stderr events.

## 0.4.0 - 2026-01-19

- Added the HTTP runtime, built on a standalone execution engine.

## 0.3.0 to 0.3.5 - 2026-01-13 to 2026-01-14

- Added `promote` and `cicd init` for deploying from CI.
- Added Scoop as an install option.

## 0.2.0 - 2026-01-12

- Documentation and developer experience improvements.

## 0.1.0 and 0.1.1 - 2026-01-06 to 2026-01-09

- First pre-releases.
