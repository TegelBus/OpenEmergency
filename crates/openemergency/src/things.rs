//! Everything lying and standing around on the map that is not a house or a
//! unit: wrecks, containers, rubble, trees. Cranes lift them, bulldozers
//! push them, chainsaws cut them, scripts remove them.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use glam::{Mat4, Vec2, Vec3};
use oe_assets::nav::Footprint;
use oe_assets::{ModelAsset, VehicleAsset, WorldAsset};
use oe_formats::e4m::Map;

use crate::fire::OBJECT_ID_BASE;
use crate::world_renderer::{DynamicModel, FrameScene, SkinnedModel};

/// `Flags` bits of object prototypes, found by comparing the prototypes that
/// have them (bushes and trees can be cut, wrecks can be lifted, …).
const FLAG_BITS: [(&str, u32); 8] = [
    ("OF_USABLE", 2),
    ("OF_BULLDOZABLE", 3),
    ("OF_TRANSPORTABLE", 4),
    ("OF_PULLABLE", 5),
    ("OF_CUTABLE", 9),
    ("OF_RECOVERABLE", 11),
    ("OF_FLOTSAM", 12),
    ("OF_CARRYABLE_BY_BULLDOZER", 15),
];

pub struct Thing {
    pub id: u32,
    pub prototype: String,
    pub flags: i32,
    /// Size of the model, around its origin.
    pub bounds: [f32; 6],
    pub transform: Mat4,
    /// The unit that carries it.
    pub on: Option<u32>,
    /// How far its door has been cut open, 0 to 1.
    pub cut: f32,
    /// How it is turned on whatever carries it.
    pub turned: Mat4,
    pub gone: bool,
    /// Taken out of sight by a script; it is still there.
    pub hidden: bool,
    /// Not where the map has it any more: drawn on its own.
    pub moved: bool,
    /// Shown or taken out of sight during the game.
    pub changed: bool,
    /// How full of air it is, for jump pads: 0 to 1.
    pub blown: f32,
    /// The way a gate moves, and since how many seconds.
    pub pose: Option<(&'static str, f32)>,
    /// A script set it in motion: the clock of `pose` runs by itself.
    playing: bool,
    models: Vec<(Arc<ModelAsset>, Mat4)>,
    instances: Range<usize>,
    /// What it blocks, where it stands now.
    pub blocks: Vec<Footprint>,
    pub script: crate::persons::ScriptState,
}

impl Thing {
    fn corners(&self, m: &Mat4) -> [Vec3; 8] {
        let b = self.bounds;
        std::array::from_fn(|i| {
            let pick = |bit: usize, a: usize| b[if i >> bit & 1 == 0 { a } else { a + 3 }];
            m.transform_point3(Vec3::new(pick(0, 0), pick(1, 1), pick(2, 2)))
        })
    }

    /// Lowest and highest corner of the box around it when placed with `m`.
    pub fn extent(&self, m: &Mat4) -> (Vec3, Vec3) {
        let c = self.corners(m);
        let low = c.iter().copied().fold(Vec3::MAX, Vec3::min);
        let high = c.iter().copied().fold(Vec3::MIN, Vec3::max);
        (low, high)
    }

    /// Would it touch `other` if it were placed with `m`?
    pub fn touches(&self, m: &Mat4, other: &Thing) -> bool {
        let (a, b) = (self.corners(m), other.corners(&other.transform));
        let sides = [
            m.x_axis,
            m.y_axis,
            other.transform.x_axis,
            other.transform.y_axis,
        ];
        let sides = sides.map(|s| Vec3::new(s.x, s.y, 0.0));
        // two boxes are apart if there is a direction in which they are
        std::iter::once(Vec3::Z).chain(sides).all(|d| {
            let reach = |c: &[Vec3; 8]| {
                let all = c.iter().map(|p| p.dot(d));
                all.fold((f32::MAX, f32::MIN), |r, x| (r.0.min(x), r.1.max(x)))
            };
            let (a, b) = (reach(&a), reach(&b));
            a.0 <= b.1 && b.0 <= a.1
        })
    }

