//! Text fields backed by gpui's `EntityInputHandler`. Return submits unless multiline is enabled.

use gpui::{
    App, Bounds, Context, ElementId, ElementInputHandler, Entity, EntityInputHandler, EventEmitter,
    FocusHandle, Focusable, Global, GlobalElementId, LayoutId, MouseButton, MouseDownEvent,
    PaintQuad, Pixels, ShapedLine, SharedString, Style, StyledText, TextLayout, TextRun,
    UTF16Selection, UnderlineStyle, Window, canvas, div, fill, hsla, point, prelude::*, px,
    relative, rgb, size,
};
use std::{collections::HashMap, ops::Range, sync::Arc, time::Instant};

/// The theme's color for the hint in an empty inline field.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Hint(pub u32);

impl Global for Hint {}

/// How a reference in the text is drawn: its symbol, its color and its size on disk.
#[derive(Clone, PartialEq)]
pub(crate) struct Chip {
    pub icon: ChipIcon,
    pub color: u32,
    pub detail: SharedString,
}

#[derive(Clone, PartialEq)]
pub(crate) enum ChipIcon {
    Glyph(&'static str, &'static [u8]),
    Picture(Arc<gpui::Image>),
}

const CHIP_TEXT: f32 = 16.;
const CHIP_DETAIL: f32 = CHIP_TEXT * 0.84;
const CHIP_PAD: f32 = 5.;
// What the composer keeps beside its text.
const FIELD_SIDES: f32 = 46.;

const BULLET: char = '•';

struct ChipMark {
    label: usize,
    detail: usize,
    chip: Chip,
}

pub struct Submit;
pub struct Edited;

#[derive(Clone)]
pub(crate) struct SelectionSnapshot {
    pub text: SharedString,
    pub range: Range<usize>,
}

pub(crate) struct BeforeEdit {
    pub previous: SelectionSnapshot,
    pub typing_end: Option<usize>,
}

enum InputMode {
    SingleLine,
    Search,
    Wrapping,
    Multiline {
        scroll: gpui::ScrollHandle,
        last_scroll: Option<Instant>,
        reveal_edit: bool,
        min_height: Pixels,
        max_height: Pixels,
    },
}

enum InputLayout {
    SingleLine(Arc<gpui::LineLayout>, Bounds<Pixels>),
    Wrapped(TextLayout, usize, Chips),
}

#[derive(Default)]
struct Chips(Vec<(Range<usize>, Range<usize>)>);

impl Chips {
    /// The text to lay out. A chip leaves room for its icon and its size, which are painted later.
    fn project(
        source: &str,
        looks: &HashMap<String, Chip>,
        blanks: impl Fn(Option<&Chip>) -> (usize, usize),
        shorten: impl Fn(&str, Option<&Chip>) -> Option<String>,
    ) -> (String, Self, Vec<ChipMark>) {
        let mut chips = Self::default();
        let mut marks = Vec::new();
        let mut rendered = String::new();
        let mut offset = 0;
        for r in crate::quote::chips(source) {
            rendered.push_str(&source[offset..r.range.start]);
            let start = rendered.len();
            let look = looks.get(r.id);
            let (before, after) = blanks(look);
            rendered.extend(std::iter::repeat_n('\u{a0}', before));
            let label = rendered.len();
            let name = if r.label.is_empty() { r.kind } else { &r.label };
            let short = shorten(name, look);
            rendered.push_str(&short.as_deref().unwrap_or(name).replace(' ', "\u{a0}"));
            let detail = rendered.len();
            rendered.extend(std::iter::repeat_n('\u{a0}', after));
            marks.extend(look.map(|chip| ChipMark {
                label,
                detail,
                chip: chip.clone(),
            }));
            offset = r.range.end;
            chips.0.push((r.range, start..rendered.len()));
        }
        rendered.push_str(&source[offset..]);
        (rendered, chips, marks)
    }
    fn map(&self, index: usize, to_source: bool) -> usize {
        let mut previous = (0, 0);
        for (source, display) in &self.0 {
            let (from, to) = if to_source {
                (display, source)
            } else {
                (source, display)
            };
            if index <= from.start {
                break;
            }
            if index < from.end {
                return if index - from.start < from.end - index {
                    to.start
                } else {
                    to.end
                };
            }
            previous = (from.end, to.end);
        }
        previous.1 + (index - previous.0)
    }
    fn display(&self, index: usize) -> usize {
        self.map(index, false)
    }
}

