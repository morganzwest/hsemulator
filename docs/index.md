# hsemulator

Run and test HubSpot custom code actions on your own machine.

Paste in the same JavaScript or Python you use in a HubSpot workflow, give it a sample event, and see the result in your terminal. From there you can add checks that catch mistakes, and deploy to HubSpot once they pass.

New here? Start with [Getting started](getting-started.md).

## What it does

- Runs JavaScript and Python actions unchanged, with any event you give it
- Checks the output with [assertions](assertions.md) and [snapshots](snapshots.md)
- Fails runs that take too long or use too much memory, with [budgets](budgets.md)
- Repeats runs to expose [flaky actions](running-actions.md#repeat-runs)
- [Updates the action in HubSpot](cicd-promotion.md) after tests pass, from your machine or [GitHub Actions](github-actions.md)
- Runs actions [over HTTP](runtime.md)

## What it doesn't do

It does not mock the HubSpot API or copy HubSpot's servers and limits. If your action calls HubSpot, it makes a real request with the token you provide.

```{toctree}
:caption: Start here
:maxdepth: 1
:hidden:

getting-started
project-structure
configuration
running-actions
```

```{toctree}
:caption: Checks
:maxdepth: 1
:hidden:

assertions
snapshots
budgets
```

```{toctree}
:caption: Deploy and integrate
:maxdepth: 1
:hidden:

cicd-promotion
github-actions
runtime
```

## Links

- [Source code](https://github.com/morganzwest/hsemulator) and [example projects](https://github.com/morganzwest/hsemulator/tree/main/examples)
- [Changelog](https://github.com/morganzwest/hsemulator/blob/main/CHANGELOG.md)
- [Report a bug or request a feature](https://github.com/morganzwest/hsemulator/issues)
