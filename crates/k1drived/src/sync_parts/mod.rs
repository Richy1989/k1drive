//! What the tasks of one folder's sync share: the steps that run now ([`running_steps`]), the
//! account's restores whose request is in flight ([`restore_requests`]), the wake of the plan
//! ([`sync_plan_wake`]), the plan's answers as last published
//! ([`published_plan`]), what a step answers ([`step_outcome`]), what holds sending
//! ([`sending_holds`]), whether the cloud has space ([`cloud_space`]), the folder's lease
//! ([`lease`]) and the states of the folders shared with the account ([`shared_folder_states`]).

pub(crate) mod lease;
pub(crate) mod cloud_space;
pub(crate) mod published_plan;
pub(crate) mod restore_requests;
pub(crate) mod running_steps;
pub(crate) mod sending_holds;
pub(crate) mod shared_folder_states;
pub(crate) mod step_outcome;
pub(crate) mod sync_plan_wake;
