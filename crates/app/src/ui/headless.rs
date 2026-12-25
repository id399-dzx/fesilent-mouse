//! 不开窗口跑界面代码：按画出来的字找到位置点下去，看发出什么动作（只给测试用）。

use egui::{Event, Pos2, Rect, Vec2};

pub(super) struct Headless {
    ctx: egui::Context,
    size: Vec2,
    /// 上一帧画出来的字和它们的位置
    texts: Vec<(String, Rect)>,
}

impl Headless {
    pub(super) fn new(size: Vec2) -> Self {
        let ctx = egui::Context::default();
        let mut fonts = egui::FontDefinitions::default();
        let plain = fonts.families[&egui::FontFamily::Proportional].clone();
        for name in ["medium", "label", "semibold"] {
            let family = egui::FontFamily::Name(name.into());
            fonts.families.insert(family, plain.clone());
        }
        ctx.set_fonts(fonts);
        Self {
            ctx,
            size,
            texts: Vec::new(),
        }
    }

    pub(super) fn frame<R>(
        &mut self,
        events: Vec<Event>,
        mut draw: impl FnMut(&mut egui::Ui) -> R,
    ) -> R {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            events,
            ..Default::default()
        };
        let mut result = None;
        let output = self.ctx.run(input, |ctx| {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ctx, |ui| result = Some(draw(ui)));
        });
        self.texts = output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) => Some((
                    text.galley.job.text.clone(),
                    Rect::from_min_size(text.pos, text.galley.size()),
                )),
                _ => None,
            })
            .collect();
        result.unwrap_or_else(|| panic!("一帧也没画"))
    }

    /// 每一处写着这几个字的位置，按画的先后。
    pub(super) fn all(&self, text: &str) -> Vec<Rect> {
        let same = self.texts.iter().filter(|(t, _)| t == text);
        same.map(|(_, rect)| *rect).collect()
    }

    pub(super) fn shows(&self, text: &str) -> bool {
        !self.all(text).is_empty()
    }

    pub(super) fn find(&self, text: &str) -> Rect {
        self.all(text).first().copied().unwrap_or_else(|| {
            let drawn: Vec<&str> = self.texts.iter().map(|(t, _)| t.as_str()).collect();
            panic!("没画出「{text}」，画了：{drawn:?}")
        })
    }
}

/// 点一下要的三帧：移过去、按下、松开。
pub(super) fn click(pos: Pos2) -> [Vec<Event>; 3] {
    let button = |pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    [
        vec![Event::PointerMoved(pos)],
        vec![button(true)],
        vec![button(false)],
    ]
}

pub(super) fn key(key: egui::Key) -> Vec<Event> {
    vec![Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }]
}
