# Synthetic modpack fixtures

All payloads were authored for local tests. The JAR and shader destinations use
plain-text payloads because these tests verify transfer and placement. The
Minecraft and Fabric identifiers match the [feature 004 Fabric profile](../install/fabric-profile.json).
The catalog URLs and manifest fields follow the [publication contract](../../../../../specs/003-catalog-manifests/contracts/publication.md).
The tests serve every publication and payload over loopback.

| Fixture | Source and expected use |
| --- | --- |
| `catalog-v1.json`, `catalog-v2.json` | Consecutive synthetic revisions for `fixture-pack`. Each SHA-256 binds the exact corresponding `manifest-v*.json` bytes. |
| `catalog-withdrawn.json` | A later signed publication with an empty pack list, for withdrawal during install or update. |
| `*.minisig`, `fixture.pub` | Detached, prehashed Minisign signatures and a disposable test public key, using the same format as the [feature 003 catalog fixtures](../catalog/). |
| `manifest-v*.json` | Public release manifests. Sizes are byte counts of the named fixture payloads. Hashes are derived from those bytes. |
| `expected-v*.json` | Maps default active client destinations to exact source files under `payloads/` in a clean instance. Player edits and inactive placements are scenario-specific. |
| `overrides-v*.json`, `payloads/overrides-v*.zip` | ZIP member recipes and exact signed archive bytes. Each recipe maps a member path to its source under `payloads/`. |

## Update and option behavior

- The update adds `mods/added.jar`, removes `mods/retired.jar`, changes
  `mods/changed.jar`, and keeps `mods/stable.jar`. With the v1 contents
  available for reuse, the additional direct-file transfers are `added.txt`
  and `changed-v2.txt`. The v2 override archive is a separate transfer.
- `mods/stable.jar` uses SHA-512. `mods/changed.jar` uses SHA-1 plus
  SHA-256. The v1 and v2 archive containers exercise the same two forms,
  respectively, as defined by the [manifest schema](../../../../../schemas/manifest.schema.json).
- The optional mod and optional config default on. The optional shader defaults
  off. The server-only mod and config are excluded from both client inventories.
- V2 changes the preserved config, drops a config, and marks the forced config
  for explicit overwrite approval when the player edited it. The clean v2
  inventory records the release defaults.

## Rebuilding the ZIP fixtures

The checked-in ZIPs use stored entries in recipe order with regular-file mode
`0644`, the DOS epoch timestamp supplied by Python's `ZipInfo` default, and no
explicit directory entries. Run from this directory:

```python
import json
from pathlib import Path
from zipfile import ZipFile, ZipInfo

payloads = Path("payloads")
for recipe in sorted(Path().glob("overrides-v*.json")):
    with ZipFile(payloads / recipe.with_suffix(".zip").name, "w") as archive:
        for destination, source in json.loads(recipe.read_text()).items():
            entry = ZipInfo(destination)
            entry.create_system = 3
            entry.external_attr = 0o100644 << 16
            archive.writestr(entry, (payloads / source).read_bytes())
```

After changing bytes, update affected manifest sizes and hashes, recompute catalog
manifest references, and sign all catalog revisions with the same fresh
test-only key. Store the one-line public key and detached signatures. The
disposable private key used for these fixtures was removed after signing.
