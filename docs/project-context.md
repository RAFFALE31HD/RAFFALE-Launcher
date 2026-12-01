# Project context

Confirmed by the developer and product owner on 2026-11-30.

- The developer works for RAFFALE, owns the product, and makes project decisions.
- The first release must provide complete Minecraft authentication, autonomous installation of the game, curated modpacks and launcher-managed Java versions, restricted access, and automatic updates for modpacks and the launcher by default.
- Modpacks are created by the team and retrieved through a request. Fabric, Forge and NeoForge are desired first-release loaders where feasible; precise version support remains to be determined.
- The launcher is public. Players must not see modpacks they are not authorized to access. Individual mods within an otherwise accessible modpack may also be restricted to selected user groups. Group membership is managed manually by Minecraft UUID; restricted files must be protected server-side as required by the constitution.
- The catalog and modpack format may be designed anew; the product owner can convert existing configurations or request assistance.
- Players may add their own mods on top of a curated modpack, as with the old launcher's `mods/custom` directory. Full custom modpacks are out of scope. Modpack updates must preserve custom mods and should change only managed modpack content that has changed.
- First-release migration from the Windows-only legacy launcher is desired if feasible, especially for worlds and user settings.
- Skin management is excluded from the first release.
- Authentication and offline behavior must comply with Microsoft's requirements for launcher approval; verify applicable requirements against official sources during specification and planning.
- The audience is the public community of Twitch streamer RAFFALE.
- The previous .NET/WPF launcher is a functional reference, not a binding specification. An initial review of the supplied `Minecraft_Launcher-master.zip` found account sign-in, curated modpacks, launcher updates, RAM settings, access scopes and skin management; first-release parity for individual features remains to be confirmed.
- The Microsoft application form has been submitted and approval is pending.
- An existing AWS account can be made available on request. The budget is not yet defined.
- Brand assets will be provided separately; clarify visual requirements with the product owner when they are available.
- There is no fixed release date. Development testing is available on Arch Linux and Windows; macOS testing can be arranged for release.
- Follow Spec Kit. Agents may work autonomously on routine decisions and should consult the product owner on important decisions or uncertainty. The product owner handles Git commits and pushes using a security key.
