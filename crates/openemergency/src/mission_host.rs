//! The part of the script interface that missions use: timers, counters,
//! cut scenes, triggers, fires, falling objects. (Part of `ScriptWorld`.)

use super::*;
use crate::mission::{self, Level, View, FIRE_ID_BASE, PATH_ID_BASE, TRIGGER_ID_BASE};
use crate::persons;

fn text(args: &[Value], i: usize) -> String {
    args.get(i).map(|v| v.as_str()).unwrap_or_default()
}

fn float(args: &[Value], i: usize) -> f32 {
    args.get(i).map_or(0.0, |v| v.as_float()) as f32
}

fn int(args: &[Value], i: usize) -> i64 {
    args.get(i).map_or(0, |v| v.as_int())
}

fn id_at(args: &[Value], i: usize) -> i64 {
    args.get(i).map_or(-1, |v| v.handle_id())
}

/// Yes unless the script says no.
fn yes(args: &[Value], i: usize) -> bool {
    args.get(i).is_none_or(|v| v.truthy())
}

fn vec3(v: &Value) -> Option<Vec3> {
    match v {
        Value::Vec3(a) => Some(Vec3::new(a[0] as f32, a[1] as f32, a[2] as f32)),
        _ => None,
    }
}

/// Is `p` above this outline, and not higher than `height`?
pub fn within(points: &[[f32; 3]], height: f32, p: Vec3) -> bool {
    if !crate::audio::inside(points, p.truncate()) {
        return false;
    }
    let low = points.iter().map(|q| q[2]).fold(f32::MAX, f32::min);
    let high = points.iter().map(|q| q[2]).fold(f32::MIN, f32::max);
    p.z > low - 60.0 && p.z < high + height.max(100.0) + 60.0
}