pub struct TextInput {
    grouped_edit: bool,
    focus_handle: FocusHandle,
    content: SharedString,
    placeholder: SharedString,
    selected_range: Range<usize>,
    marked_range: Option<Range<usize>>,
    mode: InputMode,
    inline: bool,
    size: f32,
    prose: bool,
    masked: bool,
    last_layout: Option<InputLayout>,
    /// Set while the text needs a second line: the width the narrow row gave it.
    wraps: Option<Pixels>,
    looks: HashMap<String, Chip>,
}

impl EventEmitter<Submit> for TextInput {}
impl EventEmitter<Edited> for TextInput {}
impl EventEmitter<BeforeEdit> for TextInput {}

impl TextInput {
    pub fn selection(&self) -> Range<usize> {
        self.edit_range(self.selected_range.clone())
    }

    pub fn select_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_range = 0..self.content.len();
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    pub fn select_word_at(
        &mut self,
        position: gpui::Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use unicode_segmentation::UnicodeSegmentation;
        if !self.selected_range.is_empty() || self.marked_range.is_some() {
            return;
        }
        let Some(InputLayout::Wrapped(layout, _, chips)) = self.last_layout.as_ref() else {
            return;
        };
        let Ok(index) = layout.index_for_position(position) else {
            return;
        };
        let offset = chips.map(index, true);
        let range = chips
            .0
            .iter()
            .find(|(_, display)| display.contains(&index))
            .map(|(source, _)| source.clone())
            .or_else(|| {
                self.content
                    .split_word_bound_indices()
                    .find_map(|(start, word)| {
                        let range = start..start + word.len();
                        (range.contains(&offset) && !word.trim().is_empty()).then_some(range)
                    })
            });
        if let Some(range) = range {
            self.selected_range = self.edit_range(range);
            window.notify_text_selection_changed(&self.focus_handle);
            cx.notify();
        }
    }

    pub(crate) fn snapshot(&self) -> SelectionSnapshot {
        SelectionSnapshot {
            text: self.content.clone(),
            range: self.selected_range.clone(),
        }
    }

    pub(crate) fn restore(
        &mut self,
        state: SelectionSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.content = state.text;
        self.selected_range = state.range;
        self.marked_range = None;
        self.last_layout = None;
        if let InputMode::Multiline { reveal_edit, .. } = &mut self.mode {
            *reveal_edit = true;
        }
        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(Edited);
        cx.notify();
    }

    pub(crate) fn grouped(&mut self, change: impl FnOnce(&mut Self)) {
        self.grouped_edit = true;
        change(self);
        self.grouped_edit = false;
    }

    fn before_edit(&self, typing_end: Option<usize>, cx: &mut Context<Self>) {
        if self.inline && !self.masked && !self.grouped_edit && self.marked_range.is_none() {
            cx.emit(BeforeEdit {
                previous: self.snapshot(),
                typing_end,
            });
        }
    }

    pub(crate) fn set_looks(&mut self, looks: HashMap<String, Chip>, cx: &mut Context<Self>) {
        if self.looks != looks {
            self.looks = looks;
            cx.notify();
        }
    }

    pub fn reference_at(&self, position: gpui::Point<Pixels>) -> Option<String> {
        let InputLayout::Wrapped(layout, _, chips) = self.last_layout.as_ref()? else {
            return None;
        };
        let position = layout.index_for_position(position).ok()?;
        let (range, _) = chips
            .0
            .iter()
            .find(|(_, display)| display.contains(&position))?;
        crate::quote::chips(&self.content[range.clone()])
            .first()
            .map(|item| item.id.to_owned())
    }

    pub fn remove_reference(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.before_edit(None, cx);
        let mut text = self.text();
        let mut cursor = self.selected_range.start;
        let ranges: Vec<_> = crate::quote::chips(&text)
            .into_iter()
            .filter(|r| r.id == id)
            .map(|r| r.range)
            .collect();
        for range in ranges.into_iter().rev() {
            cursor -= cursor.min(range.end).saturating_sub(range.start);
            text.replace_range(range, "");
        }
        self.reset(&text, cx);
        self.selected_range = cursor..cursor;
        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(Edited);
    }

