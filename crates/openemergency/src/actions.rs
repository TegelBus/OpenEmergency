//! What units are told to do, one step after the other (EM4's action lists).

use std::collections::VecDeque;

use glam::Vec2;

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Go to a point.
    Move(Vec2),
    /// Go next to another object (`TARGET_PASSENGERDOOR` etc.).
    MoveToObject(u32),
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
    SwitchAnim(&'static str),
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

#[derive(Debug, Clone, Default)]
pub struct ActionList {
    pub queue: VecDeque<Action>,
    /// The action being carried out.
    pub current: Option<Action>,
    /// Seconds spent on the current action.
    pub elapsed: f32,
    /// Set when the current action was replaced and the unit must stop
    /// what it was doing.
    pub interrupted: bool,
}

impl ActionList {
    pub fn push(&mut self, mode: Push, action: Action) {
        match mode {
            Push::NewList => {
                self.queue.clear();
                if self.current.take().is_some() {
                    self.interrupted = true;
                }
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
                if self.current.take().is_some() {
                    self.interrupted = true;
                }
                self.queue.push_front(action);
            }
        }
    }

    pub fn clear(&mut self) {
        self.queue.clear();
        if self.current.take().is_some() {
            self.interrupted = true;
        }
    }

    pub fn is_idle(&self) -> bool {
        self.current.is_none() && self.queue.is_empty()
    }

    /// Kind of the current action, as scripts name them (`EActionMove`, …).
    pub fn current_name(&self) -> &'static str {
        match &self.current {
            Some(Action::Move(_)) | Some(Action::MoveToObject(_)) => "EActionMove",
            Some(Action::EnterCar(_)) => "EActionEnterCar",
            Some(Action::LeaveCar) => "EActionLeaveCar",
            Some(Action::Wait(_)) => "EActionWait",
            Some(Action::TurnTo(_)) | Some(Action::TurnToObject(_)) => "EActionTurnTo",
            Some(Action::ReturnToBase) => "EActionReturnToBase",
            Some(Action::LightOn(_)) => "EActionLightOn",
            Some(Action::ExecuteCommand(..)) => "EActionExecuteCommand",
            Some(Action::DeleteOwner) => "EActionDeleteOwner",
            Some(Action::GetEquipment(..)) => "EActionGetEquipment",
            Some(Action::RemoveEquipment) => "EActionRemoveEquipment",
            Some(Action::Extinguish(..)) => "EActionExtinguish",
            Some(Action::ShowHide(_)) => "EActionShowHide",
            Some(Action::Heal(_)) => "EActionTreatPerson",
            Some(Action::Lift(_)) => "EActionLift",
            Some(Action::UnloadPerson) => "EActionUnloadPerson",
            Some(Action::PutInCar(_)) => "EActionPutInCar",
            Some(Action::Arrest(_)) => "EActionArrest",
            Some(Action::Release) => "EActionRelease",
            Some(Action::UseEquipment(..)) => "EActionUseEquipment",
            Some(Action::PlaceBarrier(_)) => "EActionUseEquipment",
            Some(Action::PickUp(_)) => "EActionPickUp",
            Some(Action::Pull(_)) => "EActionPull",
            Some(Action::StopPulling) => "EActionStopPulling",
            Some(Action::DogSearch(_)) => "EActionDogSearch",
            Some(Action::CallDog) => "EActionCallDog",
            Some(Action::ScoutHouse(_)) => "EActionScoutHouse",
            Some(Action::LetDownEngineer) => "EActionLetDownEngineer",
            Some(Action::LiftWithRope(_)) => "EActionLiftWithRope",
            Some(Action::ScoutArea) => "EActionScoutArea",
            Some(Action::Use(_)) => "EActionUse",
            Some(Action::Repair(_)) => "EActionRepair",
            Some(Action::Halt(_)) => "EActionHalt",
            Some(Action::SwitchAnim(_)) => "EActionSwitchAnim",
            Some(Action::EquipWeapon(_)) => "EActionEquipWeapon",
            Some(Action::Aim(_)) => "EActionPrepareAim",
            Some(Action::Shoot(_)) => "EActionShoot",
            Some(Action::SendPeople(..)) => "EActionSendPeople",
            Some(Action::Redirect) => "EActionRedirect",
            Some(Action::HaltVehicles(_)) => "EActionHalt",
            Some(Action::FlyTo(..)) => "EActionFlyTo",
            Some(Action::HeliFollow(_)) => "EActionHeliFollow",
            Some(Action::LoadUp(_)) => "EActionLoadUp",
            Some(Action::Unload(_)) => "EActionUnload",
            Some(Action::Install(on)) => {
                if *on {
                    "EActionInstall"
                } else {
                    "EActionDeinstall"
                }
            }
            Some(Action::InstallAt(_)) => "EActionInstall",
            Some(Action::Cool(_)) => "EActionCool",
            Some(Action::Throw(_)) => "EActionThrow",
            Some(Action::Negotiate(_)) => "EActionNegotiate",
            Some(Action::BasketUp) => "EActionBasketUp",
            Some(Action::BasketDown(_)) => "EActionBasketDown",
            Some(Action::EnterBasket(_)) => "EActionEnterBasket",
            Some(Action::TurnBase(_)) => "EActionTurnBase",
            Some(Action::CannonExtinguish(..)) => "EActionCannonExtinguish",
            Some(Action::StopUseCannon) => "EActionStopUseCannon",
            Some(Action::WaterCannon(_)) => "EActionWaterOn",
            Some(Action::EnterHouse(_)) => "EActionEnterHouse",
            Some(Action::LeaveHouse) => "EActionLeaveHouse",
            Some(Action::Dive(_)) => "EActionDive",
            Some(Action::EmptyBoat) => "EActionEmptyBoat",
            Some(Action::Drop) => "EActionDrop",
            Some(Action::LaunchBoat(_)) => "EActionUnload",
            Some(Action::CraneLift(_)) => "EActionLiftWithCrane",
            Some(Action::CraneDrop(_)) => "EActionDropWithCrane",
            Some(Action::MoveBucket(_)) => "EActionMoveBucket",
            Some(Action::Flatten(_)) => "EActionPlanate",
            Some(Action::Unsupported(_)) => "EActionUnknown",
            None => "",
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
