//! The game's films: the scene before a mission, the intro, and the
//! supervisor who talks to the player over the radio. (Part of `App`.)

use super::*;
use crate::audio::Audio;
use oe_formats::mpeg;

/// A film that plays, with its sound.
pub struct Player {
    film: mpeg::Film,
    sound: Option<rodio::Sink>,
    texture: Option<egui::TextureHandle>,
    time: f32,
    /// Pictures decoded so far.
    pictures: usize,
    looped: bool,
    pub ended: bool,
}

impl Player {
    pub fn open(
        vfs: &Vfs,
        audio: &mut Audio,
        path: &str,
        looped: bool,
        silent: bool,
    ) -> Option<Player> {
        let streams = mpeg::demux(&vfs.read(path).ok()?);
        let film = mpeg::Film::new(streams.video);
        if film.is_none() {
            eprintln!("film: {path} can't be shown");
        }
        let film = film?;
        println!("film: {path}, {} by {}", film.width, film.height);
        let sound = (!silent && !streams.audio.is_empty())
            .then(|| audio.film(streams.audio.into()))
            .flatten();
        Some(Player {
            film,
            sound,
            texture: None,
            time: 0.0,
            pictures: 0,
            looped,
            ended: false,
        })
    }

    /// Go on to the picture that belongs to this moment, if it is a new one.
    fn advance(&mut self, dt: f32, volume: f32) -> Option<mpeg::Picture> {
        if let Some(s) = &self.sound {
            s.set_volume(volume);
            if dt > 0.0 {
                s.play();
            } else {
                s.pause();
            }
        }
        if self.ended {
            return None;
        }
        self.time += dt;
        let wanted = (self.time * self.film.rate) as usize + 1;
        // a slow computer leaves some out, but never gets stuck in it
        if wanted > self.pictures + 10 {
            self.time = (self.pictures + 9) as f32 / self.film.rate;
        }
        let wanted = wanted.min(self.pictures + 10);
        while self.pictures + 1 < wanted {
            self.film.skip_picture();
            self.pictures += 1;
        }
        if self.pictures >= wanted {
            return None;
        }
        let picture = self.film.next_picture();
        if picture.is_none() {
            if self.looped && self.pictures > 0 {
                self.film.rewind();
                (self.time, self.pictures) = (0.0, 0);
            } else {
                self.ended = true;
            }
            return None;
        }
        self.pictures += 1;
        picture
    }

    pub fn step(&mut self, ctx: &egui::Context, dt: f32, volume: f32) {
        let Some(p) = self.advance(dt, volume) else {
            return;
        };
        let image = egui::ColorImage::from_rgba_unmultiplied([p.width, p.height], &p.rgba);
        match &mut self.texture {
            Some(t) => t.set(image, egui::TextureOptions::LINEAR),
            t => *t = Some(ctx.load_texture("film", image, egui::TextureOptions::LINEAR)),
        }
    }

    /// The sound may go on for a moment after the last picture.
    fn is_over(&self) -> bool {
        self.ended && self.sound.as_ref().is_none_or(|s| s.empty())
    }

    fn draw(&self, painter: &egui::Painter, rect: Rect, tint: Color32) {
        if let Some(t) = &self.texture {
            let all = Rect::from_min_max(Pos2::ZERO, egui::pos2(1.0, 1.0));
            painter.image(t.id(), rect, all, tint);
        }
    }
}

/// Something the supervisor has to say.
pub struct Comment {
    text: String,
    clip: Option<String>,
}

#[derive(Default)]
pub struct Supervisor {
    waiting: VecDeque<Comment>,
    /// What is said now, its film, and how long the text stays.
    now: Option<(Comment, Option<Player>, f32)>,
    /// (test) everything said since the last look.
    log: Vec<String>,
}

impl Supervisor {
    pub fn speaks(&self) -> bool {
        self.now.is_some() || !self.waiting.is_empty()
    }

    pub fn silence(&mut self) {
        self.waiting.clear();
        self.now = None;
    }

