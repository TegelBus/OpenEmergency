//! What units are told to do, one step after the other (EM4's action lists).

use std::collections::VecDeque;

use glam::Vec2;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Action {
    /// Ask somebody what they know.
    Ask(u32),
    /// Go to a point.
    Move(Vec2),
    /// Lay a pontoon bridge at this place of the map.
    LayBridge(usize),
    /// Go next to another object (`TARGET_PASSENGERDOOR` etc.).
    MoveToObject(u32),
    /// Go where one can shoot at it (`TARGET_SHOOT`).
    MoveToShoot(u32),
    /// Get into this vehicle.
    EnterCar(u32),
    /// Get out of the vehicle the person is in.
    LeaveCar,
    Wait(f32),
    TurnTo(Vec2),
    TurnToObject(u32),
    /// Drive off the map.
    ReturnToBase,
    LightOn(bool),
    /// Run a command later: (command, target id, child id).
    ExecuteCommand(String, i64, i64),
    /// Remove the unit.
    DeleteOwner,
    /// Take equipment (`EQUIP_…`) out of a vehicle.
    GetEquipment(u32, i64),
    /// Put the equipment away.
    RemoveEquipment,
    /// Put water on a burning object: (target, energy per second).
    Extinguish(i64, f32),
    /// Hide the owner (true) or show it again.
    ShowHide(bool),
    /// Treat an injured person until stable.
    Heal(u32),
    /// Pick an injured person up.
    Lift(u32),
    /// Lay the carried person down.
    UnloadPerson,
    /// Bring the carried person into this vehicle, staying outside.
    PutInCar(u32),
    /// Catch this person and take them along.
    Arrest(u32),
    /// Let the arrested person go.
    Release,
    /// Use what the person carries on a target: (target, child, seconds).
    UseEquipment(i64, i64, f32),
    /// Look through the door of this house: the roof comes off.
    ScoutHouse(usize),
    /// Look for mines around here.
    ScoutArea,
    /// Fight somebody with bare hands, until one of them is down or for at
    /// most so many seconds (0: no matter how long).
    Fight(u32, f32),
    /// Pull a lever, press a button.
    Use(i64),
    /// Put the road block down here.
    PlaceBarrier(Vec2),
    /// Take a road block along again.
    PickUp(u32),
    /// Drag an object along, and let go of it.
    Pull(u32),
    StopPulling,
    /// A dog looks for people around where it was let loose.
    DogSearch(Option<Vec2>),
    CallDog,
    Repair(u32),
    /// Hold up everybody within this radius.
    Halt(f32),
    /// Animation for a moment; "none" goes back to normal.
    #[serde(with = "crate::names")]
    SwitchAnim(crate::names::Name),
    /// One that others go on after: for so many seconds, or once.
    PlayAnim(#[serde(with = "crate::names")] crate::names::Name, f32),
    /// Draw (true) or put away the pistol.
    EquipWeapon(bool),
    Aim(bool),
    Shoot(u32),
    /// Send passers-by within a radius to a point.
    SendPeople(f32, Vec2),
    Redirect,
    HaltVehicles(f32),
    FlyTo(Vec2, bool),
    HeliFollow(u32),
    /// Helicopter: the engineer goes down the rope, and stays there or
    /// fetches somebody.
    LetDownEngineer,
    LiftWithRope(u32),
    /// Tow truck and crane.
    LoadUp(u32),
    Unload(Option<Vec2>),
    Install(bool),
    /// Ladder: at the window of this house.
    InstallAt(usize),
    /// Wet something so that it does not catch fire.
    Cool(i64),
    /// Throw the flash grenade.
    Throw(Vec2),
    /// Talk somebody into giving up.
    Negotiate(u32),
    /// Turntable ladder: out and in, get into the basket, turn, and spray
    /// from up there.
    BasketUp,
    BasketDown(Option<Vec2>),
    EnterBasket(u32),
    TurnBase(i64),
    CannonExtinguish(i64, f32),
    StopUseCannon,
    /// Water cannon that looks for fires itself.
    WaterCannon(bool),
    /// Go through the door of this house (number in `WorldAsset::houses`).
    EnterHouse(usize),
    LeaveHouse,
    /// Stay under water for so many seconds.
    Dive(f32),
    /// Everybody gets out of the boat, onto the landing stage.
    EmptyBoat,
    /// Bring those who were rescued ashore.
    Drop,
    /// Let the boat into the water at this landing stage.
    LaunchBoat(usize),
    /// Crane: lift this, or put the load down there.
    CraneLift(u32),
    CraneDrop(Vec2),
    /// Bulldozer: bucket up (true) or down, and push something flat.
    MoveBucket(bool),
    Flatten(u32),
    /// Hand in whoever came along, at the police station or hospital.
    PutInBase,
    /// Look at a murder victim.
    CheckVictim(u32),
    /// Get everybody out of this house, or away from here (-1).
    Evacuate(i64),
    /// Off something, into the water.
    JumpIn(Vec2),
    ThrowStone(Vec2),
    ThrowMolotov(Vec2),
    /// Another way to the same place.
    RedirectCar,
    /// Only tells the mission script that it is this far.
    Tag(String),
    /// A thing moves in a straight line to a place, turning like another
    /// object that is there.
    Glide {
        to: glam::Vec3,
        like: Option<u32>,
        speed: f32,
    },
    /// Fade away in so many seconds.
    Disappear(f32),
    /// Go along this path of the map.
    UsePath(usize),
    /// An action the engine does not do yet; it is skipped.
    Unsupported(String),
}

/// How a new action is added (`ACTION_NEWLIST`, `ACTION_APPEND`, `ACTION_INSERT`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Push {
    NewList,
    Append,
    Insert,
    /// Behind the first one still to do.
    Second,
    BeforeLast,
    /// Instead of the one being carried out.
    ReplaceFirst,
}

