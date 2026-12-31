# Mobile navigation

Home and thread routes share the [root native stack](../../apps/mobile/src/Stack.tsx) so UIKit
animates headers within one navigation controller; the iPad sidebar has its own stack. See
[Mobile layout](./11_mobile-layout.md) for how the stack maps to columns, sheets, and panes.

## Selecting versus drilling in

Opening a page has two intents:

- **Select** replaces the workspace's active detail page via
  [`selectWorkspaceDetail`](../../apps/mobile/src/features/layout/workspace/workspace-detail-selection.ts),
  preserving route keys when updating in place across phones and splits.
- **Drill in** pushes a page onto the stack with `StackActions.push` so Back returns.

Lint rejects `navigate` to `Thread` or `PullRequest` because its behavior depends on what happens to
be on top. Never infer navigation intent from transition events (UIKit emits them for sidebar
appearances too). Settings pages beside the list share one native screen whose content swaps so
navigating between settings does not pop/push the column or unmount its header.

## Interactive Back in the iOS GPUI client

The [GPUI client](../../apps/mobile-gpui/src/app/motion.rs) draws both pages during a slide.
GPUI hit-tests each gesture event at the original touch point. Keep the listener on a stationary
surface so it still receives the release after the front page moves away from the edge. An
overlay that blocks hits, such as the GPUI fallback for the Usage filter, needs its own listener.

Use the platform's decision on release. A quick flick can commit before the halfway point.
Keep the current page and its subscriptions alive until the slide finishes. Closing a thread
while previewing the list would clear its messages even if the user reversed the swipe.
With Reduce Motion enabled, apply the same navigation decision immediately.

The [native controls](../../apps/mobile-gpui/src/app/native_controls.rs) use UIKit for the
thread and Usage menus. Resolve menu choices by ID when the action arrives because the
list of environments can change while a menu is open.

On iOS 26 and later, UIKit also owns [thread search](../../apps/mobile-gpui/src/search_header.m).
Match the [workspace toolbar](../../apps/mobile/src/features/layout/workspace/WorkspaceToolbar.tsx)
and [glass header](../../apps/mobile/src/native/glass-header-options.ts) together. Set the editor
style before attaching the compact title so UIKit can lay it out on the leading edge. Use
integrated button placement with toolbar integration disabled on iPhone. UIKit then owns the
search and Cancel transition. Rebuilding the controller during a GPUI redraw can interrupt
that transition or dismiss the keyboard.

The navigation controller needs the full safe area for presentation. Limit hit testing to
the header so the transparent view leaves the thread list and tabs interactive.

Keep the idle Chats header and filters mounted but hidden on other tabs, as in the
[native workspace](../../apps/mobile/src/features/layout/workspace/WorkspaceNativeTabs.ios.tsx).
UIKit fades in newly attached bar items, and GPUI measures the badge and filters differently.
On return, reveal the same controls at their final bounds and animate only the results below.

During a push or interactive Back, both pages share the window. Detach the native controls
and draw their GPUI equivalents so they move with the page and cannot intercept touches
on another screen. Keep the query in Rust and restore it without replaying the animation
or opening the keyboard. Giving GPUI focus while UIKit owns the field interrupts native text entry.

On iPhones running iOS 26 or later, keep the [system tab bar](../../apps/mobile-gpui/src/tab_bar.m)
attached across tab switches so UIKit can finish its selection animation. Rust owns navigation.
Use stable tab identifiers because hiding a tab changes the visible positions. Reserve space for
the compose button even on pages that hide it so the remaining targets stay under the same fingers.

During a page slide or while a GPUI menu covers the dock, [switch to the in-page bar](../../apps/mobile-gpui/src/app/motion.rs).
Leaving the UIKit bar attached would let it intercept taps above the menu. Recheck the current
screen and permissions when a queued tap arrives because either can change after touch-down.

## UIKit and `react-native-screens` fork constraints

The [react-native-screens fork](../../apps/mobile/deps/README.md#react-native-screens) preserves native header
behavior that is easy to break:

- Keep the brand in `headerTitle` (UIKit on iOS 26.5 morphs a background-free leading toolbar item
  into the next screen's back button).
- Keep the empty native label supplying custom title geometry so UIKit's scroll-edge fade recognizes
  Fabric text views.
- Keep independent caches for leading, trailing, and center item groups (and header config) so
  rebuilding an unchanged group does not pull buttons out of an active UIKit animation.
- Horizontal `ScrollView`s at their leading edge must yield to the full-screen back gesture.
- Register header scroll views only through
  [`NativeScrollViewMarker`](../../apps/mobile/src/native/NativeScrollViewMarker.tsx) or
  `NativeScrollView` (lint enforces this): shifting via bounds origin rather than content offset
  avoids React Native layout passes resetting scroll position under the side bar.

## Native media presentations

- iOS uses AVKit for full-screen video, Quick Look for documents, and our own
  [image viewer](../../apps/mobile/modules/t3-native-controls/ios/T3NativeImageViewer.swift) for
  images (Quick Look drags images during swipe/dismiss). Do not layer a custom UIKit zoom transition
  over AVKit or Quick Look—it breaks AVKit's Close action and Quick Look's interactive dismiss.
- Thumbnail registrations hold weak references and resolve promises only after dismissal so callers
  keep local file leases alive. Treat dismissal as pending until UIKit finishes its transition;
  video cleanup must restore the prior audio configuration without deactivating the shared audio
  session.
- Pin the initial signed asset URL for a video preview's lifetime (reacting to token refreshes
  restarts playback), and copy Quick Look inputs into a temporary directory so preview/sharing
  cannot mutate workspace files.
