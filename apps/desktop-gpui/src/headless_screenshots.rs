use gpui::{
    AnyWindowHandle, App, AppContext as _, Entity, Pixels, Render, Size, VisualTestContext, Window,
};
use gpui_component::{Root, Theme, ThemeMode};
use std::{path::PathBuf, sync::Arc};

pub const OUTPUT_DIR_ENV: &str = "T3CODE_GPUI_SCREENSHOT_DIR";

pub fn output_dir() -> Option<PathBuf> {
    std::env::var_os(OUTPUT_DIR_ENV)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

pub struct HeadlessHarness {
    headless: gpui::HeadlessAppContext,
    visual: VisualTestContext,
    window: AnyWindowHandle,
    output_dir: PathBuf,
}

impl HeadlessHarness {
    pub fn new<V: Render + 'static>(
        output_dir: PathBuf,
        size: Size<Pixels>,
        build_content: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
    ) -> Self {
        // MacPlatform::new requires the main thread even in headless mode. Apple's text system
        // does not, and is the same text backend that platform would provide.
        #[cfg(target_os = "macos")]
        let text_system = Arc::new(gpui_apple::AppleTextSystem::new());
        #[cfg(not(target_os = "macos"))]
        let text_system = gpui_platform::current_platform(true).text_system();
        let mut headless = gpui::HeadlessAppContext::with_platform(
            text_system,
            Arc::new(crate::assets::AppAssets),
            gpui_platform::current_headless_renderer,
        );
        headless.update(|cx| {
            gpui_component::init(cx);
            Theme::change(ThemeMode::Dark, None, cx);
        });
        let window = headless
            .open_window(size, |window, cx| {
                let content = build_content(window, cx);
                cx.new(|cx| Root::new(content, window, cx))
            })
            .expect("open headless GPUI window");
        let window = AnyWindowHandle::from(window);

        // VisualTestContext supplies semantic bounds and input dispatch, but its TestAppContext
        // has no renderer. Point its public app/executor handles at the headless app instead.
        let test_context = gpui::TestAppContext::single();
        let mut visual = VisualTestContext::from_window(window, &test_context);
        visual.cx.app = headless.app.clone();
        visual.cx.background_executor = headless.background_executor.clone();
        visual.cx.foreground_executor = headless.foreground_executor.clone();

        Self {
            headless,
            visual,
            window,
            output_dir,
        }
    }

    pub fn visual_and_capture(&mut self) -> (VisualTestContext, Capture<'_>) {
        (
            self.visual.clone(),
            Capture {
                headless: &mut self.headless,
                window: self.window,
                output_dir: self.output_dir.clone(),
            },
        )
    }
}

pub struct Capture<'a> {
    headless: &'a mut gpui::HeadlessAppContext,
    window: AnyWindowHandle,
    output_dir: PathBuf,
}

impl Capture<'_> {
    pub fn capture(&mut self, name: &str) -> PathBuf {
        std::fs::create_dir_all(&self.output_dir).expect("create screenshot directory");
        let image = self
            .headless
            .capture_screenshot(self.window)
            .expect("render headless GPUI screenshot");
        assert!(image.width() > 0 && image.height() > 0, "empty screenshot");
        let path = self.output_dir.join(format!("{name}.png"));
        image.save(&path).expect("write screenshot PNG");
        path
    }
}
