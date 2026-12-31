fn main() -> Result<(), Box<dyn std::error::Error>> {
    nitride::build::compile_project("language/nitride.nproj", "controller.rs")?;
    nitride::build::compile_project("cad/nitride.nproj", "cad.rs")?;
    Ok(())
}
