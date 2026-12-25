//! Pontoon bridges: the THW truck lays one at a place the map has for it.
//! (Part of `App`.)

use super::*;
use crate::world_renderer::DynamicModel;
use glam::{Mat3, Mat4};

/// Length of one pontoon, cm.
const PONTOON: f32 = 213.0;
/// The truck stands this close to the end of the bridge it lays, cm.
const REACH: f32 = 1200.0;
/// Seconds between two pontoons.
const EACH: f32 = 1.2;

/// Seconds it takes to lay the bridge at `site`.
pub fn time_to_lay(site: &oe_formats::e4m::BridgeSite) -> f32 {
    3.0 + site.half[0] * 2.0 / PONTOON * EACH
}

/// Where the truck stands to lay a bridge: on the road at the end that it
/// can get to, the nearest one if it can get to both.
pub fn place_of_truck(
    world: &WorldAsset,
    site: &oe_formats::e4m::BridgeSite,
    from: V2,
) -> Option<V2> {
    let ends = site.ends().map(|e| {
        let e = V2::from(e);
        let out = (e - V2::new(site.position[0], site.position[1])).normalize_or_zero();
        let spot = world.nav.nearest_to(from, e + out * 250.0);
        spot.map(|s| (e.distance(s), s))
    });
    let near = |e: &(f32, V2)| e.0 < REACH;
    let best = ends.iter().flatten().filter(|e| near(e));
    best.min_by(|a, b| a.1.distance(from).total_cmp(&b.1.distance(from)))
        // neither: then as close as it gets
        .or_else(|| ends.iter().flatten().min_by(|a, b| a.0.total_cmp(&b.0)))
        .map(|e| e.1)
}

impl App {
    /// The truck at work; false when the bridge is there.
    pub(super) fn lay_bridge(&mut self, vi: usize, site: usize, dt: f32) -> bool {
        let Some(place) = self
            .world
            .as_ref()
            .and_then(|w| w.map.bridge_sites.get(site).cloned())
        else {
            return false;
        };
        let begun = self.things.bridges.iter().any(|b| b.0 == site);
        let at = self.vehicles[vi].position;
        let far = |e: [f32; 2]| V2::from(e).distance(at) > REACH + 300.0;
        if !begun && place.ends().into_iter().all(far) {
            self.toast("The bridge can't be laid from here");
            return false;
        }
        let v = &mut self.vehicles[vi];
        if v.boat_gone && !begun {
            // it had only one
            return false;
        }
        v.boat_gone = true;
        v.installed = true;
        let needed = time_to_lay(&place);
        let all = &mut self.things.bridges;
        let at = all.iter().position(|b| b.0 == site).unwrap_or_else(|| {
            all.push((site, 0.0));
            all.len() - 1
        });
        let time = &mut all[at].1;
        let before = *time;
        *time += dt;
        if before < needed && *time >= needed {
            self.things.new_bridges.push(site);
        }
        self.things.bridges[at].1 < needed
    }

    pub(super) fn draw_bridges(&mut self, scene: &mut FrameScene) {
        let Some(world) = self.world.clone() else {
            return;
        };
        self.show_bridge_sites(&world, scene);
        if self.things.bridges.is_empty() {
            return;
        }
        let truck = self.vehicles.iter().find(|v| v.bridge_layer());
        let folder = truck
            .and_then(|v| v.asset.prototype.rsplit_once('/'))
            .map_or("mod:Prototypes/Vehicles/TEC", |p| p.0)
            .to_string();
        let Some(model) = self.model_of_prototype(&format!("{folder}/fgrb_ponton_super.e4p"))
        else {
            return;
        };
        for (site, time) in &self.things.bridges {
            let Some(place) = world.map.bridge_sites.get(*site) else {
                continue;
            };
            let along = V2::from(place.along());
            let middle = V2::new(place.position[0], place.position[1]);
            let n = (place.half[0] * 2.0 / PONTOON).ceil().max(1.0);
            let step = place.half[0] * 2.0 / n;
            for k in 0..n as usize {
                if k as f32 * EACH > *time {
                    break;
                }
                let at = middle + along * ((k as f32 + 0.5) * step - place.half[0]);
                let h = |d: f32| {
                    let p = at + along * d;
                    place.surface(&world.map, p.x, p.y)
                };
                let (a, b) = (h(-step * 0.5), h(step * 0.5));
                let x = Vec3::new(along.x * step, along.y * step, b - a).normalize();
                let y = Vec3::Z.cross(x).normalize();
                let turn = Mat3::from_cols(x, y, x.cross(y));
                let top = model.bounds[5];
                let to = Vec3::new(at.x, at.y, (a + b) * 0.5 - top);
                scene.dynamic.push(DynamicModel {
                    model: model.clone(),
                    transform: Mat4::from_translation(to) * Mat4::from_mat3(turn),
                });
            }
        }
    }

    /// Whoever has the truck selected sees where a bridge can go.
    fn show_bridge_sites(&self, world: &WorldAsset, scene: &mut FrameScene) {
        let truck = |v: &Vehicle| Some(v.id) == self.selected && v.bridge_layer() && !v.boat_gone;
        if !self.vehicles.iter().any(truck) {
            return;
        }
        for (i, site) in world.map.bridge_sites.iter().enumerate() {
            if self.things.bridges.iter().any(|b| b.0 == i) {
                continue;
            }
            let along = V2::from(site.along());
            let middle = V2::new(site.position[0], site.position[1]);
            let (l, w) = (along * site.half[0], along.perp() * site.half[1]);
            let corner = |p: V2| Vec3::new(p.x, p.y, site.surface(&world.map, p.x, p.y) + 12.0);
            for (from, to) in [
                (-l - w, l - w),
                (l - w, l + w),
                (l + w, -l + w),
                (-l + w, -l - w),
            ] {
                let points = (0..=12)
                    .map(|k| corner(middle + from.lerp(to, k as f32 / 12.0)))
                    .collect();
                scene.ribbons.push(crate::world_renderer::Ribbon {
                    points,
                    width: 14.0,
                    color: [0.35, 0.95, 0.45],
                });
            }
        }
    }
}
