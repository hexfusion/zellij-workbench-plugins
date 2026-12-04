# zellij-workbench-plugins

Zellij plugins for [workbench](https://github.com/hexfusion/workbench), an AI-native workspace manager for zellij. Each plugin renders a slice of workbench state in a zellij pane.

## Plugins

### tab-groups

A tab-bar plugin that renders tabs in two levels. A tab named `group/name` collapses under a clickable `group` chip on the top row; the active group's members expand as sub-tabs on the row below. Left-clicking a chip or a sub-tab switches to it. Tabs without a `/` render as standalone entries. Zellij tabs stay flat underneath; the plugin only changes how they are presented and navigated.

### tab-stats

A status-line plugin that shows the focused tab's workbench session: the agent account answering it (colored by runtime), any queued migrate or handoff target, and spend. Reads `workbench tab info`.

### context-rail

A side-pane plugin: the navigation menu for a workbench instance. It shows the director and every workstream as a folding tree, with each session's state (awake, stopped, dormant), the issue it is on and its latest status line. Reads `workbench stream list <instance> --json` every few seconds and on tab change.

- Go to a session, or fold and unfold a workstream: left click, or `Enter`.
- Expand or contract (wake or dismiss a worker, open or close a whole workstream): right click, or `x`, then confirm.
- Move: `j`/`k` or arrows; `Tab` and `Shift-Tab` jump between workstreams.
- Filter: `/` then type (matches names, issue keys, titles and status lines); `d` or the `[awake]` chip hides everything dormant; `Esc` clears.
- `e` unfolds every workstream, `c` folds them all.

Keys work when the rail pane has focus. Each tab has its own rail, so fold state, filter and selection are per tab. Enable it per instance with `rail: true` in `workspaces.yaml`.

## Build

Requires the `wasm32-wasip1` target: `rustup target add wasm32-wasip1`.

    make           # build the plugins (release, wasm32-wasip1)
    make install   # build, then install to ~/.config/zellij/plugins/

Installed as `tab_groups.wasm`, `tab_stats.wasm` and `context_rail.wasm`. Reference one from a zellij layout with `plugin location="file:~/.config/zellij/plugins/<name>.wasm"`.

## License

Apache-2.0.
