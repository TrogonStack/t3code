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
    headless: gpui::TestAppContext,
    window: AnyWindowHandle,
    output_dir: PathBuf,
}

impl HeadlessHarness {
    pub fn new<V: Render + 'static>(
        output_dir: PathBuf,
        size: Size<Pixels>,
        build_content: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
    ) -> Self {
        let headless = gpui::TestAppContext::builder()
            .with_text_system(gpui_platform::current_text_system())
            .with_assets(Arc::new(crate::assets::AppAssets))
            .with_renderer_factory(gpui_platform::current_headless_renderer)
            .build();
        headless.update(|cx| {
            gpui_component::init(cx);
            Theme::change(ThemeMode::Dark, None, cx);
        });
        let window = headless
            .open_headless_window(size, |window, cx| {
                let content = build_content(window, cx);
                cx.new(|cx| Root::new(content, window, cx))
            })
            .expect("open headless GPUI window");
        headless.run_until_parked();
        Self {
            headless,
            window: window.into(),
            output_dir,
        }
    }

    pub fn visual_and_capture(&mut self) -> (VisualTestContext, Capture<'_>) {
        (
            VisualTestContext::from_window(self.window, &self.headless),
            Capture {
                headless: &mut self.headless,
                window: self.window,
                output_dir: self.output_dir.clone(),
            },
        )
    }
}

pub struct Capture<'a> {
    headless: &'a mut gpui::TestAppContext,
    window: AnyWindowHandle,
    output_dir: PathBuf,
}

impl Capture<'_> {
    pub fn capture(&mut self, name: &str) -> PathBuf {
        std::fs::create_dir_all(&self.output_dir).expect("create screenshot directory");
        self.headless.run_until_parked();
        let image = self
            .headless
            .capture_screenshot(self.window)
            .expect("render headless GPUI screenshot");
        let size = image.size();
        let mut rgba = image.into_bytes();
        for pixel in rgba.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        let path = self.output_dir.join(format!("{name}.png"));
        image::save_buffer(
            &path,
            &rgba,
            size.width.into(),
            size.height.into(),
            image::ColorType::Rgba8,
        )
        .expect("write screenshot PNG");
        path
    }
}
