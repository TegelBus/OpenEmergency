//! What the scripts of a lesson put on screen: instructions, questions and
//! buttons that draw attention; and the rallying point. (Part of `App`.)

use super::*;

/// The colour that draws attention, coming and going.
fn glow(time: f64) -> Color32 {
    let k = ((time * 5.0).sin() * 0.5 + 0.5) as f32;
    Color32::from_rgb(255, 214, 60).gamma_multiply(0.25 + 0.75 * k)
}

impl App {
    /// Draw attention to `r` when a script asked for it.
    pub(super) fn attention(&self, ui: &egui::Ui, r: Rect, what: &str) {
        if self.state.lesson.blink.contains(what) {
            let c = glow(ui.input(|i| i.time));
            let edge = Stroke::new(3.0, c);
            let p = ui.painter();
            p.rect_stroke(r.expand(2.0), 5.0, edge, egui::StrokeKind::Outside);
            ui.ctx().request_repaint();
        }
    }

    /// The buttons of the bar a script points at.
    pub(super) fn attention_in_bar(
        &self,
        ui: &egui::Ui,
        d: &crate::hud::Dialog,
        place: crate::hud::Place,
        slots: &[String],
    ) {
        let lesson = &self.state.lesson;
        if lesson.blink.is_empty() {
            return;
        }
        let at = |id: &str| d.get(id).map(|e| place.rect(e.rect));
        for (id, what) in [
            ("btnFireDept", "fire"),
            ("btnPolice", "police"),
            ("btnAmbulance", "ambulance"),
            ("btnTHW", "tec"),
        ] {
            if let Some(r) = at(id) {
                self.attention(ui, r, what);
            }
        }
        for (n, key) in slots.iter().enumerate() {
            let what = match key.split_once(':') {
                Some(("unit", i)) => {
                    let u = i.parse().ok().and_then(|i: usize| self.catalog.get(i));
                    u.map_or(String::new(), |u| format!("unit:{}", u.id.to_lowercase()))
                }
                _ => key.to_lowercase(),
            };
            if let Some(r) = at(&format!("button{n}")) {
                self.attention(ui, r, &what);
                self.attention(ui, r, &what.replace("cmd:", "equ:"));
            }
        }
    }

    /// The instruction at the top and the question in the middle.
    pub(super) fn lesson_windows(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let lesson = &self.state.lesson;
        if let Some(id) = &lesson.instruction {
            let text = self.text(id);
            let painter = ui.painter();
            let font = FontId::proportional(18.0);
            let galley = painter.layout(text, font, Color32::WHITE, 480.0);
            let size = galley.size() + Vec2::new(28.0, 20.0);
            let at = rect.center_top() + Vec2::new(-size.x * 0.5, 52.0 + self.hud_top(rect));
            let panel = Rect::from_min_size(at, size);
            painter.rect_filled(panel, 8.0, PANEL);
            let edge = Stroke::new(1.5, Color32::from_rgb(255, 214, 60));
            painter.rect_stroke(panel, 8.0, edge, egui::StrokeKind::Inside);
            painter.galley(at + Vec2::new(14.0, 10.0), galley, Color32::WHITE);
        }
        let Some(id) = lesson.question.clone() else {
            return;
        };
        let question = self.text(&id);
        // `ID_TUTORIAL_QUESTION` goes with `ID_TUTORIAL_OK`
        let stem = id.rsplit_once('_').map_or(id.as_str(), |s| s.0);
        let word = |end: &str, ours: &str| {
            let own = self.texts.get(&format!("{stem}_{end}"));
            own.cloned().unwrap_or(ours.to_string())
        };
        let (yes, no) = (word("OK", "OK"), word("CANCEL", "Cancel"));
        let mut answer = None;
        egui::Area::new(egui::Id::unique("question"))
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ui.ctx(), |ui| {
                egui::Frame::new()
                    .fill(PANEL)
                    .corner_radius(8.0)
                    .inner_margin(24.0)
                    .show(ui, |ui| {
                        ui.set_max_width(420.0);
                        ui.label(RichText::new(question).size(20.0));
                        ui.add_space(14.0);
                        ui.horizontal(|ui| {
                            let b = |t: &str| {
                                let t = RichText::new(t).size(18.0);
                                egui::Button::new(t).min_size(Vec2::new(150.0, 38.0))
                            };
                            if ui.add(b(&yes)).clicked() {
                                answer = Some(true);
                            }
                            if ui.add(b(&no)).clicked() {
                                answer = Some(false);
                            }
                        });
                    });
            });
        if let Some(a) = answer {
            self.answer(a);
        }
    }

    pub(super) fn answer(&mut self, yes: bool) {
        self.state.lesson.question = None;
        self.state.lesson.answer = Some(yes);
    }

    /// The button that folds the list of goals in and out.
    pub(super) fn goals_button(&mut self, ui: &mut egui::Ui, rect: Rect, open: usize) {
        let at = Rect::from_min_size(
            rect.left_top() + Vec2::new(14.0, 24.0),
            Vec2::new(118.0, 26.0),
        );
        let modern = self.hud_top(rect) > 0.0;
        let r = ui.interact(at, ui.scope_id().with("goals"), egui::Sense::click());
        let fill = match r.hovered() {
            true => Color32::from_rgb(48, 56, 74),
            false if modern => crate::hud::theme::PANEL,
            false => PANEL,
        };
        let hidden = self.state.lesson.goals_hidden;
        let title = self.texts.get("ID_STATIC_OBJECTIVES");
        let title = title.map_or("Goals", |t| t.as_str());
        let text = format!("{} {title} ({open})", if hidden { "+" } else { "–" });
        let p = ui.painter();
        p.rect_filled(at, if modern { 8.0 } else { 5.0 }, fill);
        p.text(
            at.left_center() + Vec2::new(8.0, 0.0),
            Align2::LEFT_CENTER,
            text,
            FontId::proportional(14.0),
            Color32::WHITE,
        );
        self.attention(ui, at, "goals");
        let key = ui.input(|i| i.key_pressed(Key::O));
        if (r.clicked() || key) && !self.state.lesson.goals_locked {
            self.state.lesson.goals_hidden = !hidden;
        }
    }

    // ---- the rallying point -------------------------------------------------

    /// Where units go that are not sent to a place of their own: near where
    /// the player looks first.
    pub(super) fn rally(&self) -> Option<Vec3> {
        let world = self.world.as_ref()?;
        let to = self.home_view?.target;
        let to = world
            .nav_for(oe_assets::Mover::Land)
            .nearest_free(V2::new(to.x, to.y))?;
        Some(Vec3::new(to.x, to.y, world.map.height_at(to.x, to.y)))
    }

    /// Look at the rallying point, like the Home key does in the original.
    pub(super) fn look_home(&mut self) {
        let Some(home) = self.home_view else { return };
        self.camera = home;
        if self.run.is_some() && self.hears("OnJumpToEntryPoint") {
            self.mission_call(Vec3::ZERO, "OnJumpToEntryPoint", Vec::new());
        }
    }

    /// May a unit be sent here? A script can have a say in it.
    pub(super) fn may_send(&mut self, to: Vec3) -> bool {
        if self.run.is_none() || !self.hears("OnCheckSendToTarget") {
            return true;
        }
        let at = script_host::vec3_value(to);
        let r = self.mission_call(Vec3::ZERO, "OnCheckSendToTarget", vec![at]);
        r.is_none_or(|v| v.truthy())
    }
}
