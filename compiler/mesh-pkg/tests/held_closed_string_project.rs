//! Exercise the actual held compiler adapter and inventory types without
//! LLVM, codegen, or a meshc consumer build.
#[allow(dead_code)]
#[path = "../../meshc/src/verify_logic_closed_string.rs"]
mod closed_string;
#[allow(dead_code)]
#[path = "../../meshc/src/verify_inventory.rs"]
mod inventory;
#[allow(dead_code)]
#[path = "../../meshc/src/verify_logic_model.rs"]
mod model;
#[path = "../../meshc/src/verify_logic_project_string.rs"]
mod project_string;

#[path = "../../meshc/src/verify_logic_string_render.rs"]
mod string_render;