    fn edit_range(&self, mut range: Range<usize>) -> Range<usize> {
        if self.inline && matches!(self.mode, InputMode::Multiline { .. }) {
            for r in crate::quote::chips(&self.content) {
                if range.is_empty() && r.range.contains(&range.start) && range.start > r.range.start
                {
                    return r.range.end..r.range.end;
                }
                if range.start < r.range.end && range.end > r.range.start {
                    range.start = range.start.min(r.range.start);
                    range.end = range.end.max(r.range.end);
                }
            }
        }
        range
    }
    pub fn new(placeholder: &str, initial: &str, cx: &mut Context<Self>) -> Self {
        Self {
            grouped_edit: false,
            focus_handle: cx.focus_handle(),
            content: initial.to_owned().into(),
            placeholder: placeholder.to_owned().into(),
            selected_range: initial.len()..initial.len(),
            marked_range: None,
            last_layout: None,
            wraps: None,
            looks: HashMap::new(),
            mode: InputMode::SingleLine,
            inline: false,
            size: 16.,
            prose: false,
            masked: false,
        }
    }

    /// The keyboard corrects, capitalizes and suggests words.
    pub fn prose(mut self) -> Self {
        self.prose = true;
        self
    }

    /// A one-line field that shows and hands the system bullets in place of its text.
    pub fn masked(mut self) -> Self {
        self.masked = true;
        self
    }

    pub fn is_masked(&self) -> bool {
        self.masked
    }

    pub fn set_masked(&mut self, masked: bool, cx: &mut Context<Self>) {
        self.masked = masked;
        self.last_layout = None;
        cx.notify();
    }

    /// Where a place in the text lands in the line that is drawn for it.
    fn drawn(&self, offset: usize) -> usize {
        if self.masked {
            self.content[..offset].chars().count() * BULLET.len_utf8()
        } else {
            offset
        }
    }

    pub fn inline(mut self) -> Self {
        self.inline = true;
        self
    }
    pub fn sized(mut self, size: f32) -> Self {
        self.size = size;
        self
    }
    pub fn search(mut self) -> Self {
        self.mode = InputMode::Search;
        self
    }

    pub fn wrapping(mut self) -> Self {
        self.mode = InputMode::Wrapping;
        self
    }

    pub fn multiline(mut self, min_height: Pixels, max_height: Pixels) -> Self {
        self.mode = InputMode::Multiline {
            scroll: gpui::ScrollHandle::new(),
            last_scroll: None,
            reveal_edit: false,
            min_height,
            max_height,
        };
        self
    }

    /// The text needs more than the one line the composer row has room for.
    pub fn wraps(&self) -> bool {
        self.wraps.is_some()
    }

    pub fn text(&self) -> String {
        self.content.to_string()
    }

    pub fn unselected_utf16_len(&self) -> usize {
        self.content[..self.selected_range.start]
            .encode_utf16()
            .count()
            + self.content[self.selected_range.end..]
                .encode_utf16()
                .count()
    }

    pub fn set_placeholder(&mut self, value: &str, cx: &mut Context<Self>) {
        if self.placeholder.as_ref() != value {
            self.placeholder = value.to_owned().into();
            cx.notify();
        }
    }

    pub fn reset(&mut self, value: &str, cx: &mut Context<Self>) {
        self.content = value.to_owned().into();
        self.selected_range = value.len()..value.len();
        self.marked_range = None;
        self.last_layout = None;
        cx.notify();
    }

    /// Changes a part of the text while nobody types in the field.
    pub(crate) fn amend(&mut self, range: Range<usize>, value: &str, cx: &mut Context<Self>) {
        let moved = |at: usize| {
            if at >= range.end {
                at - range.len() + value.len()
            } else {
                at.min(range.start)
            }
        };
        self.selected_range = moved(self.selected_range.start)..moved(self.selected_range.end);
        self.splice(range, value);
        self.marked_range = None;
        self.last_layout = None;
        cx.notify();
    }

    pub fn newline(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.before_edit(None, cx);
        let start = self.selected_range.start;
        self.splice(self.selected_range.clone(), "\n");
        self.selected_range = start + 1..start + 1;
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(Edited);
        cx.notify();
    }

