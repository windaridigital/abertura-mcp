# `atspi2` Abertura Adapter (Tier-3 Universal Fallback)

Provides zero-screenshot structural UI snapshots for any GTK, Qt, or Electron application on Linux via AT-SPI2 when no native Tier-1 SDK or Tier-2 IPC adapter exists.

- **Traits:** `org.abertura.trait.context.v1`
- **Tools:** `list_accessible_apps`, `snapshot_app`
- **Requirements:** `at-spi2-core` + `python-gobject` (gracefully reports availability if absent)