/// Seconds it takes to use something.
pub const USE_TIME: f32 = 1.5;

#[derive(Debug, Clone, Default)]
pub struct ActionList {
    pub queue: VecDeque<Action>,
    /// The action being carried out.
    pub current: Option<Action>,
    /// Seconds spent on the current action.
    pub elapsed: f32,
    /// How long a script says it takes, in seconds.
    pub takes: Option<f32>,
    /// Whether scripts want to hear what the stone hits.
    pub reports: bool,
    /// Set when the current action was replaced and the unit must stop
    /// what it was doing.
    pub interrupted: bool,
    /// What was broken off, for the scripts to hear about.
    pub aborted: Vec<Action>,
}

impl ActionList {
    /// The flames in reach are out: closer to the ones left on the same
    /// thing, and on. Then to what else burns less than `reach` from `at`,
    /// when there is nothing else to do. Not when there was nothing in reach
    /// to begin with.
    pub fn on_to_the_next(&mut self, fires: &crate::fire::Fires, at: glam::Vec3, reach: f32) {
        let Some(Action::Extinguish(target, energy)) = self.current else {
            return;
        };
        let next = match fires.is_burning(target) {
            true if self.elapsed <= 0.3 => None,
            true => Some(target),
            false if self.queue.is_empty() => fires.burning_near(at, reach),
            false => None,
        };
        if let Some(target) = next {
            self.current = None;
            self.queue.push_front(Action::Extinguish(target, energy));
            self.queue.push_front(Action::MoveToObject(target as u32));
        }
    }

    pub fn push(&mut self, mode: Push, action: Action) {
        match mode {
            Push::NewList => {
                self.queue.clear();
                self.break_off();
                self.queue.push_back(action);
            }
            Push::Append => self.queue.push_back(action),
            Push::Insert => {
                // in front of everything still to do, after the current one
                self.queue.push_front(action);
            }
            Push::Second => self.queue.insert(self.queue.len().min(1), action),
            Push::BeforeLast => self
                .queue
                .insert(self.queue.len().saturating_sub(1), action),
            Push::ReplaceFirst => {
                self.break_off();
                self.queue.push_front(action);
            }
        }
    }

    pub fn clear(&mut self) {
        self.queue.clear();
        self.break_off();
    }

    fn break_off(&mut self) {
        if let Some(a) = self.current.take() {
            self.interrupted = true;
            self.aborted.push(a);
        }
    }

    pub fn is_idle(&self) -> bool {
        self.current.is_none() && self.queue.is_empty()
    }

    /// All that is still to do, for a saved game; what was begun starts
    /// again, but nobody waits twice.
    pub fn orders(&self) -> Vec<Action> {
        let left = |t: f32| (t - self.elapsed).max(0.0);
        let first = self.current.clone().map(|a| match a {
            Action::Wait(t) => Action::Wait(left(t)),
            Action::Dive(t) => Action::Dive(left(t)),
            other => other,
        });
        first
            .into_iter()
            .chain(self.queue.iter().cloned())
            .collect()
    }

    pub fn from_orders(orders: Vec<Action>) -> ActionList {
        ActionList {
            queue: orders.into(),
            ..Default::default()
        }
    }

    /// Kind of the current action, as scripts name them (`EActionMove`, …).
    pub fn current_name(&self) -> &'static str {
        self.current.as_ref().map_or("", |a| a.name())
    }
}

