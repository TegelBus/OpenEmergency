//! Passers-by who say something when the player clicks on them. What they
//! can say comes with the map. (Part of `App`.)

use super::*;

/// What somebody said, and for how many more seconds it is there to read.
pub struct Said {
    pub who: u32,
    text: String,
    left: f32,
}

impl App {
    /// Somebody the player doesn't command has something to say.
    pub(super) fn speak(&mut self, id: u32) -> Option<String> {
        let p = self.persons.iter().find(|p| p.id == id)?;
        let well = p.role == 1 && !p.selectable && !p.is_down() && p.on_foot();
        if !well {
            return None;
        }
        let world = self.world.clone()?;
        let group = |name: &str| {
            let all = world.map.talks.iter();
            let mut all = all.filter(|t| t.0.eq_ignore_ascii_case(name) && !t.1.is_empty());
            all.next().map(|t| &t.1)
        };
        // their own, that of the mission at the moment, that of the map
        let usual = world.map.usual_talk.as_deref();
        let lines = p
            .talk
            .as_deref()
            .and_then(group)
            .or_else(|| group(&self.state.talk_group))
            .or_else(|| usual.and_then(group))?;
        let known: Vec<&String> = lines.iter().filter_map(|l| self.texts.get(l)).collect();
        let last = self.said.as_ref().map(|s| s.text.clone());
        let new = known.iter().filter(|t| Some(**t) != last.as_ref());
        let mut new: Vec<String> = new.map(|t| t.to_string()).collect();
        if new.is_empty() {
            new = known.iter().map(|t| t.to_string()).collect();
        }
        let n = (self.random() * new.len() as f32) as usize;
        let text = new.get(n)?.clone();
        self.said = Some(Said {
            who: id,
            left: 3.0 + text.len() as f32 / 18.0,
            text: text.clone(),
        });
        Some(text)
    }

    /// The words above the head of whoever spoke last.
    pub(super) fn speech(&mut self, ui: &egui::Ui, rect: Rect, dt: f32) {
        let Some(s) = &mut self.said else { return };
        s.left -= dt;
        let who = self.persons.iter().find(|p| p.id == s.who);
        let who = who.filter(|p| s.left > 0.0 && p.on_foot() && !p.is_down());
        let Some(p) = who else {
            self.said = None;
            return;
        };
        let head = p.transform.w_axis.truncate() + Vec3::Z * (p.asset.height + 30.0);
        let aspect = rect.width() / rect.height().max(1.0);
        let clip = self.camera.view_proj(aspect) * head.extend(1.0);
        if clip.w <= 0.0 {
            return;
        }
        let at = Vec2::new(clip.x / clip.w + 1.0, 1.0 - clip.y / clip.w) * 0.5;
        let at = rect.min + at * rect.size();
        let painter = ui.painter_at(rect);
        let dark = Color32::from_gray(25);
        let galley = painter.layout(s.text.clone(), FontId::proportional(14.0), dark, 260.0);
        let size = galley.size() + Vec2::new(18.0, 12.0);
        let bubble = Rect::from_min_size(at - Vec2::new(size.x * 0.5, size.y + 12.0), size);
        if !rect.contains(at) {
            return;
        }
        // never half outside the window
        let x = (rect.left() + 4.0 - bubble.left()).max(0.0)
            - (bubble.right() - rect.right() + 4.0).max(0.0);
        let bubble = bubble.translate(Vec2::new(x, (rect.top() + 4.0 - bubble.top()).max(0.0)));
        let paper = Color32::from_rgb(250, 249, 242);
        painter.rect_filled(bubble, 8.0, paper);
        let foot = bubble.bottom() - 1.0;
        let tip = vec![
            egui::pos2(at.x - 7.0, foot),
            egui::pos2(at.x + 7.0, foot),
            egui::pos2(at.x, foot + 12.0),
        ];
        painter.add(egui::Shape::convex_polygon(tip, paper, Stroke::NONE));
        painter.galley(bubble.min + Vec2::new(9.0, 6.0), galley, dark);
    }
}
