//! Every CSNitrogen profile vendored under languages/csharp prepares and
//! parses C#, and each admits the syntax of its version and not the next.
use std::path::{Path, PathBuf};

const PROFILES: [&str; 18] = [
    "CSharp1",
    "CSharp1Safe",
    "CSharp2",
    "CSharp3",
    "CSharp4",
    "CSharp5",
    "CSharp6",
    "CSharp7",
    "CSharp7_1",
    "CSharp7_2",
    "CSharp7_3",
    "CSharp8",
    "CSharp9",
    "CSharp10",
    "CSharp11",
    "CSharp12",
    "CSharp13",
    "CSharp14",
];

fn project(profile: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../languages/csharp")
        .join(profile)
        .join(format!("{profile}.nproj"))
}

/// Whether `profile` accepts each source, in order.
fn accepts(profile: &str, sources: &[&str]) -> Vec<bool> {
    static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let call = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let directory = std::env::temp_dir().join(format!(
        "nitride-csharp-profiles-{}-{call}",
        std::process::id()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let paths: Vec<String> = sources
        .iter()
        .enumerate()
        .map(|(index, source)| {
            let path = directory.join(format!("{index}.cs"));
            std::fs::write(&path, source).unwrap();
            path.display().to_string()
        })
        .collect();
    let observations = nitride_cli::parse_project(&project(profile), &paths)
        .unwrap_or_else(|e| panic!("{profile}: {e}"));
    std::fs::remove_dir_all(&directory).unwrap();
    observations.iter().map(|o| o["ok"] == true).collect()
}

const CLASS: &str = "namespace N { class C { int F(int x) { return x + 1; } } }\n";
const GENERIC: &str = "class C<T> { T F(T x) { return x; } }\n";
const ASYNC: &str = "class C { async System.Threading.Tasks.Task F() { await F(); } }\n";
const INTERPOLATED: &str =
    "class C { string F(int a, int b) { return $\"{a}-{b,3:x}\" + $@\"{a}\"; } }\n";

#[test]
fn every_profile_parses_csharp() {
    for profile in PROFILES {
        assert_eq!(accepts(profile, &[CLASS]), [true], "{profile}");
    }
}

#[test]
fn profiles_admit_their_version_and_not_the_next() {
    assert_eq!(accepts("CSharp1", &[GENERIC]), [false]);
    assert_eq!(accepts("CSharp2", &[GENERIC]), [true]);
    assert_eq!(accepts("CSharp4", &[ASYNC]), [false]);
    assert_eq!(accepts("CSharp5", &[ASYNC, INTERPOLATED]), [true, false]);
    for profile in ["CSharp6", "CSharp7", "CSharp10", "CSharp14"] {
        assert_eq!(
            accepts(profile, &[ASYNC, INTERPOLATED]),
            [true, true],
            "{profile}"
        );
    }
}

/// A fresh temporary directory holding `files`.
fn directory(files: &[(&str, &str)]) -> PathBuf {
    static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let call = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let directory = std::env::temp_dir().join(format!(
        "nitride-csharp-observe-{}-{call}",
        std::process::id()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    for (name, text) in files {
        std::fs::write(directory.join(name), text).unwrap();
    }
    directory
}

/// The rule of each node `manifest`'s language observes in `source`.
fn rules(manifest: &Path, source: &Path) -> Vec<String> {
    let observation =
        &nitride_cli::parse_project(manifest, &[source.display().to_string()]).unwrap()[0];
    assert_eq!(observation["ok"], true, "{observation}");
    observation["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["rule"].as_str().unwrap().to_owned())
        .collect()
}

/// As in Nitrogen, a rule whose body tests context is not an alias, though
/// specialization folds its body to one reference: its node is observed.
#[test]
fn a_context_tested_rule_keeps_its_node() {
    let root = directory(&[
        (
            "T.ngr",
            "syntax module T\n{\n context V;\n token A = \"a\";\n token B = \"b\";\n syntax Fmt = (context(V) Value:A) / (!context(V) Value:B);\n syntax Hole = \"{\" Format:Fmt? \"}\";\n syntax Start = \"x\" with(V = false) Hole;\n}\n",
        ),
        (
            "T.nproj",
            "language T\n{\n  extensions .t;\n  grammar T.ngr;\n  start T.Start;\n}\n",
        ),
        ("s.t", "x{b}"),
    ]);
    assert_eq!(
        rules(&root.join("T.nproj"), &root.join("s.t")),
        ["T.Start", "T.Hole", "T.Fmt", "T.B"]
    );
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn interpolation_formats_are_observed() {
    let root = directory(&[(
        "f.cs",
        "class C { string F(int a) { return $\"{a:x}\"; } }\n",
    )]);
    let observed = rules(&project("CSharp6"), &root.join("f.cs"));
    let format = observed
        .iter()
        .position(|r| r == "CSharp.InterpolatedStrings.InterpolationFormat")
        .expect("InterpolationFormat node");
    assert_eq!(
        observed[format + 1],
        "CSharp.InterpolatedStrings.RegularFormatText"
    );
    std::fs::remove_dir_all(&root).unwrap();
}
