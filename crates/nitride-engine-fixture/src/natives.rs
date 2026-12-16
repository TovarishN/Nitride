//! The host functions Engine.ngr names: one of each kind a program can
//! supply. Simple on purpose; they exist to exercise the interface.
use nitride_core::Diagnostic;
use nitride_core::boundary::{Remembered, Text};
use nitride_core::natives::{NativeBoundary, NativeScan, Natives, Preprocessor};
use nitride_core::preprocess::{CATEGORY, Directive, Preprocessed};

/// The end of the `=>` after a balanced `( … )` starting at `start`.
pub fn find_arrow(text: &dyn Text, start: usize) -> Option<usize> {
    text.remember(
        Remembered::new(0, "Engine.Fixture.FindArrow"),
        start,
        &|| {
            let mut at = start;
            let mut depth = 0usize;
            loop {
                match text.get(at)? {
                    '(' => depth += 1,
                    ')' if depth == 1 => break,
                    ')' => depth = depth.checked_sub(1)?,
                    _ if depth == 0 => return None,
                    ';' | '{' | '}' => return None,
                    _ => {}
                }
                at += 1;
            }
            at += 1;
            while text.get(at)?.is_ascii_whitespace() {
                at += 1;
            }
            (text.get(at)? == '=' && text.get(at + 1)? == '>').then_some((at + 2, 0))
        },
    )
    .map(|(end, _)| end)
}

/// The `}` that closes an interpolation hole whose code starts at `start`:
/// the first one outside nested brackets and plain strings.
pub fn find_hole_end(source: &str, start: usize) -> Option<usize> {
    find_end(source, start, b"}")
}

/// As [`find_hole_end`], or the `:` before the hole's format.
pub fn find_formatted_hole_end(source: &str, start: usize) -> Option<usize> {
    find_end(source, start, b":}")
}

fn find_end(source: &str, start: usize, ends: &[u8]) -> Option<usize> {
    let mut depth = 0usize;
    let mut quoted = false;
    for (at, byte) in source.as_bytes().iter().enumerate().skip(start) {
        match byte {
            b'"' => quoted = !quoted,
            _ if quoted => {}
            _ if depth == 0 && ends.contains(byte) => return Some(at),
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.checked_sub(1)?,
            _ => {}
        }
    }
    None
}

/// Masks `#if NAME` and `#endif` lines and the lines between them when NAME
/// is not a conditional symbol. Sections do not nest.
pub fn directives(source: &str, symbols: &[&str]) -> Preprocessed {
    let mut out = Preprocessed::default();
    let mut masked = String::with_capacity(source.len());
    let mut open: Option<([u32; 2], bool)> = None;
    let mut at = 0;
    for line in source.split_inclusive('\n') {
        let text = line.trim_end_matches(['\r', '\n']);
        let span = [at as u32, (at + text.len()) as u32];
        at += line.len();
        let active = open.is_none_or(|(_, active)| active);
        let directive = match text.split_once(' ').unwrap_or((text, "")) {
            ("#if", name) => {
                open = Some((span, symbols.contains(&name.trim())));
                Some("if")
            }
            ("#endif", _) => {
                if open.take().is_none() {
                    out.diagnostics
                        .push(Diagnostic::new(CATEGORY, span, "#endif without #if"));
                }
                Some("endif")
            }
            _ => None,
        };
        if directive.is_none() && active {
            masked.push_str(line);
            continue;
        }
        masked.extend(line.bytes().map(|b| match b {
            b'\r' | b'\n' => b as char,
            _ => ' ',
        }));
        match directive {
            Some(kind) => out.directives.push(Directive {
                kind: kind.into(),
                span,
                active: true,
            }),
            None => out.inactive.push(span),
        }
    }
    if let Some((span, _)) = open {
        out.diagnostics
            .push(Diagnostic::new(CATEGORY, span, "#if without #endif"));
    }
    out.masked = (masked != source).then_some(masked);
    out
}

/// The `engine` trivia policy.
pub static ENGINE: Preprocessor = Preprocessor {
    name: "engine",
    path: "nitride_engine_fixture::natives::ENGINE",
    run: directives,
};

/// Everything crates/nitride-engine-fixture/language needs.
pub const NATIVES: Natives = Natives {
    scans: &[NativeScan {
        name: "Engine.Fixture.FindArrow",
        path: "nitride_engine_fixture::natives::find_arrow",
        find: find_arrow,
    }],
    boundaries: &[
        NativeBoundary {
            name: "Engine.Fixture.FindHoleEnd",
            path: "nitride_engine_fixture::natives::find_hole_end",
            find: find_hole_end,
        },
        NativeBoundary {
            name: "Lexical.Fixture.FindHoleEnd",
            path: "nitride_engine_fixture::natives::find_formatted_hole_end",
            find: find_formatted_hole_end,
        },
    ],
    trivia: &[&ENGINE],
};
