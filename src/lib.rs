//! Reusable simulation components for Shadow Tower.
//!
//! The airport application and its API remain in the binary; this library
//! exposes geometry and a headless, deterministic airport-operations model.
pub mod faa;
pub mod ground;
pub mod operations;
pub mod operations_benchmark;
pub mod operations_controller;
pub mod operations_graph;
pub mod operations_surface;
pub mod osm;
pub mod surface;
pub mod topology;

pub mod air_route;

pub mod procedures;

pub mod navigation_graph;

pub mod procedure_flight;

mod turn_path;

pub mod arrival_flight;

pub mod controller_actions;

pub mod surface_traffic;
pub mod taxi_following;
