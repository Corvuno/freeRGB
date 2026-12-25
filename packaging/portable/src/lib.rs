//! The portable folder: what an update package is and how it takes the place of
//! the version that is there. See `README.md`.
#![forbid(unsafe_code)]

pub mod package;
pub mod update;

#[cfg(test)]
mod tests;
