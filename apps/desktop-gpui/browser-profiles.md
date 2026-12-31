# Browser profile support in GPUI

If you copy a browser profile called **Work** in Settings, GPUI creates an empty profile called **Work**. You still need to sign in to websites. Selecting Work as the default saves a preference, but some preview entry points do not apply it.

## Where GPUI differs from Electron

| Feature                   | Current GPUI behavior                                                                             | Remaining gap                                                                                              |
| ------------------------- | ------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------- |
| Add profile → Import from | You can select several profile names, retry a failed save and keep the profiles you already have. | Safari profile names are unavailable. Copying names leaves the new profiles signed out.                    |
| Browser import wizard     | Tests exercise the wizard with simulated data. The shipped picker creates empty profiles.         | GPUI lacks the [one-time browser session import](../../docs/user/browser-import.md) available in Electron. |

Remembering a sign-in made inside GPUI and bringing an existing sign-in from another browser are separate capabilities. A successful restart test only verifies the former.

## What each preview saves

| Preview                        | Current behavior                                                                                                                                                                                                                                                                                                                                           |
| ------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Local private preview on macOS | [WebKit](./src/ui/floating_preview/webkit.rs) uses a temporary website data store. A named profile in Settings does not give this view persistent storage.                                                                                                                                                                                                 |
| Open locally via tunnel        | [Chromium](./src/preview_stream/chromium.rs) runs locally with a temporary profile. Closing the private preview ends that session.                                                                                                                                                                                                                         |
| Open on environment            | The [server browser](../server/src/preview/ServerBrowserContexts.ts) supports persistent named profiles. The [Details card](./src/details_card.rs) and [desktop preview](./src/ui/floating_preview/desktop.rs) omit the selected profile ID when requesting a server tab. The server can therefore open a different profile from the one selected in GPUI. |

The [preview contract](../../packages/contracts/src/preview.ts) supports a profile ID fixed when the tab opens. GPUI saves the [default profile](./src/settings_browser.rs) but lacks the [web client's profile reporting](../web/src/browser/BrowserProfileReporter.ts) for agent-opened tabs. The [Clear and Remove controls](./src/ui/settings/scoped_panel/browser.rs) currently depend on a connected server browser. Their success does not establish that local browser data was cleared.

## Acceptance checks for outstanding behavior

Use disposable profiles and a test site with a distinct marker for each profile. Use two environments with matching profile IDs to catch accidental sharing. Keep the local and server results separate.

- **Profile selection.** Open tabs from the Details card and desktop preview. Verify an explicit selection takes precedence over the default. Display the active profile. Changing the default should affect only new tabs. Docking, undocking and reconnecting should preserve the original choice.
- **Agent-opened tabs.** Verify each authorized environment sees the current profile list and default after edits and reconnects. Check that a disconnected environment or revoked permission stops further updates.
- **Named and private browsing.** Restart the app and verify each named profile retains only its own site data. Repeat in private mode and confirm no site state survives. Check local WebKit and tunneled Chromium separately.
- **Rename, clear and remove.** Rename should preserve site data. Clear should keep the profile and remove its data. Removing the default should leave a valid default. Test an open tab, a failed operation and a retry. Verify the user receives the correct outcome and other profiles remain intact.
- **Discovery and relaunch.** Verify duplicate names, profile limits, unreadable metadata, managed restrictions and translated notices. Check the saved selection after a packaged app restart on each supported platform.

Headless fixtures cover name selection, failed saves, retries and settings readback. They do not establish packaged browser discovery, native profile persistence or behavior over a live remote connection.