    /// (test) what was said since the last time.
    pub fn heard(&mut self) -> Vec<String> {
        std::mem::take(&mut self.log)
    }
}

/// Seconds it takes to read a text.
fn reading_time(text: &str) -> f32 {
    2.5 + text.len() as f32 / 16.0
}

impl App {
    /// The film in which the supervisor says this.
    pub(super) fn clip_of(&self, id: &str) -> Option<String> {
        if id.is_empty() || id.contains([' ', '/', '\n']) {
            return None;
        }
        let vfs = self.vfs.as_ref()?;
        // mods also have them outside of the languages
        let mut all = ["", "lang/en/", "lang/de/", "lang/fr/"].iter();
        let path = |l| format!("{l}supervisor/{}.mpg", id.to_lowercase());
        all.find_map(|l| Some(path(l)).filter(|p| vfs.exists(p)))
    }

    /// The supervisor says something, after what is being said already.
    pub(super) fn comment(&mut self, id: &str, text: String) {
        if self.borrowed_seat {
            self.seat_comments.push((id.to_string(), text));
            return;
        }
        for s in &mut self.seats {
            s.comments.push((id.to_string(), text.clone()));
        }
        self.net_note_comment(id, &text);
        let clip = self.clip_of(id);
        let same = |c: &Comment| c.text == text;
        let now = self.supervisor.now.as_ref().is_some_and(|n| same(&n.0));
        if now || self.supervisor.waiting.iter().any(same) {
            return;
        }
        if self.screenshot.is_some() {
            self.supervisor.log.push(text.clone());
        }
        self.supervisor.waiting.push_back(Comment { text, clip });
    }

    pub(super) fn supervisor_step(&mut self, dt: f32) {
        if self.supervisor.now.is_none() {
            let Some(c) = self.supervisor.waiting.pop_front() else {
                return;
            };
            let vfs = self.vfs.clone();
            let film = c.clip.as_ref().zip(vfs).and_then(|(path, vfs)| {
                let mut p = Player::open(&vfs, &mut self.audio, path, false, false)?;
                // the first picture at once
                p.step(&self.ctx, 0.001, 0.0);
                Some(p)
            });
            let time = reading_time(&c.text);
            self.supervisor.now = Some((c, film, time));
        }
        let volume = self.audio.volume;
        if let Some((_, film, left)) = &mut self.supervisor.now {
            *left -= dt;
            let over = match film {
                Some(f) => {
                    f.step(&self.ctx, dt, volume);
                    f.is_over()
                }
                None => *left <= 0.0,
            };
            if over {
                self.supervisor.now = None;
            }
        }
    }

    /// The supervisor at the top right, with the text below.
    pub(super) fn supervisor_window(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let Some((c, film, _)) = &self.supervisor.now else {
            return;
        };
        let wide = (rect.width() * 0.2).clamp(200.0, 320.0);
        let picture = match film {
            Some(_) => Vec2::new(wide, wide * 0.75),
            None => Vec2::ZERO,
        };
        let painter = ui.painter();
        let text = painter.layout(
            c.text.clone(),
            FontId::proportional(14.0),
            Color32::WHITE,
            wide,
        );
        let gap = if film.is_some() { 6.0 } else { 0.0 };
        let size = Vec2::new(wide, picture.y + gap + text.size().y) + Vec2::splat(16.0);
        // the tasks of a round are in that corner too
        let beside = match self.round.is_some() && !self.round_waits() {
            true => 300.0,
            false => 0.0,
        };
        let corner = rect.right_top() + Vec2::new(-12.0 - beside - size.x, 34.0);
        let panel = Rect::from_min_size(corner, size);
        painter.rect_filled(panel, 8.0, PANEL);
        let inner = panel.shrink(8.0);
        if let Some(f) = film {
            let at = Rect::from_min_size(inner.min, picture);
            f.draw(painter, at, Color32::WHITE);
        }
        let below = inner.min + Vec2::new(0.0, picture.y + gap);
        painter.galley(below, text, Color32::WHITE);
        let r = ui.interact(
            panel,
            ui.scope_id().with("supervisor"),
            egui::Sense::click(),
        );
        if r.on_hover_text("Click to go on").clicked() {
            self.supervisor.now = None;
        }
    }