    /// Height of its lowest point when placed with `m`.
    pub fn foot(&self, m: &Mat4) -> f32 {
        let points = self.models.iter().flat_map(|(model, local)| {
            let m = *m * *local;
            let all = model.surfaces.iter().flat_map(|s| &s.vertices);
            all.map(move |v| m.transform_point3(Vec3::new(v[0], v[1], v[2])).z)
        });
        let low = points.fold(f32::MAX, f32::min);
        if low < f32::MAX {
            low
        } else {
            self.extent(m).0.z
        }
    }

    pub fn center(&self) -> Vec3 {
        let (a, b) = self.extent(&self.transform);
        (a + b) * 0.5
    }

    /// A car that lies around: nobody can drive it.
    pub fn is_vehicle(&self) -> bool {
        self.prototype
            .to_lowercase()
            .contains("prototypes/vehicles/")
    }

    pub fn radius(&self) -> f32 {
        let b = self.bounds;
        Vec2::new(b[3] - b[0], b[4] - b[1]).length() * 0.5
    }

    /// Next to it on the side of `me`, `gap` away from its box.
    pub fn beside(&self, me: Vec2, gap: f32) -> Vec2 {
        let m = self.transform.inverse();
        let p = m.transform_point3(me.extend(self.transform.w_axis.z));
        let b = self.bounds;
        // trees are wide at the top only
        let k = if self.prototype.to_lowercase().contains("trees/") {
            0.1
        } else {
            1.0
        };
        let c = p.truncate().clamp(
            Vec2::new(b[0], b[1]) * k - gap,
            Vec2::new(b[3], b[4]) * k + gap,
        );
        self.transform.transform_point3(c.extend(0.0)).truncate()
    }

    pub fn is_jumppad(&self) -> bool {
        self.prototype.to_lowercase().contains("/jumppad")
    }

    pub fn has(&self, flag: &str) -> bool {
        let bit = FLAG_BITS.iter().find(|f| f.0 == flag);
        bit.is_some_and(|(_, b)| self.flags >> b & 1 != 0)
    }

    /// Turned like `turn`, with the middle of its top at `hook`.
    pub fn hanging(&self, hook: Vec3, turn: Mat4) -> Mat4 {
        let (a, b) = self.extent(&turn);
        let top = Vec3::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5, b.z);
        Mat4::from_translation(hook - top) * turn
    }

    /// Turned like `turn`, standing at `foot`.
    pub fn standing(&self, foot: Vec3, turn: Mat4) -> Mat4 {
        let (a, b) = self.extent(&turn);
        let low = Vec3::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5, a.z);
        Mat4::from_translation(foot - low) * turn
    }

    /// The way it is turned, without where it is.
    pub fn turn(&self) -> Mat4 {
        Mat4::from_mat3(glam::Mat3::from_mat4(self.transform))
    }

    /// How far along a ray, if the ray hits its box.
    fn hit(&self, origin: Vec3, dir: Vec3) -> Option<f32> {
        let m = self.transform.inverse();
        let (o, d) = (m.transform_point3(origin), m.transform_vector3(dir));
        let (mut near, mut far) = (0.0f32, f32::MAX);
        for i in 0..3 {
            let (lo, hi) = (self.bounds[i] - 5.0, self.bounds[i + 3] + 5.0);
            if d[i].abs() < 1e-6 {
                if o[i] < lo || o[i] > hi {
                    return None;
                }
                continue;
            }
            let (a, b) = ((lo - o[i]) / d[i], (hi - o[i]) / d[i]);
            near = near.max(a.min(b));
            far = far.min(a.max(b));
        }
        (near <= far).then_some(near)
    }
}

/// The parts of houses with a name get ids from here on.
pub const PIECE_ID_BASE: u32 = 1_800_000;

type Models = Vec<(Arc<ModelAsset>, Mat4)>;

/// These instances of the map, as seen from something with `back` as the
/// way back to its origin.
fn models_of(world: &WorldAsset, which: impl Iterator<Item = usize>, back: Mat4) -> Models {
    which
        .map(|n| {
            let i = &world.instances[n];
            let m = Mat4::from_cols_array(&i.transform);
            (world.models[i.model].clone(), back * m)
        })
        .collect()
}

