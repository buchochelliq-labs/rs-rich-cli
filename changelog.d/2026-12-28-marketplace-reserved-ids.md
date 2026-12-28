### rs-rich-marketplace: ids that name the client's own files (0.1.2)

- **A package whose id is `marketplace.lock.json`, `marketplace.state.json`
  or `agents.json` does not install.** Its directory would take the file's
  place. `scripts/validate_marketplace.py` and the marketplace's listing
  check refuse the same ids.
