# Memory-only client storage

Memory-only client storage keeps chat caches and connection credentials in memory.
The connected server stores drafts so that they can survive a client restart.
Enable the setting in Settings > Connections, then restart and reconnect to your server.
The server must support server drafts before you can edit chats in this mode.

This mode disables the desktop app's local server and uses a separate browser session without a disk cache.
The app does not import credentials or browser data from its normal profile.
Existing local data stays in place when you enable the setting.
The storage preference itself stays on disk so that the app remembers the mode after restart.

The banner shows whether drafts loaded, saved, or failed to save.
If drafts fail to save, keep the window open and reconnect to the server.
The client refuses conflicting saves when another client changes the same server drafts.
If a connected draft server disconnects, reconnect it before saving.

To return to normal storage, turn off the same setting and restart.
The app refuses this change while server drafts remain unsaved.
Your previous local server preference applies again after the restart.
The app does not copy server drafts into the previous local profile.

An administrator can set `T3CODE_DESKTOP_CLIENT_STORAGE=memory` or `persistent` to lock the mode.
The older `T3CODE_PRIVATE_CLIENT=true` override also locks memory-only mode.
Invalid storage preferences stop startup instead of silently enabling persistent storage.

This setting controls client storage, not model routing or agent permissions.
Files that you export and data on the connected server use their normal storage rules.
It does not prevent an administrator from reading the running client or prevent operating-system swap and crash files.