impl ScriptWorld<'_> {
    /// `Mission::`, `Camera::`, `Weather::` … functions of missions.
    pub(super) fn mission_static(
        &mut self,
        scope: &str,
        name: &str,
        args: &mut [Value],
    ) -> Option<Value> {
        Some(match (scope, name) {
            ("Mission", "StartSingleTimer") => {
                self.mission
                    .start_timer(&text(args, 0), float(args, 1), false);
                Value::Void
            }
            ("Mission", "StartIntervalTimer") => {
                self.mission
                    .start_timer(&text(args, 0), float(args, 1), true);
                Value::Void
            }
            ("Mission", "StopTimer") => {
                self.mission.stop_timer(&text(args, 0));
                Value::Void
            }
            ("Mission", "TimerIsStarted") => {
                Value::Bool(self.mission.timer(&text(args, 0)).is_some())
            }
            ("Mission", "PauseTimer" | "ResumeTimer") => {
                if let Some(t) = self.mission.timer(&text(args, 0)) {
                    t.paused = name == "PauseTimer";
                }
                Value::Void
            }
            ("Mission", "GetCounter") => Value::Int(self.counter(&text(args, 0))),
            ("Mission", "IncCounter") => {
                let n = args.get(1).map_or(1, |v| v.as_int());
                self.mission.add(&text(args, 0), n);
                Value::Void
            }
            ("Mission", "SetCounter") => {
                self.mission.set(&text(args, 0), int(args, 1));
                Value::Void
            }
            ("Mission", "AllObjectivesAccomplished") => {
                Value::Bool(self.objectives.iter().all(|o| o.1))
            }
            ("Mission", "IsObjectiveAccomplished") => {
                let t = text(args, 0);
                // one that was never set stands for nothing left to do:
                // scripts would praise the player over and over
                Value::Bool(!self.objectives.iter().any(|o| o.0 == t && !o.1))
            }
            ("Mission", "AddObjective") => {
                let t = text(args, 0);
                if args.len() > 2 {
                    self.mission.praise.insert(t.clone(), text(args, 2));
                }
                if !self.objectives.iter().any(|o| o.0 == t) {
                    self.objectives.push((t, false));
                }
                Value::Void
            }
            ("Mission", "SetObjectiveAccomplished") => {
                let t = text(args, 0);
                let done = yes(args, 1);
                if let Some(o) = self.objectives.iter_mut().find(|o| o.0 == t) {
                    if done && !o.1 {
                        if let Some(p) = self.mission.praise.get(&t) {
                            self.requests.messages.push(p.clone());
                        }
                    }
                    o.1 = done;
                }
                Value::Void
            }
            ("Mission", "StartCutScene") => {
                if !self.mission.cut_scene {
                    self.mission.cut_scene = true;
                    self.mission.before = Some(*self.view);
                }
                Value::Void
            }
            ("Mission", "EndCutScene") => {
                self.mission.cut_scene = false;
                self.mission.bars = false;
                self.mission.pursuit = Default::default();
                let from = self.mission.view.unwrap_or(*self.view);
                match self.mission.before.take() {
                    // the player goes on from here, unless the script says so
                    Some(to) if !args.is_empty() && yes(args, 0) => {
                        let takes = args.get(1).map_or(1.5, |v| v.as_float()) as f32;
                        self.mission.fly(from, to, takes);
                    }
                    _ => {
                        self.mission.view = None;
                        self.mission.flight = None;
                    }
                }
                Value::Void
            }
            ("Mission", "IsCutSceneRunning") => Value::Bool(self.mission.cut_scene),
            ("Mission", "ShowBlackBars" | "HideBlackBars" | "CloseBlackBars") => {
                self.mission.bars = name == "ShowBlackBars";
                Value::Void
            }
            ("Mission", "PlayComment") => {
                self.requests.comments.push(text(args, 0));
                Value::Void
            }
            ("Mission", "GetDefaultCommentForEfficiency") => {
                let e = float(args, 0);
                // from excellent down to a narrow escape
                let n = 1 + ((1.0 - e.clamp(0.0, 1.0)) * 5.0) as i32;
                Value::str(&format!("SUPERV_RES{:02}A", n.min(5)))
            }
            ("Mission", "IsDefaultLogicPositive") => Value::Bool(
                ["injured persons", "contaminated persons", "drowning"]
                    .iter()
                    .all(|c| self.counter(c) == 0),
            ),
            ("Mission", "StartCountDown") => {
                self.mission.count_down = Some(float(args, 0));
                Value::Void
            }
            ("Mission", "StopCountDown") => {
                self.mission.count_down = None;
                Value::Void
            }
            ("Mission", "SetCountDownColor") => Value::Void,

            ("Camera", "StartTransition") => {
                let to = match args.first() {
                    // a place saved in the map
                    Some(Value::Str(n)) => {
                        let mut all = self.world.map.cameras.iter();
                        let to = all.find(|c| c.0.eq_ignore_ascii_case(n))?;
                        Some((View::from(to.1), float(args, 1)))
                    }
                    Some(v) => vec3(v).map(|eye| {
                        let v = View {
                            eye,
                            yaw: float(args, 1),
                            pitch: float(args, 2),
                        };
                        (v, float(args, 4))
                    }),
                    _ => None,
                };
                if let Some((to, takes)) = to {
                    let from = self.mission.view.unwrap_or(*self.view);
                    self.mission.fly(from, to, takes);
                }
                Value::Void
            }
            ("Camera", "SetCameraToLocation") => {
                let n = text(args, 0);
                let mut all = self.world.map.cameras.iter();
                if let Some(c) = all.find(|c| c.0.eq_ignore_ascii_case(&n)) {
                    let from = self.mission.view.unwrap_or(*self.view);
                    self.mission.fly(from, c.1.into(), 0.01);
                }
                Value::Void
            }
            ("Camera", "LookAtPoint") => {
                let from = self.mission.view.unwrap_or(*self.view);
                if let Some(p) = args.first().and_then(vec3) {
                    let d = p - from.eye;
                    let to = View {
                        eye: from.eye,
                        yaw: d.y.atan2(d.x).to_degrees(),
                        pitch: (-d.z).atan2(d.truncate().length()).to_degrees(),
                    };
                    self.mission.fly(from, to, float(args, 3).max(0.5));
                }
                Value::Void
            }
            ("Camera", "Get") => vec3_value(self.mission.view.unwrap_or(*self.view).eye),
            ("Camera", "GetRotation") => {
                let v = self.mission.view.unwrap_or(*self.view);
                for (a, x) in args.iter_mut().zip([v.yaw, v.pitch, 0.0]) {
                    *a = Value::Float(x as f64);
                }
                Value::Void
            }
            ("Camera", "GetDirection") => {
                let d = self.mission.view.unwrap_or(*self.view).direction();
                for (a, x) in args.iter_mut().zip(d.to_array()) {
                    *a = Value::Float(x as f64);
                }
                Value::Void
            }
            ("Camera", "GetTransition") => {
                let n = text(args, 0);
                let mut all = self.world.map.cameras.iter();
                let c = all.find(|c| c.0.eq_ignore_ascii_case(&n));
                if let (Some(c), true) = (c, args.len() >= 5) {
                    let v = View::from(c.1);
                    args[1] = vec3_value(v.eye);
                    args[2] = Value::Float(v.yaw as f64);
                    args[3] = Value::Float(v.pitch as f64);
                    args[4] = Value::Float(0.0);
                }
                Value::Bool(c.is_some())
            }
            ("Camera", "FollowTarget") => {
                let goal = self.mission.flight.take().map(|f| f.goal());
                self.mission.pursuit = mission::Pursuit {
                    goal,
                    follow: Some(id_at(args, 0)),
                    ..Default::default()
                };
                Value::Void
            }
            ("Camera", "LookAtTarget") => {
                self.mission.pursuit.look = Some(id_at(args, 0));
                Value::Void
            }
            ("Camera", "Rotate") => {
                // so many degrees, and how fast
                self.mission.pursuit.turn = float(args, 0);
                self.mission.pursuit.speed = float(args, 3);
                Value::Void
            }
            ("Camera", "StopFollow") => {
                self.mission.pursuit = Default::default();
                Value::Void
            }
            ("Camera", "StartCamShake") => {
                let takes = float(args, 0).max(0.1);
                self.mission.shake = Some(mission::Shake {
                    left: takes,
                    takes,
                    strength: float(args, 1),
                });
                Value::Void
            }
            ("Camera", "SetShakingEnabled") => {
                if !yes(args, 0) {
                    self.mission.shake = None;
                }
                Value::Void
            }

            ("Weather", "SetFogColor") => {
                let c = self.mission.weather.fog_color.get_or_insert([128.0; 3]);
                if let Some(c) = c.get_mut(int(args, 0).max(0) as usize) {
                    *c = float(args, 1);
                }
                Value::Void
            }
            ("Weather", "SetFlashNow") => {
                self.mission.strike = true;
                Value::Void
            }
            ("Weather", n) => {
                let w = &mut self.mission.weather;
                let kinds: [(&str, &mut Level); 5] = [
                    ("Rain", &mut w.rain),
                    ("Snow", &mut w.snow),
                    ("Fog", &mut w.fog),
                    ("Flash", &mut w.flash),
                    ("Storm", &mut w.storm),
                ];
                let (_, level) = kinds.into_iter().find(|k| n.contains(k.0))?;
                match n {
                    n if n.starts_with("Get") => Value::Float(level.amount as f64),
                    n if n.ends_with("Visible") => {
                        level.visible = yes(args, 0);
                        Value::Void
                    }
                    n if n.ends_with("Intensity") => {
                        level.amount = float(args, 0);
                        Value::Void
                    }
                    _ => return None,
                }
            }

            ("Game", "ExistsCarWithEnclosedPerson") => {
                Value::Bool(self.persons.iter().any(|p| p.trapped_in.is_some()))
            }
            ("Camera", "EnableEntryPoint") => Value::Void,
            ("Game", "ActivateTrigger") => {
                self.mission.quiet.remove(&text(args, 0).to_lowercase());
                Value::Void
            }
            ("Game", "DeactivateTrigger") => {
                self.mission.quiet.insert(text(args, 0).to_lowercase());
                Value::Void
            }
            ("Game", "CollectObstaclesOnTrigger" | "CollectObstaclesOnVirtualObject") => {
                let mask = args.get(2).map_or(!0, |v| v.as_int());
                let found = self.inside(&text(args, 0), mask, name.ends_with("Trigger"));
                if let Some(Value::List(_, items)) = args.get(1) {
                    let found = found.into_iter().map(|id| self.typed(id)).collect();
                    *items.borrow_mut() = found;
                }
                Value::Void
            }
            ("Game", "IsInTrigger" | "IsSquadInTrigger" | "IsCivilianInTrigger") => {
                // the name and the object come in either order
                let n = args.iter().find_map(|a| match a {
                    Value::Str(s) => Some(s.to_string()),
                    _ => None,
                })?;
                // a place, or something that stands there?
                let one = args.iter().find_map(|a| match a {
                    Value::Handle { id, .. } => Some(*id),
                    _ => None,
                });
                let at = match one {
                    Some(id) if name == "IsInTrigger" => {
                        Some(self.position_of(id).unwrap_or(Vec3::INFINITY))
                    }
                    _ => args.iter().find_map(vec3),
                };
                if let Some(at) = at {
                    let mut all = self.world.map.triggers.iter();
                    return Some(Value::Bool(all.any(|t| {
                        t.name.eq_ignore_ascii_case(&n)
                            && crate::audio::inside(&t.points, at.truncate())
                    })));
                }
                let role = match name {
                    "IsSquadInTrigger" => Some(2),
                    "IsCivilianInTrigger" => Some(1),
                    _ => None,
                };
                // only persons, or only vehicles
                let kinds = args.iter().find_map(|a| match a {
                    Value::Int(k) => Some(*k),
                    _ => None,
                });
                let found = self.inside(&n, kinds.unwrap_or(!0), true);
                let any = found.iter().any(|id| {
                    one.is_none_or(|o| o == *id)
                        && role.is_none_or(|r| match self.find(*id) {
                            Ent::Person(i) => self.persons[i].role == r,
                            Ent::Vehicle(i) => r == 2 && self.vehicles[i].is_squad(),
                            _ => false,
                        })
                });
                Value::Bool(any)
            }
            // glowing posts around the place; the trigger itself is enough
            ("Game", "CreateAreaLightsAroundTrigger") => {
                self.area_lights(&text(args, 0), &text(args, 1), float(args, 2));
                Value::Void
            }
            ("Game", "GetTime") => {
                let t = self.mission.clock;
                let parts = [t / 3600.0, t / 60.0 % 60.0, t % 60.0];
                for (a, x) in args.iter_mut().zip(parts) {
                    *a = Value::Int(x as i64);
                }
                Value::Float((t / 3600.0) as f64)
            }
            ("Game", "SetTimeSpeed") => {
                self.mission.clock_speed = Some(float(args, 0));
                Value::Void
            }
            ("Game", "SetGameSpeed") => {
                let k = float(args, 0);
                self.mission.game_speed = (k != 1.0).then_some(k.clamp(0.1, 4.0));
                Value::Void
            }
            ("Game", "PlayEmitter") => {
                if let Some(at) = args.get(1).and_then(vec3) {
                    self.requests.effects.push((text(args, 0), at));
                }
                Value::Void
            }
            ("Game", "SetDefaultMessageGroup") => {
                self.mission.talk_group = text(args, 0);
                Value::Void
            }
            ("Game", "GetNumInjuredPersonNotOnTransport") => {
                let hurt = |p: &&Person| p.health.injured && !p.health.dead() && !p.patient;
                Value::Int(self.persons.iter().filter(hurt).count() as i64)
            }
            ("Game", "GetNrObjectsWithFlagSet") => {
                let flag = int(args, 0);
                let mut ids: Vec<u32> = self.dummies.iter().map(|d| d.id).collect();
                ids.extend(self.persons.iter().map(|p| p.id));
                ids.extend(self.vehicles.iter().map(|v| v.id));
                ids.extend(self.things.list.iter().filter(|t| !t.gone).map(|t| t.id));
                ids.sort_unstable();
                ids.dedup();
                let n = ids.into_iter().filter(|id| self.has_flag(*id as i64, flag));
                Value::Int(n.count() as i64)
            }
            ("Game", "HasNamePrefix") => {
                let (n, p) = (text(args, 0).to_lowercase(), text(args, 1).to_lowercase());
                Value::Bool(n.starts_with(&p))
            }
            ("Game", "RemoveGameObject") => {
                self.requests.remove.push(id_at(args, 0));
                Value::Void
            }
            ("Game", "GetGameString") => {
                let t = (self.lookup)(&text(args, 0));
                if let Some(a) = args.get_mut(1) {
                    *a = Value::str(&t);
                }
                Value::str(&t)
            }
            ("", "snprintf" | "sprintf") => {
                let from = if name == "snprintf" { 2 } else { 1 };
                let t = format_printf(args.get(from..).unwrap_or(&[]));
                args[0] = Value::str(&t);
                Value::Int(t.len() as i64)
            }
            ("Game", "GetLastTickDuration") => Value::Float(1.0 / 30.0),
            ("System", "GetTickCount") => Value::Int((self.mission.time * 1000.0) as i64),
            ("Math", "VectorLen") => {
                let v = Vec3::new(float(args, 0), float(args, 1), float(args, 2));
                let v = args.first().and_then(vec3).unwrap_or(v);
                Value::Float(v.length() as f64)
            }
            ("Game", "GetGameObjects" | "GetActors") if args.is_empty() => {
                Value::list("GameObjectList", self.everything())
            }
            // all of one kind: `GetGameObjects(TYPE_PERSON)`
            ("Game", "GetGameObjects") if matches!(args[0], Value::Int(_)) => {
                let what = int(args, 0);
                let mut all = self.everything();
                all.retain(|v| {
                    let t = match self.find(v.handle_id()) {
                        Ent::Person(_) => "TYPE_PERSON",
                        Ent::Vehicle(_) => "TYPE_VEHICLE",
                        _ => "TYPE_OBJECT",
                    };
                    self.consts.get(t) == Some(what)
                });
                Value::list("GameObjectList", all)
            }
            ("Game", "GetActors") if matches!(args[0], Value::Int(_)) => {
                Value::list("ActorList", self.of_kind(int(args, 0)))
            }
            ("Game", "GetFirefighters" | "GetDoctors" | "GetParamedics") => {
                let types: &[&str] = match name {
                    "GetFirefighters" => &["PT_FIREFIGHTER_NORMAL", "PT_FIREFIGHTER_MASK"],
                    "GetDoctors" => &["PT_DOCTOR"],
                    _ => &["PT_PARAMEDIC"],
                };
                let types: Vec<_> = types.iter().map(|t| self.consts.get(t)).collect();
                let hit = (0..self.persons.len())
                    .filter(|&i| {
                        let t = self.person_type(i);
                        types.contains(&Some(t))
                    })
                    .collect::<Vec<_>>();
                let ids = hit.into_iter().map(|i| self.persons[i].id as i64);
                Value::list(
                    "PersonList",
                    ids.map(|id| Value::handle("Person", id)).collect(),
                )
            }
            ("Game", "GetNumSelectedGameObjects") => Value::Int(self.selected.len() as i64),
            ("Game", "IsFreeplay") => Value::Bool(!self.mission.running),
            ("Game", "CloseHelpTextWindow") => {
                self.requests.help.push(String::new());
                Value::Void
            }
            (
                "Game",
                "EnableUpdateMissionOnPause"
                | "SetNavigatorCounter"
                | "ActivateLiquid"
                | "DeactivateLiquid",
            ) => Value::Void,
            ("Game", "ActivateWaitingPoint" | "DeactivateWaitingPoint") => {
                let point = text(args, 0).to_lowercase();
                self.mission.points.insert(point, name.starts_with('A'));
                Value::Void
            }
            ("Game", "StopAmbientSound") => {
                self.requests.quiet_zones.push((text(args, 0), 0.0));
                Value::Void
            }
            ("Game", "SetAmbientSoundVolumeByName") => {
                self.requests
                    .quiet_zones
                    .push((text(args, 0), float(args, 1)));
                Value::Void
            }
            ("Audio", "PlaySoundtrack") => {
                self.requests.music = Some(text(args, 0));
                Value::Void
            }
            ("Audio", "SetMusicLevel") => {
                self.requests.music_level = Some(float(args, 0));
                Value::Void
            }
            ("Audio", "SetVolume" | "UpdatePos") => Value::Void,

            ("Mission", "IsCommentPlaying") => Value::Bool(self.mission.opened.comment),
            ("Game", "EnableMultiSelection") => {
                self.mission.lesson.one_at_a_time = !yes(args, 0);
                Value::Void
            }
            ("Camera", n) if n.starts_with("DisableCamera") || n.starts_with("EnableCamera") => {
                self.mission.lesson.hold_camera(n);
                Value::Void
            }
            // the lessons of the first missions look at what is open
            ("ScriptInterface", "IsFireDepartmentWindowOpen") => {
                let open = self.mission.opened.menu.as_deref();
                Value::Bool(open.is_some_and(|m| m.to_lowercase().contains("fire")))
            }
            ("ScriptInterface", "IsAmbulanceWindowOpen") => {
                let open = self.mission.opened.menu.as_deref();
                Value::Bool(open.is_some_and(|m| m.to_lowercase().contains("ambulance")))
            }
            (
                "ScriptInterface",
                "IsFireDepartmentVehicleSelected" | "IsAmbulanceVehicleSelected",
            ) => {
                let v = self.mission.opened.placing.as_deref();
                Value::Bool(v.is_some_and(|v| v.eq_ignore_ascii_case(&text(args, 0))))
            }
            ("ScriptInterface", "IsCurrentCommand") => {
                let c = self.mission.opened.command.as_deref();
                Value::Bool(c.is_some_and(|c| c.eq_ignore_ascii_case(&text(args, 0))))
            }
            ("ScriptInterface", "GetNumVehicleCrewMembersAdded") => {
                Value::Int(self.mission.opened.crew)
            }
            ("ScriptInterface", "IsEquipmentMenuOpen") => {
                Value::Bool(self.mission.opened.equipment)
            }
            ("ScriptInterface", "GetOrderTargetMode") => {
                Value::Bool(self.mission.opened.placing.is_some())
            }
            ("ScriptInterface", "IsObjectivesWindowOpen") => {
                Value::Bool(!self.mission.lesson.goals_hidden)
            }
            ("ScriptInterface", "NoticeIsHidden") => {
                Value::Bool(self.mission.lesson.question.is_none())
            }
            ("ScriptInterface", "DidUserHitOK") => {
                Value::Bool(self.mission.lesson.answer == Some(true))
            }
            (
                "ScriptInterface",
                "IsTutorialMessageOpen" | "IsMessageTickerOpen" | "IsNoticeOpen",
            ) => Value::Bool(self.mission.opened.comment),
            ("ScriptInterface", "CloseAllVehicleBrowsers") => {
                self.requests.close_menu = true;
                Value::Void
            }
            ("ScriptInterface", "ShowTutorialMessage" | "ShowBriefing") => {
                self.requests.comments.push(text(args, 0));
                Value::Void
            }
            // it is not known what else there is: nothing the game needs
            ("ScriptInterface", n) => {
                let on = yes(args, 1);
                // `true` and `false` are 1 and 0 here
                let first = match args.first() {
                    Some(Value::Bool(b)) => (*b as i32).to_string(),
                    Some(Value::Int(i)) => i.to_string(),
                    _ => text(args, 0),
                };
                if n == "ShowTutorialInstruction" {
                    // the number of its sound comes back
                    self.mission.lesson.command(n, &first, on);
                    return Some(Value::Int(-1));
                }
                let known = ["Enable", "Disable", "Hide", "Show", "Close", "Open", "Set"];
                if self.mission.lesson.command(n, &first, on).is_none()
                    && !known.iter().any(|k| n.starts_with(k))
                    && !n.starts_with("Unlock")
                {
                    return None;
                }
                Value::Void
            }
            ("Game", "SetMapBoundsBlockCamera") => {
                self.mission.lesson.past_borders = !yes(args, 0);
                Value::Void
            }
            ("Game", "SetObjectsSelectable") => {
                self.mission.lesson.hands_off = !yes(args, 0);
                Value::Void
            }
            ("Game", "ScheduleMissionStart") => {
                self.requests.mission = args.first().map(|v| v.as_int());
                Value::Void
            }
            ("Audio", "PlayTextureVideo") => {
                let film = (text(args, 0), text(args, 1), yes(args, 2));
                self.requests.texture_film = Some(film);
                Value::Void
            }
            ("Audio", "StopTextureVideo") => {
                self.requests.texture_film = Some((text(args, 0), String::new(), false));
                Value::Void
            }
            ("Audio", "PlayVideo") => {
                self.requests.film = Some(text(args, 0));
                Value::Void
            }
            _ => return None,
        })
    }

    /// `PathList x("name")`, `VehicleList x(VT_…, VT_…)` and so on.
    pub(super) fn mission_list(&mut self, ty: &str, args: &[Value]) -> Option<Value> {
        let first = args.first()?;
        if let Value::Int(k) = first {
            if ty == "VehicleList" {
                let types: Vec<i64> = args.iter().map(|a| a.as_int()).collect();
                let all = self.vehicles.iter();
                let hit = all.filter(|v| types.contains(&(v.asset.task_type as i64)));
                let ids = hit.map(|v| Value::handle("Vehicle", v.id as i64));
                return Some(Value::list(ty, ids.collect()));
            }
            if ty == "PersonList" {
                // `PersonList x(ROLE_CIVILIAN)`
                let hit = self.persons.iter().filter(|p| i64::from(p.role) == *k);
                let ids = hit.map(|p| Value::handle("Person", p.id as i64));
                return Some(Value::list(ty, ids.collect()));
            }
            return Some(Value::list(ty, self.of_kind(*k)));
        }
        let Value::Str(n) = first else { return None };
        let n = n.to_string();
        let items = match ty {
            "PathList" => {
                let all = self.world.map.paths.iter().enumerate();
                all.filter(|(_, p)| p.name.eq_ignore_ascii_case(&n))
                    .map(|(i, _)| Value::handle("Path", PATH_ID_BASE + i as i64))
                    .collect()
            }
            "FireObjectList" => {
                let all = self.fires.points.iter().enumerate();
                all.filter(|(_, p)| p.name.eq_ignore_ascii_case(&n))
                    .map(|(i, _)| Value::handle("FireObject", FIRE_ID_BASE + i as i64))
                    .collect()
            }
            _ => {
                let mut items = self.named(&n, false, ty == "ActorList");
                let only = match ty {
                    "PersonList" => "Person",
                    "VehicleList" => "Vehicle",
                    _ => "",
                };
                items.retain(|v| {
                    only.is_empty()
                        || matches!(v, Value::Handle { class, .. } if &**class == only)
                        || (only == "Vehicle" && self.is_wreck(v.handle_id()))
                });
                items
            }
        };
        Some(Value::list(ty, items))
    }

    /// Ids of vehicles, persons and things with a name.
    fn everything(&self) -> Vec<Value> {
        let v = self.vehicles.iter().map(|v| ("Vehicle", v.id));
        let p = self.persons.iter().map(|p| ("Person", p.id));
        let d = self.dummies.iter().map(|d| ("GameObject", d.id));
        v.chain(p)
            .chain(d)
            .map(|(c, id)| Value::handle(c, id as i64))
            .collect()
    }

    fn typed(&self, id: i64) -> Value {
        let class = match self.find(id) {
            Ent::Vehicle(_) => "Vehicle",
            Ent::Person(_) => "Person",
            _ => "GameObject",
        };
        Value::handle(class, id)
    }

    /// All actors of these `ACTOR_…` kinds.
    fn of_kind(&mut self, mask: i64) -> Vec<Value> {
        let mut out = Vec::new();
        for v in self.everything() {
            if self.actor_type(v.handle_id()) & mask != 0 {
                out.push(v);
            }
        }
        let map = &self.world.map;
        for (kind, base, n) in [
            ("ACTOR_PATH", PATH_ID_BASE, map.paths.len()),
            ("ACTOR_VIRTUAL", VIRTUAL_ID_BASE, map.areas.len()),
            ("ACTOR_TRIGGER", TRIGGER_ID_BASE, map.triggers.len()),
            ("ACTOR_FIREOBJECT", FIRE_ID_BASE, self.fires.points.len()),
        ] {
            if self.consts.get(kind).is_some_and(|k| k & mask != 0) {
                out.extend((0..n as i64).map(|i| Value::handle("Actor", base + i)));
            }
        }
        out
    }

    /// Who and what is in the triggers (or areas) of this name.
    pub fn inside(&mut self, name: &str, mask: i64, trigger: bool) -> Vec<i64> {
        let map = &self.world.map;
        let places: Vec<(&[[f32; 3]], f32)> = if trigger {
            let all = map.triggers.iter();
            all.filter(|t| t.name.eq_ignore_ascii_case(name))
                .map(|t| (t.points.as_slice(), t.height))
                .collect()
        } else {
            let all = map.areas.iter();
            all.filter(|a| a.name.eq_ignore_ascii_case(name))
                .map(|a| (a.points.as_slice(), a.height.max(400.0)))
                .collect()
        };
        let mut found = Vec::new();
        if places.is_empty() {
            return found;
        }
        // straight from the lists: mods ask this for every click
        let here = |p: Vec3| places.iter().any(|(o, h)| within(o, *h, p));
        let wants = |kind: Option<i64>| kind.is_some_and(|k| k & mask != 0);
        let cars = wants(self.consts.get("ACTOR_VEHICLE"));
        let people = wants(self.consts.get("ACTOR_PERSON"));
        let vehicles = self.vehicles.iter().filter(|_| cars);
        let vehicles = vehicles.map(|v| (v.id, v.transform.w_axis.truncate()));
        let persons = self.persons.iter().filter(|_| people).map(|p| {
            let car = p.in_vehicle;
            let car = car.and_then(|v| self.vehicles.iter().find(|x| x.id == v));
            let t = car.map_or(p.transform, |v| v.transform);
            (p.id, t.w_axis.truncate())
        });
        let things = self.dummies.iter().map(|d| {
            let moved = self.things.get(d.id as i64).filter(|t| t.moved);
            (d.id, moved.map_or(d.position, |t| t.center()))
        });
        let all = vehicles.chain(persons).filter(|x| here(x.1));
        found.extend(all.map(|x| x.0 as i64));
        let hits: Vec<i64> = things.filter(|x| here(x.1)).map(|x| x.0 as i64).collect();
        for id in hits {
            if self.actor_type(id) & mask != 0 {
                found.push(id);
            }
        }
        found
    }

    /// Lamps every `gap` along the edge of a trigger.
    fn area_lights(&mut self, trigger: &str, name: &str, gap: f32) {
        let map = &self.world.map;
        let mut spots = Vec::new();
        let all = map.triggers.iter();
        for t in all.filter(|t| t.name.eq_ignore_ascii_case(trigger)) {
            for (i, a) in t.points.iter().enumerate() {
                let b = Vec3::from(t.points[(i + 1) % t.points.len()]);
                let a = Vec3::from(*a);
                let n = (a.distance(b) / gap.max(100.0)).ceil().max(1.0) as usize;
                spots.extend((0..n).map(|k| a.lerp(b, k as f32 / n as f32)));
            }
        }
        for p in spots {
            let id = *self.next_id;
            *self.next_id += 1;
            self.dummies.push(Dummy {
                id,
                name: name.to_string(),
                position: Vec3::new(p.x, p.y, map.height_at(p.x, p.y)),
                script: Default::default(),
                actions: Default::default(),
                commands: Vec::new(),
                barrier: None,
                lamp: Some(true),
            });
        }
    }

    /// What `Mission::GetCounter` says.
    pub fn counter(&self, name: &str) -> i64 {
        let own = self.mission.counter(name);
        if let Some(n) = mission::count_persons(name, self.persons) {
            return n + own;
        }
        let name = name.to_lowercase();
        let Some((state, what)) = name.split_once(' ') else {
            return own;
        };
        let fires = &*self.fires;
        let there = fires.objects.iter().filter(|o| match what {
            "houses" => o.house,
            "vehicles" => o.vehicle,
            "objects" => !o.house && !o.vehicle || !o.house && state == "burning",
            _ => false,
        });
        let n = match state {
            "burning" => there.filter(|o| fires.is_burning(o.id() as i64)).count(),
            "burnt" => there.filter(|o| fires.destroyed(o.id() as i64)).count(),
            _ => 0,
        };
        n as i64 + own
    }

    /// Methods of paths, fire points and triggers, and what missions do
    /// with everything else.
    pub(super) fn mission_method(
        &mut self,
        id: i64,
        name: &str,
        args: &mut [Value],
    ) -> Option<Value> {
        if id >= FIRE_ID_BASE {
            return Some(self.fire_method((id - FIRE_ID_BASE) as usize, name, args));
        }
        if id >= PATH_ID_BASE {
            return Some(self.path_method((id - PATH_ID_BASE) as usize, name, args));
        }
        if id >= TRIGGER_ID_BASE {
            let t = self
                .world
                .map
                .triggers
                .get((id - TRIGGER_ID_BASE) as usize)?;
            return Some(match name {
                "IsValid" => Value::Bool(true),
                "GetID" => Value::Int(id),
                "GetName" => Value::str(&t.name),
                "HasName" => Value::Bool(t.name.eq_ignore_ascii_case(&text(args, 0))),
                "GetType" => Value::Int(self.consts.get("ACTOR_TRIGGER").unwrap_or(0)),
                "GetPosition" => {
                    let n = t.points.len().max(1) as f32;
                    let sum = t.points.iter().fold(Vec3::ZERO, |s, p| s + Vec3::from(*p));
                    vec3_value(sum / n)
                }
                _ => return None,
            });
        }
        if let Some(v) = self.fire_of_object(id, name, args) {
            return Some(v);
        }
        if let Some(v) = self.physics_method(id, name, args) {
            return Some(v);
        }
        Some(match name {
            "HasNamePrefix" => {
                let n = self.name_of_actor(id).to_lowercase();
                Value::Bool(n.starts_with(&text(args, 0).to_lowercase()))
            }
            "SetHighlighted" => {
                if yes(args, 0) {
                    self.mission.highlighted.insert(id);
                } else {
                    self.mission.highlighted.remove(&id);
                }
                Value::Void
            }
            "IsIdle" => {
                let still = match self.find(id) {
                    Ent::Person(i) => !self.persons[i].is_moving(),
                    Ent::Vehicle(i) => !self.vehicles[i].is_moving(),
                    _ => true,
                };
                Value::Bool(still && self.actions(id).is_none_or(|a| a.is_idle()))
            }
            "IsWaiting" => {
                let a = self.actions(id).and_then(|a| a.current.clone());
                Value::Bool(matches!(a, Some(Action::Wait(_))))
            }
            "IsMoving" => match self.find(id) {
                Ent::Person(i) => Value::Bool(self.persons[i].is_moving()),
                Ent::Vehicle(i) => Value::Bool(self.vehicles[i].is_moving()),
                _ => Value::Bool(false),
            },
            "StopMovement" => {
                match self.find(id) {
                    Ent::Person(i) => self.persons[i].stop(),
                    Ent::Vehicle(i) => self.vehicles[i].stop(),
                    _ => {}
                }
                self.mission.followers.remove(&(id.max(0) as u32));
                Value::Void
            }
            "Hide" | "Show" => {
                let on = name == "Hide";
                match self.find(id) {
                    Ent::Person(i) => self.persons[i].hidden = on,
                    Ent::Vehicle(i) => self.vehicles[i].hidden = on,
                    Ent::Dummy(i) if self.dummies[i].lamp.is_some() => {
                        self.dummies[i].lamp = Some(!on)
                    }
                    Ent::None | Ent::Floor | Ent::Virtual(_) => {}
                    _ => {
                        self.things.show(id, !on);
                        self.fires.map_effect(id, |e| e.hidden = on);
                    }
                }
                Value::Void
            }
            "IsHidden" => match self.find(id) {
                Ent::Person(i) => Value::Bool(self.persons[i].hidden),
                Ent::Vehicle(i) => Value::Bool(self.vehicles[i].hidden),
                _ => Value::Bool(self.things.is_hidden(id)),
            },
            "StartParticleEffect" | "StopParticleEffect" => {
                let on = name.starts_with("Start");
                self.fires.map_effect(id, |e| {
                    e.on = on;
                    e.hidden &= !on;
                });
                Value::Void
            }
            "SetParticleEffectStrength" => {
                let k = float(args, 0);
                self.fires.map_effect(id, |e| e.strength = k.max(0.0));
                Value::Void
            }
            "HasParticleEffectEnded" => {
                let mut on = false;
                self.fires.map_effect(id, |e| on = e.on);
                Value::Bool(!on)
            }
            "SetSmoking" => {
                let at = self.position_of(id)?;
                self.fires.smoke(id, yes(args, 0).then_some(at));
                if let Ent::Vehicle(i) = self.find(id) {
                    let smoke = self.vehicles[i].smoke.get_or_insert_default();
                    smoke.on = yes(args, 0);
                }
                Value::Void
            }
            "IsSmoking" => Value::Bool(self.fires.smokes(id)),
            "SetSmokeLevelDuration" => {
                if let Ent::Vehicle(i) = self.find(id) {
                    let smoke = self.vehicles[i].smoke.get_or_insert_default();
                    smoke.every = float(args, 0);
                }
                Value::Void
            }
            "GetObjectsInRange" => {
                let (r, mask) = (float(args, 0), args.get(1).map_or(!0, |v| v.as_int()));
                let ids = self.near(id, r, |w, o| w.actor_type(o) & mask != 0);
                let items = ids.into_iter().map(|o| self.typed(o)).collect();
                Value::list("GameObjectList", items)
            }
            // (how far, not closer than, which kinds)
            "GetClosestObjectInRange" => {
                let (r, mask) = (float(args, 0), args.last().map_or(!0, |v| v.as_int()));
                let least = if args.len() > 2 { float(args, 1) } else { 0.0 };
                let me = self.position_of(id)?;
                let far = |w: &Self, o: i64| {
                    let at = w.position_of(o).unwrap_or(me);
                    at.truncate().distance(me.truncate())
                };
                let ids = self.near(id, r, |w, o| w.actor_type(o) & mask != 0);
                let mut ids: Vec<_> = ids.into_iter().filter(|o| far(self, *o) >= least).collect();
                ids.extend(self.near_scenery(id, me, least..r, mask));
                let best = ids
                    .into_iter()
                    .min_by(|a, b| far(self, *a).total_cmp(&far(self, *b)));
                self.typed(best.unwrap_or(-1))
            }
            "IsSquadInRange" | "IsPoliceSquadInRange" => {
                let police = name.contains("Police");
                let hit = self.near(id, float(args, 0), |w, o| match w.find(o) {
                    Ent::Person(i) => {
                        let p = &w.persons[i];
                        let right = !police || p.serves(persons::POLICE);
                        p.role == 2 && p.on_foot() && right
                    }
                    _ => false,
                });
                Value::Bool(!hit.is_empty())
            }
            "IsSquadCarInRange" => {
                let hit = self.near(id, float(args, 0), |w, o| match w.find(o) {
                    Ent::Vehicle(i) => w.vehicles[i].is_squad(),
                    _ => false,
                });
                Value::Bool(!hit.is_empty())
            }
            "IsCarWithPrefixInRange" => {
                let p = args.iter().find_map(|a| match a {
                    Value::Str(s) => Some(s.to_lowercase()),
                    _ => None,
                })?;
                let r = args.iter().map(|a| a.as_float()).fold(0.0, f64::max) as f32;
                let hit = self.near(id, r, |w, o| match w.find(o) {
                    Ent::Vehicle(i) => w.vehicles[i].name.to_lowercase().starts_with(&p),
                    _ => false,
                });
                // which one it was
                if let (Some(a), Some(v)) = (args.get_mut(2), hit.first()) {
                    *a = Value::Int(*v);
                }
                Value::Bool(!hit.is_empty())
            }
            "GetSquadPersonsInside" | "GetNonSquadPersonsInside" => {
                let h = self.house_of(id);
                let squad = name.starts_with("GetSquad");
                let all = self.persons.iter();
                let hit = all
                    .filter(|p| h.is_some() && p.house.map(|x| x.0) == h && (p.role == 2) == squad);
                let ids = hit.map(|p| Value::handle("Person", p.id as i64));
                Value::list("PersonList", ids.collect())
            }
            "NumSquadPersonsInside" | "NumNonSquadPersonsInside" => {
                let h = self.house_of(id);
                let squad = name.starts_with("NumSquad");
                let all = self.persons.iter();
                let hit = all
                    .filter(|p| h.is_some() && p.house.map(|x| x.0) == h && (p.role == 2) == squad);
                Value::Int(hit.count() as i64)
            }
            "RemoveEnclosedPerson" => {
                let me = u32::try_from(id).ok();
                for p in self.persons.iter_mut().filter(|p| p.trapped_in == me) {
                    p.trapped_in = None;
                    p.hidden = true;
                }
                Value::Void
            }
            "SetEnclosedPerson" => {
                let who = text(args, 0);
                let at = self.position_of(id)?;
                let mut all = self.persons.iter_mut();
                if let Some(p) = all.find(|p| p.name.eq_ignore_ascii_case(&who)) {
                    p.trapped_in = u32::try_from(id).ok();
                    p.position = at.truncate();
                    p.hidden = true;
                }
                Value::Void
            }
            "HasBlockedPerson" => {
                let who = self.things.pinned_by(id)?;
                let mut all = self.persons.iter();
                Value::Bool(all.any(|p| p.is_pinned() && p.name.eq_ignore_ascii_case(who)))
            }
            "HasEnclosedPerson" => {
                let n = self.persons.iter();
                let inside = n.clone().any(|p| p.trapped_in == Some(id.max(0) as u32));
                Value::Bool(inside)
            }
            "ShowCeiling" => {
                if let Some(h) = self.house_of(id) {
                    if yes(args, 0) {
                        self.open_houses.remove(&h);
                    } else {
                        self.open_houses.insert(h);
                    }
                }
                Value::Void
            }
            "IsCeilingOpen" => {
                let h = self.house_of(id);
                Value::Bool(h.is_some_and(|h| self.open_houses.contains(&h)))
            }
            "OpenDoor" | "CloseDoor" => {
                if let (Some(h), true) = (self.house_of(id), name == "OpenDoor") {
                    let child = int(args, 0);
                    self.locks.inner.remove(&(h, child));
                    self.locks.houses.remove(&h);
                    self.locks.opened.push((h, child));
                }
                Value::Void
            }
            "SetVirtualObjectTerrain" => {
                let i = id - VIRTUAL_ID_BASE;
                if i >= 0 && (i as usize) < self.world.map.areas.len() {
                    self.mission.areas.push((i as usize, text(args, 0)));
                }
                Value::Void
            }
            "IsInsideVirtualObject" => {
                let i = id - VIRTUAL_ID_BASE;
                let area = self.world.map.areas.get(usize::try_from(i).ok()?)?;
                let p = args.first().and_then(vec2)?;
                Value::Bool(crate::audio::inside(&area.points, p))
            }
            "IsInsideMap" => {
                let p = self.position_of(id)?;
                let b = self
                    .world
                    .map
                    .borders
                    .get(1)
                    .or(self.world.map.borders.first())?;
                let b = b.bounds;
                Value::Bool(p.x > b[0] && p.x < b[3] && p.y > b[1] && p.y < b[4])
            }
            "PushActionTag" => self.push(id, args, Action::Tag(text(args, 1))),
            "PushActionMoveToPoint" => {
                // to a point, or into the place of another object
                let speed = args.get(2).map_or(200.0, |v| v.as_float()) as f32;
                let (to, like) = match args.get(1)? {
                    v @ Value::Vec3(_) => (vec3(v)?, None),
                    v => (self.position_of(v.handle_id())?, Some(v.handle_id())),
                };
                let like = like.map(|l| l.max(0) as u32);
                self.push(id, args, Action::Glide { to, like, speed })
            }
            "PushActionDisappear" => {
                let t = float(args, 1);
                let gone = args.last().is_some_and(|v| matches!(v, Value::Bool(true)));
                self.push(id, args, Action::Disappear(t));
                if gone {
                    let mut end = args.to_vec();
                    end[0] = Value::Int(0);
                    self.push(id, &end, Action::DeleteOwner);
                }
                Value::Void
            }
            "PushActionInterruptAnim" => {
                let a = crate::names::intern(&text(args, 1));
                self.push(id, args, Action::PlayAnim(a, float(args, 2)))
            }
            "PushActionNOP" => self.push(id, args, Action::Wait(0.0)),
            "PushActionLinkPerson" => {
                let t = id_at(args, 1).max(0) as u32;
                self.push(id, args, Action::Arrest(t))
            }
            "PushActionUsePath" => {
                let n = self.path_arg(args.get(1)?)?;
                self.push(id, args, Action::UsePath(n))
            }
            "SetObjectPath" => {
                let me = u32::try_from(id).ok()?;
                match args.first().and_then(|a| self.path_arg(a)) {
                    Some(n) => {
                        let speed = float(args, 1);
                        let speed = (speed > 0.0).then_some(speed);
                        self.requests.follow.push((me, n, speed));
                    }
                    None => {
                        self.mission.followers.remove(&me);
                    }
                }
                Value::Void
            }
            "HasObjectPath" if self.mission.running => {
                let on = self.mission.followers.get(&(id.max(0) as u32)).copied();
                // the way they walk on their own, unless they run from it
                let own = match self.find(id) {
                    Ent::Person(i) => Some(&self.persons[i]),
                    _ => None,
                };
                let own = own.filter(|p| p.nerves.resort <= 0.0);
                let on = on.or(own.and_then(|p| p.stroll.as_ref()).map(|s| s.path));
                match args.first() {
                    None => Value::Bool(on.is_some()),
                    // on that one, or for NULL on none
                    Some(a) => Value::Bool(on == self.path_arg(a)),
                }
            }
            "GetObjectPath" => {
                let p = self.mission.followers.get(&(id.max(0) as u32));
                Value::handle("Path", p.map_or(-1, |p| PATH_ID_BASE + *p as i64))
            }
            "SetEscapePath" => {
                let me = id.max(0) as u32;
                match self.path_arg(args.first()?) {
                    Some(n) => self.mission.escape.insert(me, n),
                    None => self.mission.escape.remove(&me),
                };
                Value::Void
            }
            "SetStandardPath" => {
                let me = id.max(0) as u32;
                match self.path_arg(args.first()?) {
                    Some(n) => self.requests.follow.push((me, n, None)),
                    None => {
                        self.mission.followers.remove(&me);
                    }
                }
                Value::Void
            }
            "SetFleeing" => {
                let me = id.max(0) as u32;
                if yes(args, 0) {
                    self.mission.fleeing.insert(me);
                    if let Some(n) = self.mission.escape.get(&me).copied() {
                        self.requests.follow.push((me, n, None));
                    }
                    if let Ent::Person(i) = self.find(id) {
                        self.persons[i].running = true;
                    }
                } else {
                    self.mission.fleeing.remove(&me);
                }
                Value::Void
            }
            "IsFleeing" => Value::Bool(self.mission.fleeing.contains(&(id.max(0) as u32))),
            "HasArrived" => {
                let me = self.position_of(id)?.truncate();
                let n = self.path_arg(args.first()?)?;
                let end = self.world.map.paths[n].points.last()?;
                let reach = args.get(1).map_or(150.0, |v| v.as_float()) as f32;
                Value::Bool(me.distance(Vec2::new(end[0], end[1])) < reach)
            }
            "ChangeModel" | "SetAnimation" | "StopAnimation" | "SetAnimationTime" => {
                if let Ent::Person(i) = self.find(id) {
                    let a = text(args, 0);
                    let on = name == "SetAnimation"
                        && !a.is_empty()
                        && !["none", "idle"].contains(&a.to_lowercase().as_str());
                    if name != "SetAnimationTime" {
                        self.persons[i].busy_anim = on.then(|| crate::names::intern(&a));
                        self.persons[i].posed = self.persons[i].busy_anim;
                        self.persons[i].anim_time = 0.0;
                    }
                } else if name == "SetAnimationTime" {
                    if let Some(p) = self.things.get_mut(id).and_then(|t| t.pose.as_mut()) {
                        p.1 = float(args, 0);
                    }
                } else if name != "ChangeModel" {
                    let a = text(args, 0);
                    self.things.play(id, (name == "SetAnimation").then_some(&a));
                }
                Value::Void
            }
            // nothing in this engine to switch
            "SetSightAngle"
            | "SetAutoHealDistance"
            | "AddRifleToGetawayCar"
            | "AddExplosionForceField"
            | "SetTraceAccuracy_Polygons"
            | "SetEffect"
            | "SetActive"
            | "SetAutoShoot"
            | "SetVehicleRole"
            | "SetShootAtPsychologist"
            | "SetPrimaryTarget"
            | "SetTraceAccuracy_NoCollision"
            | "SetTerrain"
            | "SetIgnoreUserData"
            | "SetPlacementNone"
            | "SetParking"
            | "SetCeilingCollision"
            | "SetDoorCollision"
            | "SetBloodPuddle"
            | "SetIdleAnimation"
            | "EnableOnContactCallback"
            | "RemoveRouterObject"
            | "SetStoneThrowLifeDuration"
            | "ClearReceivedEnergies"
            | "SetSpeed"
            | "Restart"
            | "PauseParticleEffectChild"
            | "EnableCommand" => Value::Void,
            "SetPausePath" => {
                let me = id.max(0) as u32;
                if yes(args, 0) {
                    self.mission.paused.insert(me);
                } else {
                    self.mission.paused.remove(&me);
                }
                Value::Void
            }
            "IsPathPaused" => Value::Bool(self.mission.paused.contains(&(id.max(0) as u32))),
            "GetSmokeLevelDuration" => Value::Float(match self.find(id) {
                Ent::Vehicle(i) => self.vehicles[i].smoke.unwrap_or_default().every as f64,
                _ => 60.0,
            }),
            "GetOBBCollision" => Value::Bool(true),
            "IsPhysicsObjectFloating" => {
                let mut all = self.mission.bodies.iter();
                Value::Bool(all.any(|b| i64::from(b.id) == id && b.wet))
            }
            // on the way there, not back
            "IsForwardOnPath" => Value::Bool(true),
            "IsCollidingWithTrigger" => {
                let at = self.position_of(id)?;
                let n = text(args, 0);
                let mut all = self.world.map.triggers.iter();
                Value::Bool(
                    all.any(|t| t.name.eq_ignore_ascii_case(&n) && within(&t.points, t.height, at)),
                )
            }
            "IsInSight" => {
                let to = match args.first()? {
                    Value::Int(i) => *i,
                    v => v.handle_id(),
                };
                let far = self.position_of(id)?.distance(self.position_of(to)?);
                Value::Bool(far < 3000.0)
            }
            "WasStoppedByRoadblock" | "IsPolarBear" => Value::Bool(false),
            "SetMessageGroup" => {
                let group = text(args, 0);
                if let Some(p) = self.persons.iter_mut().find(|p| p.id as i64 == id) {
                    p.talk = Some(group);
                }
                Value::Void
            }
            "AddTrainWaggon" => {
                let wagon = args.first().map_or(-1, |v| v.handle_id());
                self.requests.couple.push((id, wagon));
                Value::Void
            }
            "RemoveTrainWaggon" => {
                let wagon = args.first().map_or(-1, |v| v.handle_id());
                self.requests.uncouple.push(wagon);
                Value::Void
            }
            "SetContaminationArea" => {
                self.mission.poison.insert(id, float(args, 1));
                Value::Void
            }
            "GetHeliSound" => Value::Int(-1),
            "GetChildID" => Value::Int(int(args, 0)),
            "UpdatePlacement" => Value::Void,
            // vehicles that are scenery
            "GetVehicleType" if self.is_wreck(id) => Value::Int(0),
            "IsParking" if self.is_wreck(id) => Value::Bool(true),
            "IsCivilCar" if self.is_wreck(id) => Value::Bool(true),
            "GetTransports" | "GetPassengers" if self.is_wreck(id) => {
                Value::list("PersonList", Vec::new())
            }
            "IsCommandable" => Value::Bool(self.commands_of(id).is_some_and(|c| !c.is_empty())),
            "SetSelectable" | "SetCommandable" => {
                let on = yes(args, 0);
                match self.find(id) {
                    Ent::Person(i) => self.persons[i].selectable = on,
                    Ent::Vehicle(i) => self.vehicles[i].selectable = on,
                    _ => {}
                }
                Value::Void
            }
            "GetPrototypeName" => {
                // the name within the prototype; mods call their vehicles
                // by it ("01_46_01")
                let given = match self.find(id) {
                    Ent::Vehicle(i) => Some(self.vehicles[i].asset.name.clone()),
                    Ent::Person(i) => Some(self.persons[i].asset.name.clone()),
                    _ => None,
                };
                if let Some(name) = given.filter(|n| !n.is_empty()) {
                    return Some(Value::str(&name));
                }
                let p = self.object_prototype(id);
                let f = p.rsplit('/').next().unwrap_or(&p);
                Value::str(f.trim_end_matches(".e4p"))
            }
            "GetAimTargetID" => {
                let Ent::Person(i) = self.find(id) else {
                    return Some(Value::Int(-1));
                };
                let p = &self.persons[i];
                let told = match p.actions.current {
                    Some(Action::Shoot(t) | Action::MoveToShoot(t)) => Some(t),
                    _ => None,
                };
                Value::Int(told.or(p.aim.target).map_or(-1, |t| t as i64))
            }
            // in paces of half a metre
            "SetShootRange" => {
                if let Ent::Person(i) = self.find(id) {
                    self.persons[i].aim.range = Some(float(args, 0) * 50.0);
                }
                Value::Void
            }
            "SetShootFrequency" => {
                if let Ent::Person(i) = self.find(id) {
                    self.persons[i].aim.every = Some((float(args, 0) / 1000.0).max(0.2));
                }
                Value::Void
            }
            "GetNumOpenHouses" => Value::Int(self.house_of(id).is_some() as i64),
            "IsPolice" | "IsAmbulance" | "IsThw" | "IsFirefighter" | "IsFireFighterABC"
            | "IsEngineer" | "IsDoctor" | "IsParamedicTeam" => {
                let Ent::Person(i) = self.find(id) else {
                    return Some(Value::Bool(false));
                };
                let p = &self.persons[i];
                Value::Bool(match name {
                    "IsPolice" => p.serves(persons::POLICE),
                    "IsAmbulance" => p.serves(persons::RESCUE),
                    "IsThw" => p.serves(persons::TECHNICAL),
                    "IsEngineer" => p.is_engineer(),
                    "IsDoctor" => p.is_doctor(),
                    "IsParamedicTeam" => p.is_paramedic_team(),
                    "IsFireFighterABC" => p.serves(persons::FIRE_BRIGADE) && p.sealed(),
                    _ => p.serves(persons::FIRE_BRIGADE),
                })
            }
            _ => return self.hurt_method(id, name, args),
        })
    }

    /// Injuries, energy and contamination of persons.
    fn hurt_method(&mut self, id: i64, name: &str, args: &mut [Value]) -> Option<Value> {
        let Ent::Person(i) = self.find(id) else {
            // what explodes takes its fire along
            return (name == "Explode").then(|| {
                self.requests.explode.push(id);
                Value::Void
            });
        };
        let p = &mut self.persons[i];
        Some(match name {
            "GetHealth" => Value::Float(p.health.energy as f64),
            "GetMaxHealth" | "GetMaxLife" | "GetMaxEnergy" => {
                Value::Float(crate::persons::MAX_LIFE as f64)
            }
            "IsResorting" => Value::Bool(p.nerves.resort > 0.0),
            "GetNeverResort" => Value::Bool(p.nerves.steadfast),
            "SetNeverResort" => {
                p.nerves.steadfast = yes(args, 0);
                Value::Void
            }
            "PushIgnoreEnergy" | "PopIgnoreEnergy" => {
                p.nerves.ignores = name == "PushIgnoreEnergy";
                Value::Void
            }
            // in metres
            "SetCivilsFleeRange" => {
                p.nerves.scares = Some(float(args, 0) * 50.0);
                Value::Void
            }
            "SetResistance" => {
                let n = int(args, 0).max(0) as usize;
                p.nerves.resists.insert(n, float(args, 1));
                // whom nothing can hurt
                p.nerves.ignores |= n == 0 && float(args, 1) > 1e6;
                Value::Void
            }
            "GetResistance" => {
                let n = int(args, 0).max(0) as usize;
                Value::Float(p.resists(n) as f64)
            }
            "SetHealth" => {
                p.health.energy = float(args, 0);
                Value::Void
            }
            "SetMaxHealth" => Value::Void,
            "Injure" => {
                const DROWN: i64 = 4;
                let (x, y) = (p.position.x, p.position.y);
                let wet = self.world.map.water_at(x, y).is_some();
                p.drowning |= wet && int(args, 0) == DROWN;
                let life = match args.get(1) {
                    Some(Value::Float(l)) => *l as f32,
                    _ => crate::persons::MAX_LIFE * 0.8,
                };
                if !p.health.injured {
                    p.health.injure(life);
                    p.stop();
                    p.actions.clear();
                    p.was_down = true;
                }
                Value::Void
            }
            "Hurt" => {
                if p.health.hurt(float(args, 1)) {
                    p.stop();
                    p.actions.clear();
                    p.was_down = true;
                }
                Value::Void
            }
            "Kill" => {
                p.health.injured = true;
                p.health.life = 0.0;
                p.stop();
                p.actions.clear();
                // what the script gives them to do after this stays
                p.was_down = true;
                Value::Void
            }
            "ExposeContamination" => {
                p.health.contaminated |= !p.sealed();
                Value::Void
            }
            "IsContaminated" => Value::Bool(p.health.contaminated),
            "Decontaminate" => {
                p.health.contaminated = false;
                Value::Void
            }
            "SetEnteredHouseID" => {
                let h = self.house_of(int(args, 0));
                let floor = h.map(|h| (h, self.world.houses[h].floor));
                let p = &mut self.persons[i];
                p.house = floor;
                p.doors.clear();
                p.place(&self.world.map);
                Value::Void
            }
            _ => return None,
        })
    }

    /// `ContainsSquad` and the like: who is in a list?
    pub(super) fn contains(&mut self, ids: &[i64], what: &str) -> bool {
        ids.iter().any(|&id| match self.find(id) {
            Ent::Person(i) => {
                let p = &self.persons[i];
                let ours = p.role == 2;
                match what {
                    "ContainsSquad" => ours,
                    "ContainsNonSquad" => !ours,
                    "ContainsPoliceSquad" => ours && p.serves(persons::POLICE),
                    _ => false,
                }
            }
            _ => false,
        })
    }

    fn name_of_actor(&self, id: i64) -> String {
        match self.find(id) {
            Ent::Vehicle(i) => self.vehicles[i].name.clone(),
            Ent::Person(i) => self.persons[i].name.clone(),
            Ent::Virtual(i) => self.world.map.areas[i].name.clone(),
            _ => self.object_name(id),
        }
    }

    /// Others within `r` that fit, the nearest first.
    fn near(&mut self, id: i64, r: f32, fits: impl Fn(&mut Self, i64) -> bool) -> Vec<i64> {
        let Some(me) = self.position_of(id) else {
            return Vec::new();
        };
        let mut found: Vec<(f32, i64)> = Vec::new();
        for v in self.everything() {
            let o = v.handle_id();
            let Some(p) = self.position_of(o).filter(|_| o != id) else {
                continue;
            };
            let mut d = p.truncate().distance(me.truncate());
            if let Ent::Vehicle(i) = self.find(o) {
                // up to its side, not its middle
                let v = &self.vehicles[i];
                let at = v.transform.inverse().transform_point3(me).truncate();
                let half = v.asset.size.truncate() * 0.5;
                let side = at.clamp(-half, half);
                d = side.distance(at);
            }
            if d <= r && fits(self, o) {
                found.push((d, o));
            }
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        found.into_iter().map(|f| f.1).collect()
    }

    /// Things and houses of the map without a name of their own.
    fn near_scenery(
        &mut self,
        id: i64,
        me: Vec3,
        range: std::ops::Range<f32>,
        mask: i64,
    ) -> Vec<i64> {
        let houses = self.world.buildings.iter();
        let houses = houses.map(|(o, _)| crate::fire::OBJECT_ID_BASE as i64 + *o as i64);
        let things = self.things.list.iter().filter(|t| !t.gone && !t.hidden);
        let things = things.map(|t| t.id as i64);
        let all: Vec<i64> = houses.chain(things).filter(|o| *o != id).collect();
        let hit = |w: &mut Self, o: i64| {
            let at = w.position_of(o)?.truncate();
            let near = range.contains(&at.distance(me.truncate()));
            (near && w.actor_type(o) & mask != 0).then_some(o)
        };
        all.into_iter().filter_map(|o| hit(self, o)).collect()
    }

    /// A path by its name or as an object.
    pub(super) fn path_arg(&self, v: &Value) -> Option<usize> {
        let paths = &self.world.map.paths;
        match v {
            Value::Str(n) if !n.is_empty() => {
                paths.iter().position(|p| p.name.eq_ignore_ascii_case(n))
            }
            Value::Handle { id, .. } => {
                let i = usize::try_from(id - PATH_ID_BASE).ok()?;
                (i < paths.len()).then_some(i)
            }
            _ => None,
        }
    }

    fn path_method(&mut self, i: usize, name: &str, args: &mut [Value]) -> Value {
        let Some(path) = self.world.map.paths.get(i) else {
            return Value::Void;
        };
        let point = |n: usize| {
            let p = path.points.get(n).or(path.points.last());
            vec3_value(p.map_or(Vec3::ZERO, |p| Vec3::from(*p)))
        };
        match name {
            "IsValid" => Value::Bool(true),
            "GetID" => Value::Int(PATH_ID_BASE + i as i64),
            "GetType" => Value::Int(self.consts.get("ACTOR_PATH").unwrap_or(0)),
            "GetName" => Value::str(&path.name),
            "HasName" => Value::Bool(path.name.eq_ignore_ascii_case(&text(args, 0))),
            "HasNamePrefix" => {
                let p = text(args, 0).to_lowercase();
                Value::Bool(path.name.to_lowercase().starts_with(&p))
            }
            "GetPointID" => Value::Int(int(args, 0).max(0)),
            "GetNumPoints" => Value::Int(path.points.len() as i64),
            "GetPoint" => point(int(args, 0).max(0) as usize),
            "GetStartPosition" | "GetPosition" => point(0),
            "GetEndPosition" => point(usize::MAX),
            "GetPathSpeed" => Value::Float(100.0),
            "GetNearestPointIndex" => {
                let at = args.first().and_then(vec2).unwrap_or_default();
                let far = |p: &[f32; 3]| at.distance(Vec2::new(p[0], p[1]));
                let all = path.points.iter().enumerate();
                let best = all.min_by(|a, b| far(a.1).total_cmp(&far(b.1)));
                Value::Int(best.map_or(0, |b| b.0 as i64))
            }
            "SetOnFinishDeleteObject" => {
                if yes(args, 0) {
                    self.mission.keep_at_end.remove(&i);
                } else {
                    self.mission.keep_at_end.insert(i);
                }
                Value::Void
            }
            _ => self.unknown(name),
        }
    }

    /// One fire point (`FireObject`).
    fn fire_method(&mut self, i: usize, name: &str, args: &mut [Value]) -> Value {
        let Some(p) = self.fires.points.get_mut(i) else {
            return Value::Void;
        };
        match name {
            "IsValid" => Value::Bool(true),
            "GetID" => Value::Int(FIRE_ID_BASE + i as i64),
            "GetType" => Value::Int(self.consts.get("ACTOR_FIREOBJECT").unwrap_or(0)),
            "GetName" => Value::str(&p.name),
            "HasName" => Value::Bool(p.name.eq_ignore_ascii_case(&text(args, 0))),
            "GetPosition" => vec3_value(p.world),
            "IsBurning" => Value::Bool(p.active()),
            "IsDestroyed" => Value::Bool(p.burned_out),
            "Burn" => {
                p.light(0.15);
                Value::Void
            }
            "SetActive" => {
                if yes(args, 0) {
                    p.light(0.15);
                } else {
                    p.burning = false;
                }
                Value::Void
            }
            "StopBurning" => {
                p.burning = false;
                p.heat = 0.0;
                Value::Void
            }
            "GetMaxMaterialTemperature" => Value::Float(1000.0),
            "GetTemperature" => Value::Float(p.temp as f64 * 1000.0),
            "SetTemperature" => {
                p.temp = (float(args, 0) / 1000.0).clamp(0.0, 1.0);
                if p.temp > 0.5 && !p.burned_out {
                    p.burning = true;
                }
                Value::Void
            }
            _ => self.unknown(name),
        }
    }

    fn fire_of_object(&mut self, id: i64, name: &str, args: &mut [Value]) -> Option<Value> {
        let own: Vec<usize> = self
            .fires
            .object(id)
            .map(|o| o.points.clone())
            .unwrap_or_default();
        // by number, or by the name it has in the editor
        let pick = |fires: &crate::fire::Fires, v: Option<&Value>| match v {
            Some(Value::Str(n)) => own
                .iter()
                .copied()
                .find(|&p| fires.points[p].name.eq_ignore_ascii_case(n)),
            Some(v) => own.get(v.as_int().max(0) as usize).copied(),
            None => own.first().copied(),
        };
        Some(match name {
            "GetNumFireChilds" | "GetNumFireObjects" => Value::Int(own.len() as i64),
            "GetFireChild" | "GetFireObject" => {
                let p = pick(self.fires, args.first());
                Value::handle("FireObject", p.map_or(-1, |p| FIRE_ID_BASE + p as i64))
            }
            "SetFireObjectBurning" => {
                if let Some(p) = pick(self.fires, args.first()) {
                    self.fires.points[p].light(0.3);
                }
                Value::Void
            }
            "Burn" => {
                self.fires.ignite(id, false);
                Value::Void
            }
            "StopBurning" => {
                self.fires.quench(id);
                Value::Void
            }
            "GetBurningStatus" => {
                let burned = own.iter().filter(|&&p| self.fires.points[p].burned_out);
                let burned = burned.count();
                let state = if self.fires.destroyed(id) && !own.is_empty() {
                    "OBS_FULLBURNED"
                } else if burned > 0 && burned * 2 >= own.len() {
                    "OBS_HALFBURNED"
                } else {
                    "OBS_NORMAL"
                };
                Value::Int(self.consts.get(state).unwrap_or(1))
            }
            "GetNumBurningObjects" => Value::Int(self.fires.active_points(id) as i64),
            _ => return None,
        })
    }

    /// Falling and being pushed.
    fn physics_method(&mut self, id: i64, name: &str, args: &mut [Value]) -> Option<Value> {
        let me = u32::try_from(id).ok()?;
        Some(match name {
            "EnablePhysicsSimulation" | "EnablePhysics" => {
                let frozen = args.get(1).is_some_and(|v| v.truthy());
                self.things.free_house(me, self.world);
                let b = self.mission.body(me);
                b.frozen = frozen;
                b.resting = false;
                Value::Void
            }
            "UnfreezePhysics" | "FreezePhysics" => {
                let b = self.mission.body(me);
                b.frozen = name == "FreezePhysics";
                b.resting = false;
                Value::Void
            }
            "DisablePhysicsSimulation" | "DisablePhysics" => {
                self.mission.bodies.retain(|b| b.id != me);
                Value::Void
            }
            "IsPhysicsSimulationEnabled" => {
                Value::Bool(self.mission.bodies.iter().any(|b| b.id == me))
            }
            "IsPhysicsFreezed" => {
                let mut all = self.mission.bodies.iter();
                Value::Bool(all.find(|b| b.id == me).is_none_or(|b| b.frozen))
            }
            "ApplyForce" => {
                let push = args.last().and_then(vec3)?;
                let push = (push * 100.0 / self.mass_of(id)).clamp_length_max(900.0);
                // off its middle it turns as well
                let arm = self.things.get(id).map(|t| {
                    let (low, high) = t.extent(&t.transform);
                    let at = args.get(1).and_then(vec3).unwrap_or(t.center());
                    let r = (high - low).max_element().max(20.0);
                    (at - t.center()).clamp_length_max(r) / (r * r)
                });
                let b = self.mission.body(me);
                b.frozen = false;
                b.resting = false;
                b.velocity += push;
                b.spin += arm.map_or(Vec3::ZERO, |a| a.cross(push) * 6.0);
                b.spin = b.spin.clamp_length_max(6.0);
                Value::Void
            }
            "SetPhysicsVelocity" => {
                let v = Vec3::new(float(args, 0), float(args, 1), float(args, 2));
                self.mission.body(me).velocity = v;
                Value::Void
            }
            "GetPhysicsPosition" => {
                let p = vec3_value(self.position_of(id)?);
                if let Some(a) = args.first_mut() {
                    *a = p.clone();
                }
                p
            }
            "SetPhysicsPosition" => {
                let p = args.first().and_then(vec3)?;
                self.move_thing(id, p);
                Value::Void
            }
            "StartPhysicsEvent" => {
                // counted in steps of the original's physics
                self.mission.physics.push((me, float(args, 0) / 20.0));
                Value::Void
            }
            "SetCollisionMode"
            | "SetCollisionResponseByForces"
            | "ActivateOBBCollision"
            | "SetPhysicsStatic"
            | "SetPhysicsFriction" => Value::Void,
            "SetFloatage" => {
                let b = self.mission.body(me);
                b.floatage = Some(float(args, 0));
                b.resting = false;
                Value::Void
            }
            "GetPhysicsMass" => Value::Float(self.mass_of(id) as f64),
            "RelativeToWorldPosition" => {
                let m = self.things.get(id).map(|t| t.transform);
                let p = args.first().and_then(vec3)?;
                let p = vec3_value(m.map_or(p, |m| m.transform_point3(p)));
                args[0] = p.clone();
                p
            }
            _ => return None,
        })
    }

    /// About how many kilograms something weighs, going by its size.
    fn mass_of(&self, id: i64) -> f32 {
        const CUBIC_METER: f32 = 300.0;
        let size = match self.find(id) {
            Ent::Person(_) => return 75.0,
            Ent::Vehicle(i) => self.vehicles[i].asset.size,
            _ => match self.things.get(id) {
                Some(t) => {
                    let b = t.bounds;
                    Vec3::new(b[3] - b[0], b[4] - b[1], b[5] - b[2])
                }
                None => return 1000.0,
            },
        };
        (size.x * size.y * size.z / 1e6 * CUBIC_METER).max(5.0)
    }

    fn move_thing(&mut self, id: i64, p: Vec3) {
        if let Some(mut at) = self.things.get(id).map(|t| t.transform) {
            at.w_axis = p.extend(1.0);
            self.things.put(id, at);
        }
        self.fires.map_effect(id, |e| e.at = p);
        if let Some(d) = self.dummies.iter_mut().find(|d| d.id as i64 == id) {
            d.position = p;
        }
    }

    /// `SetPosition` with a point or another object, for things.
    pub(super) fn place_thing(&mut self, id: i64, to: Option<&Value>) -> Option<()> {
        let to = to?;
        let p = vec3(to).or_else(|| self.position_of(to.handle_id()))?;
        self.move_thing(id, p);
        Some(())
    }
}
