# Using ember with opencode

[Back to the README](../README.md)

Starting a model in the window puts it into opencode's model list, when opencode is installed (the terminal program or
the desktop app). Pick the `ember` agent there. The same from a terminal:

```
ember opencode            write the setup (starts the default model first if none is running)
ember opencode --launch   the same, then start opencode in the current folder
ember opencode --default  also make "ember" the agent opencode opens with
ember opencode --remove   take ember's entries out again
```

It adds two things to opencode's global config and leaves everything else in it alone, comments too (the previous file is
kept next to it as `*.before-ember`): a provider `ember` pointing at the local server, and an agent `ember` that
uses the running model and **asks before running a command, editing a file, fetching a URL or leaving the
project folder**. Other agents keep their own rules, so use the `ember` agent with this model.

- opencode 1.x: `opencode --agent ember`, or `ember opencode --launch`.
- opencode 2.x has no agent option for its main screen: use `ember opencode --default` once, or switch to the
  `ember` agent inside opencode.

ember asks the installed opencode for its version and config folder and writes the matching format
(1.x and 2.x use different key names). Run `ember opencode` again after starting a different model.
