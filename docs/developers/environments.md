# Building an environment

> To be written.

An environment (a sandbox template) is the container image a task's sandbox runs, with the tools the agent may use
there. An administrator can start from a built-in environment and add packages with a recipe, without writing a
Dockerfile, or register an image of their own
([Environments](../admin-guide/settings-environments.md#environments), [Build one from a recipe](../admin-guide/settings-environments.md#build-one-from-a-recipe)).
This page will describe how to build an image of your own, what it must contain, and how to check it.
