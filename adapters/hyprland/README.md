# `hyprland` Abertura Adapter

Exposes Hyprland window, workspace, and live focus state via Hyprland's native Unix IPC socket (`$HYPRLAND_INSTANCE_SIGNATURE`)—zero screenshots.

- **Traits:** `org.abertura.trait.context.v1`, `org.abertura.trait.window.v1`
- **Tools:** `get_focused_window`, `list_windows`, `list_workspaces`, `focus_window`