/// Something of the map that stands where it was built.
fn solid(id: u32, prototype: &str, at: Mat4, instances: Range<usize>, models: Models) -> Thing {
    let (mut low, mut high) = (Vec3::MAX, Vec3::MIN);
    for (m, local) in &models {
        let b = m.bounds;
        for i in 0..8 {
            let pick = |bit: usize| b[bit + 3 * (i >> bit & 1)];
            let p = local.transform_point3(Vec3::new(pick(0), pick(1), pick(2)));
            low = low.min(p);
            high = high.max(p);
        }
    }
    if models.is_empty() {
        (low, high) = (Vec3::ZERO, Vec3::ZERO);
    }
    Thing {
        id,
        prototype: prototype.to_string(),
        flags: 0,
        bounds: [low.x, low.y, low.z, high.x, high.y, high.z],
        transform: at,
        on: None,
        cut: 0.0,
        turned: Mat4::IDENTITY,
        gone: false,
        hidden: false,
        moved: false,
        changed: false,
        blown: 1.0,
        pose: None,
        playing: false,
        models,
        instances,
        blocks: Vec::new(),
        script: Default::default(),
    }
}

#[derive(Default)]
pub struct Things {
    /// Objects whose special lights a script switched on.
    pub lit: std::collections::BTreeSet<u32>,
    pub list: Vec<Thing>,
    by_id: HashMap<u32, usize>,
    /// Instances of the map that are not where they were.
    hidden: Arc<HashSet<usize>>,
    /// The models of houses, by id, and which houses are out of sight.
    houses: HashMap<u32, Range<usize>>,
    unseen: HashSet<u32>,
    /// Changes for the route grids: what, and whether it is there now.
    pub changes: Vec<(Vec<Footprint>, bool)>,
    /// Pontoon bridges: which place of the map, and for how long already.
    pub bridges: Vec<(usize, f32)>,
    /// Those that were just finished.
    pub new_bridges: Vec<usize>,
    /// Which thing lies on whom, by name.
    pub pins: Vec<(u32, String)>,
}

impl Things {
    pub fn of(world: &WorldAsset) -> Things {
        let mut things = Things::default();
        for (i, o) in world.map.objects.iter().enumerate() {
            if let Some(who) = &o.pins {
                things.pins.push((OBJECT_ID_BASE + i as u32, who.clone()));
            }
        }
        for (object, models) in &world.buildings {
            let id = OBJECT_ID_BASE + *object as u32;
            things.houses.insert(id, models.clone());
        }
        for s in &world.scenery {
            let o = &world.map.objects[s.object];
            let at = Mat4::from_translation(Vec3::from(o.position))
                * Mat4::from_mat3(oe_assets::world::rotation_from_rows(&o.rotation));
            let back = at.inverse();
            let models = world.instances[s.instances.clone()]
                .iter()
                .map(|i| {
                    let m = Mat4::from_cols_array(&i.transform);
                    (world.models[i.model].clone(), back * m)
                })
                .collect();
            things.push(Thing {
                id: OBJECT_ID_BASE + s.object as u32,
                prototype: o.prototype.clone(),
                flags: s.flags,
                bounds: s.bounds,
                transform: at,
                on: None,
                cut: 0.0,
                turned: Mat4::IDENTITY,
                gone: false,
                hidden: false,
                moved: false,
                changed: false,
                blown: 1.0,
                pose: None,
                playing: false,
                models,
                instances: s.instances.clone(),
                blocks: s.blocks.clone(),
                script: Default::default(),
            });
        }
        for (n, p) in world.pieces.iter().enumerate() {
            let back = p.transform.inverse();
            things.push(solid(
                PIECE_ID_BASE + n as u32,
                &p.prototype,
                p.transform,
                p.instances.clone(),
                models_of(world, p.instances.clone(), back),
            ));
        }
        things
    }

    /// The name of who lies under it; empty for nobody.
    pub fn pinned_by(&self, id: i64) -> Option<&str> {
        let mut all = self.pins.iter();
        let who = all.find(|p| p.0 as i64 == id).map(|p| p.1.as_str());
        Some(who.unwrap_or(""))
    }

