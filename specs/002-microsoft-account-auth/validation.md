# Live Microsoft account validation

## Maintainer report, 2026-12-03

Mojang confirmed allowlist approval for the submitted application ID. The maintainer reported the following live results.

| Check | Observed result |
| --- | --- |
| Browser sign-in | Passed. The Minecraft username and skin head appeared. |
| Restart | Passed. The account persisted after restarting the launcher. |
| Remove account | Passed in the launcher. The report did not include a separate native credential-store inspection. |
| Second account and switching | Pending. A second account was unavailable. |
| Device authorization | Pending. No device-code result was reported. |

The operating system was not specified in the report. The remaining platform, native vault and fallback checks follow the [quickstart](quickstart.md#live-validation). T037 remains open.
