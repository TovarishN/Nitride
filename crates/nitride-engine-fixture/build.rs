//! Compiles the test languages, as a program compiles its own.
#[path = "src/natives.rs"]
mod natives;

fn main() {
    compile("language/Engine.nproj", "engine.rs");
    compile("lexical/project.json", "lexical.rs");
    compile("views/Views.nproj", "views.rs");
    println!("cargo:rerun-if-changed=src/natives.rs");
}

fn compile(project: &str, output: &str) {
    let prepared = nitride_prepare::prepare_project_in(
        std::path::Path::new(project),
        &nitride_prepare::DiskProjectReader,
        &natives::NATIVES,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    for input in &prepared.inputs {
        println!("cargo:rerun-if-changed={}", input.display());
    }
    let data = prepared.data.to_string();
    let mut generated = nitride_codegen::generate_in(&data, &natives::NATIVES).unwrap();
    generated += &nitride_codegen::views(&data).unwrap();
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    std::fs::write(out.join(output), generated).unwrap();
}