    /// Who is free since the last look: what lay on them is somewhere else.
    pub fn freed(&mut self, world: &WorldAsset) -> Vec<String> {
        const FAR: f32 = 100.0;
        let away = |things: &Things, id: u32| {
            let old = Vec3::from(world.map.objects[(id - OBJECT_ID_BASE) as usize].position);
            things.get(id as i64).is_some_and(|t| {
                let at = t.transform.w_axis.truncate();
                t.gone || t.hidden || t.on.is_some() || t.moved && at.distance(old) > FAR
            })
        };
        let (gone, left): (Vec<_>, Vec<_>) = std::mem::take(&mut self.pins)
            .into_iter()
            .partition(|p| away(self, p.0));
        self.pins = left;
        let still = |n: &str| self.pins.iter().any(|p| p.1.eq_ignore_ascii_case(n));
        let names = gone.into_iter().map(|p| p.1);
        names.filter(|n| !still(n)).collect()
    }

    /// A house of the map as if it were a thing that can move.
    pub fn house(&self, id: u32, world: &WorldAsset) -> Option<Thing> {
        let instances = self
            .houses
            .get(&id)
            .filter(|_| self.index(id as i64).is_none())?;
        let o = world
            .map
            .objects
            .get(id.checked_sub(OBJECT_ID_BASE)? as usize)?;
        let at = Mat4::from_translation(Vec3::from(o.position))
            * Mat4::from_mat3(oe_assets::world::rotation_from_rows(&o.rotation));
        let back = at.inverse();
        // parts that went their own way stay out of it
        let ours = instances.clone().filter(|n| !self.hidden.contains(n));
        let models = models_of(world, ours, back);
        let mut t = solid(id, &o.prototype, at, instances.clone(), models);
        t.hidden = self.unseen.contains(&id);
        Some(t)
    }

    /// A house comes loose from the ground.
    pub fn free_house(&mut self, id: u32, world: &WorldAsset) {
        if let Some(t) = self.house(id, world) {
            self.push(t);
        }
    }

    fn push(&mut self, t: Thing) {
        self.by_id.insert(t.id, self.list.len());
        self.list.push(t);
    }

    /// Something new, made by a script.
    pub fn add(&mut self, id: u32, asset: &VehicleAsset, at: Mat4) {
        let body = asset.parts.first();
        self.push(Thing {
            id,
            prototype: asset.prototype.clone(),
            flags: asset.flags,
            bounds: body.map_or([0.0; 6], |p| p.model.bounds),
            transform: at,
            on: None,
            cut: 0.0,
            turned: Mat4::IDENTITY,
            gone: false,
            hidden: false,
            moved: true,
            changed: false,
            blown: 1.0,
            pose: None,
            playing: false,
            models: asset
                .parts
                .iter()
                .map(|p| (p.model.clone(), p.local))
                .collect(),
            instances: 0..0,
            blocks: Vec::new(),
            script: Default::default(),
        });
    }

    fn index(&self, id: i64) -> Option<usize> {
        let i = *self.by_id.get(&u32::try_from(id).ok()?)?;
        (!self.list[i].gone).then_some(i)
    }

    pub fn get(&self, id: i64) -> Option<&Thing> {
        self.index(id).map(|i| &self.list[i])
    }

    pub fn get_mut(&mut self, id: i64) -> Option<&mut Thing> {
        self.index(id).map(|i| &mut self.list[i])
    }

    /// What vehicle or person `id` carries.
    pub fn carried(&self, id: u32) -> Option<&Thing> {
        self.list.iter().find(|t| t.on == Some(id) && !t.gone)
    }

    /// It leaves its place on the map.
    fn loosen(&mut self, i: usize) {
        let t = &mut self.list[i];
        if !t.moved {
            t.moved = true;
            Arc::make_mut(&mut self.hidden).extend(t.instances.clone());
        }
        if t.on.is_none() && !t.blocks.is_empty() {
            self.changes.push((t.blocks.clone(), false));
        }
    }

    /// `by` takes it along; `turned` is how it hangs or lies there.
    pub fn take(&mut self, id: i64, by: u32, turned: Mat4) {
        if let Some(i) = self.index(id) {
            self.loosen(i);
            self.list[i].on = Some(by);
            self.list[i].turned = turned;
        }
    }

