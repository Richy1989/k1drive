//! The names of a folder that stay local ([`ignore`]) and the machine's name in the names
//! of conflict copies ([`machine_name`]).

mod ignore;
pub(crate) mod machine_name;

pub(crate) use ignore::{IgnoreList, SharedIgnore};
