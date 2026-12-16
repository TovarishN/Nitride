//! Compiles the Engine language, as a program compiles its own.
#[path = "src/natives.rs"]
mod natives;

fn main() {
    let project = std::path::Path::new("language/Engine.nproj");
    let prepared = nitride_prepare::prepare_project_in(
        project,
        &nitride_prepare::DiskProjectReader,
        &natives::NATIVES,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    println!("cargo:rerun-if-changed=src/natives.rs");
    for input in &prepared.inputs {
        println!("cargo:rerun-if-changed={}", input.display());
    }
    let generated =
        nitride_codegen::generate_in(&prepared.data.to_string(), &natives::NATIVES).unwrap();
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    std::fs::write(out.join("engine.rs"), generated).unwrap();
}
