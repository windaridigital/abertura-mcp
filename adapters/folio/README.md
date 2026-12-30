# `folio` Abertura Adapter (Tier-2 Fallback for Stock Folio)

Gives every user cloning `abertura-mcp` immediate Folio navigation and safe file/folder creation—even with stock unmodified Folio.

When a native **Tier-1** Abertura build of Folio is running, `aberturad` automatically prefers the live Tier-1 Unix socket over this Tier-2 adapter.

- **Traits:** `org.abertura.trait.context.v1`, `org.abertura.trait.navigator.v1`
- **Tools:** `get_location`, `navigate`, `list_items`, `get_selection`, `open_item`, `create_folder`, `create_file`, `rename_item`, `trash_items` (destructive, policy-gated)
