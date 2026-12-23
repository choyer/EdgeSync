---
name: takt
description: Use before running any test (even one file), build, browser, server, render or eval. Takt runs them across your machines instead of in the agent session.
---

# Work with Takt

This repository runs its tests, builds, browsers, servers, renders and evals through [Takt](https://takt.now), on whichever of the team's machines has room, instead of in the agent session.

If `takt` is installed (`command -v takt` prints a path), run `takt skill print` and follow the skill it prints before running any of them. It matches the Takt installed here.

If it isn't installed, run them as the project's own instructions say.