    // ---- films on something in the world -------------------------------------

    /// Show `film` where the world has this texture; without a film the last
    /// picture stays.
    pub(super) fn film_on(&mut self, texture: &str, film: &str, looped: bool) {
        self.projection = None;
        let Some(vfs) = self.vfs.clone() else { return };
        if film.is_empty() {
            return;
        }
        if let Some(p) = Player::open(&vfs, &mut self.audio, film, looped, false) {
            let name = texture.rsplit(['/', '\\', ':']).next().unwrap_or(texture);
            self.projection = Some((name.to_lowercase(), p));
        }
    }

    pub(super) fn projection_step(&mut self, dt: f32) {
        let volume = self.audio.volume;
        let Some((name, film)) = &mut self.projection else {
            return;
        };
        if let Some(p) = film.advance(dt, volume) {
            self.projected = Some((name.clone(), Arc::new(p)));
        }
    }

    // ---- films over the whole screen ----------------------------------------

    pub(super) fn show_film(&mut self, path: &str) {
        let Some(vfs) = self.vfs.clone() else { return };
        self.scene = Player::open(&vfs, &mut self.audio, path, false, false);
    }

    /// Draw the film that covers everything; false when there is none.
    pub(super) fn scene_screen(&mut self, ui: &mut egui::Ui) -> bool {
        let volume = self.audio.volume;
        let Some(film) = &mut self.scene else {
            return false;
        };
        let rect = ui.max_rect();
        let ctx = ui.ctx().clone();
        let (dt, stop) = ui.input(|i| {
            let key = [Key::Escape, Key::Space, Key::Enter];
            let stop = i.pointer.any_click() || key.iter().any(|k| i.key_pressed(*k));
            (i.stable_dt.min(0.2), stop)
        });
        film.step(&ctx, dt, volume);
        let (w, h) = (film.film.width as f32, film.film.height as f32);
        let scale = (rect.width() / w).min(rect.height() / h);
        let painter = ui.painter();
        painter.rect_filled(rect, 0.0, Color32::BLACK);
        let at = Rect::from_center_size(rect.center(), Vec2::new(w, h) * scale);
        film.draw(painter, at, Color32::WHITE);
        painter.text(
            rect.right_bottom() - Vec2::new(16.0, 12.0),
            Align2::RIGHT_BOTTOM,
            "Click to skip",
            FontId::proportional(13.0),
            Color32::from_gray(120),
        );
        let ready = film.pictures > 0;
        if film.is_over() || (stop && ready) {
            self.scene = None;
        }
        ctx.request_repaint();
        true
    }

    /// The game's own moving background of the menu.
    pub(super) fn menu_film(&mut self, ui: &egui::Ui, rect: Rect) {
        if self.backdrop.is_none() {
            let vfs = self.vfs.clone();
            let film = vfs.and_then(|vfs| {
                let path = "Video/video_background.mpg";
                vfs.exists(path)
                    .then(|| Player::open(&vfs, &mut self.audio, path, true, true))?
            });
            self.backdrop = Some(film);
        }
        if let Some(Some(film)) = &mut self.backdrop {
            let dt = ui.input(|i| i.unstable_dt.min(0.2));
            film.step(ui.ctx(), dt, 0.0);
            // fill the window, whatever falls outside is cut off
            let scale = (rect.width() / 4.0).max(rect.height() / 3.0);
            let at = Rect::from_center_size(rect.center(), Vec2::new(4.0, 3.0) * scale);
            film.draw(&ui.painter_at(rect), at, Color32::from_gray(110));
            let next = std::time::Duration::from_millis(30);
            ui.ctx().request_repaint_after(next);
        }
    }
}