    /// It stands at `at` now, on its own.
    pub fn put(&mut self, id: i64, at: Mat4) {
        let Some(i) = self.index(id) else {
            return;
        };
        self.loosen(i);
        let t = &mut self.list[i];
        // the footprints still are where it was last put down
        let blocks: Vec<Footprint> = match t.blocks.is_empty() {
            true => Vec::new(),
            false => vec![Footprint::from_bounds(t.bounds, &at)],
        };
        t.blocks = blocks;
        t.transform = at;
        t.on = None;
        if !t.blocks.is_empty() {
            self.changes.push((t.blocks.clone(), true));
        }
    }

    /// Out of sight and out of the way, or back again (`Hide`, `Show`).
    pub fn show(&mut self, id: i64, on: bool) {
        // with the parts that came loose
        let house = u32::try_from(id).ok().and_then(|i| self.houses.get(&i));
        if let Some(all) = house.cloned() {
            let parts = self.list.iter_mut().filter(|t| t.id >= PIECE_ID_BASE);
            for t in parts.filter(|t| t.moved && all.contains(&t.instances.start)) {
                t.hidden = !on;
            }
        }
        if let Some(i) = self.index(id) {
            let t = &mut self.list[i];
            if t.hidden != on {
                return;
            }
            t.hidden = !on;
            t.changed = true;
            if !t.moved {
                let all = Arc::make_mut(&mut self.hidden);
                for n in t.instances.clone() {
                    if on {
                        all.remove(&n);
                    } else {
                        all.insert(n);
                    }
                }
            }
            if t.on.is_none() && !t.blocks.is_empty() {
                self.changes.push((t.blocks.clone(), on));
            }
            return;
        }
        let Some(house) = u32::try_from(id)
            .ok()
            .filter(|i| self.houses.contains_key(i))
        else {
            return;
        };
        let all = Arc::make_mut(&mut self.hidden);
        for n in self.houses[&house].clone() {
            if on {
                all.remove(&n);
            } else {
                all.insert(n);
            }
        }
        if on {
            self.unseen.remove(&house);
        } else {
            self.unseen.insert(house);
        }
    }

    /// Models of the map that are no longer where they were.
    pub fn gone(&self) -> &Arc<HashSet<usize>> {
        &self.hidden
    }

    pub fn is_hidden(&self, id: i64) -> bool {
        self.get(id).is_some_and(|t| t.hidden)
            || u32::try_from(id).is_ok_and(|i| self.unseen.contains(&i))
    }

    /// It has fallen or slid to `at`; what it blocks stays as it is until
    /// it is put down.
    pub fn swing(&mut self, id: i64, at: Mat4) {
        if let Some(i) = self.index(id) {
            if !self.list[i].moved {
                self.loosen(i);
                self.list[i].blocks.clear();
            }
            self.list[i].transform = at;
        }
    }