    pub fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_text("", window, cx);
    }

    pub fn set_text(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.replace_text_in_range(
            Some(0..self.content.encode_utf16().count()),
            value,
            window,
            cx,
        );
    }

    pub fn insert_dictation(
        &mut self,
        transcript: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.selected_range.clone();
        if let Some(text) = spaced_dictation(&self.content, &range, transcript) {
            self.replace_text_in_range(Some(self.range_to_utf16(&range)), &text, window, cx);
        }
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        window.request_virtual_keyboard();
        let offset = self.index_at(event.position).unwrap_or(self.content.len());
        self.selected_range = offset..offset;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn index_at(&self, position: gpui::Point<Pixels>) -> Option<usize> {
        if self.content.is_empty() {
            return Some(0);
        }
        Some(match self.last_layout.as_ref()? {
            InputLayout::SingleLine(line, bounds) => {
                let index = line.closest_index_for_x(position.x - bounds.left());
                if self.masked {
                    self.content
                        .char_indices()
                        .nth(index / BULLET.len_utf8())
                        .map_or(self.content.len(), |(at, _)| at)
                } else {
                    index
                }
            }
            InputLayout::Wrapped(layout, _, chips) => chips.map(
                layout
                    .index_for_position(position)
                    .unwrap_or_else(|index| index),
                true,
            ),
        })
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let (mut utf8, mut utf16) = (0, 0);
        for ch in self.content.chars() {
            if utf16 >= offset {
                break;
            }
            utf16 += ch.len_utf16();
            utf8 += ch.len_utf8();
        }
        utf8
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let (mut utf8, mut utf16) = (0, 0);
        for ch in self.content.chars() {
            if utf8 >= offset {
                break;
            }
            utf8 += ch.len_utf8();
            utf16 += ch.len_utf16();
        }
        utf16
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range.start)..self.offset_from_utf16(range.end)
    }

    fn splice(&mut self, range: Range<usize>, new_text: &str) {
        self.last_layout = None;
        if let InputMode::Multiline { reveal_edit, .. } = &mut self.mode {
            *reveal_edit = true;
        }
        self.content =
            (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..])
                .into();
    }

    fn on_scroll(
        &mut self,
        event: &gpui::ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let InputMode::Multiline {
            scroll,
            last_scroll,
            ..
        } = &mut self.mode
            && scroll.max_offset().y > Pixels::ZERO
            && event
                .delta
                .pixel_delta(window.line_height(), scroll.bounds().size)
                .y
                != Pixels::ZERO
        {
            // The inner scroll view consumed this drag. Keep the form stationary.
            cx.stop_propagation();
            *last_scroll = Some(cx.background_executor().now());
        }
    }

    fn paint_scroll_indicator(&mut self, window: &mut Window, cx: &App) {
        let InputMode::Multiline {
            scroll,
            last_scroll,
            ..
        } = &mut self.mode
        else {
            return;
        };
        let Some(last) = *last_scroll else { return };
        let elapsed = cx
            .background_executor()
            .now()
            .duration_since(last)
            .as_secs_f32();
        let overflow = scroll.max_offset().y;
        if elapsed >= 0.45 || overflow <= Pixels::ZERO {
            *last_scroll = None;
            return;
        }
        let viewport = scroll.bounds();
        let height = viewport.size.height;
        let track = (height - px(4.)).max(Pixels::ZERO);
        let thumb = (track * (height / (height + overflow)))
            .max(px(18.))
            .min(track);
        let progress = (-scroll.offset().y / overflow).clamp(0., 1.);
        let origin = point(
            viewport.right() + px(2.),
            viewport.top() + px(2.) + (track - thumb) * progress,
        );
        let opacity = 0.5 * ((0.45 - elapsed) / 0.3).min(1.);
        window.paint_quad(
            fill(
                Bounds::new(origin, size(px(3.), thumb)),
                hsla(0., 0., 1., opacity),
            )
            .corner_radii(px(1.5)),
        );
        window.request_animation_frame();
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        let actual = self.range_to_utf16(&range);
        actual_range.replace(actual.clone());
        if self.masked {
            return Some(BULLET.to_string().repeat(actual.len()));
        }
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: false,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_range = self.edit_range(self.range_from_utf16(&range_utf16));
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn text_input_configuration(
        &mut self,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> gpui::TextInputConfiguration {
        gpui::TextInputConfiguration {
            autocorrect: self.prose,
            autocapitalize: if self.prose {
                gpui::Autocapitalize::Sentences
            } else {
                gpui::Autocapitalize::None
            },
            // Text the keyboard predicts inside the field would count as typed.
            suggestions: false,
            ..Default::default()
        }
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range| self.range_from_utf16(range))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        let range = self.edit_range(range);
        // A pasted address or search term can include a trailing newline.
        let multiline = matches!(self.mode, InputMode::Multiline { .. });
        let submit = !multiline && matches!(new_text, "\n" | "\r" | "\r\n");
        let new_text = if multiline {
            new_text.replace("\r\n", "\n").replace('\r', "\n")
        } else {
            new_text.replace(['\n', '\r'], "")
        };
        let typed = range.is_empty()
            && range == self.selected_range
            && new_text.chars().count() == 1
            && new_text != "\n";
        self.before_edit(typed.then_some(range.start + new_text.len()), cx);
        self.splice(range.clone(), &new_text);
        let cursor = range.start + new_text.len();
        self.selected_range = cursor..cursor;
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
        cx.emit(Edited);
        if submit {
            cx.emit(Submit);
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range| self.range_from_utf16(range))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        let range = self.edit_range(range);
        self.before_edit(None, cx);
        self.splice(range.clone(), new_text);
        self.marked_range =
            (!new_text.is_empty()).then(|| range.start..range.start + new_text.len());
        let start_utf16 = self.offset_to_utf16(range.start);
        let length_utf16 = new_text.encode_utf16().count();
        self.selected_range = new_selected_range_utf16
            .map(|selected| {
                self.range_from_utf16(
                    &(start_utf16 + selected.start.min(length_utf16)
                        ..start_utf16 + selected.end.min(length_utf16)),
                )
            })
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
        cx.emit(Edited);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.range_from_utf16(&range_utf16);
        match self.last_layout.as_ref()? {
            InputLayout::SingleLine(line, _) => Some(Bounds::from_corners(
                point(
                    bounds.left() + line.x_for_index(self.drawn(range.start)),
                    bounds.top(),
                ),
                point(
                    bounds.left() + line.x_for_index(self.drawn(range.end)),
                    bounds.bottom(),
                ),
            )),
            InputLayout::Wrapped(layout, _, chips) => {
                let start = layout.position_for_index(chips.display(range.start))?;
                let end = layout.position_for_index(chips.display(range.end))?;
                // UIKit requests the first rectangle of a selection spanning several rows.
                let right = if start.y == end.y {
                    end.x
                } else {
                    layout.bounds().right()
                };
                Some(Bounds::from_corners(
                    start,
                    point(right, start.y + layout.line_height()),
                ))
            }
        }
    }

    fn character_index_for_point(
        &mut self,
        point: gpui::Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        if let InputLayout::SingleLine(_, bounds) = self.last_layout.as_ref()? {
            bounds.localize(&point)?;
        }
        Some(self.offset_to_utf16(self.index_at(point)?))
    }
}

