fn main() -> Result<(), Box<dyn std::error::Error>> {
    nitride::build::compile_project("language/nitride.nproj", "limits.rs")?;
    Ok(())
}