    /// Show object `id` moving (`open` or `close`), or as the map has it.
    pub fn set_pose(&mut self, id: i64, pose: Option<(&'static str, f32)>) {
        let Some(i) = self.index(id) else {
            return;
        };
        let t = &mut self.list[i];
        if t.hidden || t.pose.is_none() && pose.is_none() {
            return;
        }
        let was = t.pose.is_some();
        t.pose = pose;
        if was != pose.is_some() && !t.moved {
            // drawn on its own while it moves
            let all = Arc::make_mut(&mut self.hidden);
            for n in t.instances.clone() {
                match pose.is_some() {
                    true => all.insert(n),
                    false => all.remove(&n),
                };
            }
        }
    }

    /// `SetAnimation` of a script; `None` and unknown ones stop it. A gate
    /// that opens is out of the way.
    pub fn play(&mut self, id: i64, name: Option<&str>) {
        let Some(i) = self.index(id) else {
            return;
        };
        let name = name.map(str::to_lowercase);
        let name = name.filter(|n| self.list[i].models.iter().any(|(m, _)| m.can(n)));
        let t = &mut self.list[i];
        let open = |n: &str| ["open", "opened"].contains(&n);
        let was = t.pose.is_some_and(|p| open(p.0));
        let now = name.as_deref().is_some_and(open);
        if was != now && !t.blocks.is_empty() {
            self.changes.push((t.blocks.clone(), !now));
        }
        t.playing = name.is_some();
        self.set_pose(id, name.map(|n| (crate::names::intern(&n), 0.0)));
    }

    /// The animation a script had it play, and whether that is over.
    pub fn plays(&self, id: i64) -> Option<(&'static str, bool)> {
        let t = self.get(id)?;
        let (name, time) = t.pose?;
        let model = t.models.iter().map(|m| &m.0).find(|m| m.can(name))?;
        let over = !model.way(name).0 && time >= model.length(name)?;
        Some((name, over))
    }

    pub fn advance(&mut self, dt: f32) {
        for t in self.list.iter_mut().filter(|t| t.playing) {
            if let Some(p) = &mut t.pose {
                p.1 += dt;
            }
        }
    }

    /// The shears bend its door open, `cut` from 0 to 1.
    pub fn cut_open(&mut self, id: i64, cut: f32) {
        let Some(t) = self.get_mut(id).filter(|t| t.is_vehicle()) else {
            return;
        };
        t.cut = cut;
        let name = crate::vdoors::SLICE;
        if let Some(long) = t.models.iter().find_map(|(m, _)| m.length(name)) {
            self.set_pose(id, Some((name, cut * long)));
        }
    }

    /// Don't draw these models of the map any more.
    pub fn hide(&mut self, instances: &[usize]) {
        Arc::make_mut(&mut self.hidden).extend(instances.iter().copied());
    }

    pub fn remove(&mut self, id: i64) {
        if let Some(i) = self.index(id) {
            self.loosen(i);
            self.list[i].on = None;
            self.list[i].gone = true;
        }
    }

    /// The nearest one under the mouse that somebody can do something with.
    pub fn pick(&self, origin: Vec3, dir: Vec3) -> Option<(f32, u32)> {
        let mask = FLAG_BITS.iter().fold(0, |m, f| m | 1 << f.1);
        self.list
            .iter()
            .filter(|t| !t.gone && !t.hidden)
            .filter(|t| t.flags & mask != 0 || !t.script.flags.is_empty() || t.is_jumppad())
            .filter_map(|t| Some((t.hit(origin, dir)?, t.id)))
            .min_by(|a, b| a.0.total_cmp(&b.0))
    }

    pub fn draw(&self, scene: &mut FrameScene) {
        scene.hidden = self.hidden.clone();
        for t in &self.list {
            if t.gone || t.hidden || !t.moved && t.pose.is_none() {
                continue;
            }
            let air = Mat4::from_scale(Vec3::new(1.0, 1.0, t.blown));
            for (model, local) in &t.models {
                let transform = t.transform * air * *local;
                let posed = t.pose.and_then(|(name, time)| {
                    let (again, speed) = model.way(name);
                    model.posed(name, time * speed * 1000.0, again)
                });
                match posed {
                    Some(surfaces) => scene.skinned.push(SkinnedModel {
                        model: model.clone(),
                        surfaces,
                        transform,
                    }),
                    None => scene.dynamic.push(DynamicModel {
                        model: model.clone(),
                        transform,
                    }),
                }
            }
        }
    }

    pub fn save(&self) -> Vec<SavedThing> {
        self.list
            .iter()
            .filter(|t| t.moved || t.changed || t.playing || t.cut > 0.0)
            .map(|t| SavedThing {
                id: t.id,
                prototype: (t.id < OBJECT_ID_BASE).then(|| t.prototype.clone()),
                transform: t.transform.to_cols_array(),
                turned: t.turned.to_cols_array(),
                on: t.on,
                gone: t.gone,
                flags: t.flags,
                moved: t.moved,
                hidden: t.hidden,
                blown: Some(t.blown),
                cut: t.cut,
                playing: t.pose.filter(|_| t.playing).map(|p| (p.0.into(), p.1)),
            })
            .collect()
    }

    /// As saved; what scripts made has to be there already.
    pub fn restore(&mut self, saved: &[SavedThing]) {
        for s in saved {
            let id = s.id as i64;
            let Some(t) = self.get_mut(id) else {
                continue;
            };
            t.flags = s.flags;
            t.blown = s.blown.unwrap_or(t.blown);
            self.show(id, !s.hidden);
            if let Some((name, time)) = &s.playing {
                self.play(id, Some(name));
                if let Some(p) = self.get_mut(id).and_then(|t| t.pose.as_mut()) {
                    p.1 = *time;
                }
            }
            if s.cut > 0.0 {
                self.cut_open(id, s.cut);
            }
            if !s.moved {
                continue;
            }
            if s.gone {
                self.remove(id);
            } else if let Some(by) = s.on {
                self.take(id, by, Mat4::from_cols_array(&s.turned));
                if let Some(t) = self.get_mut(id) {
                    t.transform = Mat4::from_cols_array(&s.transform);
                }
            } else {
                self.put(id, Mat4::from_cols_array(&s.transform));
            }
        }
    }
}

/// Something that is not where the map has it.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct SavedThing {
    pub id: u32,
    /// Made by a script: what it is.
    pub prototype: Option<String>,
    transform: [f32; 16],
    turned: [f32; 16],
    on: Option<u32>,
    gone: bool,
    flags: i32,
    #[serde(default = "yes")]
    moved: bool,
    #[serde(default)]
    hidden: bool,
    #[serde(default)]
    blown: Option<f32>,
    #[serde(default)]
    cut: f32,
    #[serde(default)]
    playing: Option<(String, f32)>,
}