struct TextElement {
    input: Entity<TextInput>,
}

struct Prepaint {
    line: ShapedLine,
    cursor: Option<PaintQuad>,
    scroll: Pixels,
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = Prepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Prepaint {
        let input = self.input.read(cx);
        let style = window.text_style();
        let (text, color) = if input.content.is_empty() {
            let hint = cx.try_global().map(|Hint(color)| rgb(*color).into());
            let color = if let Some(hint) = hint.filter(|_| input.inline) {
                hint
            } else if input.inline || matches!(input.mode, InputMode::Search) {
                style.color.opacity(0.48)
            } else {
                hsla(0., 0., 1., 0.35)
            };
            (input.placeholder.clone(), color)
        } else {
            (
                if input.masked {
                    BULLET
                        .to_string()
                        .repeat(input.content.chars().count())
                        .into()
                } else if input.content.contains('\n') {
                    // The single-line layout shares byte offsets with the original text and IME.
                    input.content.replace('\n', " ").into()
                } else {
                    input.content.clone()
                },
                style.color,
            )
        };
        let run = TextRun {
            len: text.len(),
            font: style.font(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = match input
            .marked_range
            .as_ref()
            .filter(|_| !input.content.is_empty())
            .map(|marked| input.drawn(marked.start)..input.drawn(marked.end))
        {
            Some(marked) => [
                TextRun {
                    len: marked.start,
                    ..run.clone()
                },
                TextRun {
                    len: marked.end - marked.start,
                    underline: Some(UnderlineStyle {
                        color: Some(color),
                        thickness: px(1.),
                        wavy: false,
                    }),
                    ..run.clone()
                },
                TextRun {
                    len: text.len() - marked.end,
                    ..run
                },
            ]
            .into_iter()
            .filter(|run| run.len > 0)
            .collect(),
            None => vec![run],
        };
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window
            .text_system()
            .shape_line(text, font_size, &runs, None);
        let cursor_x = line.x_for_index(input.drawn(input.selected_range.end));
        let scroll = (cursor_x - bounds.size.width + px(4.)).max(Pixels::ZERO);
        let cursor = Some(fill(
            Bounds::new(
                point(bounds.left() + cursor_x - scroll, bounds.top()),
                size(px(2.), bounds.size.height),
            ),
            rgb(0x6ea8ff),
        ));
        Prepaint {
            line,
            cursor,
            scroll,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        prepaint: &mut Prepaint,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );
        let origin = point(bounds.origin.x - prepaint.scroll, bounds.origin.y);
        prepaint
            .line
            .paint(
                origin,
                window.line_height(),
                gpui::TextAlign::Left,
                None,
                window,
                cx,
            )
            .ok();
        if focus_handle.is_focused(window)
            && let Some(cursor) = prepaint.cursor.take()
        {
            window.paint_quad(cursor);
        }
        self.input.update(cx, |input, _| {
            input.last_layout = (!input.content.is_empty()).then(|| {
                InputLayout::SingleLine(
                    Arc::clone(&prepaint.line),
                    Bounds {
                        origin,
                        size: bounds.size,
                    },
                )
            });
        });
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let field = div()
            .track_focus(&self.focus_handle)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .w_full()
            .flex()
            .overflow_hidden();
        if matches!(self.mode, InputMode::Search) {
            return field
                .h_full()
                .items_center()
                .text_size(px(17.))
                .child(TextElement { input: cx.entity() });
        }
        let field = if self.inline {
            field.text_size(px(self.size))
        } else {
            field
                .when(matches!(self.mode, InputMode::SingleLine), |f| {
                    f.px(px(12.))
                })
                .rounded_lg()
                .bg(rgb(0x1c1c1e))
                .text_color(rgb(0xf6f6f6))
                .border_1()
                .border_color(
                    if self.focus_handle.is_focused(window)
                        && !matches!(self.mode, InputMode::Multiline { .. })
                    {
                        rgb(0x6ea8ff)
                    } else {
                        rgb(0x1c1c1e)
                    },
                )
                .text_size(px(16.))
        };
        if matches!(self.mode, InputMode::SingleLine) {
            return field
                .h(px(44.))
                .items_center()
                .child(TextElement { input: cx.entity() });
        }

        let empty = self.content.is_empty();
        let mut chips = Chips::default();
        let mut marks = Vec::new();
        let font = window.text_style().font();
        let mut text = StyledText::new(if empty {
            self.placeholder.clone()
        } else if self.inline && crate::quote::may_hold_chips(&self.content) {
            let measure = |text: &str, size: f32| chip_text(text, size, 0, &font, window).width;
            let blank = measure("\u{a0}", CHIP_TEXT).max(px(1.));
            let fill = |width: Pixels| (width / blank).ceil() as usize;
            let ends = |chip: &Chip| {
                let detail = if chip.detail.is_empty() {
                    px(0.)
                } else {
                    measure(&format!(" {}", chip.detail), CHIP_DETAIL)
                };
                (px(CHIP_PAD + CHIP_TEXT * 1.25), px(CHIP_PAD) + detail)
            };
            let line = window.viewport_size().width - px(FIELD_SIDES);
            let blanks = |chip: Option<&Chip>| {
                chip.map(ends)
                    .map_or((1, 1), |(before, after)| (fill(before), fill(after)))
            };
            let shorten = |name: &str, chip: Option<&Chip>| {
                let (before, after) = chip.map(ends)?;
                let room = (line - before - after).max(px(CHIP_TEXT * 3.));
                cut_middle(name, |text| measure(text, CHIP_TEXT) <= room)
            };
            let (rendered, tokens, drawn) =
                Chips::project(&self.content, &self.looks, blanks, shorten);
            chips = tokens;
            marks = drawn;
            rendered.into()
        } else {
            self.content.clone()
        });
        let mut highlights: Vec<_> = chips
            .0
            .iter()
            .map(|(_, range)| {
                (
                    range.clone(),
                    match marks.iter().find(|mark| range.contains(&mark.label)) {
                        Some(mark) => gpui::HighlightStyle {
                            color: Some(rgb(mark.chip.color).into()),
                            font_weight: Some(crate::MEDIUM),
                            ..Default::default()
                        },
                        None => gpui::HighlightStyle {
                            background_color: Some(gpui::rgba(0x448aff38).into()),
                            ..Default::default()
                        },
                    },
                )
            })
            .collect();
        let collapsed = self.selected_range.is_empty();
        if self.inline && !collapsed && self.marked_range.is_none() {
            let selected =
                chips.display(self.selected_range.start)..chips.display(self.selected_range.end);
            highlights.retain(|(r, _)| r.end <= selected.start || r.start >= selected.end);
            highlights.push((
                selected,
                gpui::HighlightStyle {
                    background_color: Some(gpui::rgba(0x448aff77).into()),
                    ..Default::default()
                },
            ));
        }
        if let Some(marked) = &self.marked_range {
            highlights.push((
                chips.display(marked.start)..chips.display(marked.end),
                gpui::HighlightStyle {
                    underline: Some(UnderlineStyle {
                        thickness: px(1.),
                        color: None,
                        wavy: false,
                    }),
                    ..Default::default()
                },
            ));
        }
        if !highlights.is_empty() {
            highlights.sort_by_key(|h| h.0.start);
            text = text.with_highlights(highlights);
        }
        // Use the same measured rows for sizing, taps, the caret and UIKit's selection geometry.
        let layout = text.layout().clone();
        let input = cx.entity();
        let focus = self.focus_handle.clone();
        let cursor = chips.display(self.selected_range.end);
        let mut field = field
            .flex_col()
            .flex_none()
            .min_w_0()
            .whitespace_normal()
            .when(empty, |field| {
                if self.inline {
                    field.text_color(rgb(cx.try_global().map_or(0x888888, |Hint(color)| *color)))
                } else {
                    field.text_color(hsla(0., 0., 1., 0.35))
                }
            });
        let mut reveal = None;
        if let InputMode::Multiline {
            scroll,
            min_height,
            max_height,
            reveal_edit,
            ..
        } = &mut self.mode
        {
            // Dictation can edit a blurred field. Opening a long prompt should still start at the top.
            if std::mem::take(reveal_edit)
                || (focus.is_focused(window)
                    && !matches!(self.last_layout, Some(InputLayout::Wrapped(_, last, _)) if last == cursor))
            {
                reveal = Some(scroll.clone());
            }
            field = field
                .min_h(*min_height)
                .max_h(if self.inline {
                    let insets = window.insets();
                    let available = window.viewport_size().height
                        - insets.safe_area.top
                        - insets.safe_area.bottom.max(insets.ime.bottom);
                    // Reserve space for the header, composer padding and a tappable context row.
                    (*max_height).min((available - px(128.)).max(*min_height))
                } else {
                    *max_height
                })
                .pr(px(7.))
                .line_height(px(23.))
                .child(
                    div()
                        .id("multiline-scroll")
                        .min_h_0()
                        .overflow_y_scroll()
                        .restrict_scroll_to_axis()
                        .track_scroll(scroll)
                        .on_scroll(cx.listener(Self::on_scroll))
                        .when(empty && self.inline, |d| {
                            d.whitespace_nowrap().text_ellipsis()
                        })
                        .child(text),
                );
        } else {
            field = field.min_h(px(44.)).py(px(9.)).child(text);
        }
        let overlay = canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                window.handle_input(&focus, ElementInputHandler::new(bounds, input.clone()), cx);
                window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                    paint_chips(&marks, &layout, &font, window, cx);
                });
                if (focus.is_focused(window) || reveal.is_some())
                    && let Some(position) = layout.position_for_index(cursor)
                {
                    if let Some(scroll) = reveal {
                        let viewport = scroll.bounds();
                        let delta = position.y
                            - position.y.clamp(
                                viewport.top(),
                                (viewport.bottom() - layout.line_height()).max(viewport.top()),
                            );
                        if delta != Pixels::ZERO {
                            scroll.set_offset(scroll.offset() - point(px(0.), delta));
                            window.request_animation_frame();
                        }
                    }
                    if focus.is_focused(window) && collapsed {
                        window.paint_quad(fill(
                            Bounds::new(position, size(px(2.), layout.line_height())),
                            rgb(0x6ea8ff),
                        ));
                    }
                }
                let wraps = {
                    let previous = input.read(cx).wraps;
                    let end = layout.position_for_index(layout.len());
                    let start = layout.bounds().origin;
                    // The wide editor may fit on one line what the narrow row could not.
                    let row = previous.unwrap_or(layout.bounds().size.width);
                    end.filter(|end| !empty && (end.y > start.y + px(1.) || end.x - start.x > row))
                        .map(|_| row)
                };
                input.update(cx, |input, cx| {
                    if input.wraps != wraps {
                        input.wraps = wraps;
                        let this = cx.entity();
                        cx.defer(move |cx| this.update(cx, |_, cx| cx.notify()));
                    }
                    input.paint_scroll_indicator(window, cx);
                    input.last_layout = Some(InputLayout::Wrapped(layout, cursor, chips))
                });
            },
        );
        field.child(overlay.absolute().inset_0())
    }
}

