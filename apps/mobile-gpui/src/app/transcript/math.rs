use super::*;
use ratex_layout::{LayoutOptions, layout, to_display_list};
use ratex_render::{RenderOptions, render_to_png};
use ratex_types::{color::Color, math_style::MathStyle};
use std::cell::RefCell;

struct Picture {
    image: Arc<gpui::Image>,
    width: f32,
    height: f32,
}

fn render(tex: &str, display: bool, size: f32, ink: u32) -> Option<Picture> {
    // Bound work before parsing, and cap the actual surface before rasterization.
    if tex.is_empty()
        || tex.len() > 4096
        || tex.matches('{').count() > 128
        || tex.matches('\\').count() > 256
    {
        return None;
    }
    let ast = ratex_parser::parse(tex).ok()?;
    let opts = LayoutOptions {
        color: Color::from_hex(&format!("#{ink:06x}"))?,
        style: if display {
            MathStyle::Display
        } else {
            MathStyle::Text
        },
        ..Default::default()
    };
    let list = to_display_list(&layout(&ast, &opts));
    let width = (list.width as f32 * size + 4.).ceil();
    let height = ((list.height + list.depth) as f32 * size + 4.).ceil();
    if !(4.0..=2048.).contains(&width)
        || !(4.0..=768.).contains(&height)
        || width * height > 260_000.
    {
        return None;
    }
    let png = render_to_png(
        &list,
        &RenderOptions {
            font_size: size,
            padding: 2.,
            device_pixel_ratio: 2.,
            background_color: Color::new(0., 0., 0., 0.),
            ..Default::default()
        },
    )
    .ok()?;
    Some(Picture {
        image: Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, png)),
        width,
        height,
    })
}

struct Job {
    result: Rc<RefCell<Option<Picture>>>,
    _task: gpui::Task<()>,
}

pub(super) struct Equation {
    tex: String,
    display: bool,
    job: RefCell<Option<Job>>,
}

impl Equation {
    pub(super) fn new(tex: String, display: bool) -> Self {
        Self {
            tex,
            display,
            job: Default::default(),
        }
    }

    pub(super) fn view(&self, index: usize, size: f32, ink: u32, cx: &Context<App>) -> Div {
        let tex = self.tex.clone();
        let display = self.display;

        let mut slot = self.job.borrow_mut();
        let job = slot.get_or_insert_with(|| {
            let result = Rc::new(RefCell::new(None));
            let target = result.clone();
            let task = cx.spawn(async move |this, cx| {
                let picture = cx
                    .background_executor()
                    .spawn(async move {
                        std::panic::catch_unwind(|| render(&tex, display, size, ink))
                            .ok()
                            .flatten()
                    })
                    .await;
                if let Some(picture) = picture {
                    *target.borrow_mut() = Some(picture);
                    let _ = this.update(cx, |app, cx| {
                        if app
                            .transcript
                            .as_ref()
                            .is_some_and(|rows| index < rows.len())
                        {
                            app.scroll.remeasure_items(index..index + 1);
                            cx.notify();
                        }
                    });
                }
            });
            Job {
                result,
                _task: task,
            }
        });
        let result = job.result.borrow();
        let base = div().min_w_0().max_w_full();
        match result.as_ref() {
            None => base.child(self.tex.clone()),
            Some(pic) => base.child(
                div()
                    .id("equation")
                    .aria_label(self.tex.clone())
                    .overflow_x_scroll()
                    .child(
                        gpui::img(pic.image.clone())
                            .flex_none()
                            .w(px(pic.width))
                            .h(px(pic.height)),
                    ),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rendered_formula_has_ink_and_rejects_extreme_dimensions() {
        let pic = render(r"\frac{1}{2} + \sqrt{x^2}", true, 16., 0xeef2ff).unwrap();
        assert!(pic.height > 20. && pic.width > 40.);
        assert!(render(&"x".repeat(4097), false, 16., 0).is_none());
        assert!(render(r"\rule{99999em}{99999em}", true, 16., 0).is_none());
    }
}