impl Action {
    /// What scripts call this action.
    pub fn name(&self) -> &'static str {
        match self {
            Action::Move(_) | Action::MoveToObject(_) | Action::MoveToShoot(_) => "EActionMove",
            Action::EnterCar(_) => "EActionEnterCar",
            Action::LeaveCar => "EActionLeaveCar",
            Action::Wait(_) => "EActionWait",
            Action::Ask(_) => "EActionAskPerson",
            Action::TurnTo(_) | Action::TurnToObject(_) => "EActionTurnTo",
            Action::ReturnToBase => "EActionReturnToBase",
            Action::LightOn(_) => "EActionLightOn",
            Action::ExecuteCommand(..) => "EActionExecuteCommand",
            Action::DeleteOwner => "EActionDeleteOwner",
            Action::GetEquipment(..) => "EActionGetEquipment",
            Action::RemoveEquipment => "EActionRemoveEquipment",
            Action::Extinguish(..) => "EActionExtinguish",
            Action::ShowHide(_) => "EActionShowHide",
            Action::Heal(_) => "EActionTreatPerson",
            Action::Lift(_) => "EActionLiftPerson",
            Action::UnloadPerson => "EActionUnloadPerson",
            Action::PutInCar(_) => "EActionPutInCar",
            Action::Arrest(_) => "EActionArrestPerson",
            Action::Fight(..) => "EActionFistFight",
            Action::Release => "EActionRelease",
            Action::UseEquipment(..) => "EActionUseEquipment",
            Action::PlaceBarrier(_) => "EActionUseEquipment",
            Action::PickUp(_) => "EActionPickUp",
            Action::Pull(_) => "EActionPull",
            Action::StopPulling => "EActionStopPulling",
            Action::DogSearch(_) => "EActionDogSearch",
            Action::CallDog => "EActionCallDog",
            Action::ScoutHouse(_) => "EActionScout",
            Action::LetDownEngineer => "EActionLetDownEngineer",
            Action::LiftWithRope(_) => "EActionLiftWithRope",
            Action::ScoutArea => "EActionScout",
            Action::Use(_) => "EActionUse",
            Action::Repair(_) => "EActionRepair",
            Action::Halt(_) => "EActionHalt",
            Action::SwitchAnim(_) => "EActionSwitchAnim",
            Action::PlayAnim(..) => "EActionInterruptAnim",
            Action::EquipWeapon(_) => "EActionEquipWeapon",
            Action::Aim(_) => "EActionPrepareAim",
            Action::Shoot(_) => "EActionShoot",
            Action::SendPeople(..) => "EActionSendPeople",
            Action::Redirect => "EActionRedirect",
            Action::HaltVehicles(_) => "EActionHalt",
            Action::FlyTo(..) => "EActionFlyTo",
            Action::HeliFollow(_) => "EActionHeliFollow",
            Action::LoadUp(_) => "EActionLoadUp",
            Action::Unload(_) => "EActionUnload",
            Action::Install(on) => {
                if *on {
                    "EActionInstall"
                } else {
                    "EActionDeinstall"
                }
            }
            Action::InstallAt(_) | Action::LayBridge(_) => "EActionInstall",
            Action::Cool(_) => "EActionCool",
            Action::Throw(_) => "EActionThrow",
            Action::Negotiate(_) => "EActionNegotiate",
            Action::BasketUp => "EActionBasketUp",
            Action::BasketDown(_) => "EActionBasketDown",
            Action::EnterBasket(_) => "EActionEnterBasket",
            Action::TurnBase(_) => "EActionTurnBase",
            Action::CannonExtinguish(..) => "EActionCannonExtinguish",
            Action::StopUseCannon => "EActionStopUseCannon",
            Action::WaterCannon(_) => "EActionWaterOn",
            Action::EnterHouse(_) => "EActionEnterHouse",
            Action::LeaveHouse => "EActionLeaveHouse",
            Action::Dive(_) => "EActionDive",
            Action::EmptyBoat => "EActionEmptyBoat",
            Action::Drop => "EActionDrop",
            Action::LaunchBoat(_) => "EActionUnload",
            Action::CraneLift(_) => "EActionLiftWithCrane",
            Action::CraneDrop(_) => "EActionDropWithCrane",
            Action::MoveBucket(_) => "EActionMoveBucket",
            Action::Flatten(_) => "EActionPlanate",
            Action::PutInBase => "EActionPutInBase",
            Action::CheckVictim(_) => "EActionCheckVictim",
            Action::Evacuate(_) => "EActionEvacuate",
            Action::JumpIn(_) => "EActionJump",
            Action::ThrowStone(_) => "EActionThrowStone",
            Action::ThrowMolotov(_) => "EActionThrowMolotov",
            Action::RedirectCar => "EActionRedirectCar",
            Action::Tag(_) => "EActionTag",
            Action::Glide { .. } => "EActionMoveToPoint",
            Action::Disappear(_) => "EActionDisappear",
            Action::UsePath(_) => "EActionUsePath",
            Action::Unsupported(_) => "EActionUnknown",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_modes() {
        let mut l = ActionList::default();
        l.push(Push::Append, Action::Wait(1.0));
        l.push(Push::Append, Action::LeaveCar);
        l.push(Push::Insert, Action::DeleteOwner);
        assert_eq!(l.queue[0], Action::DeleteOwner);
        l.current = l.queue.pop_front();
        l.push(Push::NewList, Action::ReturnToBase);
        assert!(l.interrupted);
        assert_eq!(l.queue.len(), 1);
        assert!(l.current.is_none());
    }
}
