//! Reusable simulation components for Shadow Tower.
//!
//! The airport application and its API remain in the binary; this library
//! currently exposes the independent ground-route building block.
pub mod faa;
pub mod ground;
pub mod osm;
pub mod topology;

pub mod air_route;