fn yes() -> bool {
    true
}

/// The ground at `p` as a point.
pub fn ground(map: &Map, p: Vec2) -> Vec3 {
    p.extend(map.height_at(p.x, p.y))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn things() -> Things {
        let mut t = Things::default();
        t.push(Thing {
            id: OBJECT_ID_BASE,
            prototype: String::new(),
            flags: 1 << 11,
            bounds: [-100.0, -50.0, 0.0, 100.0, 50.0, 80.0],
            transform: Mat4::from_translation(Vec3::new(1000.0, 0.0, 0.0)),
            on: None,
            cut: 0.0,
            turned: Mat4::IDENTITY,
            gone: false,
            hidden: false,
            moved: false,
            changed: false,
            blown: 1.0,
            pose: None,
            playing: false,
            models: Vec::new(),
            instances: 4..6,
            blocks: vec![Footprint {
                center: Vec2::new(1000.0, 0.0),
                axis_x: Vec2::X,
                axis_y: Vec2::Y,
                half: Vec2::new(100.0, 50.0),
                span: (0.0, 80.0),
                ground: 0.0,
            }],
            script: Default::default(),
        });
        t
    }

    #[test]
    fn moving_a_thing_frees_its_place_and_blocks_the_new_one() {
        let mut t = things();
        let id = OBJECT_ID_BASE as i64;
        t.take(id, 7, Mat4::IDENTITY);
        assert_eq!(t.hidden.len(), 2);
        assert_eq!(t.changes.len(), 1);
        assert!(!t.changes[0].1);
        assert!(t.carried(7).is_some());
        let turn = Mat4::from_rotation_z(1.0);
        let at = t
            .get(id)
            .unwrap()
            .standing(Vec3::new(0.0, 500.0, 20.0), turn);
        t.put(id, at);
        assert_eq!(t.changes.len(), 2);
        assert!(t.changes[1].1);
        assert!(t.changes[1].0[0].center.distance(Vec2::new(0.0, 500.0)) < 1.0);
        assert!((t.get(id).unwrap().extent(&at).0.z - 20.0).abs() < 0.1);
        t.remove(id);
        assert!(t.get(id).is_none());
        assert_eq!(t.changes.len(), 3);
    }

    #[test]
    fn a_click_hits_the_box() {
        let t = things();
        let down = -Vec3::Z;
        assert!(t.pick(Vec3::new(1090.0, 40.0, 500.0), down).is_some());
        assert!(t.pick(Vec3::new(1090.0, 80.0, 500.0), down).is_none());
        let hang = t.list[0].hanging(Vec3::new(0.0, 0.0, 300.0), Mat4::IDENTITY);
        assert!((t.list[0].extent(&hang).1.z - 300.0).abs() < 0.1);
    }
}