/// The longest form of the text that fits with its middle left out, or none when all of it fits.
fn cut_middle(text: &str, fits: impl Fn(&str) -> bool) -> Option<String> {
    if text.len() <= 24 || fits(text) {
        return None;
    }
    let chars: Vec<char> = text.chars().collect();
    let cut = |keep: usize| -> String {
        let tail = keep / 2;
        let head = chars[..keep - tail].iter();
        let ellipsis = std::iter::once(&'…');
        head.chain(ellipsis)
            .chain(&chars[chars.len() - tail..])
            .collect()
    };
    let (mut low, mut high) = (0, chars.len() - 1);
    while low < high {
        let middle = (low + high).div_ceil(2);
        if fits(&cut(middle)) {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    Some(cut(low))
}

fn chip_text(text: &str, size: f32, color: u32, font: &gpui::Font, window: &Window) -> ShapedLine {
    let run = TextRun {
        len: text.len(),
        font: gpui::Font {
            weight: crate::MEDIUM,
            ..font.clone()
        },
        color: rgb(color).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(text.to_owned().into(), px(size), &[run], None)
}

fn paint_chips(
    marks: &[ChipMark],
    layout: &TextLayout,
    font: &gpui::Font,
    window: &mut Window,
    cx: &mut App,
) {
    let row = layout.line_height();
    for ChipMark {
        label,
        detail,
        chip,
    } in marks
    {
        if let Some(at) = layout.position_for_index(*label) {
            let bounds = Bounds::new(
                at + point(px(CHIP_TEXT * -1.25), (row - px(CHIP_TEXT)) / 2.),
                size(px(CHIP_TEXT), px(CHIP_TEXT)),
            );
            match &chip.icon {
                ChipIcon::Glyph(name, data) => {
                    window
                        .paint_svg(
                            bounds,
                            SharedString::from(format!("chip-{name}")),
                            Some(data),
                            gpui::TransformationMatrix::default(),
                            rgb(chip.color).into(),
                            cx,
                        )
                        .ok();
                }
                ChipIcon::Picture(image) => {
                    if let Some(image) = Arc::clone(image).use_render_image(window, cx) {
                        window
                            .paint_image(bounds, bounds, Default::default(), image, 0, false)
                            .ok();
                    }
                }
            }
        }
        if !chip.detail.is_empty()
            && let Some(at) = layout.position_for_index(*detail)
        {
            let text = format!(" {}", chip.detail);
            // Both sizes stand on one baseline.
            chip_text(&text, CHIP_DETAIL, chip.color, font, window)
                .paint(
                    at + point(px(0.), px((CHIP_TEXT - CHIP_DETAIL) * 0.36)),
                    row,
                    gpui::TextAlign::Left,
                    None,
                    window,
                    cx,
                )
                .ok();
        }
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// The transcript as it goes into `content` over `range`, with the spaces that set it apart.
pub fn spaced_dictation(content: &str, range: &Range<usize>, transcript: &str) -> Option<String> {
    let mut text = transcript.trim().to_owned();
    if text.is_empty() {
        return None;
    }
    if range.is_empty()
        && !matches!(
            crate::phone::language(),
            "zh" | "ja" | "cmn" | "yue" | "th" | "lo" | "km" | "my"
        )
    {
        let left = content[..range.start].chars().next_back();
        let right = content[range.end..].chars().next();
        if left.is_some_and(|c| c.is_alphanumeric() || ".!?,:;)]}'\"".contains(c))
            && right.is_none_or(char::is_whitespace)
        {
            text.insert(0, ' ');
        }
        if right.is_some_and(|c| c.is_alphanumeric() || "([{'\"".contains(c))
            && left.is_none_or(char::is_whitespace)
        {
            text.push(' ');
        }
    }
    Some(text)
}
