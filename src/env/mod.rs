//! What the environment a command runs in says about the code being
//! benchmarked: the git checkout ([`git`]) and the CI run around it ([`ci`]).

pub mod ci;
pub mod git;
