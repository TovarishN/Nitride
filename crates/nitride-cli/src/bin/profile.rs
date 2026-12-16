#[cfg(not(feature = "uninstrumented-profiler"))]
#[global_allocator]
static ALLOCATOR: nitride_cli::profile::CountingSystem = nitride_cli::profile::CountingSystem;

fn main() -> std::process::ExitCode {
    nitride_cli::profile::run(&[])
}
